// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The transmitters: one TCP port (:9014) that answers the IS-04 Node API (v1.3, GET) and takes IS-12 WebSockets at
//! /x-nmos/ncp/v1.0/<module>. This file holds the node's identity, its devices (one for each module) and the HTTP
//! listener.
//!
//! Why it is a separate file: the transmitters are a job apart from the receivers (controller.rs). Other files:
//! - host.rs: the Tap as the host of the device models (TapHost, re-exported here).
//! - session.rs: the IS-12 sessions, subscriptions and notifications.
//! - registrar.rs: the registration with a registry, or the advertisement peer to peer.
//!
//! lib.rs calls start(), facts() and status(). uuid() and href() are the library's (wbs_nmos_model), so that SNMP and
//! Ember+ give the same ids.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use wbs_common::guard;

use crate::model::{self, Device};
use crate::registrar::{browse_registries, mode, registrar, NODE_MDNS, REGISTERED, REGISTRY_TYPES};
use crate::session::{sessions, sync_monitors, watcher, ws_session};
use crate::{port, state};

pub(crate) use crate::registrar::mdns;

/// The IS-04 control type of IS-12. Why: each device's control, and the controller's finder, use it.
pub const NCP: &str = "urn:x-nmos:control:ncp/v1.0";

/// The stable ids and the IS-12 URL of a device. Why: they are the library's, so that SNMP and Ember+ give the same.
pub use wbs_nmos_model::{href, uuid};

/// Gives this host's IPv4 address. Why: the node's endpoints and the IS-12 hrefs give it.
pub(crate) fn host() -> Ipv4Addr {
    wbs_net::host_v4()
}

/// Gives the host name. Why: the ids and the labels start with it.
pub(crate) fn host_name() -> String {
    crate::sdp::host_name()
}

/// Gives the node's stable id. Why: the resources, the registrar and the status use it.
pub(crate) fn node_id() -> String {
    uuid(&format!("wbs-is12-node:{}", host_name()))
}

/// Gives a module's device id. Why: each device keeps its id between starts (the library's, as SNMP and Ember+ give it).
fn device_id(module: &str) -> String {
    wbs_nmos_model::device_id(&host_name(), module)
}

/// Gives the time when the node started. Why: it is the version of the resources.
fn started() -> f64 {
    static T: OnceLock<f64> = OnceLock::new();
    *T.get_or_init(wbs_common::now_f64)
}

/// Gives the resources' NMOS version "<seconds>:<nanoseconds>". Why: IS-04 requires a version.
fn version() -> String {
    let t = started();
    format!("{}:{}", t.trunc() as u64, (t.fract() * 1e9) as u64)
}

/// Gives the name and the MAC of the interface that has the host's address (Linux `ip`). Why: the node's interfaces.
fn iface() -> Option<(String, String)> {
    let out = wbs_common::run_cmd(&["ip", "-o", "-4", "addr", "show"], Duration::from_secs(3))?;
    let want = host().to_string();
    let name = out.lines().find_map(|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        let i = w.iter().position(|x| *x == "inet")?;
        (w.get(i + 1)?.split('/').next()? == want).then(|| w.get(1).map(|n| n.trim_end_matches(':').to_string()))?
    })?;
    let mac = std::fs::read_to_string(format!("/sys/class/net/{name}/address")).ok().map(|m| m.trim().replace(':', "-").to_lowercase())?;
    Some((name, mac))
}

/// Gives iface(), read one time. Why: the node resource is made often.
fn iface_cached() -> Option<(String, String)> {
    static I: OnceLock<Option<(String, String)>> = OnceLock::new();
    I.get_or_init(iface).clone()
}

/// Locks the devices, one for each module. Why: HTTP, the sessions, the watcher and the registrar share them.
pub(crate) fn devices() -> MutexGuard<'static, BTreeMap<String, Device>> {
    static D: OnceLock<Mutex<BTreeMap<String, Device>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(BTreeMap::new())).lock().unwrap_or_else(|e| e.into_inner())
}

