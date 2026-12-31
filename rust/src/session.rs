// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The IS-12 (Interface Specification 12 of NMOS (Networked Media Open Specifications)) sessions: the controllers' WebSockets, their commands, their subscriptions and the property-changed
//! notifications.
//!
//! Why it is a separate file: the sessions are the IS-12 protocol. server.rs accepts the connections and starts the
//! watcher; this file serves each session and sends the notifications.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tungstenite::{Message, WebSocket};

use crate::host::{reply_json, FrameHost, TapHost};
use crate::model::{self, Host, Kind};
use crate::server::devices;
use crate::state;

/// Makes the bcp008 (BCP-008, Best Current Practice 008) module's monitors the objects of its device now. Notifies the blocks whose members changed (to
/// each subscriber), and gives each monitor's properties (for the changes since the last look).
///
/// Why: the monitors come and go with the bcp008 module's list. server.rs calls it before a session on that device
/// opens; the watcher calls it each second while one is open.
pub(crate) fn sync_monitors() -> Vec<(u32, BTreeMap<String, Value>)> {
    let module = model::MONITORS_MODULE;
    if !devices().contains_key(module) {
        return Vec::new();
    }
    let Some(Ok(monitors_reply)) = wbs_plugin::route_get("/api/bcp008/monitors", "").map(reply_json) else { return Vec::new() };
    let list = monitors_reply.as_array().cloned().unwrap_or_default();
    let (changed, keys, members) = {
        let mut all = devices();
        let Some(device) = all.get_mut(module) else { return Vec::new() };
        let changed = device.sync_monitors(&list);
        let members: Vec<(u32, Value)> = changed.iter().filter_map(|block_oid| device.get(*block_oid, (2, 2), &TapHost).ok().map(|members| (*block_oid, members))).collect();
        (changed, device.monitor_keys(), members)
    };
    if !changed.is_empty() {
        notify(module, &members.into_iter().map(|(block_oid, members)| (block_oid, (2, 2), members)).collect::<Vec<_>>());
    }
    let by_key: HashMap<&str, &Value> = list.iter().filter_map(|monitor| Some((monitor["key"].as_str()?, &monitor["props"]))).collect();
    keys.into_iter()
        .filter_map(|(oid, monitor_key)| by_key.get(monitor_key.as_str()).and_then(|properties| properties.as_object()).map(|properties| (oid, properties.iter().map(|(property_id, property_value)| (property_id.clone(), property_value.clone())).collect())))
        .collect()
}

/// One controller's WebSocket session on one module's device.
///
/// Why: notify() sends to the sessions that subscribed; status() lists them.
pub(crate) struct Session {
    id: u64,
    pub(crate) module: String,
    pub(crate) peer: String,
    /// The oids that the controller subscribed to.
    pub(crate) subscriptions: Arc<Mutex<HashSet<u32>>>,
    /// The channel of the messages to send on the WebSocket.
    sender: Sender<String>,
    pub(crate) since: f64,
}

/// Locks the list of open sessions. Why: the sessions, the watcher and the status share it.
pub(crate) fn sessions() -> MutexGuard<'static, Vec<Session>> {
    static SESSIONS: OnceLock<Mutex<Vec<Session>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Gives one property-changed notification. Why: notify() sends a list of them.
fn notification(oid: u32, id: (u32, u32), value: &Value) -> Value {
    json!({"oid": oid, "eventId": {"level": model::PROPERTY_CHANGED.0, "index": model::PROPERTY_CHANGED.1},
           "eventData": {"propertyId": {"level": id.0, "index": id.1}, "changeType": 0, "value": value, "sequenceItemIndex": null}})
}

/// Sends property-changed notifications to each session of `module` that subscribed to the object.
///
/// Why: IS-12 controllers follow changes by notification.
pub(crate) fn notify(module: &str, changes: &[(u32, (u32, u32), Value)]) {
    if changes.is_empty() {
        return;
    }
    for session in sessions().iter().filter(|session| session.module == module) {
        let subscribed = session.subscriptions.lock().unwrap();
        let notifications: Vec<Value> = changes.iter().filter(|change| subscribed.contains(&change.0)).map(|change| notification(change.0, change.1, &change.2)).collect();
        if !notifications.is_empty() {
            let _ = session.sender.send(json!({"messageType": 2, "notifications": notifications}).to_string());
        }
    }
}

/// Gives an IS-12 protocol error message. Why: a bad frame gets one.
fn protocol_error(status: u16, error_message: &str) -> String {
    json!({"messageType": 5, "status": status, "errorMessage": error_message}).to_string()
}

