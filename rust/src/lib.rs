// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! NMOS (Networked Media Open Specifications) IS-12 (Interface Specification 12): the Tap's device control.
//!
//! Why: the user asked for it (user, 2026-12-09: "a new tab in the discovery called NMOS IS-12 … all the
//! configuration advertisements for all the API (Application Programming Interface) blocks that are the module … a full IS-12 transmission system and
//! full IS-12 receivers to view the things out there").
//!
//! Transmitters: an IS-04 v1.3 node of its own on :9014 (WBS_IS12_PORT, on each interface). It has one IS-04 device
//! for each Tap module (each plugged-in plugin). Each device has its IS-12 control (urn:x-nmos:control:ncp/v1.0,
//! ws://<host>:9014/x-nmos/ncp/v1.0/<module>) and its MS-05-02 device model: root block, device manager, class
//! manager, one WbsApiEndpoint worker for each /api path of the module, and one Wbs*Parameter object for each
//! parameter that the module declares in the Tap's parameter registry (in wbs_plugin). The node registers with a registry
//! when it hears one (_nmos-register._tcp). Else it advertises peer to peer (_nmos-node._tcp). It serves commands,
//! subscriptions and property-changed notifications (it reads a subscribed endpoint's value one time each second, only
//! while subscribed). A Post on an endpoint (a write to the Tap) works only while CONTROL is on (on by default; a saved choice wins).
//!
//! Receivers: each IS-12 control heard (NMOS nodes on Bonjour, Query APIs, URLs added by hand), and an IS-12
//! controller that opens one: it walks the tree, reads each property, subscribes, sets and invokes.
//!
//! - GET  /api/is12[?open=<ws url>]: {transmit, receive}. open = the controller wants that device (it stays open
//!   while asked for, and closes 20 seconds after the last ask).
//! - POST /api/is12: {"advertise": boolean} | {"control": boolean} | {"add": url} | {"remove": url}
//!   | {"set": {href, oid, id: {level, index}, value}} | {"invoke": {href, oid, methodId, arguments}}.
//!
//! The settings are in is12.json beside the log. WBS_DRY_RUN=1: the node serves, but advertises nothing
//! (WBS_IS12_LIVE=1 advertises in all cases). The install profile (wbs_common::profile): listen and local neither
//! serve :9014 nor advertise; a live switch to them leaves the registry and stops the advertisement at once.
//!
//! Files:
//! - lib.rs (this file): the settings, the events, the API replies, the devices list and the start.
//! - the MS-05-02 device model of one module (objects, Get, Set, invoke), its class and datatype descriptors and the
//!   stable ids: the library wbs-nmos-model (the Tap's utils/nmos-model), re-exported here as `model`.
//! - server.rs: the node, its devices and its HTTP (HyperText Transfer Protocol) listener.
//! - host.rs: the Tap as the host of the device models.
//! - session.rs: the IS-12 sessions, subscriptions and notifications.
//! - registrar.rs: the registration with a registry, or the advertisement peer to peer.
//! - finder.rs: the finder of the IS-12 controls on the network.
//! - controller.rs: the controller of an opened device.
//! - plugin.rs: the plugin that connects the crate to the Tap host.

/// The receivers' controller. Why: lib.rs and the face's API use it.
pub mod controller;
mod finder;
mod host;
/// The device model, a library. Why: SNMP (Simple Network Management Protocol) and Ember+ read the same objects from it (wbs_nmos_model), not from this
/// plugin (Ward-Beck-Audio-Tap #19).
pub use wbs_nmos_model::model;
/// The Tap plugin. Why: the host plugs it in.
pub mod plugin;
mod registrar;
/// The transmitters. Why: the plugin starts them.
mod server;
mod session;
pub use plugin::plug;

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, MutexGuard, OnceLock};
use wbs_common::now_seconds;

/// The SDP (Session Description Protocol) and host-name helpers. Why: the ids and labels start with the host name.
use wbs_sdp as sdp;

/// The number of events that the face's log keeps. Why: the face shows only the last events.
const EVENTS: usize = 100;

/// The node's port: WBS_IS12_PORT, else 9014. Why: the listener, the resources and the finder use it; it is in the
/// library because each device's href names it.
pub use wbs_nmos_model::port;

/// Tells if the node must advertise nothing: the install profile announces nothing, or a dry run (WBS_IS12_LIVE=1
/// advertises in all cases).
///
/// Why: a quiet install must not show on the network.
pub fn quiet() -> bool {
    !wbs_common::profile::announce_with(Some("WBS_IS12_LIVE"))
}

