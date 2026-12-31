// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The receivers: a controller for the IS-12 (Interface Specification 12) device that the page opens.
//!
//! To open a device, the controller opens a WebSocket and sends GetMemberDescriptors(recurse) on the root. It sends
//! GetControlClass(includeInherited) for each class that the device uses (the standard's own descriptors when the
//! device has no class manager), Get on each property, and a subscription to each object. Then it keeps the
//! property-changed notifications in the tree. It closes the device 20 seconds after the page stops asking.
//!
//! Why it is a separate file: the controller is a job apart from the transmitters (server.rs) and from the finder
//! (finder.rs). lib.rs calls want(), command(), facts() and status(); this file re-exports start() and
//! refresh_soon() from finder.rs.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

use crate::finder::{apis, endpoints, ASKED};
use crate::model;
use crate::server::CONTROL_TYPE;

pub use crate::finder::{refresh_soon, start};

/// The time that a device stays open after the page's last ask. Why: a hidden page must not keep a connection.
const KEEP_OPEN: Duration = Duration::from_secs(20);
/// The largest value (as JSON (JavaScript Object Notation) text) that the status gives whole. Why: a large value goes to the page as a preview.
const BIG: usize = 4000;
/// The most that the controller takes from one device: the length of a message, the objects, the properties of all of
/// them, and the items that notifications add to one sequence. Why: each of them comes from the device and is kept.
const LONGEST_MESSAGE: usize = 16 * 1024 * 1024;
const MOST_OBJECTS: usize = 10_000;
const MOST_PROPERTIES: usize = 200_000;
const MOST_ITEMS: usize = 10_000;

/// One command from the page to an open device, with the channel of its reply. Why: command() waits for the reply.
struct Command {
    oid: u32,
    method: Value,
    arguments: Value,
    reply: Sender<Value>,
}

/// The tree of an open device: its state, its objects (with properties and methods) and the count of notifications.
///
/// Why: the client thread writes it; status() shows it.
#[derive(Default)]
struct Tree {
    state: String,
    error: Option<String>,
    /// oid → the object's description (its oid, owner, role, path, depth, classId, className, properties and methods)
    objects: BTreeMap<u32, Value>,
    order: Vec<u32>,
    notifications: u64,
}

/// One open device: when the page last wanted it, its tree, its command channel and its start.
///
/// Why: want() keeps it open; the client closes it 20 seconds after the last want.
struct Open {
    wanted: Instant,
    tree: Arc<Mutex<Tree>>,
    sender: Sender<Command>,
    started: Instant,
}

/// Locks the open devices, by href. Why: want(), command(), facts() and status() share them.
fn open() -> MutexGuard<'static, HashMap<String, Open>> {
    static OPEN_DEVICES: OnceLock<Mutex<HashMap<String, Open>>> = OnceLock::new();
    OPEN_DEVICES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Gives the controller for GET /api/plugins: (controls heard, of them on other hosts, open now).
///
/// Why: lib.rs devices() shows it.
pub fn facts() -> (usize, usize, usize) {
    let (heard, others) = { let endpoints_heard = endpoints(); (endpoints_heard.len(), endpoints_heard.values().filter(|endpoint| !endpoint.mine).count()) };
    (heard, others, open().len())
}

/// Marks `href` as wanted by the page, and opens it when it is not open (or tries again 5 seconds after a drop).
///
/// Why: GET /api/is12?open=<href> calls it each poll.
pub fn want(href: &str) {
    let mut open_devices = open();
    if let Some(device) = open_devices.get_mut(href) {
        device.wanted = Instant::now();
        let dead = matches!(device.tree.lock().unwrap().state.as_str(), "closed" | "error");
        // Try a dropped one again after 5 seconds.
        if !(dead && device.started.elapsed() > Duration::from_secs(5)) {
            return;
        }
    }
    let (sender, receiver) = channel();
    let tree = Arc::new(Mutex::new(Tree { state: "connecting".into(), ..Default::default() }));
    open_devices.insert(href.to_string(), Open { wanted: Instant::now(), tree: tree.clone(), sender, started: Instant::now() });
    let owned_href = href.to_string();
    std::thread::Builder::new()
        .name("is12-controller".into())
        .spawn(move || {
            let outcome = client(&owned_href, &tree, receiver);
            let mut tree_guard = tree.lock().unwrap();
            match outcome {
                Ok(()) => tree_guard.state = "closed".into(),
                Err(client_error) => {
                    tree_guard.state = "error".into();
                    tree_guard.error = Some(client_error.clone());
                    drop(tree_guard);
                    crate::event(format!("IS-12 {owned_href}: {client_error}"));
                }
            }
        })
        .ok();
}

