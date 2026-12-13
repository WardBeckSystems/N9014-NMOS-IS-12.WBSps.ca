// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The Tap as the host of the IS-12 devices: what a device model asks of the Tap (model::Host).
//!
//! Why it is a separate file: the device model (model.rs) does not know the Tap. This file gives it the Tap's routes,
//! its parameter registry and the BCP-008 monitors. server.rs re-exports TapHost; session.rs uses FrameHost.

use serde_json::{json, Value};
use std::collections::HashMap;
use wbs_plugin::Reply;

use crate::model::Host;
use crate::state;

/// Gives a route's reply as JSON (an error for a status of 400 or more). Why: the device model reads JSON values.
pub(crate) fn reply_json(r: Result<Reply, String>) -> Result<Value, String> {
    match r? {
        Reply::Json(s, b) => {
            let v: Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
            if s >= 400 {
                Err(v["error"].as_str().map(String::from).unwrap_or_else(|| format!("HTTP {s}")))
            } else {
                Ok(v)
            }
        }
        Reply::Empty(s) => Ok(json!({"status": s})),
        Reply::Html(_) => Ok(json!("text/html")),
        Reply::Raw(s, _, b) => {
            let t = String::from_utf8_lossy(&b);
            Ok(json!({"status": s, "body": t.chars().take(4096).collect::<String>()}))
        }
    }
}

/// The Tap as the host of the device models: its routes, its parameters, CONTROL and the BCP-008 monitors.
///
/// Why: each Get, Set and Post of an IS-12 object goes through it. SNMP and Ember+ use it through server.rs.
pub struct TapHost;

impl Host for TapHost {
    /// GETs a Tap route. Why: an endpoint's GET property reads it.
    fn get(&self, path: &str) -> Option<Result<Value, String>> {
        wbs_plugin::route_get(path, "").map(reply_json)
    }
    /// POSTs to a Tap route. Why: an endpoint's Post method writes it.
    fn post(&self, path: &str, body: &Value) -> Option<Result<Value, String>> {
        wbs_plugin::route_post(path, &body.to_string()).map(reply_json)
    }
    /// Tells if CONTROL is on. Why: a write from the network needs it.
    fn control(&self) -> bool {
        state().control
    }
    /// Reads a parameter from the registry. Why: a parameter object's value.
    fn param_value(&self, path: &str) -> Value {
        wbs_plugin::params::value(path)
    }
    /// Sets a parameter through its module. Why: Set on a parameter object.
    fn param_set(&self, path: &str, value: &Value) -> Result<Value, String> {
        wbs_plugin::params::set(path, value)
    }
    /// Reads one BCP-008 monitor from the bcp008 module. Why: a monitor object's properties.
    fn monitor(&self, key: &str) -> Value {
        // Percent-encode the key (qs_first decodes it).
        let enc: String = key.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.:".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let q = format!("key={enc}");
        match wbs_plugin::route_get("/api/bcp008/monitor", &q).map(reply_json) {
            Some(Ok(v)) => v,
            _ => Value::Null,
        }
    }
    /// Sets a monitor's writable property through the bcp008 module. Why: Set on a monitor object.
    fn monitor_set(&self, key: &str, prop: &str, value: &Value) -> Result<Value, String> {
        self.post("/api/bcp008", &json!({"set": {"key": key, "id": prop, "value": value}})).unwrap_or_else(|| Err("no BCP-008 module".into()))
    }
    /// Calls a monitor's method through the bcp008 module. Why: a method on a monitor object.
    fn monitor_call(&self, key: &str, method: &str) -> Result<Value, String> {
        self.post("/api/bcp008", &json!({"call": {"key": key, "method": method}})).unwrap_or_else(|| Err("no BCP-008 module".into()))
            .map(|v| v.get("value").cloned().unwrap_or(Value::Null))
    }
}

/// The Tap for one frame of commands. It reads each BCP-008 monitor one time, however many of its properties a
/// command asks for.
///
/// Why: a controller's walk reads all monitors in one frame. One read of 400 monitors answers in time.
/// session.rs makes one for each frame.
#[derive(Default)]
pub(crate) struct FrameHost {
    monitors: std::cell::RefCell<HashMap<String, Value>>,
}

impl Host for FrameHost {
    /// GETs through TapHost. Why: only the monitors are kept for the frame.
    fn get(&self, path: &str) -> Option<Result<Value, String>> {
        TapHost.get(path)
    }
    /// POSTs through TapHost. Why: a write is never kept.
    fn post(&self, path: &str, body: &Value) -> Option<Result<Value, String>> {
        TapHost.post(path, body)
    }
    /// Tells if CONTROL is on (TapHost). Why: a write from the network needs it.
    fn control(&self) -> bool {
        TapHost.control()
    }
    /// Reads a parameter (TapHost). Why: a parameter object's value.
    fn param_value(&self, path: &str) -> Value {
        TapHost.param_value(path)
    }
    /// Sets a parameter (TapHost). Why: Set on a parameter object.
    fn param_set(&self, path: &str, value: &Value) -> Result<Value, String> {
        TapHost.param_set(path, value)
    }
    /// Reads a monitor: from the frame's copy, else all monitors at the first ask. Why: one read for each frame.
    fn monitor(&self, key: &str) -> Value {
        if let Some(v) = self.monitors.borrow().get(key) {
            return v.clone();
        }
        // The first ask of a frame reads all monitors at once (one walk reads them all).
        if self.monitors.borrow().is_empty() {
            if let Some(Ok(all)) = wbs_plugin::route_get("/api/bcp008/monitors", "").map(reply_json) {
                let mut m = self.monitors.borrow_mut();
                for x in all.as_array().into_iter().flatten() {
                    if let Some(k) = x["key"].as_str() {
                        m.insert(k.to_string(), json!({"props": x["props"], "touchpoints": x["touchpoints"]}));
                    }
                }
                if let Some(v) = m.get(key) {
                    return v.clone();
                }
            }
        }
        let v = TapHost.monitor(key);
        self.monitors.borrow_mut().insert(key.to_string(), v.clone());
        v
    }
    /// Sets a monitor's property, and forgets the frame's copy of it. Why: the next read must show the new value.
    fn monitor_set(&self, key: &str, prop: &str, value: &Value) -> Result<Value, String> {
        self.monitors.borrow_mut().remove(key);
        TapHost.monitor_set(key, prop, value)
    }
    /// Calls a monitor's method, and forgets the frame's copy of it. Why: a method can reset the counters.
    fn monitor_call(&self, key: &str, method: &str) -> Result<Value, String> {
        self.monitors.borrow_mut().remove(key);
        TapHost.monitor_call(key, method)
    }
}
