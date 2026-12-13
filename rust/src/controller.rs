// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The receivers: a controller for the IS-12 device that the page opens.
//!
//! To open a device, the controller opens a WebSocket and sends GetMemberDescriptors(recurse) on the root. It sends
//! GetControlClass(includeInherited) for each class that the device uses (the standard's own descriptors when the
//! device has no class manager), Get on each property, and a subscription to each object. Then it keeps the
//! property-changed notifications in the tree. It closes the device 20 s after the page stops asking.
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
use crate::server::NCP;

pub use crate::finder::{refresh_soon, start};

/// The time that a device stays open after the page's last ask. Why: a hidden page must not keep a connection.
const KEEP_OPEN: Duration = Duration::from_secs(20);
/// The largest value (as JSON text) that the status gives whole. Why: a large value goes to the page as a preview.
const BIG: usize = 4000;

/// One command from the page to an open device, with the channel of its reply. Why: command() waits for the reply.
struct Cmd {
    oid: u32,
    method: Value,
    args: Value,
    reply: Sender<Value>,
}

/// The tree of an open device: its state, its objects (with props and methods) and the count of notifications.
///
/// Why: the client thread writes it; status() shows it.
#[derive(Default)]
struct Tree {
    state: String,
    error: Option<String>,
    /// oid → {oid, owner, role, path, depth, classId, className, props: [..], methods: [..]}
    objects: BTreeMap<u32, Value>,
    order: Vec<u32>,
    notifications: u64,
}

/// One open device: when the page last wanted it, its tree, its command channel and its start.
///
/// Why: want() keeps it open; the client closes it 20 s after the last want.
struct Open {
    wanted: Instant,
    tree: Arc<Mutex<Tree>>,
    tx: Sender<Cmd>,
    started: Instant,
}

/// Locks the open devices, by href. Why: want(), command(), facts() and status() share them.
fn open() -> MutexGuard<'static, HashMap<String, Open>> {
    static O: OnceLock<Mutex<HashMap<String, Open>>> = OnceLock::new();
    O.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner())
}

/// Gives the controller for GET /api/plugins: (controls heard, of them on other hosts, open now).
///
/// Why: lib.rs devices() shows it.
pub fn facts() -> (usize, usize, usize) {
    let (heard, others) = { let e = endpoints(); (e.len(), e.values().filter(|x| !x.mine).count()) };
    (heard, others, open().len())
}

/// Marks `href` as wanted by the page, and opens it when it is not open (or tries again 5 s after a drop).
///
/// Why: GET /api/is12?open=<href> calls it each poll.
pub fn want(href: &str) {
    let mut o = open();
    if let Some(x) = o.get_mut(href) {
        x.wanted = Instant::now();
        let dead = matches!(x.tree.lock().unwrap().state.as_str(), "closed" | "error");
        // Try a dropped one again after 5 s.
        if !(dead && x.started.elapsed() > Duration::from_secs(5)) {
            return;
        }
    }
    let (tx, rx) = channel();
    let tree = Arc::new(Mutex::new(Tree { state: "connecting".into(), ..Default::default() }));
    o.insert(href.to_string(), Open { wanted: Instant::now(), tree: tree.clone(), tx, started: Instant::now() });
    let h = href.to_string();
    std::thread::Builder::new()
        .name("is12-controller".into())
        .spawn(move || {
            let r = client(&h, &tree, rx);
            let mut t = tree.lock().unwrap();
            match r {
                Ok(()) => t.state = "closed".into(),
                Err(e) => {
                    t.state = "error".into();
                    t.error = Some(e.clone());
                    drop(t);
                    crate::event(format!("IS-12 {h}: {e}"));
                }
            }
        })
        .ok();
}

/// Sends a command from the page to an open device, and gives its result (max. 5 s).
///
/// Why: POST /api/is12 {set} and {invoke} use it.
pub fn command(href: &str, oid: u32, method: Value, args: Value) -> Result<Value, String> {
    let tx = open().get(href).map(|o| o.tx.clone()).ok_or("not open: open the device first")?;
    let (rtx, rrx) = channel();
    tx.send(Cmd { oid, method, args, reply: rtx }).map_err(|_| "the connection is closed".to_string())?;
    rrx.recv_timeout(Duration::from_secs(5)).map_err(|_| "no answer in 5 s".to_string())
}

