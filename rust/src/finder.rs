// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The finder of the receivers: each IS-12 control on the network.
//!
//! It looks at the NMOS (Networked Media Open Specifications) nodes on Bonjour (_nmos-node._tcp), the Query API (Application Programming Interface) servers (_nmos-query._tcp), the Tap's own node, and
//! each URL (Uniform Resource Locator) added by hand (ws:// an IS-12 endpoint; http:// a node or a Query API). Each device control of type
//! urn:x-nmos:control:ncp… is an IS-12 endpoint. It looks each 10 seconds, only while the page asks (lazy).
//!
//! Why it is a separate file: finding the endpoints is a job apart from the controller of an open device
//! (controller.rs). controller.rs re-exports start() and refresh_soon(), and reads the endpoints for its status.

use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// The time between two looks. Why: the endpoints change slowly.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// One IS-12 control heard. Why: the page lists each one, and opens one by its href.
#[derive(Clone, Debug)]
pub(crate) struct Endpoint {
    pub(crate) href: String,
    pub(crate) label: String,
    pub(crate) device_id: String,
    pub(crate) node: String,
    /// "node", "query" or "manual": where the finder heard it.
    pub(crate) via: String,
    /// True when the device is on this Tap's own node.
    pub(crate) mine: bool,
    /// The time when the finder last heard it.
    pub(crate) seen: f64,
}

