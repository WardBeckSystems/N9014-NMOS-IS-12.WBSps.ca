# NMOS IS-12 (N9014)

**N9014** is the NMOS IS-12 module of the Ward-Beck console. Its number is the port of its node. In the XTM:
NMOS → NMOS IS-12. The Ward-Beck Audio Tap's AMWA **NMOS IS-12** (Device Control & Monitoring), as a module: its face (`web/`, a tab of the XTM Discovery bay) and its Tap plugin (`rust/`, crate `wbs-is12`), together.

## Transmitters: every Tap module an IS-12 device

- An IS-04 v1.3 node of its own on **:9014** (`WBS_IS12_PORT`, every interface). One IS-04 device per plugged-in Tap module, each with its IS-12 control: `urn:x-nmos:control:ncp/v1.0` at `ws://<host>:9014/x-nmos/ncp/v1.0/<module>`.
- Registered with a registry when one is heard (`_nmos-register._tcp`, heartbeats, fail-over), else advertised peer to peer (`_nmos-node._tcp`).
- The MS-05-02 device model: root block (oid 1), NcDeviceManager (2), NcClassManager (3), then one **WbsApiEndpoint** worker (class `[1, 2, 0, 1]`) per `/api` path of the module. Its properties: `path` (3p1), `methods` (3p2), `value` (3p3, what GET answers, as JSON text), `lastResult` (3p4). Its method: `Post` (3m1, a JSON body to the path).
- Then one object per **parameter** of the module (the Tap's registry, `/api/params`): `WbsBoolParameter` `[1, 2, 0, 2]` (value NcBoolean), `WbsNumberParameter` `[1, 2, 0, 3]` (value NcFloat64, `minimum` 3p5, `maximum` 3p6, `step` 3p7, `unit` 3p8), `WbsStringParameter` `[1, 2, 0, 4]` (value NcString, enum `options` 3p5), `WbsActionParameter` `[1, 2, 0, 5]` (method `Fire` 3m1). Each: `path` 3p1, `label` 3p2, `value` 3p3, `onAir` 3p4; its role is the path with `-` (`faders-3-level`). Set on `value` (or Fire) writes through the module's own POST, only while CONTROL is on; a subscribed parameter notifies when its value changes.
- In the `bcp008` module's device: AMWA **BCP-008** status monitors ([NMOS-BCP-008.WBSps.ca](https://github.com/WardBeckSystems/NMOS-BCP-008.WBSps.ca), the GENERATOR). It holds a block per group (receivers, senders, modules, buckets), with an NcReceiverMonitor `[1, 2, 2, 1]`, NcSenderMonitor `[1, 2, 2, 2]` or NcStatusMonitor `[1, 2, 2]` in each, its touchpoint the IS-04 resource it watches.
  - The values are the bcp008 module's. While a controller has the device open, the objects follow its list every second, and each key keeps its oid.
  - `statusReportingDelay` and `autoResetCountersAndMessages` can be Set, and the counter methods and `ResetCountersAndMessages` can be invoked.
  - The classes and datatypes are AMWA's monitoring feature set (`nmos-control-feature-sets/monitoring/models`, bundled with the MS-05-02 ones).
  - AMWA nmos-testing IS-12-01 against `…/ncp/v1.0/bcp008` (2026-12-12, 409 monitors): 119 pass, 0 fail.
- The API catalogue comes from the plugin sources at build time (`build.rs`). A path counts as GET only where a plugin's `get` answers it, so reading a value never acts.
- Commands (batched), subscriptions and property-changed notifications. A subscribed block's value is read once a second, and only while something is subscribed.
- **CONTROL** is off by default. Until it is on, `Post` answers 401 and controllers can only read.
- The class and datatype descriptors are AMWA's own MS-05-02 and monitoring (BCP-008) models (in the library `wbs-nmos-model`, the Tap's `utils/nmos-model/models/`, Apache 2.0, `LICENSE-AMWA`).
- AMWA nmos-testing IS-12-01 (2026-12-09, v1.0): 106 pass, 0 fail. With invasive MS-05 testing: 109 pass, 0 fail. The rest are optional feature sets this device doesn't use.

## Receivers: an IS-12 controller

- Finds IS-12 controls on NMOS nodes (Bonjour), on query APIs (`_nmos-query._tcp`), on this Tap, and on URLs added by hand (`ws://…` endpoints, `http://…` nodes or registries).
- Opens one, walks it with `GetMemberDescriptors(recurse)`, reads `GetControlClass(includeInherited)` for every class, reads every property, subscribes to every object and keeps the notifications. Sets writable properties and invokes methods.
- Checked against AMWA's `nmos-device-control-mock`: the whole tree and every property read, and a gain set.