/// Tells if the command `method` changes nothing on an object of `kind`: a Get of a property or of a sequence, a search
/// of a block, a question to the class manager, or no such object. Everything else counts as a write.
///
/// Why: each write from a caller that `WBS_CONTROL_PEERS` does not allow is refused. Set of a user label and the methods
/// of a status monitor need no CONTROL, so the list names the reads and not the writes.
fn only_reads(kind: Option<&Kind>, method: (u32, u32)) -> bool {
    let Some(kind) = kind else { return true };
    matches!((method, kind), ((1, 1) | (1, 3) | (1, 7), _) | ((2, 1..=4), Kind::Block(_)) | ((3, 1 | 2), Kind::ClassManager))
}

/// The most commands in one frame, and about how many bytes their results can have together.
///
/// Why: a small command can have a result of a megabyte (all members of the root block), and a frame has room for many
/// thousands of commands.
const MOST_COMMANDS: usize = 2000;
const MOST_RESULT_BYTES: usize = 16 << 20;

/// Handles one text frame (commands or subscriptions), and gives the frames to send back.
///
/// Why: websocket_session() calls it for each text frame. A Set of a user label is kept in is12.json.
fn handle_text(module: &str, text: &str, subscriptions: &Arc<Mutex<HashSet<u32>>>, may_write: bool) -> Vec<String> {
    let Ok(message) = serde_json::from_str::<Value>(text) else { return vec![protocol_error(400, "not JSON")] };
    match message["messageType"].as_u64() {
        Some(0) => {
            let Some(commands) = message["commands"].as_array() else { return vec![protocol_error(400, "commands missing")] };
            if commands.len() > MOST_COMMANDS {
                return vec![protocol_error(400, "too many commands in one message")];
            }
            let mut responses = Vec::new();
            let mut result_bytes = 0;
            // Work on a copy, one for each frame: a Get can call the Tap's own routes (this one also).
            let Some(mut device_copy) = devices().get(module).cloned() else { return vec![protocol_error(404, "device gone")] };
            let host = FrameHost::default();
            for command in commands {
                // A handle is 1 … 65535.
                let Some(handle) = command["handle"].as_u64().filter(|handle| (1..=65535).contains(handle)) else {
                    return vec![protocol_error(400, "a command handle must be a number 1 … 65535")];
                };
                let (Some(oid), Some(method_level), Some(method_index)) = (command["oid"].as_u64(), command["methodId"]["level"].as_u64(), command["methodId"]["index"].as_u64()) else {
                    responses.push(json!({"handle": handle, "result": {"status": 400, "errorMessage": "oid and methodId needed"}}));
                    continue;
                };
                let arguments = if command["arguments"].is_object() { command["arguments"].clone() } else { json!({}) };
                let method = (method_level as u32, method_index as u32);
                if !may_write && !only_reads(device_copy.objects.get(&(oid as u32)).map(|object| &object.kind), method) {
                    responses.push(json!({"handle": handle, "result": {"status": wbs_nmos_model::model::st::UNAUTHORIZED, "errorMessage": wbs_common::guard::CONTROL_PEER_REFUSAL}}));
                    continue;
                }
                if result_bytes > MOST_RESULT_BYTES {
                    responses.push(json!({"handle": handle, "result": {"status": 500, "errorMessage": "the answers to this message are too long: ask in several messages"}}));
                    continue;
                }
                let (result, changes) = device_copy.invoke(oid as u32, method, &arguments, &host);
                if !changes.is_empty() {
                    let mut all = devices();
                    if let Some(device) = all.get_mut(module) {
                        for (oid, _, _) in &changes {
                            if let Some(object) = device_copy.objects.get(oid) {
                                let mut object = object.clone();
                                // A block keeps its present members: the device can have grown since the copy was made.
                                if let Some(Kind::Block(members)) = device.objects.get(oid).map(|object| &object.kind) {
                                    object.kind = Kind::Block(members.clone());
                                }
                                device.objects.insert(*oid, object);
                            }
                        }
                    }
                    drop(all);
                    if changes.iter().any(|change| change.1 == (1, 6)) {
                        let mut settings = state();
                        let module_labels = settings.labels.entry(module.to_string()).or_default();
                        for object in device_copy.objects.values() {
                            match &object.user_label {
                                Some(label) => module_labels.insert(object.oid, label.clone()),
                                None => module_labels.remove(&object.oid),
                            };
                        }
                        crate::save(&settings);
                    }
                }
                result_bytes += result.to_string().len();
                responses.push(json!({"handle": handle, "result": result}));
                notify(module, &changes);
            }
            vec![json!({"messageType": 1, "responses": responses}).to_string()]
        }
        Some(3) => {
            let Some(list) = message["subscriptions"].as_array() else { return vec![protocol_error(400, "subscriptions missing")] };
            // Only objects that the device has, each one time: the watcher looks at every subscribed object again and again.
            let known: HashSet<u32> = devices().get(module).map(|device| device.objects.keys().copied().collect()).unwrap_or_default();
            let mut taken = HashSet::new();
            let oids: Vec<u32> = list.iter().filter_map(|oid| u32::try_from(oid.as_u64()?).ok()).filter(|oid| known.contains(oid) && taken.insert(*oid)).collect();
            *subscriptions.lock().unwrap() = oids.iter().copied().collect();
            vec![json!({"messageType": 4, "subscriptions": oids}).to_string()]
        }
        _ => vec![protocol_error(400, "unknown messageType")],
    }
}