/// Sends a command from the page to an open device, and gives its result (at most 5 seconds).
///
/// Why: POST /api/is12 {set} and {invoke} use it.
pub fn command(href: &str, oid: u32, method: Value, arguments: Value) -> Result<Value, String> {
    let sender = open().get(href).map(|open_device| open_device.sender.clone()).ok_or("not open: open the device first")?;
    let (reply_sender, reply_receiver) = channel();
    sender.send(Command { oid, method, arguments, reply: reply_sender }).map_err(|_| "the connection is closed".to_string())?;
    reply_receiver.recv_timeout(Duration::from_secs(5)).map_err(|_| "no answer in 5 s".to_string())
}

/// Gives the host and the port of a ws:// URL (Uniform Resource Locator) (wss:// is refused). Why: client() connects to them.
fn parse_websocket_url(href: &str) -> Result<(String, u16), String> {
    if href.starts_with("wss://") {
        return Err("wss:// (TLS) is not supported by this controller".into());
    }
    let rest = href.strip_prefix("ws://").ok_or("not a ws:// URL")?;
    let hostport = rest.split('/').next().unwrap_or("");
    let (host, port) = match hostport.rsplit_once(':') {
        Some((host, port)) => (host.trim_matches(['[', ']']).to_string(), port.parse().map_err(|_| "bad port")?),
        None => (hostport.to_string(), 80),
    };
    Ok((host, port))
}

/// One controller's WebSocket, and the next command handle. Why: client() sends all commands through it.
struct Connection {
    websocket: WebSocket<TcpStream>,
    next: u64,
}

/// Gives a property id {level, index} as a pair. Why: notifications and properties compare ids.
fn property_id_pair(property_id: &Value) -> Option<(u64, u64)> {
    Some((property_id["level"].as_u64()?, property_id["index"].as_u64()?))
}

/// Applies a notification to the tree. Why: the tree must follow the device's changes.
fn apply(tree: &Arc<Mutex<Tree>>, message: &Value) {
    let mut tree_guard = tree.lock().unwrap();
    for notification in message["notifications"].as_array().into_iter().flatten() {
        let Some(oid) = notification["oid"].as_u64() else { continue };
        let Some(id) = property_id_pair(&notification["eventData"]["propertyId"]) else { continue };
        let change_type = notification["eventData"]["changeType"].as_u64().unwrap_or(0);
        let value = notification["eventData"]["value"].clone();
        let sequence_index = notification["eventData"]["sequenceItemIndex"].as_u64();
        tree_guard.notifications += 1;
        if let Some(object) = tree_guard.objects.get_mut(&(oid as u32)) {
            if let Some(property) = object["props"].as_array_mut().and_then(|properties| properties.iter_mut().find(|property| property_id_pair(&property["id"]) == Some(id))) {
                match (change_type, sequence_index) {
                    // ValueChanged.
                    (0, _) => property["value"] = value,
                    // SequenceItemAdded / Changed / Removed.
                    (1, _) => {
                        if let Some(sequence) = property["value"].as_array_mut().filter(|sequence| sequence.len() < MOST_ITEMS) {
                            sequence.push(value)
                        }
                    }
                    (2, Some(item_index)) => {
                        if let Some(item) = property["value"].as_array_mut().and_then(|sequence| sequence.get_mut(item_index as usize)) {
                            *item = value
                        }
                    }
                    (3, Some(item_index)) => {
                        if let Some(sequence) = property["value"].as_array_mut() {
                            if (item_index as usize) < sequence.len() {
                                sequence.remove(item_index as usize);
                            }
                        }
                    }
                    _ => {}
                }
                property["changed"] = json!(wbs_common::now_seconds());
            }
        }
    }
}