## Controls

Each module has N9014 at the top right. The name at its foot tells them apart.

| Module | Part | What it does |
|---|---|---|
| IS-12 NODE | ADVERTISE | Puts each Tap module on NMOS as an IS-12 device |
| | CONTROL | Lets controllers set values and POST. Off: they can only read |
| | TOOLKIT key | Installs, starts and stops the NMOS toolkit (it says INSTALL, LAUNCH, TOOLKIT or DOCKER) |
| | The address box, ADD | Adds an IS-12 device (`ws://`) or an NMOS node (`http://`) by hand |
| IS-12 MODULES | A line | Opens that Tap module in IS-12 DEVICE. Green while a controller is connected |
| IS-12 HEARD | A line | Opens that device of the network. Green while open |
| | × | Forgets a device added by hand |
| IS-12 DEVICE (2 wide) | The tree | The objects of the open device. Push one to see its properties |
| | A bold property | Push it, type the value, then push Enter. Escape stops |
| | POST | Sends the JSON body to that API block (CONTROL must be on) |

Without the Tap, IS-12 NODE shows **NO TAP**.

## Use it in your own work

- **As a device to control:** open `ws://<host>:9014/x-nmos/ncp/v1.0/<module>` with any IS-12 controller.
- **As a controller:** `GET /api/is12?open=<ws url>` gives the whole tree of a device, and `POST /api/is12 {"set": …}`
  sets a property.
- **As a crate:** `wbs-is12` builds in the workspace of the Ward-Beck Audio Tap. A new Tap module is an IS-12 device
  with no code of its own. [rust/examples/use_it.rs](rust/examples/use_it.rs) makes one device and reads it:
  `cargo run -p wbs-is12 --example use_it`.

## API (on the Tap, `localhost:8467`)

    GET  /api/is12[?open=<ws url>]   {transmit, receive, events}; open = keep that device open (20 s after the last ask)
    POST /api/is12  {"advertise": bool} | {"control": bool} | {"add": url} | {"remove": url}
                    | {"set": {href, oid, id: {level, index}, value}}
                    | {"invoke": {href, oid, methodId, arguments}}

Saved in `is12.json` beside the Tap's log. With `WBS_DRY_RUN=1` it serves but advertises nothing (`WBS_IS12_LIVE=1` advertises anyway).

## Files

| File | What it holds |
|---|---|
| `rust/src/lib.rs` | The crate root: the settings (`is12.json`), the events, `GET`/`POST /api/is12`, the devices list, the start. |
| `rust/src/server.rs` | The node: its identity, one device for each module, the HTTP listener on :9014. |
| `rust/src/host.rs` | The Tap as the host of the device models (`TapHost`, `FrameHost`). |
| `rust/src/session.rs` | The IS-12 WebSocket sessions, subscriptions, notifications and the watcher. |
| `rust/src/registrar.rs` | The registration with a registry, or the advertisement peer to peer. |
| `rust/src/finder.rs` | The finder of the IS-12 controls on the network. |
| `rust/src/controller.rs` | The controller of an opened device: walk, subscribe, set, invoke. |
| `rust/src/plugin.rs` | The Tap plugin (`/api/is12`). |
| `rust/examples/use_it.rs` | The example: one module's device, read as a controller reads it. |
| `rust/build.rs` | Writes the endpoint catalogue. |
| `web/index.ts` | The face (`Is12View`): NODE, MODULES, HEARD and the DEVICE browser. |
| `web/is12.css` | The face's styles. |
| `module.json` | The cards: model, name, engine and guide of each face. |
| `TEST.md`, `test/module-test.json` | The tests. |

The MS-05-02 device model (objects, Get, Set, invoke, BCP-008 monitor blocks), its class and datatype descriptors and
the stable ids are the library `wbs-nmos-model` (the Tap's `utils/nmos-model`), so that SNMP and Ember+ read the same
objects without a dependency on this plugin (Ward-Beck-Audio-Tap #19). `lib.rs` re-exports it as `wbs_is12::model`.

The face takes the NMOS TOOLKIT key from NMOS-IS-04 through the XTM shell file `src/modules/nmos.ts`.

## Where it is mounted

- Tap: `modules/NMOS-IS-12.WBSps.ca` (`rust/` is a workspace member, `wbs_is12::plug()` in `host/src/main.rs`).
- XTM: `NMOS-IS-12.WBSps.ca/`. `Is12View` mounts in `src/views/discovery-view.ts` (bucket page "NMOS IS-12"); `web/is12.css` is imported in `css/xtm.css`.

© 2016 Tony Kuzub. Ward-Beck Systems is a trademark. See LICENSE.
