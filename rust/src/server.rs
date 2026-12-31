// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The transmitters: one TCP (Transmission Control Protocol) port (:9014) that answers the IS-04 Node API (Application Programming Interface; v1.3, GET) and takes IS-12 WebSockets at
//! /x-nmos/ncp/v1.0/<module>. This file holds the node's identity, its devices (one for each module) and the HTTP (HyperText Transfer Protocol)
//! listener.
//!
//! Why it is a separate file: the transmitters are a job apart from the receivers (controller.rs). Other files:
//! - host.rs: the Tap as the host of the device models (TapHost, re-exported here).
//! - session.rs: the IS-12 sessions, subscriptions and notifications.
//! - registrar.rs: the registration with a registry, or the advertisement peer to peer.
//!
//! lib.rs calls start(), facts() and status(). uuid() and href() are the library's (wbs_nmos_model), so that SNMP (Simple Network Management Protocol) and
//! Ember+ give the same ids.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use wbs_common::limit::{ConnectionLimit, MAXIMUM_CONNECTIONS};
use wbs_common::response::Response;
use wbs_common::bind::Binding;
use wbs_common::guard;
use wbs_plugin::params::Parameter;

use crate::host::TapHost;
use crate::model::{self, Device, Kind};
use crate::registrar::{browse_registries, mode, registrar, NODE_MDNS, REGISTERED, REGISTRY_TYPES};
use crate::session::{notify, sessions, sync_monitors, watcher, websocket_session};
use crate::{port, state};

pub(crate) use crate::registrar::mdns;

/// The IS-04 control type of IS-12. Why: each device's control, and the controller's finder, use it.
pub const CONTROL_TYPE: &str = "urn:x-nmos:control:ncp/v1.0";

/// The stable ids and the IS-12 URL (Uniform Resource Locator) of a device. Why: they are the library's, so that SNMP and Ember+ give the same.
pub use wbs_nmos_model::{href, uuid};

/// Gives this host's IPv4 address. Why: the node's endpoints and the IS-12 hrefs give it.
pub(crate) fn host() -> Ipv4Addr {
    wbs_net::host_ip_version_4()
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
    static STARTED: OnceLock<f64> = OnceLock::new();
    *STARTED.get_or_init(wbs_common::now_seconds)
}

/// Gives the NMOS (Networked Media Open Specifications) version "<seconds>:<nanoseconds>" of a resource that changed last at `t`. Why: IS-04 requires it.
fn version(time: f64) -> String {
    format!("{}:{}", time.trunc() as u64, (time.fract() * 1e9) as u64)
}

/// Gives the name and the MAC (Media Access Control) address of the interface that has the host's address (Linux `ip`). Why: the node's interfaces.
fn interface() -> Option<(String, String)> {
    let out = wbs_common::run_command(&["ip", "-o", "-4", "addr", "show"], Duration::from_secs(3))?;
    let want = host().to_string();
    let name = out.lines().find_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let inet_position = words.iter().position(|word| *word == "inet")?;
        (words.get(inet_position + 1)?.split('/').next()? == want).then(|| words.get(1).map(|name| name.trim_end_matches(':').to_string()))?
    })?;
    let mac = std::fs::read_to_string(format!("/sys/class/net/{name}/address")).ok().map(|address| address.trim().replace(':', "-").to_lowercase())?;
    Some((name, mac))
}

/// Gives interface(), read one time. Why: the node resource is made often.
fn interface_cached() -> Option<(String, String)> {
    static INTERFACE: OnceLock<Option<(String, String)>> = OnceLock::new();
    INTERFACE.get_or_init(interface).clone()
}