impl Connection {
    /// Sends `commands` (oid, methodId, arguments) in one frame, and waits for each response (in order).
    ///
    /// Why: a walk sends many commands at a time. Notifications that come between go into the tree.
    fn call(&mut self, commands: &[(u32, Value, Value)], tree: &Arc<Mutex<Tree>>) -> Result<Vec<Value>, String> {
        if commands.is_empty() {
            return Ok(Vec::new());
        }
        // Handles are 1 … 65535.
        if self.next + commands.len() as u64 > 65535 {
            self.next = 1;
        }
        let first = self.next;
        let list: Vec<Value> = commands
            .iter()
            .enumerate()
            .map(|(offset, (oid, method_id, arguments))| json!({"handle": first + offset as u64, "oid": oid, "methodId": method_id, "arguments": arguments}))
            .collect();
        self.next += commands.len() as u64;
        self.websocket.send(Message::text(json!({"messageType": 0, "commands": list}).to_string())).map_err(|send_error| send_error.to_string())?;
        let mut got: HashMap<u64, Value> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while got.len() < commands.len() {
            if Instant::now() > deadline {
                return Err("no answer in 10 s".into());
            }
            match self.read()? {
                Some(message) if message["messageType"] == 1 => {
                    for response in message["responses"].as_array().into_iter().flatten() {
                        // Only what was asked: a device could give any number of others.
                        if let Some(handle) = response["handle"].as_u64().filter(|handle| (first..self.next).contains(handle)) {
                            got.insert(handle, response["result"].clone());
                        }
                    }
                }
                Some(message) if message["messageType"] == 2 => apply(tree, &message),
                Some(message) if message["messageType"] == 5 => return Err(format!("device error {}: {}", message["status"], message["errorMessage"].as_str().unwrap_or(""))),
                _ => {}
            }
        }
        Ok((0..commands.len()).map(|offset| got.remove(&(first + offset as u64)).unwrap_or(Value::Null)).collect())
    }

    /// Reads one message, or None after the read time limit. Why: the live loop must also serve the page's commands.
    fn read(&mut self) -> Result<Option<Value>, String> {
        match self.websocket.read() {
            Ok(Message::Text(text)) => Ok(serde_json::from_str(text.as_str()).ok()),
            Ok(Message::Close(_)) => Err("closed by the device".into()),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(read_error)) if matches!(read_error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
            Err(read_error) => Err(read_error.to_string()),
        }
    }
}

/// The most blocks around an object. Why: `role_path` must end when a device says that two blocks own each other.
const DEEPEST: usize = 64;

/// Gives the roles from the root block down to the object `oid`, with its own role last.
///
/// Why: the page shows each object by its path. The owners come from the device.
fn role_path(by_oid: &HashMap<u64, Value>, oid: u64) -> Vec<String> {
    let mut path_parts = Vec::new();
    let mut at = by_oid.get(&oid);
    while let Some(object) = at.filter(|_| path_parts.len() < DEEPEST) {
        path_parts.push(object["role"].as_str().unwrap_or("?").to_string());
        at = object["owner"].as_u64().filter(|owner_oid| *owner_oid != object["oid"].as_u64().unwrap_or(0)).and_then(|owner_oid| by_oid.get(&owner_oid));
    }
    path_parts.reverse();
    path_parts
}

