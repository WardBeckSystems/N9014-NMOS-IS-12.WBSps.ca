// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The build step: writes this plugin's own endpoint catalogue.
//!
//! Why: wbs_plugin::endpoints!() in plugin.rs reads the catalogue. The endpoints of the other modules are their own:
//! IS-12 asks each plugin at run time (Plugin::endpoints). The MS-05-02 models are bundled by the library
//! wbs-nmos-model (Ward-Beck-Audio-Tap #19).

/// Writes the endpoint catalogue. Why: Cargo runs it before the build.
fn main() {
    wbs_plugin_build::endpoints();
}