/// Locks the endpoints heard, by href. Why: the finder writes them; the status and the devices list read them.
pub(crate) fn endpoints() -> MutexGuard<'static, BTreeMap<String, Endpoint>> {
    static ENDPOINTS: OnceLock<Mutex<BTreeMap<String, Endpoint>>> = OnceLock::new();
    ENDPOINTS.get_or_init(|| Mutex::new(BTreeMap::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Locks the NMOS APIs heard on Bonjour: full name → ("node" | "query", base URL, name).
///
/// Why: the finder reads each one; the status shows them.
pub(crate) fn apis() -> MutexGuard<'static, BTreeMap<String, (&'static str, String, String)>> {
    static APIS: OnceLock<Mutex<BTreeMap<String, (&'static str, String, String)>>> = OnceLock::new();
    APIS.get_or_init(|| Mutex::new(BTreeMap::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The time of the page's last GET. Why: the finder looks only while the page asks (lazy).
pub(crate) static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
/// True when the finder must look at once (a new API, an add or a remove). Why: the page shows a change fast.
static SOON: AtomicBool = AtomicBool::new(true);

/// Makes the finder look at once. Why: lib.rs calls it after an add or a remove; browse() after a new API.
pub fn refresh_soon() {
    SOON.store(true, Ordering::Relaxed);
}

/// Tells if the page asked in the last 30 seconds. Why: the finder sleeps while the page does not show.
fn asked_lately() -> bool {
    ASKED.lock().unwrap().map(|asked_at| asked_at.elapsed() < Duration::from_secs(30)).unwrap_or(false)
}

/// Browses one Bonjour type, and keeps each API heard. Why: start() starts one for nodes and one for Query APIs.
fn browse(service_type: &'static str, kind: &'static str) {
    // Local only (Tap #9): no Bonjour browse.
    if !wbs_common::profile::receive() {
        return;
    }
    let Some(daemon) = crate::server::mdns() else { return };
    let Ok(receiver) = daemon.browse(service_type) else { return };
    while let Ok(service_event) = receiver.recv() {
        match service_event {
            mdns_sd::ServiceEvent::ServiceResolved(info) => {
                let addresses = info.get_addresses_v4();
                let Some(ip) = addresses.iter().find(|address| !address.is_loopback()).or(addresses.iter().next()) else { continue };
                let full = info.get_fullname().to_string();
                let name = full.split("._").next().unwrap_or(&full).replace("\\032", " ");
                apis().insert(full, (kind, format!("http://{ip}:{}", info.get_port()), name));
                refresh_soon();
            }
            mdns_sd::ServiceEvent::ServiceRemoved(_, full) => {
                apis().remove(&full);
            }
            _ => {}
        }
    }
}

/// Makes the HTTP (HyperText Transfer Protocol) agent (2 seconds time limit). Why: a dead API must not stop the finder.
fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(2)).build()
}

/// Gets one URL as JSON (JavaScript Object Notation), or None. Why: the finder reads the NMOS APIs with it.
fn get_json(agent: &ureq::Agent, url: &str) -> Option<Value> {
    serde_json::from_str(&agent.get(url).call().ok()?.into_string().ok()?).ok()
}

/// Gives the newest v1.x that a versioned API lists ("v1.3/" …). Why: the finder reads the newest version.
fn newest(agent: &ureq::Agent, url: &str) -> Option<String> {
    let listing = get_json(agent, url)?;
    let mut versions: Vec<String> = listing.as_array()?.iter().filter_map(|entry| entry.as_str()).map(|version| version.trim_end_matches('/').to_string()).filter(|version| version.starts_with("v1.")).collect();
    versions.sort_by_key(|version| version[3..].parse::<u32>().unwrap_or(0));
    versions.pop()
}

/// Adds the IS-12 endpoints of a device list to `out`. Why: each device's ncp controls are its IS-12 endpoints.
fn from_devices(devices: &Value, node: &str, via: &str, out: &mut Vec<Endpoint>) {
    let me = crate::server::uuid(&format!("wbs-is12-node:{}", crate::sdp::host_name()));
    for device in devices.as_array().into_iter().flatten() {
        for control in device["controls"].as_array().into_iter().flatten() {
            let (Some(control_type), Some(control_href)) = (control["type"].as_str(), control["href"].as_str()) else { continue };
            if control_type.starts_with("urn:x-nmos:control:ncp") {
                out.push(Endpoint {
                    href: control_href.to_string(),
                    label: device["label"].as_str().unwrap_or("").to_string(),
                    device_id: device["id"].as_str().unwrap_or("").to_string(),
                    node: node.to_string(),
                    via: via.to_string(),
                    mine: device["node_id"].as_str() == Some(me.as_str()),
                    seen: wbs_common::now_seconds(),
                });
            }
        }
    }
}

/// Looks one time at each API and each URL added by hand, and keeps the endpoints found.
///
/// Why: the finder calls it each 10 seconds while the page asks.
fn look() {
    let agent = agent();
    let mut found: Vec<Endpoint> = Vec::new();
    let mut bases: Vec<(&'static str, String, String)> = apis().values().cloned().collect();
    bases.push(("node", format!("http://127.0.0.1:{}", crate::port()), "this Tap".into()));
    let manual = crate::state().manual.clone();
    for url in &manual {
        if url.starts_with("ws://") || url.starts_with("wss://") {
            found.push(Endpoint { href: url.clone(), label: url.clone(), device_id: String::new(), node: "added by hand".into(), via: "manual".into(), mine: false, seen: wbs_common::now_seconds() });
        } else {
            let base_url = url.trim_end_matches('/').to_string();
            bases.push(("node", base_url.clone(), base_url.clone()));
            bases.push(("query", base_url.clone(), base_url));
        }
    }
    let mut done = HashSet::new();
    for (kind, base, name) in bases {
        if !done.insert((kind, base.clone())) {
            continue;
        }
        let Some(version) = newest(&agent, &format!("{base}/x-nmos/{kind}/")) else { continue };
        let Some(devices) = get_json(&agent, &format!("{base}/x-nmos/{kind}/{version}/devices")) else { continue };
        let node = if kind == "node" {
            get_json(&agent, &format!("{base}/x-nmos/node/{version}/self")).and_then(|node_self| node_self["label"].as_str().map(String::from)).unwrap_or(name)
        } else {
            format!("registry {name}")
        };
        from_devices(&devices, &node, kind, &mut found);
    }
    let mut endpoints_heard = endpoints();
    let now = wbs_common::now_seconds();
    let fresh: HashSet<String> = found.iter().map(|endpoint| endpoint.href.clone()).collect();
    for endpoint in found {
        let new = !endpoints_heard.contains_key(&endpoint.href);
        if new {
            crate::event(format!("IS-12 found: {} ({})", endpoint.label, endpoint.href));
        }
        endpoints_heard.insert(endpoint.href.clone(), endpoint);
    }
    // Drop the endpoints not heard for 1 minute.
    endpoints_heard.retain(|href, endpoint| fresh.contains(href) || now - endpoint.seen < 60.0);
}

/// The finder thread: it looks each 10 seconds (or at once after refresh_soon()), only while the page asks.
///
/// Why: start() starts it.
fn finder() {
    let mut last = Instant::now() - LOOK_EVERY;
    while !wbs_common::is_shutting_down() {
        std::thread::sleep(Duration::from_millis(250));
        if !asked_lately() {
            continue;
        }
        if SOON.swap(false, Ordering::Relaxed) || last.elapsed() >= LOOK_EVERY {
            last = Instant::now();
            look();
        }
    }
}

/// Starts the two Bonjour browsers and the finder. Why: lib.rs start() calls it (as controller::start).
pub fn start() {
    std::thread::Builder::new().name("is12-find-nodes".into()).spawn(|| browse("_nmos-node._tcp.local.", "node")).ok();
    std::thread::Builder::new().name("is12-find-query".into()).spawn(|| browse("_nmos-query._tcp.local.", "query")).ok();
    std::thread::Builder::new().name("is12-finder".into()).spawn(finder).ok();
}