/// Locks the devices, one for each module. Why: HTTP, the sessions, the watcher and the registrar share them.
pub(crate) fn devices() -> MutexGuard<'static, BTreeMap<String, Device>> {
    static DEVICES: OnceLock<Mutex<BTreeMap<String, Device>>> = OnceLock::new();
    DEVICES.get_or_init(|| Mutex::new(BTreeMap::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let plugins = wbs_plugin::plugins();
    let now = (plugins.len(), wbs_plugin::params::count());
    if *seen == now {
        return 0;
    }
    let mut parameters_by_module: HashMap<&str, Vec<Parameter>> = HashMap::new();
    for entry in wbs_plugin::params::all() {
        parameters_by_module.entry(entry.param.module).or_default().push(entry.param);
    }
    let labels = state().labels.clone();
    let mut added = 0;
    let mut grew = Vec::new();
    {
        let mut devices_now = devices();
        for plugin in plugins {
            let name = plugin.name();
            // The parameter registry's own routes are not a module: its parameters are in their modules' devices.
            // Just the modules: never a protocol, never what other devices said (wbs_plugin::PROTOCOLS).
            if !wbs_plugin::device_served(name) {
                continue;
            }
            let known = devices_now.contains_key(name);
            let device = devices_now.entry(name.to_string()).or_insert_with(|| {
                // Use the plugin's own endpoint catalogue (Plugin::endpoints): no module reads another module's sources.
                let endpoints = if wbs_plugin::endpoints_served(name) { plugin.endpoints() } else { Vec::new() };
                let paths: Vec<(&str, bool, bool)> = endpoints.iter().map(|endpoint| (endpoint.path.as_str(), endpoint.get, endpoint.post)).collect();
                Device::new(name, &device_id(name), &format!("{}-{name}", host_name()), env!("CARGO_PKG_VERSION"), &paths)
            });
            let have: HashSet<String> = device.objects.values().filter_map(|object| if let Kind::Param(parameter) = &object.kind { Some(parameter.path.clone()) } else { None }).collect();
            let new: Vec<Parameter> = parameters_by_module.remove(name).unwrap_or_default().into_iter().filter(|parameter| !have.contains(&parameter.path)).collect();
            if known && new.is_empty() {
                continue;
            }
            device.add_parameters(&new);
            for (oid, label) in labels.get(name).into_iter().flatten() {
                if let Some(object) = device.objects.get_mut(oid) {
                    object.user_label = Some(label.clone());
                }
            }
            if known {
                GREW.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(name.to_string(), wbs_common::now_seconds());
                grew.extend(device.get(1, (2, 2), &TapHost).ok().map(|members| (name, members)));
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

/// The thread that keeps the devices up to date: each 2 seconds in the first two minutes, then each 10 seconds.
///
/// Why: the processes of a split Tap come up in the first minute; one that starts later must show too. A look without
/// a change compares two numbers.
fn keep_devices() {
    let start = Instant::now();
    while !wbs_common::is_shutting_down() {
        std::thread::sleep(Duration::from_secs(if start.elapsed() < Duration::from_secs(120) { 2 } else { 10 }));
        // Why: a plugin that fails must not end this thread
        let added = wbs_common::guard(sync_devices).unwrap_or(0);
        if added > 0 {
            wbs_log::information("IS-12", &format!("{added} more device(s), {} in all", devices().len()));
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
        "interfaces": interface_cached().map(|(name, address)| vec![json!({"chassis_id": null, "port_id": address, "name": name})]).unwrap_or_default(),
    })
}

/// Gives the IS-04 device resource of a module, with its IS-12 control. Why: /devices and the registrar give it.
pub(crate) fn device_json(device: &Device) -> Value {
    let changed = GREW.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&device.module).copied().unwrap_or_else(started);
    json!({
        "id": device.uuid, "version": version(changed), "label": format!("{} · {}", device.module.to_uppercase(), host_name()),
        "description": format!("Ward-Beck Audio Tap module {}: {} API block(s), {} parameter(s)", device.module, device.live_oids().len(), device.parameter_oids().len()),
        "tags": {"urn:x-wbs:module": [device.module]}, "type": "urn:x-nmos:device:generic", "node_id": node_id(),
        "senders": [], "receivers": [],
        "controls": [{"type": CONTROL_TYPE, "href": href(&device.module), "authorization": false}],
    })
}

/// Answers a GET of the IS-04 Node API (None: 404). Why: serve_connection() calls it for GET and HEAD.
fn node_answer(path: &str) -> Option<Value> {
    let trimmed_path = path.split('?').next().unwrap_or("").trim_end_matches('/');
    let list = |names: &[&str]| Some(json!(names.iter().map(|name| format!("{name}/")).collect::<Vec<_>>()));
    match trimmed_path {
        "" => list(&["x-nmos"]),
        "/x-nmos" => list(&["node"]),
        "/x-nmos/node" => list(&["v1.3"]),
        "/x-nmos/node/v1.3" => list(&["self", "sources", "flows", "devices", "senders", "receivers"]),
        "/x-nmos/node/v1.3/self" => Some(node_json()),
        "/x-nmos/node/v1.3/devices" => Some(json!(devices().values().map(device_json).collect::<Vec<_>>())),
        "/x-nmos/node/v1.3/sources" | "/x-nmos/node/v1.3/flows" | "/x-nmos/node/v1.3/senders" | "/x-nmos/node/v1.3/receivers" => Some(json!([])),
        _ => {
            let id = trimmed_path.strip_prefix("/x-nmos/node/v1.3/devices/")?;
            devices().values().find(|device| device.uuid == id).map(device_json)
        }
    }
}

/// Writes an HTTP response and closes. Why: serve_connection() answers each request with it.
fn respond(stream: &mut TcpStream, code: u16, content_type: &str, body: &str) {
    Response::new(code)
        .header("Content-Type", content_type)
        .header("Content-Length", body.len())
        .header("Access-Control-Allow-Origin", "*")
        .header("Access-Control-Allow-Methods", "GET, OPTIONS")
        .header("Connection", "close")
        .send(stream, body.as_bytes());
}

/// Serves one connection: an IS-12 WebSocket upgrade for a known module, else one GET of the Node API.
///
/// Why: start() starts one thread with it for each connection.
fn serve_connection(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    // A caller that never reads must not hold its place for ever (its WebSocket too).
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let peer = stream.peer_addr().map(|address| address.to_string()).unwrap_or_default();
    // Peek at the request head. An upgrade goes to tungstenite unread.
    let mut buffer = vec![0u8; 16384];
    let start = Instant::now();
    // The length in bytes is not the length of the text: each byte that is not UTF-8 (Unicode Transformation Format)
    // becomes three.
    let (head, head_length) = loop {
        let byte_count = match stream.peek(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(byte_count) => byte_count,
        };
        if let Some(head_end) = buffer[..byte_count].windows(4).position(|window| window == b"\r\n\r\n") {
            break (String::from_utf8_lossy(&buffer[..head_end + 4]).to_string(), head_end + 4);
        }
        if byte_count == buffer.len() || start.elapsed() > Duration::from_secs(5) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut words = first.split_whitespace();
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or("/").to_string());
    let upgrade = lines.any(|line| {
        let line = line.to_ascii_lowercase();
        line.starts_with("upgrade:") && line.contains("websocket")
    });
    if upgrade {
        let module = path.split('?').next().unwrap_or("").trim_end_matches('/').strip_prefix("/x-nmos/ncp/v1.0/").map(String::from);
        let known = module.as_ref().map(|module_name| devices().contains_key(module_name)).unwrap_or(false);
        if !known {
            let _ = stream.read_exact(&mut buffer[..head_length]);
            respond(&mut stream, 404, "application/json", &json!({"code": 404, "error": format!("no IS-12 device at {path}"), "debug": null}).to_string());
            return;
        }
        // A session writes, and CORS (Cross-Origin Resource Sharing) does not cover a WebSocket: no session for an unknown web page. The GETs stay open
        // to every page, as IS-04 requires (wbs_common::guard, "The node ports", gives the reasons).
        let header = |name: &str| head.lines().skip(1).find_map(|line| line.split_once(':').filter(|(key, _)| key.trim().eq_ignore_ascii_case(name)).map(|(_, value)| value.trim()));
        if !guard::node_may_write(header("origin"), header("host"), guard::policy()) {
            guard::log_refusal(&format!("origin {}", header("origin").unwrap_or_default()), "WebSocket", &format!("{path} on the IS-12 port"), &peer);
            let _ = stream.read_exact(&mut buffer[..head_length]);
            respond(&mut stream, 403, "application/json", &json!({"code": 403, "error": "this web page may not control (WBS_ALLOW_ORIGINS)", "debug": null}).to_string());
            return;
        }
        let _ = stream.set_read_timeout(None);
        // The session of a caller that `WBS_CONTROL_PEERS` does not allow reads and subscribes, and writes nothing.
        let may_write = guard::control_write_allowed(stream.peer_addr().ok().map(|address| address.ip()), header("authorization"));
        if module.as_deref() == Some(model::MONITORS_MODULE) {
            sync_monitors();
        }
        match tungstenite::accept(stream) {
            Ok(websocket) => websocket_session(websocket, module.unwrap(), peer, may_write),
            Err(accept_error) => wbs_log::warn("IS-12", &format!("upgrade from {peer}: {accept_error}")),
        }
        return;
    }
    // Read the head (a GET has no body).
    let _ = stream.read_exact(&mut buffer[..head_length]);
    match method {
        "OPTIONS" => respond(&mut stream, 200, "text/plain", ""),
        "GET" | "HEAD" => match node_answer(&path) {
            Some(answer) => respond(&mut stream, 200, "application/json", &answer.to_string()),
            None => respond(&mut stream, 404, "application/json", &json!({"code": 404, "error": "not found", "debug": null}).to_string()),
        },
        _ => respond(&mut stream, 405, "application/json", &json!({"code": 405, "error": "read only", "debug": null}).to_string()),
    }
}

/// The node's port: bound at the start or tried again each 30 seconds while taken (Tap #74); unset when the profile serves no
/// node. Why: facts() and status() show it.
static SERVING: OnceLock<Arc<Binding>> = OnceLock::new();

/// The port that the node serves now, or None.
fn served() -> Option<u16> {
    SERVING.get().and_then(|binding| binding.served()).map(|(bound_port, _)| bound_port)
}

/// True while the node's port is taken by another program. Why: the face says PORT TAKEN.
pub fn port_taken() -> bool {
    SERVING.get().is_some_and(|binding| binding.port_taken())
}

/// Makes the devices, serves :9014, and starts the watcher, the registrar and the registry browsers.
///
/// The node serves this machine only (127.0.0.1) unless the profile announces (a dry run serves loopback; WBS_IS12_LIVE=1
/// every interface), as RPC (Remote Procedure Call), OSC (Open Sound Control) and Ember+ do (Tap #77). A port taken now is tried again each 30 seconds (Tap #74).
///
/// Why: lib.rs start() calls it. An install profile that announces nothing serves no node.
pub fn start() {
    started();
    sync_devices();
    std::thread::Builder::new().name("is12-devices".into()).spawn(keep_devices).ok();
    let port_number = port();
    if crate::unserved() {
        wbs_log::information("IS-12", &format!("profile {}: no node on :{port_number} (it announces nothing)", wbs_common::profile::current().name()));
        return;
    }
    // every interface only where the profile's firewall opens :9014 (linux/tap-ports.tsv, Tap #83)
    let local = !wbs_common::profile::lan("nmos-is12", Some("WBS_IS12_LIVE"));
    let _ = SERVING.set(listen(port_number, local, wbs_common::bind::RETRY, || {
        std::thread::Builder::new().name("is12-watch".into()).spawn(watcher).ok();
        std::thread::Builder::new().name("is12-registrar".into()).spawn(registrar).ok();
        for service_type in REGISTRY_TYPES {
            std::thread::Builder::new().name("is12-registries".into()).spawn(move || browse_registries(service_type)).ok();
        }
    }));
}

/// Binds `p` (127.0.0.1 when `local`, else every interface), each `every` until free, serves the node on it, then runs
/// `then` (the watcher and the registrar). Why: start() and the tests of the bind.
pub(crate) fn listen(port_number: u16, local: bool, every: std::time::Duration, then: impl FnOnce() + Send + 'static) -> Arc<Binding> {
    let ip = if local { "127.0.0.1" } else { "0.0.0.0" };
    wbs_common::bind::keep_bound_every(every, "IS-12", "IS-12", port_number, local, move || TcpListener::bind((ip, port_number)), move |listener| {
        std::thread::Builder::new()
            .name("is12-node".into())
            .spawn(move || {
                // each controller session holds a place while it is connected
                ConnectionLimit::new("IS-12", MAXIMUM_CONNECTIONS).serve(listener, "is12-conn", serve_connection);
            })
            .ok();
        wbs_log::information(
            "IS-12",
            &format!("node on {}:{port_number}: {} device(s), IS-12 at ws://{}:{port_number}/x-nmos/ncp/v1.0/<module>", if local { "127.0.0.1" } else { "every interface" }, devices().len(), host()),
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
    let open_sessions = sessions();
    let per: HashMap<String, Vec<Value>> = open_sessions.iter().fold(HashMap::new(), |mut by_module, session| {
        by_module.entry(session.module.clone()).or_default().push(json!({"peer": session.peer, "since": session.since, "subscriptions": session.subscriptions.lock().unwrap().len()}));
        by_module
    });
    drop(open_sessions);
    let device_list: Vec<Value> = devices()
        .values()
        .map(|device| {
            let mut summary = device.summary();
            summary.insert("href".into(), json!(href(&device.module)));
            summary.insert("sessions".into(), json!(per.get(&device.module).cloned().unwrap_or_default()));
            Value::Object(summary)
        })
        .collect();
    json!({
        "port": served(), "serving": served().is_some(), "port_taken": port_taken(), "local_only": SERVING.get().and_then(|binding| binding.served()).map(|served| served.1),
        "advertise": advertise, "control": control,
        "node_id": node_id(), "node": format!("http://{}:{}/x-nmos/node/v1.3/", host(), port()),
        "registration": mode(), "devices": device_list,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// The node binds this machine only when it does not announce (Tap #77); a port taken
    /// at the start serves soon after it is freed, and runs the watcher then (Tap #74).
    #[test]
    fn binds_loopback_unless_it_announces_and_again_when_freed() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let port_number = held.local_addr().unwrap().port();
        let ran: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let binding = listen(port_number, true, Duration::from_millis(50), move || ran.store(true, Ordering::SeqCst));
        assert!(!binding.serving() && binding.port_taken() && !ran.load(Ordering::SeqCst));
        drop(held);
        // Wait for the start of the watcher too, not only for SERVING. Why: the bind thread says SERVING first and
        // then runs the serve (the node's thread, the log line, then `then`); a test that looked at `ran` as soon as
        // it saw SERVING lost that race on a busy runner (CI 50432426820, Ward-Beck-Audio-Tap#66).
        let waiting_since = Instant::now();
        while !(binding.serving() && ran.load(Ordering::SeqCst)) && waiting_since.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(binding.served(), Some((port_number, true)));
        assert!(ran.load(Ordering::SeqCst), "the watcher and the registrar start once bound");
        let mut stream = TcpStream::connect(("127.0.0.1", port_number)).unwrap();
        write!(stream, "GET /x-nmos/node/v1.3/self HTTP/1.1\r\nHost: 127.0.0.1:{port_number}\r\nConnection: close\r\n\r\n").unwrap();
        let mut answer_start = [0u8; 12];
        stream.read_exact(&mut answer_start).unwrap();
        assert_eq!(&answer_start, b"HTTP/1.1 200");
        // Bound to 127.0.0.1: the LAN (Local Area Network) address does not reach it. (Announcing binds 0.0.0.0; the test does not open a
        // LAN port.)
        if let Some(ip) = wbs_net_lan() {
            assert!(TcpStream::connect_timeout(&(ip, port_number).into(), Duration::from_millis(300)).is_err(), "not served on {ip}");
        }
    }

    /// A LAN address of this machine, if it has one. Why: the bind test checks what the LAN sees.
    fn wbs_net_lan() -> Option<std::net::IpAddr> {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect("192.0.2.1:9").ok()?;
        let ip = socket.local_addr().ok()?.ip();
        (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
    }

    /// A foreign page reads the Node API with `*` (the specification) and gets no IS-12 session; a program, a controller
    /// whose library sends the node's own address as the Origin, and a Ward-Beck page get one.
    #[test]
    fn a_foreign_page_gets_no_session() {
        devices().insert("cors".into(), Device::new("cors", &device_id("cors"), "cors", "1", &[]));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for connection in listener.incoming().flatten() {
                std::thread::spawn(move || serve_connection(connection));
            }
        });
        let ask = |path: &str, origin: Option<&str>, upgrade: &str| -> String {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let origin_header = origin.map(|origin_header| format!("Origin: {origin_header}\r\n")).unwrap_or_default();
            write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{origin_header}{upgrade}\r\n").unwrap();
            // The head can come in more than one piece.
            let (mut answer, mut chunk) = (String::new(), [0u8; 1024]);
            while !answer.contains("\r\n\r\n") {
                let byte_count = stream.read(&mut chunk).unwrap();
                assert!(byte_count > 0, "the node closed after {answer:?}");
                answer += &String::from_utf8_lossy(&chunk[..byte_count]);
            }
            answer
        };
        let evil = Some("https://evil.example");
        let answer = ask("/x-nmos/node/v1.3/self", evil, "");
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("Access-Control-Allow-Origin: *"), "{answer}");
        let upgrade_headers = "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        let open = |origin: Option<&str>| ask("/x-nmos/ncp/v1.0/cors", origin, upgrade_headers);
        assert!(open(evil).starts_with("HTTP/1.1 403"));
        for origin in [None, Some(format!("http://127.0.0.1:{port}").as_str()), Some("https://xtm.wbsps.ca")] {
            let answer = open(origin);
            assert!(answer.starts_with("HTTP/1.1 101"), "{origin:?}: {answer}");
        }
    }

    /// The head of a refused upgrade can hold bytes that are not text; the refusal comes all the same.
    #[test]
    fn a_refused_upgrade_with_bytes_that_are_no_text_gets_its_answer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut caller = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let server = listener.accept().unwrap().0;
        let thread = std::thread::spawn(move || serve_connection(server));
        let mut head = b"GET /x-nmos/ncp/v1.0/none HTTP/1.1\r\nUpgrade: websocket\r\nX-Bytes: ".to_vec();
        head.extend([0xffu8; 8000]);
        head.extend(b"\r\n\r\n");
        caller.write_all(&head).unwrap();
        let mut answer = [0u8; 12];
        caller.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"HTTP/1.1 404");
        thread.join().unwrap();
    }

    /// A plugin for the tests: its name. Why: the device list follows the plugins and their parameters.
    struct TestPlugin(&'static str);
    impl wbs_plugin::Plugin for TestPlugin {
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
        let oids = |module: &str| -> Vec<(u32, String)> { devices()[module].objects.values().map(|object| (object.oid, object.role.clone())).collect() };
        let version_of = |module: &str| device_json(&devices()[module])["version"].clone();
        wbs_plugin::register(&TestPlugin("early"));
        wbs_plugin::params::declare(vec![Parameter::boolean("early", "early/one", "ONE")]);
        assert!(sync_devices() >= 1);
        let (before, version_before) = (oids("early"), version_of("early"));
        assert!(!devices().contains_key("late"));
        assert_eq!(sync_devices(), 0, "no change, nothing to do");

        wbs_plugin::register(&TestPlugin("late"));
        wbs_plugin::params::declare(vec![Parameter::boolean("early", "early/two", "TWO"), Parameter::boolean("late", "late/one", "ONE")]);
        assert_eq!(sync_devices(), 1);
        let after = oids("early");
        assert_eq!(after[..before.len()], before[..], "the handles of the objects that were there");
        assert_eq!(after.len(), before.len() + 1);
        assert_eq!(after.last().unwrap().1, "early-two");
        assert!(matches!(&devices()["early"].objects[&1].kind, Kind::Block(members) if members.contains(&after.last().unwrap().0)), "the root block lists it");
        assert_ne!(version_of("early"), version_before, "a device that grew has a new IS-04 version");
        assert_eq!(devices()["late"].parameter_oids().len(), 1);
    }
}