/// Serves one controller's WebSocket until it closes.
///
/// Why: server.rs starts it after the upgrade. The session's subscriptions go with it.
pub(crate) fn websocket_session(mut websocket: WebSocket<TcpStream>, module: String, peer: String, may_write: bool) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (sender, receiver): (Sender<String>, Receiver<String>) = channel();
    let subscriptions = Arc::new(Mutex::new(HashSet::new()));
    sessions().push(Session { id, module: module.clone(), peer: peer.clone(), subscriptions: subscriptions.clone(), sender, since: wbs_common::now_seconds() });
    crate::event(format!("controller {peer} opened {module}"));
    let _ = websocket.get_mut().set_read_timeout(Some(Duration::from_millis(50)));
    'run: while !wbs_common::is_shutting_down() {
        match websocket.read() {
            Ok(Message::Text(text)) => {
                for out in handle_text(&module, text.as_str(), &subscriptions, may_write) {
                    if websocket.send(Message::text(out)).is_err() {
                        break 'run;
                    }
                }
            }
            Ok(Message::Binary(_)) => {
                let _ = websocket.send(Message::text(protocol_error(400, "text frames only (JSON)")));
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(io_error)) if matches!(io_error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        while let Ok(notification_text) = receiver.try_recv() {
            if websocket.send(Message::text(notification_text)).is_err() {
                break 'run;
            }
        }
    }
    let _ = websocket.close(None);
    let _ = websocket.flush();
    // The session's subscriptions go with it.
    sessions().retain(|session| session.id != id);
    crate::event(format!("controller {peer} closed {module}"));
}