/// Makes one device for each plugged-in plugin, with its API blocks from the plugin's own endpoint catalogue, its
/// parameters and the user labels kept in is12.json.
///
/// Why: start() calls it one time. Each module of the Tap is one IS-12 device.
fn build_devices() {
    let ver = env!("CARGO_PKG_VERSION");
    let labels = state().labels.clone();
    let mut d = devices();
    for p in wbs_plugin::plugins() {
        let name = p.name();
        // The parameter registry's own routes are not a module: its parameters are in their modules' devices.
        if name.contains(['/', '.', ' ']) || name == "params" {
            continue;
        }
        // Use the plugin's own endpoint catalogue (Plugin::endpoints): no module reads another module's sources.
        let eps = p.endpoints();
        let paths: Vec<(&str, bool, bool)> = eps.iter().map(|e| (e.path.as_str(), e.get, e.post)).collect();
        let mut dev = Device::new(name, &device_id(name), &format!("{}-{name}", host_name()), ver, &paths);
        let params: Vec<wbs_plugin::params::Param> = wbs_plugin::params::all().into_iter().map(|e| e.param).filter(|p| p.module == name).collect();
        dev.add_params(&params);
        for (oid, l) in labels.get(name).into_iter().flatten() {
            if let Some(o) = dev.objs.get_mut(oid) {
                o.user_label = Some(l.clone());
            }
        }
        d.insert(name.to_string(), dev);
    }
}

/// Gives the IS-04 node resource. Why: /self and the registrar give it.
pub(crate) fn node_json() -> Value {
    json!({
        "id": node_id(), "version": version(), "label": format!("Ward-Beck Tap {} · IS-12", host_name()),
        "description": "Ward-Beck Audio Tap: every module's API blocks as NMOS IS-12 devices", "tags": {},
        "href": format!("http://{}:{}/", host(), port()), "hostname": host_name(),
        "api": {"versions": ["v1.3"], "endpoints": [{"host": host().to_string(), "port": port(), "protocol": "http", "authorization": false}]},
        "caps": {}, "services": [], "clocks": [{"name": "clk0", "ref_type": "internal"}],
        "interfaces": iface_cached().map(|(n, m)| vec![json!({"chassis_id": null, "port_id": m, "name": n})]).unwrap_or_default(),
    })
}

/// Gives the IS-04 device resource of a module, with its IS-12 control. Why: /devices and the registrar give it.
pub(crate) fn device_json(d: &Device) -> Value {
    json!({
        "id": d.uuid, "version": version(), "label": format!("{} · {}", d.module.to_uppercase(), host_name()),
        "description": format!("Ward-Beck Audio Tap module {}: {} API block(s), {} parameter(s)", d.module, d.live_oids().len(), d.param_oids().len()),
        "tags": {"urn:x-wbs:module": [d.module]}, "type": "urn:x-nmos:device:generic", "node_id": node_id(),
        "senders": [], "receivers": [],
        "controls": [{"type": NCP, "href": href(&d.module), "authorization": false}],
    })
}

/// Answers a GET of the IS-04 Node API (None: 404). Why: conn() calls it for GET and HEAD.
fn node_answer(path: &str) -> Option<Value> {
    let p = path.split('?').next().unwrap_or("").trim_end_matches('/');
    let list = |v: &[&str]| Some(json!(v.iter().map(|s| format!("{s}/")).collect::<Vec<_>>()));
    match p {
        "" => list(&["x-nmos"]),
        "/x-nmos" => list(&["node"]),
        "/x-nmos/node" => list(&["v1.3"]),
        "/x-nmos/node/v1.3" => list(&["self", "sources", "flows", "devices", "senders", "receivers"]),
        "/x-nmos/node/v1.3/self" => Some(node_json()),
        "/x-nmos/node/v1.3/devices" => Some(json!(devices().values().map(device_json).collect::<Vec<_>>())),
        "/x-nmos/node/v1.3/sources" | "/x-nmos/node/v1.3/flows" | "/x-nmos/node/v1.3/senders" | "/x-nmos/node/v1.3/receivers" => Some(json!([])),
        _ => {
            let id = p.strip_prefix("/x-nmos/node/v1.3/devices/")?;
            devices().values().find(|d| d.uuid == id).map(device_json)
        }
    }
}

