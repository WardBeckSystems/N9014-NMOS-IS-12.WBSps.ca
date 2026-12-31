// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The IS-12 device of one module, read as a controller reads it. No network: start() is what serves the node on :9014.
use serde_json::{json, Value};
use wbs_is12::model::{Device, Host};

struct Demo;
impl Host for Demo {
    fn get(&self, path: &str) -> Option<Result<Value, String>> { (path == "/api/demo").then(|| Ok(json!({"on": true}))) }
    fn post(&self, _path: &str, _body: &Value) -> Option<Result<Value, String>> { None }
    fn control(&self) -> bool { false } // read only, as CONTROL off
}

fn main() {
    let device = Device::new("demo", "00000000-0000-0000-0000-000000000000", "1", "1.0", &[("/api/demo", true, false)]);
    for object in device.objects.values() { println!("oid {} {} {:?}", object.oid, object.role, object.class_id); }
    println!("path  {}", device.get(4, (3, 1), &Demo).unwrap()); // 3p1: the path of the API (Application Programming Interface) block
    println!("value {}", device.get(4, (3, 3), &Demo).unwrap()); // 3p3: what its GET answers
}
