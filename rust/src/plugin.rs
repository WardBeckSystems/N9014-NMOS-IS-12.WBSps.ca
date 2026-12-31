// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The plugin of NMOS (Networked Media Open Specifications) IS-12: /api/is12. It starts the node (transmitters) and the controller (receivers).
//!
//! Why it is a separate file: the Tap host knows a module only through its Plugin. lib.rs re-exports plug(), and the
//! host calls it.

use wbs_plugin::reply::loads_object;
use wbs_plugin::{json_reply, Plugin, RouteResult};

/// The IS-12 plugin. Why: the Tap host calls its route, its devices and its start.
struct Is12;

impl Plugin for Is12 {
    wbs_plugin::endpoints!();
    /// Gives the plugin's name. Why: the host lists the plugin by it.
    fn name(&self) -> &'static str {
        "is12"
    }
    /// Gives the node and the controller. Why: GET /api/plugins lists them.
    fn devices(&self) -> Vec<wbs_plugin::Device> {
        crate::devices()
    }
    /// Starts the node and the controller. Why: the host starts each plugin one time.
    fn start(&self) {
        crate::start();
    }
    /// Answers GET /api/is12. Why: the IS-12 face polls it.
    fn get(&self, path: &str, query: &str) -> Option<RouteResult> {
        (path == "/api/is12").then(|| Ok(json_reply(&crate::status(query))))
    }
    /// Answers POST /api/is12. Why: the IS-12 face's keys and edits.
    fn post(&self, path: &str, body: &str) -> Option<RouteResult> {
        (path == "/api/is12").then(|| loads_object(body).and_then(|body_object| crate::control(&body_object)).map(|value| json_reply(&value)))
    }
}

/// Registers the IS-12 plugin with the host. Why: the host calls it when it starts, to add the route.
pub fn plug() {
    wbs_plugin::register(&Is12);
}