/// Writes an HTTP response and closes. Why: conn() answers each request with it.
fn respond(s: &mut TcpStream, code: u16, ctype: &str, body: &str) {
    let reason = match code {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let _ = write!(
        s,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, OPTIONS\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Serves one connection: an IS-12 WebSocket upgrade for a known module, else one GET of the Node API.
///
/// Why: start() starts one thread with it for each connection.
fn conn(mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let peer = s.peer_addr().map(|a| a.to_string()).unwrap_or_default();
    // Peek at the request head. An upgrade goes to tungstenite unread.
    let mut buf = vec![0u8; 16384];
    let start = Instant::now();
    let head = loop {
        let n = match s.peek(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        if let Some(i) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n") {
            break String::from_utf8_lossy(&buf[..i + 4]).to_string();
        }
        if n == buf.len() || start.elapsed() > Duration::from_secs(5) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut w = first.split_whitespace();
    let (method, path) = (w.next().unwrap_or(""), w.next().unwrap_or("/").to_string());
    let upgrade = lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("upgrade:") && l.contains("websocket")
    });
    if upgrade {
        let module = path.split('?').next().unwrap_or("").trim_end_matches('/').strip_prefix("/x-nmos/ncp/v1.0/").map(String::from);
        let known = module.as_ref().map(|m| devices().contains_key(m)).unwrap_or(false);
        if !known {
            let _ = s.read(&mut buf[..head.len()]);
            respond(&mut s, 404, "application/json", &json!({"code": 404, "error": format!("no IS-12 device at {path}"), "debug": null}).to_string());
            return;
        }
        // A session writes, and CORS does not cover a WebSocket: no session for an unknown web page. The GETs stay open
        // to every page, as IS-04 requires (wbs_common::guard, "The node ports", gives the reasons).
        let hdr = |name: &str| head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()));
        if !guard::node_may_write(hdr("origin"), hdr("host"), guard::policy()) {
            guard::log_refusal(&format!("origin {}", hdr("origin").unwrap_or_default()), "WebSocket", &format!("{path} on the IS-12 port"), &peer);
            let _ = s.read(&mut buf[..head.len()]);
            respond(&mut s, 403, "application/json", &json!({"code": 403, "error": "this web page may not control (WBS_ALLOW_ORIGINS)", "debug": null}).to_string());
            return;
        }
        let _ = s.set_read_timeout(None);
        if module.as_deref() == Some(model::MONITORS_MODULE) {
            sync_monitors();
        }
        match tungstenite::accept(s) {
            Ok(ws) => ws_session(ws, module.unwrap(), peer),
            Err(e) => wbs_log::warn("IS-12", &format!("upgrade from {peer}: {e}")),
        }
        return;
    }
    // Read the head (a GET has no body).
    let mut sink = vec![0u8; head.len()];
    let _ = s.read_exact(&mut sink);
    match method {
        "OPTIONS" => respond(&mut s, 200, "text/plain", ""),
        "GET" | "HEAD" => match node_answer(&path) {
            Some(v) => respond(&mut s, 200, "application/json", &v.to_string()),
            None => respond(&mut s, 404, "application/json", &json!({"code": 404, "error": "not found", "debug": null}).to_string()),
        },
        _ => respond(&mut s, 405, "application/json", &json!({"code": 405, "error": "read only", "debug": null}).to_string()),
    }
}

/// The port that the node serves, or None. Why: facts() and status() show it.
static SERVING: OnceLock<Option<u16>> = OnceLock::new();

