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
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use wbs_common::bind::Binding;
use wbs_common::guard;
use wbs_plugin::params::Param;

use crate::host::TapHost;
use crate::model::{self, Device, Kind};
use crate::registrar::{browse_registries, mode, registrar, NODE_MDNS, REGISTERED, REGISTRY_TYPES};
use crate::session::{notify, sessions, sync_monitors, watcher, websocket_session};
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

/// Gives the NMOS version "<seconds>:<nanoseconds>" of a resource that changed last at `t`. Why: IS-04 requires it.
fn version(t: f64) -> String {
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

/// The time of the last change of a device's object list: module → time. Why: IS-04 wants a new version then, and the
/// registrar registers the device again.
static GREW: Mutex<BTreeMap<String, f64>> = Mutex::new(BTreeMap::new());

/// Brings the devices up to date with the Tap's plugins and parameters: one device for each plugin, with its API blocks
/// from the plugin's own endpoint catalogue, its parameters and the user labels kept in is12.json. A device and an
/// object that is there stays as it is (its oid too); a new parameter comes after the others. Gives the number of new
/// devices.
///
/// Why: in a Tap split in processes (docs/PROCESSES.md), the plugins and the parameters of the other processes come
/// after this module's start. A list made one time held only `is12` (Ward-Beck-Audio-Tap#63).
fn sync_devices() -> usize {
    /// The numbers of plugins and parameters of the last look. Why: without a change there is nothing to do.
    static SEEN: Mutex<(usize, usize)> = Mutex::new((0, 0));
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let plugins = wbs_plugin::plugins();
    let now = (plugins.len(), wbs_plugin::params::count());
    if *seen == now {
        return 0;
    }
    let mut params: HashMap<&str, Vec<Param>> = HashMap::new();
    for e in wbs_plugin::params::all() {
        params.entry(e.param.module).or_default().push(e.param);
    }
    let labels = state().labels.clone();
    let mut added = 0;
    let mut grew = Vec::new();
    {
        let mut d = devices();
        for p in plugins {
            let name = p.name();
            // The parameter registry's own routes are not a module: its parameters are in their modules' devices.
            // Just the modules: never a protocol, never what other devices said (wbs_plugin::PROTOCOLS).
            if !wbs_plugin::device_served(name) {
                continue;
            }
            let known = d.contains_key(name);
            let dev = d.entry(name.to_string()).or_insert_with(|| {
                // Use the plugin's own endpoint catalogue (Plugin::endpoints): no module reads another module's sources.
                let eps = if wbs_plugin::endpoints_served(name) { p.endpoints() } else { Vec::new() };
                let paths: Vec<(&str, bool, bool)> = eps.iter().map(|e| (e.path.as_str(), e.get, e.post)).collect();
                Device::new(name, &device_id(name), &format!("{}-{name}", host_name()), env!("CARGO_PKG_VERSION"), &paths)
            });
            let have: HashSet<String> = dev.objs.values().filter_map(|o| if let Kind::Param(p) = &o.kind { Some(p.path.clone()) } else { None }).collect();
            let new: Vec<Param> = params.remove(name).unwrap_or_default().into_iter().filter(|p| !have.contains(&p.path)).collect();
            if known && new.is_empty() {
                continue;
            }
            dev.add_params(&new);
            for (oid, l) in labels.get(name).into_iter().flatten() {
                if let Some(o) = dev.objs.get_mut(oid) {
                    o.user_label = Some(l.clone());
                }
            }
            if known {
                GREW.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_string(), wbs_common::now_f64());
                grew.extend(dev.get(1, (2, 2), &TapHost).ok().map(|members| (name, members)));
            } else {
                added += 1;
            }
        }
    }
    for (module, members) in grew {
        notify(module, &[(1, (2, 2), members)]);
    }
    *seen = now;
    added
}

/// The thread that keeps the devices up to date: each 2 s in the first two minutes, then each 10 s.
///
/// Why: the processes of a split Tap come up in the first minute; one that starts later must show too. A look without
/// a change compares two numbers.
fn keep_devices() {
    let start = Instant::now();
    while !wbs_common::is_shutting_down() {
        std::thread::sleep(Duration::from_secs(if start.elapsed() < Duration::from_secs(120) { 2 } else { 10 }));
        let added = sync_devices();
        if added > 0 {
            wbs_log::info("IS-12", &format!("{added} more device(s), {} in all", devices().len()));
        }
    }
}

/// Gives the IS-04 node resource. Why: /self and the registrar give it.
pub(crate) fn node_json() -> Value {
    json!({
        "id": node_id(), "version": version(started()), "label": format!("Ward-Beck Tap {} · IS-12", host_name()),
        "description": "Ward-Beck Audio Tap: every module's API blocks as NMOS IS-12 devices", "tags": {},
        "href": format!("http://{}:{}/", host(), port()), "hostname": host_name(),
        "api": {"versions": ["v1.3"], "endpoints": [{"host": host().to_string(), "port": port(), "protocol": "http", "authorization": false}]},
        "caps": {}, "services": [], "clocks": [{"name": "clk0", "ref_type": "internal"}],
        "interfaces": iface_cached().map(|(n, m)| vec![json!({"chassis_id": null, "port_id": m, "name": n})]).unwrap_or_default(),
    })
}