/// The client thread of one open device: connect, walk the tree, subscribe, then live until the page stops wanting it.
///
/// Why: want() starts it.
fn client(href: &str, tree: &Arc<Mutex<Tree>>, receiver: Receiver<Command>) -> Result<(), String> {
    let (host, port) = parse_websocket_url(href)?;
    let address = (host.as_str(), port).to_socket_addrs().map_err(|resolve_error| resolve_error.to_string())?.next().ok_or("no address")?;
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|connect_error| format!("connect: {connect_error}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let limits = tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(LONGEST_MESSAGE)).max_frame_size(Some(LONGEST_MESSAGE));
    let (websocket, _) = tungstenite::client::client_with_config(href, stream, Some(limits)).map_err(|handshake_error| format!("WebSocket: {handshake_error}"))?;
    let mut connection = Connection { websocket, next: 1 };
    connection.websocket.get_mut().set_read_timeout(Some(Duration::from_millis(100))).ok();
    tree.lock().unwrap().state = "walking".into();

    // The tree.
    let members = connection.call(&[(1, json!({"level": 2, "index": 1}), json!({"recurse": true}))], tree)?.remove(0);
    if members["status"] != 200 {
        return Err(format!("GetMemberDescriptors: {} {}", members["status"], members["errorMessage"].as_str().unwrap_or("")));
    }
    let mut objects_found: Vec<Value> = vec![json!({"oid": 1, "role": "root", "classId": [1, 1], "owner": null, "userLabel": null, "description": "root block"})];
    objects_found.extend(members["value"].as_array().cloned().unwrap_or_default());
    if objects_found.len() > MOST_OBJECTS {
        return Err(format!("the device has more than {MOST_OBJECTS} objects"));
    }
    // The classes: from the device's class manager, else the standard's.
    let class_manager = objects_found.iter().find(|member| member["classId"] == json!([1, 3, 2])).and_then(|member| member["oid"].as_u64());
    let mut class_ids: Vec<Value> = Vec::new();
    for object in &objects_found {
        if !class_ids.contains(&object["classId"]) {
            class_ids.push(object["classId"].clone());
        }
    }
    let mut classes: HashMap<String, Value> = HashMap::new();
    if let Some(class_manager) = class_manager {
        let class_commands: Vec<(u32, Value, Value)> = class_ids.iter().map(|class_id| (class_manager as u32, json!({"level": 3, "index": 1}), json!({"classId": class_id, "includeInherited": true}))).collect();
        for (class_id, reply) in class_ids.iter().zip(connection.call(&class_commands, tree)?) {
            if reply["status"] == 200 {
                classes.insert(class_id.to_string(), reply["value"].clone());
            }
        }
    }
    for class_id in &class_ids {
        if !classes.contains_key(&class_id.to_string()) {
            // The nearest standard class.
            let mut id: Vec<i64> = class_id.as_array().map(|numbers| numbers.iter().filter_map(|number| number.as_i64()).collect()).unwrap_or_default();
            while !id.is_empty() {
                if let Some(descriptor) = model::class_descriptor(&id, true) {
                    classes.insert(class_id.to_string(), descriptor);
                    break;
                }
                id = model::parent(&id).unwrap_or_default();
            }
        }
    }
    // The role paths and the depth.
    let by_oid: HashMap<u64, Value> = objects_found.iter().filter_map(|object| Some((object["oid"].as_u64()?, object.clone()))).collect();
    let path_of = |oid: u64| role_path(&by_oid, oid);
    // Each property of each object.
    let mut gets: Vec<(u32, Value, Value)> = Vec::new();
    let mut want: Vec<(u32, Value)> = Vec::new();
    for object in &objects_found {
        let oid = object["oid"].as_u64().unwrap_or(0) as u32;
        let class_descriptor = classes.get(&object["classId"].to_string());
        for property in class_descriptor.and_then(|class_descriptor| class_descriptor["properties"].as_array()).into_iter().flatten() {
            gets.push((oid, json!({"level": 1, "index": 1}), json!({"id": property["id"]})));
            want.push((oid, property.clone()));
        }
        if gets.len() > MOST_PROPERTIES {
            return Err(format!("the device has more than {MOST_PROPERTIES} properties"));
        }
    }
    let mut values = Vec::new();
    for chunk in gets.chunks(100) {
        values.extend(connection.call(chunk, tree)?);
    }
    {
        let mut tree_guard = tree.lock().unwrap();
        // The properties are in the order of the objects: each object takes its own, and none is looked for twice.
        let mut replies = want.iter().zip(&values).peekable();
        for object in &objects_found {
            let oid = object["oid"].as_u64().unwrap_or(0) as u32;
            let class_descriptor = classes.get(&object["classId"].to_string()).cloned().unwrap_or(Value::Null);
            let path = path_of(oid as u64);
            let properties: Vec<Value> = std::iter::from_fn(|| replies.next_if(|((want_oid, _), _)| *want_oid == oid))
                .map(|((_, property), reply)| {
                    json!({"id": property["id"], "name": property["name"], "typeName": property["typeName"], "readOnly": property["isReadOnly"], "nullable": property["isNullable"],
                           "sequence": property["isSequence"], "status": reply["status"], "value": reply["value"], "error": reply["errorMessage"]})
                })
                .collect();
            let methods: Vec<Value> = class_descriptor["methods"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|method| json!({"id": method["id"], "name": method["name"], "params": method["parameters"].as_array().map(|parameters| parameters.iter().map(|parameter| parameter["name"].clone()).collect::<Vec<_>>()).unwrap_or_default()}))
                .collect();
            tree_guard.objects.insert(oid, json!({
                "oid": oid, "owner": object["owner"], "role": object["role"], "path": path, "depth": path.len().saturating_sub(1),
                "classId": object["classId"], "className": class_descriptor["name"], "description": object["description"], "props": properties, "methods": methods,
            }));
            tree_guard.order.push(oid);
        }
    }
    // Subscribe to each object.
    let oids: Vec<u32> = tree.lock().unwrap().order.clone();
    connection.websocket.send(Message::text(json!({"messageType": 3, "subscriptions": oids}).to_string())).map_err(|send_error| send_error.to_string())?;
    tree.lock().unwrap().state = "live".into();

    // Live: notifications in, the page's commands out.
    let mut pending: HashMap<u64, (Command, u32)> = HashMap::new();
    loop {
        if wbs_common::is_shutting_down() {
            return Ok(());
        }
        let wanted = open().get(href).map(|open_device| open_device.wanted.elapsed() < KEEP_OPEN).unwrap_or(false);
        if !wanted {
            let _ = connection.websocket.close(None);
            open().remove(href);
            return Ok(());
        }
        while let Ok(command) = receiver.try_recv() {
            let handle = connection.next;
            connection.next = if connection.next >= 65535 { 1 } else { connection.next + 1 };
            let frame = json!({"messageType": 0, "commands": [{"handle": handle, "oid": command.oid, "methodId": command.method, "arguments": command.arguments}]});
            connection.websocket.send(Message::text(frame.to_string())).map_err(|send_error| send_error.to_string())?;
            pending.insert(handle, (command, 0));
        }
        match connection.read()? {
            Some(message) if message["messageType"] == 2 => apply(tree, &message),
            Some(message) if message["messageType"] == 1 => {
                for response in message["responses"].as_array().into_iter().flatten() {
                    let Some((command, _)) = response["handle"].as_u64().and_then(|handle| pending.remove(&handle)) else { continue };
                    // A Set that worked: put the value into the tree too (a device need not tell its own controller).
                    if command.method == json!({"level": 1, "index": 2}) && response["result"]["status"] == 200 {
                        let notification = json!({"notifications": [{"oid": command.oid, "eventData": {"propertyId": command.arguments["id"], "changeType": 0, "value": command.arguments["value"]}}]});
                        apply(tree, &notification);
                    }
                    let _ = command.reply.send(response["result"].clone());
                }
            }
            _ => {}
        }
    }
}

/// Gives a value for the page: a large one is cut to a preview. Why: the poll must stay small.
fn small(value: &Value) -> Value {
    let text = value.to_string();
    if text.len() <= BIG {
        value.clone()
    } else {
        json!({"_cut": true, "size": text.len(), "preview": text.chars().take(600).collect::<String>()})
    }
}

/// Gives the receivers for GET /api/is12: the endpoints, the open tree, the APIs and the URLs added by hand.
///
/// Why: the IS-12 face shows them. Each call marks the page as asking (the finder is lazy).
pub fn status(opened: Option<&str>) -> Value {
    *ASKED.lock().unwrap() = Some(Instant::now());
    let list: Vec<Value> = endpoints()
        .values()
        .map(|endpoint| json!({"href": endpoint.href, "label": endpoint.label, "device_id": endpoint.device_id, "node": endpoint.node, "via": endpoint.via, "mine": endpoint.mine, "seen": endpoint.seen}))
        .collect();
    let tree = opened.and_then(|href| open().get(href).map(|open_device| open_device.tree.clone())).map(|opened_tree| {
        let opened_tree = opened_tree.lock().unwrap();
        let objects: Vec<Value> = opened_tree
            .order
            .iter()
            .filter_map(|oid| opened_tree.objects.get(oid))
            .map(|object| {
                let mut object = object.clone();
                if let Some(properties) = object["props"].as_array_mut() {
                    for property in properties {
                        property["value"] = small(&property["value"]);
                    }
                }
                object
            })
            .collect();
        json!({"href": opened, "state": opened_tree.state, "error": opened_tree.error, "notifications": opened_tree.notifications, "objects": objects})
    });
    json!({"endpoints": list, "open": tree, "apis": apis().values().map(|(kind, base, name)| json!({"kind": kind, "base": base, "name": name})).collect::<Vec<_>>(),
           "manual": crate::state().manual.clone(), "control_type": CONTROL_TYPE})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The path of an object goes from the root down, and ends when two blocks own each other.
    #[test]
    fn a_role_path_always_ends() {
        let objects = |owner_of_two: u64| -> HashMap<u64, Value> {
            [(1, "root", Value::Null), (2, "block", json!(owner_of_two)), (3, "gain", json!(2))].into_iter().map(|(oid, role, owner)| (oid, json!({"oid": oid, "role": role, "owner": owner}))).collect()
        };
        assert_eq!(role_path(&objects(1), 3), ["root", "block", "gain"]);
        assert_eq!(role_path(&objects(3), 3).len(), DEEPEST);
    }

    /// A device on a free port of this computer. It answers the first command with `members`, and gives its address.
    fn device(members: Value) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("ws://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut websocket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let asked: Value = serde_json::from_str(websocket.read().unwrap().to_text().unwrap()).unwrap();
            let answer = json!({"messageType": 1, "responses": [{"handle": asked["commands"][0]["handle"], "result": {"status": 200, "value": members}}]});
            let _ = websocket.send(Message::text(answer.to_string()));
            let _ = websocket.read();
        });
        address
    }

    #[test]
    fn a_device_with_too_many_objects_is_refused() {
        let member = |oid: usize| json!({"oid": oid, "role": "r", "classId": [1], "owner": 1});
        let address = device(Value::Array((2..MOST_OBJECTS + 3).map(member).collect()));
        let error = client(&address, &Default::default(), channel().1).unwrap_err();
        assert!(error.contains("more than 10000 objects"), "{error}");
        let address = device(json!([{"oid": 2, "role": "x".repeat(LONGEST_MESSAGE), "classId": [1], "owner": 1}]));
        let error = client(&address, &Default::default(), channel().1).unwrap_err();
        assert!(error.to_lowercase().contains("too long") || error.contains("too big") || error.contains("Space limit"), "{error}");
    }

    #[test]
    fn a_sequence_does_not_grow_without_end() {
        let tree = Arc::new(Mutex::new(Tree::default()));
        tree.lock().unwrap().objects.insert(2, json!({"props": [{"id": {"level": 1, "index": 1}, "value": []}]}));
        let added = json!({"oid": 2, "eventData": {"propertyId": {"level": 1, "index": 1}, "changeType": 1, "value": 5}});
        for _ in 0..3 {
            apply(&tree, &json!({"notifications": vec![added.clone(); MOST_ITEMS]}));
        }
        assert_eq!(tree.lock().unwrap().objects[&2]["props"][0]["value"].as_array().unwrap().len(), MOST_ITEMS);
    }
}
