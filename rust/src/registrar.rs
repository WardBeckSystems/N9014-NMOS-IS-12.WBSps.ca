// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The node's registration: with the best registry heard (resources, heartbeats each 5 seconds), else an advertisement peer
//! to peer.
//!
//! Why it is a separate file: registration is a job apart from the node's HTTP (HyperText Transfer Protocol) server and the sessions. server.rs starts the
//! threads and reads the mode; controller.rs uses mdns().

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::server::{device_json, devices, host, host_name, node_id, node_json};
use crate::{port, quiet, state};

/// The Bonjour type of an NMOS (Networked Media Open Specifications) node. Why: the registrar advertises the node peer to peer with it.
const NODE_TYPE: &str = "_nmos-node._tcp.local.";
/// The Bonjour types of an NMOS registry (v1.3 and an older name). Why: server.rs browses each one.
pub(crate) const REGISTRY_TYPES: [&str; 2] = ["_nmos-register._tcp.local.", "_nmos-registration._tcp.local."];
/// The time between two heartbeats. Why: a registry drops a node without a heartbeat.
const HEARTBEAT: Duration = Duration::from_secs(5);

/// Gives the module's own Bonjour daemon, or None when Bonjour does not start.
///
/// Why: the registrar and the controller's finder browse and advertise with it.
pub(crate) fn mdns() -> Option<&'static mdns_sd::ServiceDaemon> {
    static DAEMON: OnceLock<Option<mdns_sd::ServiceDaemon>> = OnceLock::new();
    DAEMON.get_or_init(|| match mdns_sd::ServiceDaemon::new() {
        Ok(daemon) => Some(daemon),
        Err(start_error) => {
            wbs_log::warn("IS-12", &format!("Bonjour off: {start_error}"));
            None
        }
    })
    .as_ref()
}

/// A registry heard on Bonjour: its URL (Uniform Resource Locator) and its priority (lower is better). Why: the registrar picks the best.
#[derive(Clone)]
struct Registry {
    url: String,
    priority: i64,
}

/// Locks the registries heard, by full name. Why: the browse threads write them; the registrar reads them.
fn registries() -> MutexGuard<'static, HashMap<String, Registry>> {
    static REGISTRIES: OnceLock<Mutex<HashMap<String, Registry>>> = OnceLock::new();
    REGISTRIES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The URL of the registry that the node is registered with. Why: mode() and server.rs facts() show it.
pub(crate) static REGISTERED: Mutex<Option<String>> = Mutex::new(None);
/// The full name of the peer-to-peer advertisement. Why: advertise(false) withdraws it; facts() shows it.
pub(crate) static NODE_MDNS: Mutex<Option<String>> = Mutex::new(None);

/// Browses one registry type, and keeps each v1.3 HTTP registry heard. Why: the registrar picks from them.
pub(crate) fn browse_registries(service_type: &'static str) {
    // Local only (Tap #9): no Bonjour browse.
    if !wbs_common::profile::receive() {
        return;
    }
    let Some(daemon) = mdns() else { return };
    let Ok(receiver) = daemon.browse(service_type) else { return };
    while let Ok(service_event) = receiver.recv() {
        match service_event {
            mdns_sd::ServiceEvent::ServiceResolved(service) => {
                let get = |key: &str| service.get_property_val_str(key).map(|value| value.to_string());
                let speaks_version_1_3 = get("api_ver").map(|versions| versions.split(',').any(|version| version.trim() == "v1.3")).unwrap_or(false);
                let http = get("api_proto").map(|protocol| protocol == "http").unwrap_or(true);
                let Some(ip) = service.get_addresses_v4().into_iter().find(|address| !address.is_loopback()).or_else(|| service.get_addresses_v4().into_iter().next()) else { continue };
                if speaks_version_1_3 && http {
                    let priority = get("pri").and_then(|priority_text| priority_text.parse().ok()).unwrap_or(100);
                    registries().insert(service.get_fullname().to_string(), Registry { url: format!("http://{ip}:{}", service.get_port()), priority });
                }
            }
            mdns_sd::ServiceEvent::ServiceRemoved(_, full) => {
                registries().remove(&full);
            }
            _ => {}
        }
    }
}

/// Advertises the node peer to peer on Bonjour, or withdraws the advertisement.
///
/// Why: without a registry, controllers find the node by this advertisement.
fn advertise(on: bool) {
    let mut advertisement = NODE_MDNS.lock().unwrap();
    // Nothing to withdraw: no Bonjour daemon (it joins 224.0.0.251; Tap #9 local only).
    if !on && advertisement.is_none() {
        return;
    }
    let Some(daemon) = mdns() else { return };
    if on && advertisement.is_none() {
        let properties = [("api_proto", "http"), ("api_ver", "v1.3"), ("api_auth", "false"), ("pri", "100")];
        let name = format!("Ward-Beck Tap {} IS-12", host_name());
        if let Ok(service) = mdns_sd::ServiceInfo::new(NODE_TYPE, &name, &crate::sdp::mdns_host(), host().to_string(), port(), &properties[..]) {
            let full = service.get_fullname().to_string();
            if daemon.register(service).is_ok() {
                *advertisement = Some(full);
            }
        }
    } else if !on {
        if let Some(full) = advertisement.take() {
            if let Ok(receiver) = daemon.unregister(&full) {
                let _ = receiver.recv_timeout(Duration::from_millis(500));
            }
        }
    }
}