/// Gives the IS-04 device resource of a module, with its IS-12 control. Why: /devices and the registrar give it.
pub(crate) fn device_json(d: &Device) -> Value {
    let changed = GREW.lock().unwrap_or_else(|e| e.into_inner()).get(&d.module).copied().unwrap_or_else(started);
    json!({
        "id": d.uuid, "version": version(changed), "label": format!("{} · {}", d.module.to_uppercase(), host_name()),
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
            Ok(ws) => websocket_session(ws, module.unwrap(), peer),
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

/// The node's port: bound at the start or tried again each 30 s while taken (Tap #74); unset when the profile serves no
/// node. Why: facts() and status() show it.
static SERVING: OnceLock<Arc<Binding>> = OnceLock::new();

/// The port that the node serves now, or None.
fn served() -> Option<u16> {
    SERVING.get().and_then(|b| b.served()).map(|(p, _)| p)
}

/// True while the node's port is taken by another program. Why: the face says PORT TAKEN.
pub fn port_taken() -> bool {
    SERVING.get().is_some_and(|b| b.port_taken())
}

/// Makes the devices, serves :9014, and starts the watcher, the registrar and the registry browsers.
///
/// The node serves this machine only (127.0.0.1) unless the profile announces (a dry run serves loopback; WBS_IS12_LIVE=1
/// every interface), as RPC, OSC and Ember+ do (Tap #77). A port taken now is tried again each 30 s (Tap #74).
///
/// Why: lib.rs start() calls it. An install profile that announces nothing serves no node.
pub fn start() {
    started();
    sync_devices();
    std::thread::Builder::new().name("is12-devices".into()).spawn(keep_devices).ok();
    let p = port();
    if crate::unserved() {
        wbs_log::info("IS-12", &format!("profile {}: no node on :{p} (it announces nothing)", wbs_common::profile::current().name()));
        return;
    }
    // every interface only where the profile's firewall opens :9014 (linux/tap-ports.tsv, Tap #83)
    let local = !wbs_common::profile::lan("nmos-is12", Some("WBS_IS12_LIVE"));
    let _ = SERVING.set(listen(p, local, wbs_common::bind::RETRY, || {
        std::thread::Builder::new().name("is12-watch".into()).spawn(watcher).ok();
        std::thread::Builder::new().name("is12-registrar".into()).spawn(registrar).ok();
        for ty in REGISTRY_TYPES {
            std::thread::Builder::new().name("is12-registries".into()).spawn(move || browse_registries(ty)).ok();
        }
    }));
}

/// Binds `p` (127.0.0.1 when `local`, else every interface), each `every` until free, serves the node on it, then runs
/// `then` (the watcher and the registrar). Why: start() and the tests of the bind.
pub(crate) fn listen(p: u16, local: bool, every: std::time::Duration, then: impl FnOnce() + Send + 'static) -> Arc<Binding> {
    let ip = if local { "127.0.0.1" } else { "0.0.0.0" };
    wbs_common::bind::keep_bound_every(every, "IS-12", "IS-12", p, local, move || TcpListener::bind((ip, p)), move |l| {
        std::thread::Builder::new()
            .name("is12-node".into())
            .spawn(move || {
                for c in l.incoming().flatten() {
                    std::thread::Builder::new().name("is12-conn".into()).spawn(move || conn(c)).ok();
                }
            })
            .ok();
        wbs_log::info(
            "IS-12",
            &format!("node on {}:{p}: {} device(s), IS-12 at ws://{}:{p}/x-nmos/ncp/v1.0/<module>", if local { "127.0.0.1" } else { "every interface" }, devices().len(), host()),
        );
        then();
    })
}

/// Gives the node for GET /api/plugins: (port served, on NMOS now, IS-04 devices, control sessions).
///
/// Why: lib.rs devices() shows it. The call does no address lookup.
pub fn facts() -> (Option<u16>, bool, usize, usize) {
    let on_air = REGISTERED.lock().unwrap().is_some() || NODE_MDNS.lock().unwrap().is_some();
    let sessions = sessions().len();
    (served(), on_air, devices().len(), sessions)
}

/// Gives the transmitters for GET /api/is12: the port, the switches, the node, the registration and each device.
///
/// Why: the IS-12 face shows them.
pub fn status(advertise: bool, control: bool) -> Value {
    let ss = sessions();
    let per: HashMap<String, Vec<Value>> = ss.iter().fold(HashMap::new(), |mut m, s| {
        m.entry(s.module.clone()).or_default().push(json!({"peer": s.peer, "since": s.since, "subscriptions": s.subscriptions.lock().unwrap().len()}));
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
        "port": served(), "serving": served().is_some(), "port_taken": port_taken(), "local_only": SERVING.get().and_then(|b| b.served()).map(|s| s.1),
        "advertise": advertise, "control": control,
        "node_id": node_id(), "node": format!("http://{}:{}/x-nmos/node/v1.3/", host(), port()),
        "registration": mode(), "devices": devs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The node binds this machine only when it does not announce (Tap #77); a port taken
    /// at the start serves soon after it is freed, and runs the watcher then (Tap #74).
    #[test]
    fn binds_loopback_unless_it_announces_and_again_when_freed() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = held.local_addr().unwrap().port();
        let ran: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let b = listen(p, true, Duration::from_millis(50), move || ran.store(true, Ordering::SeqCst));
        assert!(!b.serving() && b.port_taken() && !ran.load(Ordering::SeqCst));
        drop(held);
        // Wait for the start of the watcher too, not only for SERVING. Why: the bind thread says SERVING first and
        // then runs the serve (the node's thread, the log line, then `then`); a test that looked at `ran` as soon as
        // it saw SERVING lost that race on a busy runner (CI 50432426820, Ward-Beck-Audio-Tap#66).
        let t = Instant::now();
        while !(b.serving() && ran.load(Ordering::SeqCst)) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(b.served(), Some((p, true)));
        assert!(ran.load(Ordering::SeqCst), "the watcher and the registrar start once bound");
        let mut s = TcpStream::connect(("127.0.0.1", p)).unwrap();
        write!(s, "GET /x-nmos/node/v1.3/self HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nConnection: close\r\n\r\n").unwrap();
        let mut a = [0u8; 12];
        s.read_exact(&mut a).unwrap();
        assert_eq!(&a, b"HTTP/1.1 200");
        // Bound to 127.0.0.1: the LAN address does not reach it. (Announcing binds 0.0.0.0; the test does not open a
        // LAN port.)
        if let Some(ip) = wbs_net_lan() {
            assert!(TcpStream::connect_timeout(&(ip, p).into(), Duration::from_millis(300)).is_err(), "not served on {ip}");
        }
    }

    /// A LAN address of this machine, if it has one. Why: the bind test checks what the LAN sees.
    fn wbs_net_lan() -> Option<std::net::IpAddr> {
        let u = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        u.connect("192.0.2.1:9").ok()?;
        let ip = u.local_addr().ok()?.ip();
        (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
    }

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
            // The head can come in more than one piece.
            let (mut a, mut b) = (String::new(), [0u8; 1024]);
            while !a.contains("\r\n\r\n") {
                let n = s.read(&mut b).unwrap();
                assert!(n > 0, "the node closed after {a:?}");
                a += &String::from_utf8_lossy(&b[..n]);
            }
            a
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

    /// A plugin for the tests: its name. Why: the device list follows the plugins and their parameters.
    struct Plug(&'static str);
    impl wbs_plugin::Plugin for Plug {
        fn name(&self) -> &'static str {
            self.0
        }
        fn endpoints(&self) -> Vec<wbs_plugin::Endpoint> {
            vec![wbs_plugin::Endpoint { path: format!("/api/{}", self.0), get: true, post: true }]
        }
    }

    /// A plugin and a parameter that come after the start show, and every oid that was there stays (Tap #63).
    #[test]
    fn later_plugins_and_parameters_show_and_handles_stay() {
        let oids = |m: &str| -> Vec<(u32, String)> { devices()[m].objs.values().map(|o| (o.oid, o.role.clone())).collect() };
        let version_of = |m: &str| device_json(&devices()[m])["version"].clone();
        wbs_plugin::register(&Plug("early"));
        wbs_plugin::params::declare(vec![Param::boolean("early", "early/one", "ONE")]);
        assert!(sync_devices() >= 1);
        let (before, v) = (oids("early"), version_of("early"));
        assert!(!devices().contains_key("late"));
        assert_eq!(sync_devices(), 0, "no change, nothing to do");

        wbs_plugin::register(&Plug("late"));
        wbs_plugin::params::declare(vec![Param::boolean("early", "early/two", "TWO"), Param::boolean("late", "late/one", "ONE")]);
        assert_eq!(sync_devices(), 1);
        let after = oids("early");
        assert_eq!(after[..before.len()], before[..], "the handles of the objects that were there");
        assert_eq!(after.len(), before.len() + 1);
        assert_eq!(after.last().unwrap().1, "early-two");
        assert!(matches!(&devices()["early"].objs[&1].kind, Kind::Block(m) if m.contains(&after.last().unwrap().0)), "the root block lists it");
        assert_ne!(version_of("early"), v, "a device that grew has a new IS-04 version");
        assert_eq!(devices()["late"].param_oids().len(), 1);
    }
}