/// The watcher thread: each second, it reads each subscribed endpoint, parameter and monitor, and notifies the
/// changes.
///
/// Why: a Tap route does not tell when its value changes. The watcher keeps the value that each one last showed, so
/// that only a change goes out. It reads only while somebody subscribes.
pub(crate) fn watcher() {
    let mut last: HashMap<(String, u32), String> = HashMap::new();
    let mut monitors_last: HashMap<u32, BTreeMap<String, Value>> = HashMap::new();
    while !wbs_common::is_shutting_down() {
        std::thread::sleep(Duration::from_secs(1));
        let mut want: HashSet<(String, u32)> = HashSet::new();
        for session in sessions().iter() {
            for oid in session.subscriptions.lock().unwrap().iter() {
                want.insert((session.module.clone(), *oid));
            }
        }
        last.retain(|key, _| want.contains(key));
        // BCP-008: while a controller has the monitors' device open, read its list and values each second.
        if sessions().iter().any(|session| session.module == model::MONITORS_MODULE) {
            // Why: a plugin that fails must not end this thread
            let Some(now) = wbs_common::guard(sync_monitors) else { continue };
            let subscribed_oids: HashSet<u32> = want.iter().filter(|(module, _)| module == model::MONITORS_MODULE).map(|(_, oid)| *oid).collect();
            let mut changes = Vec::new();
            for (oid, properties) in &now {
                let seen = monitors_last.insert(*oid, properties.clone());
                if !subscribed_oids.contains(oid) {
                    continue;
                }
                if let Some(old) = seen {
                    for (property_key, property_value) in properties {
                        if old.get(property_key) != Some(property_value) {
                            if let Some((level, index)) = property_key.split_once('p').and_then(|(level, index)| Some((level.parse().ok()?, index.parse().ok()?))) {
                                changes.push((*oid, (level, index), property_value.clone()));
                            }
                        }
                    }
                }
            }
            monitors_last.retain(|oid, _| now.iter().any(|(oid_now, _)| oid_now == oid));
            notify(model::MONITORS_MODULE, &changes);
        } else {
            monitors_last.clear();
        }
        if !want.is_empty() {
            // A controller listens: the registry reads its modules at the quick rate.
            wbs_plugin::params::want();
        }
        for (module, oid) in want {
            if module == model::MONITORS_MODULE && devices().get(&module).is_some_and(|device| device.monitor_keys().iter().any(|(object_oid, _)| *object_oid == oid)) {
                continue;
            }
            // A parameter: the registry's value, as it is.
            let parameter_path = devices().get(&module).and_then(|device| device.parameter_oids().into_iter().find(|(object_oid, _)| *object_oid == oid).map(|(_, path)| path));
            if let Some(path) = parameter_path {
                let value = wbs_plugin::params::value(&path);
                let text = value.to_string();
                let key = (module.clone(), oid);
                let changed = last.get(&key).map(|old| *old != text).unwrap_or(false);
                last.insert(key, text);
                if changed {
                    notify(&module, &[(oid, (3, 3), value)]);
                }
                continue;
            }
            let path = devices().get(&module).and_then(|device| device.live_oids().into_iter().find(|(object_oid, _)| *object_oid == oid).map(|(_, path)| path));
            let Some(path) = path else { continue };
            let Some(Some(Ok(value))) = wbs_common::guard(|| TapHost.get(&path)) else { continue };
            let text = value.to_string();
            let key = (module.clone(), oid);
            let changed = last.get(&key).map(|old| *old != text).unwrap_or(false);
            last.insert(key, text);
            if changed {
                notify(&module, &[(oid, (3, 3), json!(value.to_string()))]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One message has a limit of commands, and a subscription holds only objects of the device, each one time.
    #[test]
    fn a_message_has_limits() {
        let module = "limittest";
        devices().insert(module.into(), crate::model::Device::new(module, "limittest-id", "limittest", "1", &[]));
        let subscriptions = Arc::new(Mutex::new(HashSet::new()));
        let ask = |message: Value| serde_json::from_str::<Value>(&handle_text(module, &message.to_string(), &subscriptions, false)[0]).unwrap();
        let command = json!({"handle": 1, "oid": 1, "methodId": {"level": 1, "index": 1}, "arguments": {"id": {"level": 1, "index": 1}}});
        assert_eq!(ask(json!({"messageType": 0, "commands": vec![command.clone(); 3]}))["responses"].as_array().unwrap().len(), 3);
        assert_eq!(ask(json!({"messageType": 0, "commands": vec![command; MOST_COMMANDS + 1]}))["messageType"], 5);
        let many: Vec<u64> = [1, 1, (1 << 32) + 1].into_iter().chain(1_000_000..1_050_000).collect();
        assert_eq!(ask(json!({"messageType": 3, "subscriptions": many}))["subscriptions"], json!([1]));
        assert_eq!(subscriptions.lock().unwrap().len(), 1);
        devices().remove(module);
    }

    /// With WBS_CONTROL_PEERS set, a Set from an address that is not listed (and with no token) gets status 401 and
    /// changes nothing; a Get still answers, and a listed address sets.
    #[test]
    fn an_unlisted_address_reads_and_does_not_write() {
        let module = "peertest";
        devices().insert(module.into(), crate::model::Device::new(module, "peertest-id", "peertest", "1", &[]));
        wbs_common::guard::set_control_peers(Some("192.0.2.10"));
        let subscriptions = Arc::new(Mutex::new(HashSet::new()));
        let ask = |peer: &str, method_index: u32, arguments: Value| -> Value {
            let may_write = wbs_common::guard::control_write_allowed(Some(peer.parse().unwrap()), None);
            let frame = json!({"messageType": 0, "commands": [{"handle": 1, "oid": 1, "methodId": {"level": 1, "index": method_index}, "arguments": arguments}]});
            serde_json::from_str::<Value>(&handle_text(module, &frame.to_string(), &subscriptions, may_write)[0]).unwrap()["responses"][0]["result"].clone()
        };
        let user_label = json!({"level": 1, "index": 6});
        // enabled (2p1) is a write with no CONTROL switch in front of it
        let refused = ask("192.0.2.99", 2, json!({"id": {"level": 2, "index": 1}, "value": false}));
        assert_eq!(refused["status"], 401, "{refused}");
        assert!(refused["errorMessage"].as_str().unwrap().contains("WBS_CONTROL_PEERS"));
        assert_eq!(ask("192.0.2.99", 1, json!({"id": user_label.clone()}))["status"], 200);
        for allowed in ["192.0.2.10", "127.0.0.1"] {
            let answer = ask(allowed, 2, json!({"id": {"level": 2, "index": 1}, "value": true}));
            assert_ne!(answer["status"], 401, "{allowed}: {answer}");
        }
        wbs_common::guard::set_control_peers(None);
        devices().remove(module);
    }
}
