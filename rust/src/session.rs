// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The IS-12 sessions: the controllers' WebSockets, their commands, their subscriptions and the property-changed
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

/// Makes the bcp008 module's monitors the objects of its device now. Notifies the blocks whose members changed (to
/// each subscriber), and gives each monitor's properties (for the changes since the last look).
///
/// Why: the monitors come and go with the bcp008 module's list. server.rs calls it before a session on that device
/// opens; the watcher calls it each second while one is open.
pub(crate) fn sync_monitors() -> Vec<(u32, BTreeMap<String, Value>)> {
    let module = model::MONITORS_MODULE;
    if !devices().contains_key(module) {
        return Vec::new();
    }
    let Some(Ok(v)) = wbs_plugin::route_get("/api/bcp008/monitors", "").map(reply_json) else { return Vec::new() };
    let list = v.as_array().cloned().unwrap_or_default();
    let (changed, keys, members) = {
        let mut all = devices();
        let Some(d) = all.get_mut(module) else { return Vec::new() };
        let changed = d.sync_monitors(&list);
        let members: Vec<(u32, Value)> = changed.iter().filter_map(|b| d.get(*b, (2, 2), &TapHost).ok().map(|m| (*b, m))).collect();
        (changed, d.monitor_keys(), members)
    };
    if !changed.is_empty() {
        notify(module, &members.into_iter().map(|(b, m)| (b, (2, 2), m)).collect::<Vec<_>>());
    }
    let by_key: HashMap<&str, &Value> = list.iter().filter_map(|m| Some((m["key"].as_str()?, &m["props"]))).collect();
    keys.into_iter()
        .filter_map(|(oid, k)| by_key.get(k.as_str()).and_then(|p| p.as_object()).map(|p| (oid, p.iter().map(|(a, b)| (a.clone(), b.clone())).collect())))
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
    pub(crate) subs: Arc<Mutex<HashSet<u32>>>,
    /// The channel of the messages to send on the WebSocket.
    tx: Sender<String>,
    pub(crate) since: f64,
}

/// Locks the list of open sessions. Why: the sessions, the watcher and the status share it.
pub(crate) fn sessions() -> MutexGuard<'static, Vec<Session>> {
    static S: OnceLock<Mutex<Vec<Session>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap_or_else(|e| e.into_inner())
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
    for s in sessions().iter().filter(|s| s.module == module) {
        let subs = s.subs.lock().unwrap();
        let n: Vec<Value> = changes.iter().filter(|c| subs.contains(&c.0)).map(|c| notification(c.0, c.1, &c.2)).collect();
        if !n.is_empty() {
            let _ = s.tx.send(json!({"messageType": 2, "notifications": n}).to_string());
        }
    }
}

/// Gives an IS-12 protocol error message. Why: a bad frame gets one.
fn proto_error(status: u16, msg: &str) -> String {
    json!({"messageType": 5, "status": status, "errorMessage": msg}).to_string()
}

/// Handles one text frame (commands or subscriptions), and gives the frames to send back.
///
/// Why: ws_session() calls it for each text frame. A Set of a user label is kept in is12.json.
fn handle_text(module: &str, text: &str, subs: &Arc<Mutex<HashSet<u32>>>) -> Vec<String> {
    let Ok(msg) = serde_json::from_str::<Value>(text) else { return vec![proto_error(400, "not JSON")] };
    match msg["messageType"].as_u64() {
        Some(0) => {
            let Some(cmds) = msg["commands"].as_array() else { return vec![proto_error(400, "commands missing")] };
            let mut responses = Vec::new();
            // Work on a copy, one for each frame: a Get can call the Tap's own routes (this one also).
            let Some(mut dev) = devices().get(module).cloned() else { return vec![proto_error(404, "device gone")] };
            let host = FrameHost::default();
            for c in cmds {
                // A handle is 1 … 65535.
                let Some(handle) = c["handle"].as_u64().filter(|h| (1..=65535).contains(h)) else {
                    return vec![proto_error(400, "a command handle must be a number 1 … 65535")];
                };
                let (Some(oid), Some(l), Some(i)) = (c["oid"].as_u64(), c["methodId"]["level"].as_u64(), c["methodId"]["index"].as_u64()) else {
                    responses.push(json!({"handle": handle, "result": {"status": 400, "errorMessage": "oid and methodId needed"}}));
                    continue;
                };
                let args = if c["arguments"].is_object() { c["arguments"].clone() } else { json!({}) };
                let (result, changes) = dev.invoke(oid as u32, (l as u32, i as u32), &args, &host);
                if !changes.is_empty() {
                    let mut all = devices();
                    if let Some(d) = all.get_mut(module) {
                        for (oid, _, _) in &changes {
                            if let Some(o) = dev.objs.get(oid) {
                                let mut o = o.clone();
                                // A block keeps its present members: the device can have grown since the copy was made.
                                if let Some(Kind::Block(m)) = d.objs.get(oid).map(|o| &o.kind) {
                                    o.kind = Kind::Block(m.clone());
                                }
                                d.objs.insert(*oid, o);
                            }
                        }
                    }
                    drop(all);
                    if changes.iter().any(|c| c.1 == (1, 6)) {
                        let mut st = state();
                        let m = st.labels.entry(module.to_string()).or_default();
                        for o in dev.objs.values() {
                            match &o.user_label {
                                Some(l) => m.insert(o.oid, l.clone()),
                                None => m.remove(&o.oid),
                            };
                        }
                        crate::save(&st);
                    }
                }
                responses.push(json!({"handle": handle, "result": result}));
                notify(module, &changes);
            }
            vec![json!({"messageType": 1, "responses": responses}).to_string()]
        }
        Some(3) => {
            let Some(list) = msg["subscriptions"].as_array() else { return vec![proto_error(400, "subscriptions missing")] };
            let oids: Vec<u32> = list.iter().filter_map(|v| v.as_u64()).map(|v| v as u32).collect();
            *subs.lock().unwrap() = oids.iter().copied().collect();
            vec![json!({"messageType": 4, "subscriptions": oids}).to_string()]
        }
        _ => vec![proto_error(400, "unknown messageType")],
    }
}