/// Gives the host and the port of a ws:// URL (wss:// is refused). Why: client() connects to them.
fn parse_ws(href: &str) -> Result<(String, u16), String> {
    if href.starts_with("wss://") {
        return Err("wss:// (TLS) is not supported by this controller".into());
    }
    let rest = href.strip_prefix("ws://").ok_or("not a ws:// URL")?;
    let hostport = rest.split('/').next().unwrap_or("");
    let (h, p) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.trim_matches(['[', ']']).to_string(), p.parse().map_err(|_| "bad port")?),
        None => (hostport.to_string(), 80),
    };
    Ok((h, p))
}

/// One controller's WebSocket, and the next command handle. Why: client() sends all commands through it.
struct Conn {
    ws: WebSocket<TcpStream>,
    next: u64,
}

/// Gives a property id {level, index} as a pair. Why: notifications and props compare ids.
fn pid(v: &Value) -> Option<(u64, u64)> {
    Some((v["level"].as_u64()?, v["index"].as_u64()?))
}

/// Applies a notification to the tree. Why: the tree must follow the device's changes.
fn apply(tree: &Arc<Mutex<Tree>>, msg: &Value) {
    let mut t = tree.lock().unwrap();
    for n in msg["notifications"].as_array().into_iter().flatten() {
        let Some(oid) = n["oid"].as_u64() else { continue };
        let Some(id) = pid(&n["eventData"]["propertyId"]) else { continue };
        let ct = n["eventData"]["changeType"].as_u64().unwrap_or(0);
        let value = n["eventData"]["value"].clone();
        let idx = n["eventData"]["sequenceItemIndex"].as_u64();
        t.notifications += 1;
        if let Some(o) = t.objects.get_mut(&(oid as u32)) {
            if let Some(p) = o["props"].as_array_mut().and_then(|a| a.iter_mut().find(|p| pid(&p["id"]) == Some(id))) {
                match (ct, idx) {
                    // ValueChanged.
                    (0, _) => p["value"] = value,
                    // SequenceItemAdded / Changed / Removed.
                    (1, _) => {
                        if let Some(a) = p["value"].as_array_mut() {
                            a.push(value)
                        }
                    }
                    (2, Some(i)) => {
                        if let Some(x) = p["value"].as_array_mut().and_then(|a| a.get_mut(i as usize)) {
                            *x = value
                        }
                    }
                    (3, Some(i)) => {
                        if let Some(a) = p["value"].as_array_mut() {
                            if (i as usize) < a.len() {
                                a.remove(i as usize);
                            }
                        }
                    }
                    _ => {}
                }
                p["changed"] = json!(wbs_common::now_f64());
            }
        }
    }
}

impl Conn {
    /// Sends `cmds` (oid, methodId, arguments) in one frame, and waits for each response (in order).
    ///
    /// Why: a walk sends many commands at a time. Notifications that come between go into the tree.
    fn call(&mut self, cmds: &[(u32, Value, Value)], tree: &Arc<Mutex<Tree>>) -> Result<Vec<Value>, String> {
        if cmds.is_empty() {
            return Ok(Vec::new());
        }
        // Handles are 1 … 65535.
        if self.next + cmds.len() as u64 > 65535 {
            self.next = 1;
        }
        let first = self.next;
        let list: Vec<Value> = cmds
            .iter()
            .enumerate()
            .map(|(i, (oid, m, a))| json!({"handle": first + i as u64, "oid": oid, "methodId": m, "arguments": a}))
            .collect();
        self.next += cmds.len() as u64;
        self.ws.send(Message::text(json!({"messageType": 0, "commands": list}).to_string())).map_err(|e| e.to_string())?;
        let mut got: HashMap<u64, Value> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while got.len() < cmds.len() {
            if Instant::now() > deadline {
                return Err("no answer in 10 s".into());
            }
            match self.read()? {
                Some(m) if m["messageType"] == 1 => {
                    for r in m["responses"].as_array().into_iter().flatten() {
                        if let Some(h) = r["handle"].as_u64() {
                            got.insert(h, r["result"].clone());
                        }
                    }
                }
                Some(m) if m["messageType"] == 2 => apply(tree, &m),
                Some(m) if m["messageType"] == 5 => return Err(format!("device error {}: {}", m["status"], m["errorMessage"].as_str().unwrap_or(""))),
                _ => {}
            }
        }
        Ok((0..cmds.len()).map(|i| got.remove(&(first + i as u64)).unwrap_or(Value::Null)).collect())
    }

