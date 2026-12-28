# Block diagrams: NMOS-IS-12.WBSps.ca

Written from `blocks.json` by `tools/block_diagrams.py`; do not edit by hand. Solid lines: audio or data. Dotted lines: side chain or control.

## N9014-NODE NMOS IS-12 Node and Modules

Read from: [rust/src/plugin.rs](rust/src/plugin.rs), [rust/src/lib.rs](rust/src/lib.rs), [rust/src/server.rs](rust/src/server.rs), [rust/src/session.rs](rust/src/session.rs), [rust/src/host.rs](rust/src/host.rs), [rust/src/registrar.rs](rust/src/registrar.rs), [midi/profile.json](midi/profile.json)

```mermaid
flowchart LR
    N9014_NODE__tap(["PLUGINS + PARAMETERS"])
    N9014_NODE__model[("DEVICE MODEL")]
    N9014_NODE__http(["IS-04 NODE API"])
    N9014_NODE__access{{"ORIGIN + PEER CHECK"}}
    N9014_NODE__session(["IS-12 SESSION"])
    N9014_NODE__invoke["COMMAND INVOKE"]
    N9014_NODE__control{{"CONTROL SWITCH"}}
    N9014_NODE__host(["TAP ROUTES"])
    N9014_NODE__watcher>"WATCHER"]
    N9014_NODE__notify(["NOTIFICATIONS"])
    N9014_NODE__registrar[["REGISTRATION"]]
    N9014_NODE__tap --> N9014_NODE__model
    N9014_NODE__model --> N9014_NODE__http
    N9014_NODE__model --> N9014_NODE__invoke
    N9014_NODE__session --> N9014_NODE__invoke
    N9014_NODE__invoke --> N9014_NODE__host
    N9014_NODE__invoke --> N9014_NODE__notify
    N9014_NODE__host --> N9014_NODE__watcher
    N9014_NODE__watcher --> N9014_NODE__notify
    N9014_NODE__http --> N9014_NODE__registrar
    N9014_NODE__access -.-> N9014_NODE__session
    N9014_NODE__control -.-> N9014_NODE__invoke
    N9014_NODE__control -.-> N9014_NODE__registrar
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| PLUGINS + PARAMETERS | input | One device per served module, its /api routes and registry parameters; synced each 2 s for 2 min, then 10 s | – |
| DEVICE MODEL | store | MS-05-02 root block, managers, endpoint workers, parameter objects (wbs-nmos-model) | – |
| IS-04 NODE API | output | GET only, v1.3 on :9014 (WBS_IS12_PORT); loopback unless the profile opens the LAN; bind retried each 30 s | – |
| ORIGIN + PEER CHECK | switch | Unknown web origin gets 403; a caller not allowed by WBS_CONTROL_PEERS may only read and subscribe | – |
| IS-12 SESSION | input | ws://host:9014/x-nmos/ncp/v1.0/<module>: command handles 1 to 65535, subscriptions | – |
| COMMAND INVOKE | processor | Get, Set and methods on a copy of the device per frame; user labels kept in is12.json | – |
| CONTROL SWITCH | switch | ADVERTISE and CONTROL, on by default; Post and parameter writes need CONTROL | – |
| TAP ROUTES | output | Route GET/POST, parameter set and BCP-008 monitors | – |
| WATCHER | detector | Each 1 s, only for subscribed objects: values and monitors that changed | – |
| NOTIFICATIONS | output | property-changed to each subscribed session | – |
| REGISTRATION | control | Registry with heartbeat each 5 s, else peer to peer after 5 s; only while ADVERTISE | – |

## N9014-CONTROLLER NMOS IS-12 Heard and Device

Read from: [rust/src/plugin.rs](rust/src/plugin.rs), [rust/src/lib.rs](rust/src/lib.rs), [rust/src/finder.rs](rust/src/finder.rs), [rust/src/controller.rs](rust/src/controller.rs)

```mermaid
flowchart LR
    N9014_CONTROLLER__sources(["NODES + QUERY APIS"])
    N9014_CONTROLLER__finder["FINDER"]
    N9014_CONTROLLER__heard[("HEARD LIST")]
    N9014_CONTROLLER__open[["OPEN REQUEST"]]
    N9014_CONTROLLER__client(["IS-12 CLIENT"])
    N9014_CONTROLLER__walk["TREE WALK"]
    N9014_CONTROLLER__tree[("DEVICE TREE")]
    N9014_CONTROLLER__command[["SET / INVOKE"]]
    N9014_CONTROLLER__reply(["GET /api/is12"])
    N9014_CONTROLLER__sources --> N9014_CONTROLLER__finder
    N9014_CONTROLLER__finder --> N9014_CONTROLLER__heard
    N9014_CONTROLLER__heard --> N9014_CONTROLLER__reply
    N9014_CONTROLLER__client --> N9014_CONTROLLER__walk
    N9014_CONTROLLER__walk --> N9014_CONTROLLER__tree
    N9014_CONTROLLER__tree --> N9014_CONTROLLER__reply
    N9014_CONTROLLER__open -.-> N9014_CONTROLLER__client
    N9014_CONTROLLER__command -.-> N9014_CONTROLLER__client
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| NODES + QUERY APIS | input | Bonjour, this Tap's node on 127.0.0.1 and URLs added by hand | – |
| FINDER | processor | Each 10 s while asked (30 s): urn:x-nmos:control:ncp controls; dropped after 60 s | – |
| HEARD LIST | store | IS-12 endpoints by URL | – |
| OPEN REQUEST | control | GET /api/is12?open=<ws url>; closes 20 s after the last ask | – |
| IS-12 CLIENT | input | ws:// only; 3 s connect, 10 s per call | – |
| TREE WALK | processor | Member descriptors, class descriptors, every property in groups of 100, then subscribe | – |
| DEVICE TREE | store | Objects, properties and methods, updated by notifications | – |
| SET / INVOKE | control | POST /api/is12 {set / invoke}; answer within 5 s | – |
| GET /api/is12 | output | Endpoints and the open tree; a value over 4000 characters is cut to 600 | – |