/// Serves one controller's WebSocket until it closes.
///
/// Why: server.rs starts it after the upgrade. The session's subscriptions go with it.
pub(crate) fn ws_session(mut ws: WebSocket<TcpStream>, module: String, peer: String) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx): (Sender<String>, Receiver<String>) = channel();
    let subs = Arc::new(Mutex::new(HashSet::new()));
    sessions().push(Session { id, module: module.clone(), peer: peer.clone(), subs: subs.clone(), tx, since: wbs_common::now_f64() });
    crate::event(format!("controller {peer} opened {module}"));
    let _ = ws.get_mut().set_read_timeout(Some(Duration::from_millis(50)));
    'run: while !wbs_common::is_shutting_down() {
        match ws.read() {
            Ok(Message::Text(t)) => {
                for out in handle_text(&module, t.as_str(), &subs) {
                    if ws.send(Message::text(out)).is_err() {
                        break 'run;
                    }
                }
            }
            Ok(Message::Binary(_)) => {
                let _ = ws.send(Message::text(proto_error(400, "text frames only (JSON)")));
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        while let Ok(n) = rx.try_recv() {
            if ws.send(Message::text(n)).is_err() {
                break 'run;
            }
        }
    }
    let _ = ws.close(None);
    let _ = ws.flush();
    // The session's subscriptions go with it.
    sessions().retain(|s| s.id != id);
    crate::event(format!("controller {peer} closed {module}"));
}

/// The watcher thread: each second, it reads each subscribed endpoint, parameter and monitor, and notifies the
/// changes.
///
/// Why: a Tap route does not tell when its value changes. The watcher keeps the value that each one last showed, so
/// that only a change goes out. It reads only while somebody subscribes.
pub(crate) fn watcher() {
    let mut last: HashMap<(String, u32), String> = HashMap::new();
    let mut mon_last: HashMap<u32, BTreeMap<String, Value>> = HashMap::new();
    while !wbs_common::is_shutting_down() {
        std::thread::sleep(Duration::from_secs(1));
        let mut want: HashSet<(String, u32)> = HashSet::new();
        for s in sessions().iter() {
            for oid in s.subs.lock().unwrap().iter() {
                want.insert((s.module.clone(), *oid));
            }
        }
        last.retain(|k, _| want.contains(k));
        // BCP-008: while a controller has the monitors' device open, read its list and values each second.
        if sessions().iter().any(|s| s.module == model::MONITORS_MODULE) {
            let now = sync_monitors();
            let subs: HashSet<u32> = want.iter().filter(|(m, _)| m == model::MONITORS_MODULE).map(|(_, o)| *o).collect();
            let mut changes = Vec::new();
            for (oid, props) in &now {
                let seen = mon_last.insert(*oid, props.clone());
                if !subs.contains(oid) {
                    continue;
                }
                if let Some(old) = seen {
                    for (k, v) in props {
                        if old.get(k) != Some(v) {
                            if let Some((l, i)) = k.split_once('p').and_then(|(l, i)| Some((l.parse().ok()?, i.parse().ok()?))) {
                                changes.push((*oid, (l, i), v.clone()));
                            }
                        }
                    }
                }
            }
            mon_last.retain(|o, _| now.iter().any(|(n, _)| n == o));
            notify(model::MONITORS_MODULE, &changes);
        } else {
            mon_last.clear();
        }
        if !want.is_empty() {
            // A controller listens: the registry reads its modules at the quick rate.
            wbs_plugin::params::want();
        }
        for (module, oid) in want {
            if module == model::MONITORS_MODULE && devices().get(&module).is_some_and(|d| d.monitor_keys().iter().any(|(o, _)| *o == oid)) {
                continue;
            }
            // A parameter: the registry's value, as it is.
            let param = devices().get(&module).and_then(|d| d.param_oids().into_iter().find(|(o, _)| *o == oid).map(|(_, p)| p));
            if let Some(path) = param {
                let v = wbs_plugin::params::value(&path);
                let t = v.to_string();
                let key = (module.clone(), oid);
                let changed = last.get(&key).map(|old| *old != t).unwrap_or(false);
                last.insert(key, t);
                if changed {
                    notify(&module, &[(oid, (3, 3), v)]);
                }
                continue;
            }
            let path = devices().get(&module).and_then(|d| d.live_oids().into_iter().find(|(o, _)| *o == oid).map(|(_, p)| p));
            let Some(path) = path else { continue };
            let Some(Ok(v)) = TapHost.get(&path) else { continue };
            let t = v.to_string();
            let key = (module.clone(), oid);
            let changed = last.get(&key).map(|old| *old != t).unwrap_or(false);
            last.insert(key, t);
            if changed {
                notify(&module, &[(oid, (3, 3), json!(v.to_string()))]);
            }
        }
    }
}
