// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The Tap as the host of the IS-12 devices: what a device model asks of the Tap (model::Host).
//!
//! Why it is a separate file: the device model (wbs_nmos_model::model) does not know the Tap. This file gives it the
//! Tap's routes, its parameter registry and the BCP-008 (Best Current Practice 008) monitors. session.rs uses TapHost and FrameHost.

use serde_json::{json, Value};
use std::collections::HashMap;
use wbs_plugin::Reply;

use crate::model::Host;
use crate::state;

/// Gives a route's reply as JSON (JavaScript Object Notation) (an error for a status of 400 or more). Why: the device model reads JSON values.
pub(crate) fn reply_json(route_result: Result<Reply, String>) -> Result<Value, String> {
    match route_result? {
        Reply::Json(status, body) => {
            let value: Value = serde_json::from_slice(&body).map_err(|parse_error| parse_error.to_string())?;
            if status >= 400 {
                Err(value["error"].as_str().map(String::from).unwrap_or_else(|| format!("HTTP {status}")))
            } else {
                Ok(value)
            }
        }
        Reply::Empty(status) => Ok(json!({"status": status})),
        Reply::Html(_) => Ok(json!("text/html")),
        Reply::Raw(status, _, body) => {
            let text = String::from_utf8_lossy(&body);
            Ok(json!({"status": status, "body": text.chars().take(4096).collect::<String>()}))
        }
    }
}

/// The Tap as the host of the device models: its routes, its parameters, CONTROL and the BCP-008 monitors.
///
/// Why: each Get, Set and Post of an IS-12 object goes through it. SNMP (Simple Network Management Protocol) and Ember+ use it through server.rs.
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
    fn parameter_value(&self, path: &str) -> Value {
        wbs_plugin::params::value(path)
    }
    /// Sets a parameter through its module. Why: Set on a parameter object.
    fn parameter_set(&self, path: &str, value: &Value) -> Result<Value, String> {
        wbs_plugin::params::set(path, value)
    }
    /// Reads one BCP-008 monitor from the bcp008 module. Why: a monitor object's properties.
    fn monitor(&self, key: &str) -> Value {
        // Percent-encode the key (query_value decodes it).
        let encoded_key: String = key.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect();
        let query = format!("key={encoded_key}");
        match wbs_plugin::route_get("/api/bcp008/monitor", &query).map(reply_json) {
            Some(Ok(value)) => value,
            _ => Value::Null,
        }
    }
    /// Sets a monitor's writable property through the bcp008 module. Why: Set on a monitor object.
    fn monitor_set(&self, key: &str, property: &str, value: &Value) -> Result<Value, String> {
        self.post("/api/bcp008", &json!({"set": {"key": key, "id": property, "value": value}})).unwrap_or_else(|| Err("no BCP-008 module".into()))
    }
    /// Calls a monitor's method through the bcp008 module. Why: a method on a monitor object.
    fn monitor_call(&self, key: &str, method: &str) -> Result<Value, String> {
        self.post("/api/bcp008", &json!({"call": {"key": key, "method": method}})).unwrap_or_else(|| Err("no BCP-008 module".into()))
            .map(|value| value.get("value").cloned().unwrap_or(Value::Null))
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
    fn parameter_value(&self, path: &str) -> Value {
        TapHost.parameter_value(path)
    }
    /// Sets a parameter (TapHost). Why: Set on a parameter object.
    fn parameter_set(&self, path: &str, value: &Value) -> Result<Value, String> {
        TapHost.parameter_set(path, value)
    }
    /// Reads a monitor: from the frame's copy, else all monitors at the first ask. Why: one read for each frame.
    fn monitor(&self, key: &str) -> Value {
        if let Some(value) = self.monitors.borrow().get(key) {
            return value.clone();
        }
        // The first ask of a frame reads all monitors at once (one walk reads them all).
        if self.monitors.borrow().is_empty() {
            if let Some(Ok(all)) = wbs_plugin::route_get("/api/bcp008/monitors", "").map(reply_json) {
                let mut monitors = self.monitors.borrow_mut();
                for monitor in all.as_array().into_iter().flatten() {
                    if let Some(monitor_key) = monitor["key"].as_str() {
                        monitors.insert(monitor_key.to_string(), json!({"props": monitor["props"], "touchpoints": monitor["touchpoints"]}));
                    }
                }
                if let Some(value) = monitors.get(key) {
                    return value.clone();
                }
            }
        }
        let value = TapHost.monitor(key);
        self.monitors.borrow_mut().insert(key.to_string(), value.clone());
        value
    }
    /// Sets a monitor's property, and forgets the frame's copy of it. Why: the next read must show the new value.
    fn monitor_set(&self, key: &str, property: &str, value: &Value) -> Result<Value, String> {
        self.monitors.borrow_mut().remove(key);
        TapHost.monitor_set(key, property, value)
    }
    /// Calls a monitor's method, and forgets the frame's copy of it. Why: a method can reset the counters.
    fn monitor_call(&self, key: &str, method: &str) -> Result<Value, String> {
        self.monitors.borrow_mut().remove(key);
        TapHost.monitor_call(key, method)
    }
}