/// Makes the devices, serves :9014, and starts the watcher, the registrar and the registry browsers.
///
/// Why: lib.rs start() calls it. An install profile that announces nothing serves no node.
pub fn start() {
    started();
    build_devices();
    let p = port();
    if crate::unserved() {
        wbs_log::info("IS-12", &format!("profile {}: no node on :{p} (it announces nothing)", wbs_common::profile::current().name()));
        let _ = SERVING.set(None);
        return;
    }
    let served = match TcpListener::bind(("0.0.0.0", p)) {
        Ok(l) => {
            std::thread::Builder::new()
                .name("is12-node".into())
                .spawn(move || {
                    for c in l.incoming().flatten() {
                        std::thread::Builder::new().name("is12-conn".into()).spawn(move || conn(c)).ok();
                    }
                })
                .ok();
            wbs_log::info("IS-12", &format!("node on :{p}: {} device(s), IS-12 at ws://{}:{p}/x-nmos/ncp/v1.0/<module>", devices().len(), host()));
            Some(p)
        }
        Err(e) => {
            wbs_log::warn("IS-12", &format!("IS-12 off: :{p}: {e}"));
            None
        }
    };
    let _ = SERVING.set(served);
    if served.is_none() {
        return;
    }
    std::thread::Builder::new().name("is12-watch".into()).spawn(watcher).ok();
    std::thread::Builder::new().name("is12-registrar".into()).spawn(registrar).ok();
    for ty in REGISTRY_TYPES {
        std::thread::Builder::new().name("is12-registries".into()).spawn(move || browse_registries(ty)).ok();
    }
}

/// Gives the node for GET /api/plugins: (port served, on NMOS now, IS-04 devices, control sessions).
///
/// Why: lib.rs devices() shows it. The call does no address lookup.
pub fn facts() -> (Option<u16>, bool, usize, usize) {
    let on_air = REGISTERED.lock().unwrap().is_some() || NODE_MDNS.lock().unwrap().is_some();
    let sessions = sessions().len();
    (SERVING.get().copied().flatten(), on_air, devices().len(), sessions)
}

/// Gives the transmitters for GET /api/is12: the port, the switches, the node, the registration and each device.
///
/// Why: the IS-12 face shows them.
pub fn status(advertise: bool, control: bool) -> Value {
    let ss = sessions();
    let per: HashMap<String, Vec<Value>> = ss.iter().fold(HashMap::new(), |mut m, s| {
        m.entry(s.module.clone()).or_default().push(json!({"peer": s.peer, "since": s.since, "subscriptions": s.subs.lock().unwrap().len()}));
        m
    });
    drop(ss);
    let devs: Vec<Value> = devices()
        .values()
        .map(|d| {
            let mut m = d.summary();
            m.insert("href".into(), json!(href(&d.module)));
            m.insert("sessions".into(), json!(per.get(&d.module).cloned().unwrap_or_default()));
            Value::Object(m)
        })
        .collect();
    json!({
        "port": SERVING.get().copied().flatten(), "advertise": advertise, "control": control,
        "node_id": node_id(), "node": format!("http://{}:{}/x-nmos/node/v1.3/", host(), port()),
        "registration": mode(), "devices": devs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A foreign page reads the Node API with `*` (the specification) and gets no IS-12 session; a program, a controller
    /// whose library sends the node's own address as the Origin, and a Ward-Beck page get one.
    #[test]
    fn a_foreign_page_gets_no_session() {
        devices().insert("cors".into(), Device::new("cors", &device_id("cors"), "cors", "1", &[]));
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                std::thread::spawn(move || conn(c));
            }
        });
        let ask = |path: &str, origin: Option<&str>, upgrade: &str| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let o = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
            write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{o}{upgrade}\r\n").unwrap();
            // The answer can come in pieces: read to the end of its header.
            let (mut got, mut b) = (Vec::new(), [0u8; 1024]);
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut b).unwrap() {
                    0 => break,
                    n => got.extend_from_slice(&b[..n]),
                }
            }
            String::from_utf8_lossy(&got).into_owned()
        };
        let evil = Some("https://evil.example");
        let a = ask("/x-nmos/node/v1.3/self", evil, "");
        assert!(a.starts_with("HTTP/1.1 200") && a.contains("Access-Control-Allow-Origin: *"), "{a}");
        let ws = "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        let open = |o: Option<&str>| ask("/x-nmos/ncp/v1.0/cors", o, ws);
        assert!(open(evil).starts_with("HTTP/1.1 403"));
        for o in [None, Some(format!("http://127.0.0.1:{port}").as_str()), Some("https://xtm.wbsps.ca")] {
            let a = open(o);
            assert!(a.starts_with("HTTP/1.1 101"), "{o:?}: {a}");
        }
    }
}