/// Gives {"mode": "registered" | "peer-to-peer" | null, "registry": url}. Why: GET /api/is12 shows it.
pub(crate) fn mode() -> Value {
    let registered_url = REGISTERED.lock().unwrap().clone();
    let peer = NODE_MDNS.lock().unwrap().is_some();
    json!({"mode": if registered_url.is_some() { Some("registered") } else if peer { Some("peer-to-peer") } else { None }, "registry": registered_url})
}

/// Gives the node and each device as (type, id, data). Why: the registrar registers each one.
fn resources() -> Vec<(&'static str, String, Value)> {
    let mut resource_list = vec![("node", node_id(), node_json())];
    for device in devices().values() {
        resource_list.push(("device", device.uuid.clone(), device_json(device)));
    }
    resource_list
}

/// The registrar thread: registers the node and its devices with the best registry heard, and sends heartbeats.
/// Without a registry (for 5 seconds), it advertises peer to peer.
///
/// Why: server.rs start() starts it. While ADVERTISE is off or the Tap is quiet, it leaves the registry and withdraws.
pub(crate) fn registrar() {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(3)).build();
    // The resources that the registry has: id → version. Why: a device that grew is registered again.
    let mut sent: HashMap<String, String> = HashMap::new();
    let mut current: Option<String> = None;
    let mut failed: HashSet<String> = HashSet::new();
    let mut last_heartbeat = Instant::now() - HEARTBEAT;
    let mut no_registry_since: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let quitting = wbs_common::is_shutting_down();
        let on = state().advertise && !quiet();
        if !on || quitting {
            if let Some(url) = current.take() {
                let _ = agent.delete(&format!("{url}/x-nmos/registration/v1.3/resource/nodes/{}", node_id())).call();
                crate::event(format!("node left {url}"));
            }
            sent.clear();
            *REGISTERED.lock().unwrap() = None;
            advertise(false);
            if quitting {
                return;
            }
            continue;
        }
        if current.is_none() {
            let mut registries_heard: Vec<Registry> = registries().values().cloned().collect();
            if !registries_heard.is_empty() && registries_heard.iter().all(|registry| failed.contains(&registry.url)) {
                failed.clear();
            }
            registries_heard.retain(|registry| !failed.contains(&registry.url));
            registries_heard.sort_by_key(|registry| registry.priority);
            if let Some(registry) = registries_heard.first() {
                current = Some(registry.url.clone());
                last_heartbeat = Instant::now() - HEARTBEAT;
            }
        }
        let Some(url) = current.clone() else {
            *REGISTERED.lock().unwrap() = None;
            if no_registry_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(5) {
                advertise(true);
            }
            continue;
        };
        no_registry_since = None;
        advertise(false);
        let base = format!("{url}/x-nmos/registration/v1.3");
        let mut ok = true;
        for (resource_type, id, data) in resources() {
            let version = data["version"].as_str().unwrap_or_default().to_string();
            if sent.get(&id) == Some(&version) {
                continue;
            }
            match agent.post(&format!("{base}/resource")).set("Content-Type", "application/json").send_string(&json!({"type": resource_type, "data": data}).to_string()) {
                Ok(_) => {
                    sent.insert(id, version);
                }
                Err(post_error) => {
                    wbs_log::warn("IS-12", &format!("register {resource_type} at {url}: {post_error}"));
                    ok = false;
                    break;
                }
            }
        }
        if ok && last_heartbeat.elapsed() >= HEARTBEAT {
            last_heartbeat = Instant::now();
            match agent.post(&format!("{base}/health/nodes/{}", node_id())).send_bytes(&[]) {
                Ok(_) => {}
                Err(ureq::Error::Status(404, _)) => sent.clear(),
                Err(heartbeat_error) => {
                    wbs_log::warn("IS-12", &format!("heartbeat to {url}: {heartbeat_error}"));
                    ok = false;
                }
            }
        }
        if ok {
            failed.clear();
            if REGISTERED.lock().unwrap().as_deref() != Some(url.as_str()) {
                crate::event(format!("node registered with {url}"));
            }
            *REGISTERED.lock().unwrap() = Some(url);
        } else {
            failed.insert(url);
            current = None;
            sent.clear();
            *REGISTERED.lock().unwrap() = None;
        }
    }
}