/// Tells if the node must not serve :9014 at all: the install profile announces nothing (a dry run still serves).
///
/// Why: listen and local installs open no port.
pub fn unserved() -> bool {
    !wbs_common::profile::gates().announce && std::env::var("WBS_IS12_LIVE").map(|value| value.trim() != "1").unwrap_or(true)
}

/// The module's settings (ADVERTISE, CONTROL, the URLs added by hand, the user labels) and its events.
///
/// Why: the API, the server and the controller share them through one mutex.
pub(crate) struct State {
    pub advertise: bool,
    pub control: bool,
    pub manual: Vec<String>,
    /// The user labels that controllers set: module → oid → label.
    pub labels: BTreeMap<String, BTreeMap<u32, String>>,
    pub events: VecDeque<(f64, String)>,
}

/// Gives the settings file (beside the log, or WBS_IS12_FILE). Why: the settings stay after a restart.
fn save_path() -> std::path::PathBuf {
    std::env::var("WBS_IS12_FILE").map(Into::into).unwrap_or_else(|_| wbs_log::log_path().with_file_name("is12.json"))
}

/// Locks the one state, loaded from the file at the first call. Why: each file of the crate reads the settings.
pub(crate) fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        let saved: Value = std::fs::read_to_string(save_path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null);
        let labels = saved["labels"]
            .as_object()
            .map(|saved_labels| {
                saved_labels.iter()
                    .map(|(module_name, oid_labels)| {
                        let inner = oid_labels.as_object().map(|oid_labels| oid_labels.iter().filter_map(|(oid, label)| Some((oid.parse().ok()?, label.as_str()?.to_string()))).collect()).unwrap_or_default();
                        (module_name.clone(), inner)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Mutex::new(State {
            advertise: saved["advertise"].as_bool().unwrap_or(true),
            control: saved["control"].as_bool().unwrap_or(true),
            manual: saved["manual"].as_array().map(|urls| urls.iter().filter_map(|url| url.as_str().map(String::from)).collect()).unwrap_or_default(),
            labels,
            events: VecDeque::new(),
        })
    })
    .lock()
    .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Writes the settings into the file. Why: each change of a setting or a user label is kept.
pub(crate) fn save(settings: &State) {
    let saved = json!({"advertise": settings.advertise, "control": settings.control, "manual": settings.manual, "labels": settings.labels});
    if let Err(write_error) = std::fs::write(save_path(), serde_json::to_string_pretty(&saved).unwrap_or_default()) {
        wbs_log::warn("IS-12", &format!("save {}: {write_error}", save_path().display()));
    }
}

/// Logs an event, and keeps the last 100 for the face. Why: the face shows what the node and controller did.
pub(crate) fn event(message: String) {
    wbs_log::information("IS-12", &message);
    let mut settings = state();
    settings.events.push_back((now_seconds(), message));
    while settings.events.len() > EVENTS {
        settings.events.pop_front();
    }
}

/// Gives IS-12's devices (GET /api/plugins): its NMOS node (:9014, an IS-04 device with an IS-12 control for each Tap
/// module) and its controller (the IS-12 controls heard, and those open now).
///
/// Why: the devices list shows what this plugin runs. The call is fast: counters and flags (no lookup, no browse).
pub fn devices() -> Vec<wbs_plugin::Device> {
    let (advertise, control) = { let settings = state(); (settings.advertise, settings.control) };
    devices_of(server::facts(), controller::facts(), advertise, control)
}

/// Gives the two devices from their counters and flags. Why: devices() and the test use it.
fn devices_of((served, on_air, modules, sessions): (Option<u16>, bool, usize, usize), (heard, others, opened): (usize, usize, usize), advertise: bool, control: bool) -> Vec<wbs_plugin::Device> {
    vec![
        wbs_plugin::Device {
            id: "node".into(),
            label: "IS-12 NODE".into(),
            kind: "nmos-node".into(),
            on: served.is_some(),
            writes: Vec::new(),
            reads: Vec::new(),
            endpoints: vec!["/api/is12#advertise".into(), "/api/is12#control".into()],
            extra: json!({"port": served.unwrap_or_else(port), "apis": ["IS-04 v1.3", "IS-12 ncp v1.0"], "devices": modules, "sessions": sessions,
                          "on_nmos": on_air, "advertise": advertise, "control": control}),
        },
        wbs_plugin::Device {
            id: "controller".into(),
            label: "IS-12 CONTROLLER".into(),
            kind: "nmos-controller".into(),
            on: opened > 0,
            writes: Vec::new(),
            reads: Vec::new(),
            endpoints: vec!["/api/is12#open".into(), "/api/is12#set".into(), "/api/is12#invoke".into()],
            extra: json!({"heard": heard, "heard_elsewhere": others, "open": opened}),
        },
    ]
}

/// GET /api/is12: the transmitters, the receivers, the events and the switches. `open` keeps a device open.
///
/// Why: the IS-12 face polls it.
pub fn status(query: &str) -> Value {
    let open = wbs_plugin::reply::query_value(query, "open");
    if let Some(href) = &open {
        controller::want(href);
    }
    let (advertise, control, events) = {
        let settings = state();
        (settings.advertise, settings.control, settings.events.iter().map(|(time, message)| json!({"t": time, "msg": message})).collect::<Vec<_>>())
    };
    json!({
        "transmit": server::status(advertise, control),
        "receive": controller::status(open.as_deref()),
        "events": events,
        "dry_run": wbs_common::dry_run(),
        // True when advertising is allowed now (the install profile, WBS_DRY_RUN, WBS_IS12_LIVE).
        "announce": !quiet(),
    })
}

/// POST /api/is12: ADVERTISE, CONTROL, add or remove a URL (Uniform Resource Locator), or Set / invoke on an open device.
///
/// Why: the IS-12 face's keys and the controller's edits use it.
pub fn control(body: &Map<String, Value>) -> Result<Value, String> {
    let flag = |key: &str| body.get(key).and_then(|value| value.as_bool());
    if let Some(on) = flag("advertise") {
        let mut settings = state();
        settings.advertise = on;
        save(&settings);
        drop(settings);
        event(format!("IS-12 devices {}", if on { "advertised" } else { "withdrawn" }));
    } else if let Some(on) = flag("control") {
        let mut settings = state();
        settings.control = on;
        save(&settings);
        drop(settings);
        event(format!("control from the network {}", if on { "ON: controllers can Post to the Tap's API" } else { "off (read only)" }));
    } else if let Some(url) = body.get("add").and_then(|value| value.as_str()) {
        let url = url.trim().to_string();
        if !(url.starts_with("ws://") || url.starts_with("wss://") || url.starts_with("http://")) {
            return Err("a ws:// IS-12 URL, or an http:// NMOS node / query API".into());
        }
        let mut settings = state();
        if !settings.manual.contains(&url) {
            settings.manual.push(url.clone());
            save(&settings);
        }
        drop(settings);
        controller::refresh_soon();
        event(format!("added {url}"));
    } else if let Some(url) = body.get("remove").and_then(|value| value.as_str()) {
        let mut settings = state();
        settings.manual.retain(|kept| kept != url);
        save(&settings);
        drop(settings);
        controller::refresh_soon();
    } else if let Some(set_request) = body.get("set").and_then(|value| value.as_object()) {
        let href = set_request.get("href").and_then(|value| value.as_str()).ok_or("set needs href")?;
        let oid = set_request.get("oid").and_then(|value| value.as_u64()).ok_or("set needs oid")?;
        let id = set_request.get("id").cloned().ok_or("set needs id")?;
        let value = set_request.get("value").cloned().unwrap_or(Value::Null);
        let result = controller::command(href, oid as u32, json!({"level": 1, "index": 2}), json!({"id": id, "value": value}))?;
        return Ok(json!({"result": result}));
    } else if let Some(invoke_request) = body.get("invoke").and_then(|value| value.as_object()) {
        let href = invoke_request.get("href").and_then(|value| value.as_str()).ok_or("invoke needs href")?;
        let oid = invoke_request.get("oid").and_then(|value| value.as_u64()).ok_or("invoke needs oid")?;
        let method_id = invoke_request.get("methodId").cloned().ok_or("invoke needs methodId")?;
        let arguments = invoke_request.get("arguments").cloned().unwrap_or(json!({}));
        let result = controller::command(href, oid as u32, method_id, arguments)?;
        return Ok(json!({"result": result}));
    } else {
        return Err("expected advertise, control, add, remove, set or invoke".into());
    }
    Ok(status(""))
}

/// Starts the server and the controller's finder. Why: plugin.rs calls it when the Tap starts the plugin.
pub fn start() {
    server::start();
    controller::start();
}

#[cfg(test)]
mod tests {
    #[test]
    fn devices_node_and_controller() {
        let devices = super::devices_of((Some(9014), false, 30, 1), (5, 2, 0), true, false);
        assert_eq!(devices.iter().map(|device| device.id.as_str()).collect::<Vec<_>>(), ["node", "controller"]);
        assert!(devices[0].on && !devices[1].on);
        assert_eq!((devices[0].extra["port"].as_u64(), devices[0].extra["devices"].as_u64()), (Some(9014), Some(30)));
        assert_eq!(devices[1].extra["heard"], 5);
    }
}