    /// Reads one message, or None after the read time limit. Why: the live loop must also serve the page's commands.
    fn read(&mut self) -> Result<Option<Value>, String> {
        match self.ws.read() {
            Ok(Message::Text(t)) => Ok(serde_json::from_str(t.as_str()).ok()),
            Ok(Message::Close(_)) => Err("closed by the device".into()),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The client thread of one open device: connect, walk the tree, subscribe, then live until the page stops wanting it.
///
/// Why: want() starts it.
fn client(href: &str, tree: &Arc<Mutex<Tree>>, rx: Receiver<Cmd>) -> Result<(), String> {
    let (h, p) = parse_ws(href)?;
    let addr = (h.as_str(), p).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("connect: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let (ws, _) = tungstenite::client(href, s).map_err(|e| format!("WebSocket: {e}"))?;
    let mut c = Conn { ws, next: 1 };
    c.ws.get_mut().set_read_timeout(Some(Duration::from_millis(100))).ok();
    tree.lock().unwrap().state = "walking".into();

    // The tree.
    let members = c.call(&[(1, json!({"level": 2, "index": 1}), json!({"recurse": true}))], tree)?.remove(0);
    if members["status"] != 200 {
        return Err(format!("GetMemberDescriptors: {} {}", members["status"], members["errorMessage"].as_str().unwrap_or("")));
    }
    let mut objs: Vec<Value> = vec![json!({"oid": 1, "role": "root", "classId": [1, 1], "owner": null, "userLabel": null, "description": "root block"})];
    objs.extend(members["value"].as_array().cloned().unwrap_or_default());
    // The classes: from the device's class manager, else the standard's.
    let cm = objs.iter().find(|m| m["classId"] == json!([1, 3, 2])).and_then(|m| m["oid"].as_u64());
    let mut cids: Vec<Value> = Vec::new();
    for o in &objs {
        if !cids.contains(&o["classId"]) {
            cids.push(o["classId"].clone());
        }
    }
    let mut classes: HashMap<String, Value> = HashMap::new();
    if let Some(cm) = cm {
        let cmds: Vec<(u32, Value, Value)> = cids.iter().map(|c| (cm as u32, json!({"level": 3, "index": 1}), json!({"classId": c, "includeInherited": true}))).collect();
        for (c, r) in cids.iter().zip(c.call(&cmds, tree)?) {
            if r["status"] == 200 {
                classes.insert(c.to_string(), r["value"].clone());
            }
        }
    }
    for c in &cids {
        if !classes.contains_key(&c.to_string()) {
            // The nearest standard class.
            let mut id: Vec<i64> = c.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
            while !id.is_empty() {
                if let Some(d) = model::class_descriptor(&id, true) {
                    classes.insert(c.to_string(), d);
                    break;
                }
                id = model::parent(&id).unwrap_or_default();
            }
        }
    }
    // The role paths and the depth.
    let by_oid: HashMap<u64, Value> = objs.iter().filter_map(|o| Some((o["oid"].as_u64()?, o.clone()))).collect();
    let path_of = |oid: u64| {
        let mut p = Vec::new();
        let mut at = by_oid.get(&oid);
        while let Some(o) = at {
            p.push(o["role"].as_str().unwrap_or("?").to_string());
            at = o["owner"].as_u64().filter(|w| *w != o["oid"].as_u64().unwrap_or(0)).and_then(|w| by_oid.get(&w));
        }
        p.reverse();
        p
    };
    // Each property of each object.
    let mut gets: Vec<(u32, Value, Value)> = Vec::new();
    let mut want: Vec<(u32, Value)> = Vec::new();
    for o in &objs {
        let oid = o["oid"].as_u64().unwrap_or(0) as u32;
        let cls = classes.get(&o["classId"].to_string());
        for p in cls.and_then(|c| c["properties"].as_array()).into_iter().flatten() {
            gets.push((oid, json!({"level": 1, "index": 1}), json!({"id": p["id"]})));
            want.push((oid, p.clone()));
        }
    }
    let mut values = Vec::new();
    for chunk in gets.chunks(100) {
        values.extend(c.call(chunk, tree)?);
    }
    {
        let mut t = tree.lock().unwrap();
        for o in &objs {
            let oid = o["oid"].as_u64().unwrap_or(0) as u32;
            let cls = classes.get(&o["classId"].to_string()).cloned().unwrap_or(Value::Null);
            let path = path_of(oid as u64);
            let props: Vec<Value> = want
                .iter()
                .zip(&values)
                .filter(|((w, _), _)| *w == oid)
                .map(|((_, p), r)| {
                    json!({"id": p["id"], "name": p["name"], "typeName": p["typeName"], "readOnly": p["isReadOnly"], "nullable": p["isNullable"],
                           "sequence": p["isSequence"], "status": r["status"], "value": r["value"], "error": r["errorMessage"]})
                })
                .collect();
            let methods: Vec<Value> = cls["methods"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| json!({"id": m["id"], "name": m["name"], "params": m["parameters"].as_array().map(|a| a.iter().map(|p| p["name"].clone()).collect::<Vec<_>>()).unwrap_or_default()}))
                .collect();
            t.objects.insert(oid, json!({
                "oid": oid, "owner": o["owner"], "role": o["role"], "path": path, "depth": path.len().saturating_sub(1),
                "classId": o["classId"], "className": cls["name"], "description": o["description"], "props": props, "methods": methods,
            }));
            t.order.push(oid);
        }
    }
    // Subscribe to each object.
    let oids: Vec<u32> = tree.lock().unwrap().order.clone();
    c.ws.send(Message::text(json!({"messageType": 3, "subscriptions": oids}).to_string())).map_err(|e| e.to_string())?;
    tree.lock().unwrap().state = "live".into();

    // Live: notifications in, the page's commands out.
    let mut pending: HashMap<u64, (Cmd, u32)> = HashMap::new();
    loop {
        if wbs_common::is_shutting_down() {
            return Ok(());
        }
        let wanted = open().get(href).map(|o| o.wanted.elapsed() < KEEP_OPEN).unwrap_or(false);
        if !wanted {
            let _ = c.ws.close(None);
            open().remove(href);
            return Ok(());
        }
        while let Ok(cmd) = rx.try_recv() {
            let h = c.next;
            c.next = if c.next >= 65535 { 1 } else { c.next + 1 };
            let f = json!({"messageType": 0, "commands": [{"handle": h, "oid": cmd.oid, "methodId": cmd.method, "arguments": cmd.args}]});
            c.ws.send(Message::text(f.to_string())).map_err(|e| e.to_string())?;
            pending.insert(h, (cmd, 0));
        }
        match c.read()? {
            Some(m) if m["messageType"] == 2 => apply(tree, &m),
            Some(m) if m["messageType"] == 1 => {
                for r in m["responses"].as_array().into_iter().flatten() {
                    let Some((cmd, _)) = r["handle"].as_u64().and_then(|h| pending.remove(&h)) else { continue };
                    // A Set that worked: put the value into the tree too (a device need not tell its own controller).
                    if cmd.method == json!({"level": 1, "index": 2}) && r["result"]["status"] == 200 {
                        let n = json!({"notifications": [{"oid": cmd.oid, "eventData": {"propertyId": cmd.args["id"], "changeType": 0, "value": cmd.args["value"]}}]});
                        apply(tree, &n);
                    }
                    let _ = cmd.reply.send(r["result"].clone());
                }
            }
            _ => {}
        }
    }
}

/// Gives a value for the page: a large one is cut to a preview. Why: the poll must stay small.
fn small(v: &Value) -> Value {
    let t = v.to_string();
    if t.len() <= BIG {
        v.clone()
    } else {
        json!({"_cut": true, "size": t.len(), "preview": t.chars().take(600).collect::<String>()})
    }
}

/// Gives the receivers for GET /api/is12: the endpoints, the open tree, the APIs and the URLs added by hand.
///
/// Why: the IS-12 face shows them. Each call marks the page as asking (the finder is lazy).
pub fn status(opened: Option<&str>) -> Value {
    *ASKED.lock().unwrap() = Some(Instant::now());
    let list: Vec<Value> = endpoints()
        .values()
        .map(|e| json!({"href": e.href, "label": e.label, "device_id": e.device_id, "node": e.node, "via": e.via, "mine": e.mine, "seen": e.seen}))
        .collect();
    let tree = opened.and_then(|h| open().get(h).map(|o| o.tree.clone())).map(|t| {
        let t = t.lock().unwrap();
        let objs: Vec<Value> = t
            .order
            .iter()
            .filter_map(|o| t.objects.get(o))
            .map(|o| {
                let mut o = o.clone();
                if let Some(ps) = o["props"].as_array_mut() {
                    for p in ps {
                        p["value"] = small(&p["value"]);
                    }
                }
                o
            })
            .collect();
        json!({"href": opened, "state": t.state, "error": t.error, "notifications": t.notifications, "objects": objs})
    });
    json!({"endpoints": list, "open": tree, "apis": apis().values().map(|(k, b, n)| json!({"kind": k, "base": b, "name": n})).collect::<Vec<_>>(),
           "manual": crate::state().manual.clone(), "control_type": NCP})
}
