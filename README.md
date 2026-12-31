# NMOS IS-12 (N9014)

<!-- made:blocks -->
## Block diagrams

Solid lines: audio or data. Dotted lines: side chain or control. What each block does: [BLOCKS.md](BLOCKS.md).

### N9014-NODE NMOS IS-12 Node and Modules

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

### N9014-CONTROLLER NMOS IS-12 Heard and Device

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

<!-- /made:blocks -->

<!-- made:top -->
| Module | What it does | Live module | Archive document | Core code |
|---|---|---|---|---|
| **N9014 NMOS IS-12 Node** | EVERY TAP MODULE AS AN IS-12 DEVICE | [#discovery-5](https://xtm.wbsps.ca/#discovery-5) | new module | [wbs-is12](https://github.com/WardBeckSystems/N9014-NMOS-IS-12.WBSps.ca/tree/main/rust/src) |
| **N9014 NMOS IS-12 Modules** | THE TAP MODULES THAT CONTROLLERS CAN REACH | [#discovery-5](https://xtm.wbsps.ca/#discovery-5) | new module | [wbs-is12](https://github.com/WardBeckSystems/N9014-NMOS-IS-12.WBSps.ca/tree/main/rust/src) |
| **N9014 NMOS IS-12 Heard** | THE IS-12 DEVICES ON THE NETWORK | [#discovery](https://xtm.wbsps.ca/#discovery) | new module | [wbs-is12](https://github.com/WardBeckSystems/N9014-NMOS-IS-12.WBSps.ca/tree/main/rust/src) |
| **N9014 NMOS IS-12 Device** | THE OBJECTS AND VALUES OF ONE DEVICE | [#discovery-5](https://xtm.wbsps.ca/#discovery-5) | new module | [wbs-is12](https://github.com/WardBeckSystems/N9014-NMOS-IS-12.WBSps.ca/tree/main/rust/src) |
<!-- /made:top -->

**N9014** is the NMOS IS-12 module of the Ward-Beck console. Its number is the port of its node. In the XTM:
NMOS → NMOS IS-12. The Ward-Beck Audio Tap's AMWA **NMOS IS-12** (Device Control & Monitoring), as a module: its face (`web/`, a tab of the XTM Discovery bay) and its Tap plugin (`rust/`, crate `wbs-is12`), together.

## Manual

<!-- made:manual -->
The same manual is in the console: put the pointer on the module and press **?**.

- N9014 NMOS IS-12 Node
- N9014 NMOS IS-12 Modules
- N9014 NMOS IS-12 Heard
- N9014 NMOS IS-12 Device

### N9014 NMOS IS-12 Node

#### What it is for

This module offers each module of the Audio Tap to outside controllers over NMOS IS-12. NMOS IS-12 is the standard for device control and monitoring. Use it to permit or stop control from outside, and to add a device by its address.

#### How it works

The Audio Tap runs an NMOS node on port 9014. Each Tap module is one device on it, and each parameter is one object. A controller connects to ws://\<computer>:9014/x-nmos/ncp/v1.0/\<module>. It can read, set and follow each value. The node registers with an NMOS registry, or it announces itself when there is none.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **ADVERTISE** | Puts the node on the network, so that controllers find it. The key lights while it is on. It starts on. |
| 2 | **CONTROL** | Permits controllers to set values. When it is off, they can only read. It starts on, and lights in a warning colour. |
| 3 | **State screen** | Shows REGISTERED, PEER TO PEER, STARTING, OFF or DRY RUN, and the port. PORT TAKEN means that another program uses the port. |
| 4 | **TOOLKIT** | Installs, starts and stops the NMOS toolkit: a registry and the test tool of AMWA (Advanced Media Workflow Association) in Docker. It says INSTALL, LAUNCH, TOOLKIT or DOCKER, as the state is. |
| 5 | **REGISTRY and TESTING** | Shown only while the toolkit runs. Open the pages of the toolkit. |
| 6 | **Address box** | Takes the address of an IS-12 device (ws://host:port/…) or of an NMOS node (http://host:port). |
| 7 | **ADD** | Adds the address and keeps it. A ws:// address also opens at once in the wide module. |

#### How to connect an outside controller

1. Push ADVERTISE until it lights.
2. Push CONTROL until it lights, if the controller must change values.
3. Wait until the screen shows REGISTERED or PEER TO PEER.
4. Open the controller, and pick a Tap module there.

**Result:** The line of that module lights in IS-12 MODULES.

#### How to protect the console from outside changes

1. Push CONTROL until it is dark.
2. Ask the operator of the controller to change a value.

**Result:** The controller can still read, but its change is refused.

#### How to add a device that was not found

1. Type its ws:// address in the address box.
2. Push ADD.
3. Look at IS-12 HEARD.

**Result:** The device is in the list, and its tree opens in the wide module.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The state screen shows NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap on this computer. If you do not have it, push the NO TAP screen to download it. |
| The screen shows PORT TAKEN. | Another program on this computer uses port 9014. | Stop that program, or start the Tap with another port in WBS\_IS12\_PORT. |
| The controller reads values but cannot set them. | CONTROL is off. | Push CONTROL until it lights. |
| The controller does not find the node. | ADVERTISE is off, or the install profile of the Tap does not announce. | Push ADVERTISE. If that does not help, type the ws:// address in the controller. |

#### Good to know

- The Tap keeps ADVERTISE, CONTROL and your addresses after a restart.

### N9014 NMOS IS-12 Modules

#### What it is for

This module lists the modules of this Audio Tap that a controller can reach. Use it to see who is connected, and to look at a module as a controller sees it.

#### How it works

Each line is one IS-12 device of the node. A push on a line opens the device in the wide module, over the same connection that a controller uses. More modules with a number follow when there are more than 8 devices.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **List** | Shows the name of each Tap module, its number of API (Application Programming Interface) blocks and its number of controllers, ctl. A line lights while a controller is connected. Push a line to open it, and push it again to close it. |

#### How to look at a Tap module as a controller sees it

1. Push the line of the module.
2. Look at the tree in the wide module.
3. Push an object to read its values.
4. Push the line again to close it.

**Result:** The wide module shows the objects and the live values.

#### How to find the address of a module for a controller

1. Hold the pointer on the line.
2. Read the ws:// address.
3. Type it in the controller.

**Result:** The line lights, and ctl shows one more controller.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The list shows “No modules”. | The Tap does not serve its node. | Look at the state screen of IS-12 NODE. |
| A line is lit, but you connected no controller. | The wide module is also a controller while it shows that device. | Push the line again. It goes dark if no other controller is there. |

### N9014 NMOS IS-12 Heard

#### What it is for

This module lists the IS-12 devices of other equipment on the network. Use it to open one and to read or set its values from the console.

#### How it works

The Audio Tap looks for devices every 10 s: by Bonjour, in registries and at the addresses that you added in IS-12 NODE. A push on a line opens the device in the wide module. The Tap closes it 20 s after nobody looks at it.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **List** | Shows each device with its node on the second line. A line lights when the device is open and answers. Push it to open the device, and push it again to close it. |
| 2 | **×** | On a line that you added. Forgets an address that you added by hand. |

#### How to open a device on the network

1. Find the device in the list.
2. Push its line.
3. Wait until the line lights.
4. Look at the tree in the wide module.

**Result:** You see all objects of the device, with live values.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The list shows “Listening…”. | No other IS-12 device announces itself. | Add its address in IS-12 NODE. |
| A line does not light after a push. | The device does not answer. | Read the cause in the tree of the wide module. Then test the address and the port of the device. |
| Your own Tap is not in this list. | The list shows only other equipment. | Look at IS-12 MODULES. |

### N9014 NMOS IS-12 Device

#### What it is for

This wide module shows the inside of one IS-12 device: its objects and their values. Use it to read a setting of a device or to change it.

#### How it works

The tree at the left holds the objects as the device gives them. The list at the right holds the properties of the object that you push. The Audio Tap follows each change of the device, so the values are live. A change that you make goes to the device, and its answer shows below the list.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **Tree** | Shows the objects of the device with their class. Push an object to see its properties. The first object is the root. |
| 2 | **Properties** | Show the name and value of each property. A bold property can be changed. Push it, type the value and push Enter. Escape stops the change. |
| 3 | **POST** | Only for an API block of a Tap module. Sends the JSON (JavaScript Object Notation) text in the box above it to the object. |
| 4 | **Answer line** | Below the properties of an open object. Shows OK, or the number and text of the error. |

#### How to change a value on a device

1. Push the device in IS-12 HEARD or IS-12 MODULES.
2. Push the object in the tree.
3. Push the bold property, such as value.
4. Type the new value and push Enter.
5. Read the answer line.

**Result:** The answer line shows OK, and the property shows the new value.

#### How to read the limits of a parameter

1. Push the parameter in the tree.
2. Read minimum, maximum, step and unit in the properties.

**Result:** You know which values the device takes.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| A push on a property does nothing. | The property is not bold: the device permits only reading. | Look for a bold property, or change the setting on the device. |
| The answer line shows an error, and the value does not change. | The device refused the change. Its control can be off. | For a module of this Tap, push CONTROL in IS-12 NODE until it lights. |
| The title shows CONNECTING for a long time. | The device does not answer. | Push its line again to close it. Test the address, and open it again. |

#### Good to know

- For an on or off value, type true, on, yes or 1 for on. All other words are off.
<!-- /made:manual -->

## Front

<!-- made:front -->
<img src="docs/front.png" alt="The front of the N9014 NMOS IS-12 Node" height="420">
<img src="docs/front-n9014-is-12-modules.png" alt="The front of the N9014 NMOS IS-12 Modules" height="420">
<!-- /made:front -->

## In its bucket

<!-- made:bucket -->
<img src="docs/bucket.png" alt="The whole bucket: DISCOVERY in the XTM" width="100%">
<!-- /made:bucket -->

## Its board

<!-- made:board -->
Hold the model number N9014 for 0.6 s: the board opens.

<img src="docs/pcb.png" alt="The board: IN, GUIDE, CIRCUIT, SETTINGS, OUT" width="100%">
<!-- /made:board -->

## How to use

<!-- made:use -->
Open the XTM at [#discovery-5](https://xtm.wbsps.ca/#discovery-5) and [#discovery](https://xtm.wbsps.ca/#discovery). The [Ward-Beck Audio Tap](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap) must run on the same computer.

**N9014 NMOS IS-12 Node**

1. PUSH ADVERTISE until it lights: controllers see it.
2. WATCH CONTROL: lit lets controllers set.
3. TYPE the address of a device.
4. PUSH ADD to keep that address.
5. WATCH PEER TO PEER or REGISTERED come on.

**N9014 NMOS IS-12 Modules**

1. PUSH a module in the list.
2. WATCH its line turn green.
3. WATCH its tree open in the wide module.

**N9014 NMOS IS-12 Heard**

1. WATCH the list fill with devices.
2. PUSH a line to open that device.
3. WATCH its line turn green. The tree opens.

**N9014 NMOS IS-12 Device**

1. PICK a module or device in the lists.
2. PUSH an object in the tree.
3. PUSH a bold property to change it.
4. TYPE the value. Then push Enter.
5. WATCH OK come on below the list.
<!-- /made:use -->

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

## Ins and outs

<!-- made:io -->
In: data only, no audio; out: data only, no audio.
<!-- /made:io -->

## API

<!-- made:api -->
The Tap answers on `http://localhost:8467`. The answers below are from a Tap with no settings, cut where "…" stands. Send a body with `curl -s localhost:8467/<route> -d '<body>'`.

**`GET /api/is12`**

```json
{
  "transmit": {
    "port": 9014,
    "advertise": true,
    "control": false,
    "node_id": "da6e0e4a-022c-5f86-a607-9b563e7b551a",
    "node": "http://192.0.2.20:9014/x-nmos/node/v1.3/",
    "registration": { "mode": null, "registry": null },
    "devices": [{ "…": "6 keys" }, "… 67 more"]
  },
  "receive": {
    "endpoints": [],
    "open": null,
    "apis": [],
    "manual": [],
    "control_type": "urn:x-nmos:control:ncp/v1.0"
  },
  "events": [],
  "dry_run": true,
  "announce": false
}
```

**`POST /api/is12`**. The answer is the new state, as `GET` gives it.

```jsonc
{"control":true}
```
<!-- /made:api -->

## Hooks and handles

<!-- made:hooks -->
### DSP and engine

Crate [`wbs-is12`](https://github.com/WardBeckSystems/N9014-NMOS-IS-12.WBSps.ca/tree/main/rust/src)

| Public item | What it does |
|---|---|
| `fn facts() -> (usize, usize, usize)` (`controller`) | Gives the controller for GET /api/plugins: (controls heard, of them on other hosts, open now). |
| `fn want(href: &str)` (`controller`) | Marks `href` as wanted by the page, and opens it when it is not open (or tries again 5 seconds after a drop). |
| `fn command(href: &str, oid: u32, method: Value, arguments: Value) -> Result<Value, String>` (`controller`) | Sends a command from the page to an open device, and gives its result (at most 5 seconds). |
| `fn status(opened: Option<&str>) -> Value` (`controller`) | Gives the receivers for GET /api/is12: the endpoints, the open tree, the APIs and the URLs added by hand. |
| `fn plug()` (`plugin`) | Registers the IS-12 plugin with the host. |
| `fn quiet() -> bool` | Tells if the node must advertise nothing: the install profile announces nothing, or a dry run (WBS_IS12_LIVE=1 advertises in all cases). |
| `fn unserved() -> bool` | Tells if the node must not serve :9014 at all: the install profile announces nothing (a dry run still serves). |
| `fn devices() -> Vec<wbs_plugin::Device>` | Gives IS-12's devices (GET /api/plugins): its NMOS node (:9014, an IS-04 device with an IS-12 control for each Tap module) and its controller (the IS-12 … |
| `fn status(query: &str) -> Value` | GET /api/is12: the transmitters, the receivers, the events and the switches. |
| `fn control(body: &Map<String, Value>) -> Result<Value, String>` | POST /api/is12: ADVERTISE, CONTROL, add or remove a URL (Uniform Resource Locator), or Set / invoke on an open device. |
| `fn start()` | Starts the server and the controller's finder. |

### Face

| Export | File | What it is |
|---|---|---|
| `class Is12View` | [web/index.ts](web/index.ts) | The IS-12 face: the NODE module, the MODULES and HEARD buckets, and the DEVICE browser. |

`data-*` handles (the code looks for them): `data-does`, `data-is12`, `data-is12-act`, `data-is12-body`, `data-is12-list`, `data-is12-mode`, `data-is12-oid`, `data-is12-open`, `data-is12-props`, `data-is12-rm`, `data-is12-set`, `data-is12-title`, `data-is12-tree`, `data-is12-url`, `data-nmos-kit`.

`data-*` marks (the face writes them; the XTM's shell or CSS reads them): `data-is12-msg`, `data-rack-break`, `data-rack-group`, `data-rack-units`.
<!-- /made:hooks -->

## Build with it

<!-- made:build -->
The crate `wbs-is12` is a member of the workspace of the [Ward-Beck Audio Tap](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap), where this repo is `modules/NMOS-IS-12.WBSps.ca`. It builds there, not alone. Another crate of the workspace uses it with:

```toml
[dependencies]
wbs-is12 = { path = "../../NMOS-IS-12.WBSps.ca/rust" }
```

The example [rust/examples/use_it.rs](rust/examples/use_it.rs):

```rust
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
    for object in device.objs.values() { println!("oid {} {} {:?}", object.oid, object.role, object.class_id); }
    println!("path  {}", device.get(4, (3, 1), &Demo).unwrap()); // 3p1: the path of the API (Application Programming Interface) block
    println!("value {}", device.get(4, (3, 3), &Demo).unwrap()); // 3p3: what its GET answers
}
```

Build and test:

```sh
git clone --recurse-submodules https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap && cd Ward-Beck-Audio-Tap
cargo test -p wbs-is12
cargo run -p wbs-is12 --example use_it

# the face, in the XTM
git clone --recurse-submodules https://github.com/WardBeckSystems/XTM.WBSps.ca && cd XTM.WBSps.ca
npm install && npx vite
```
<!-- /made:build -->

## Reuse it

<!-- made:reuse -->
- **As a Tap plugin**: `wbs-is12` plugs into the Audio Tap. Put it in the dependencies of `host/`; the host finds its `plug()`. Leave it out, and the Tap runs without it.
- **As a face**: the XTM mounts this repo as `NMOS-IS-12.WBSps.ca/`. The face imports the parts that it shares (the module shell, the dot screens) from the `src/` of the XTM, so it runs inside the XTM or a page with that folder. The XTM uses it so (`src/views/discovery-view.ts`):

  ```ts
  import { Is12View } from '../../NMOS-IS-12.WBSps.ca/web';
  ```
- **Licence**: Apache 2.0 ([LICENSE](LICENSE), [NOTICE](NOTICE)). Keep the notices. Ward-Beck Systems is a trademark; the licence does not cover the name.
<!-- /made:reuse -->

## Test

<!-- made:test -->
The tests and the procedure by hand: [TEST.md](TEST.md). From the XTM's folder:

```sh
node tools/module-test.mjs NMOS-IS-12.WBSps.ca
```
<!-- /made:test -->

## Transmitters: every Tap module an IS-12 device

- An IS-04 v1.3 node of its own on **:9014** (`WBS_IS12_PORT`). It serves every interface only when the install profile permits it; else only this machine. One IS-04 device per plugged-in Tap module, each with its IS-12 control: `urn:x-nmos:control:ncp/v1.0` at `ws://<host>:9014/x-nmos/ncp/v1.0/<module>`.
- Registered with a registry when one is heard (`_nmos-register._tcp`, heartbeats, fail-over), else advertised peer to peer (`_nmos-node._tcp`).
- The MS-05-02 device model: root block (oid 1), NcDeviceManager (2), NcClassManager (3), then one **WbsApiEndpoint** worker (class `[1, 2, 0, 1]`) per `/api` path of the module. Its properties: `path` (3p1), `methods` (3p2), `value` (3p3, what GET answers, as JSON text), `lastResult` (3p4). Its method: `Post` (3m1, a JSON body to the path).
- Then one object per **parameter** of the module (the Tap's registry, `/api/params`): `WbsBoolParameter` `[1, 2, 0, 2]` (value NcBoolean), `WbsNumberParameter` `[1, 2, 0, 3]` (value NcFloat64, `minimum` 3p5, `maximum` 3p6, `step` 3p7, `unit` 3p8), `WbsStringParameter` `[1, 2, 0, 4]` (value NcString, enum `options` 3p5), `WbsActionParameter` `[1, 2, 0, 5]` (method `Fire` 3m1). Each: `path` 3p1, `label` 3p2, `value` 3p3, `onAir` 3p4; its role is the path with `-` (`faders-3-level`). Set on `value` (or Fire) writes through the module's own POST, only while CONTROL is on; a subscribed parameter notifies when its value changes.
- In the `bcp008` module's device: AMWA **BCP-008** status monitors ([NMOS-BCP-008.WBSps.ca](https://github.com/WardBeckSystems/N708-NMOS-BCP-008.WBSps.ca), the GENERATOR). It holds a block per group (receivers, senders, modules, buckets), with an NcReceiverMonitor `[1, 2, 2, 1]`, NcSenderMonitor `[1, 2, 2, 2]` or NcStatusMonitor `[1, 2, 2]` in each, its touchpoint the IS-04 resource it watches.
  - The values are the bcp008 module's. While a controller has the device open, the objects follow its list every second, and each key keeps its oid.
  - `statusReportingDelay` and `autoResetCountersAndMessages` can be Set, and the counter methods and `ResetCountersAndMessages` can be invoked.
  - The classes and datatypes are AMWA's monitoring feature set (`nmos-control-feature-sets/monitoring/models`, bundled with the MS-05-02 ones).
  - AMWA nmos-testing IS-12-01 against `…/ncp/v1.0/bcp008` (2026-12-12, 409 monitors): 119 pass, 0 fail.
- The API catalogue comes from the plugin sources at build time (`build.rs`). A path counts as GET only where a plugin's `get` answers it, so reading a value never acts.
- Commands (batched), subscriptions and property-changed notifications. A subscribed block's value is read once a second, and only while something is subscribed.
- **CONTROL** is on by default (a saved choice wins). While it is off, `Post` answers 401 and controllers can only read.
- The class and datatype descriptors are AMWA's own MS-05-02 and monitoring (BCP-008) models (in the library `wbs-nmos-model`, the Tap's `utils/nmos-model/models/`, Apache 2.0, `LICENSE-AMWA`).
- AMWA nmos-testing IS-12-01 (2026-12-09, v1.0): 106 pass, 0 fail. With invasive MS-05 testing: 109 pass, 0 fail. The rest are optional feature sets this device doesn't use.

## Receivers: an IS-12 controller

- Finds IS-12 controls on NMOS nodes (Bonjour), on query APIs (`_nmos-query._tcp`), on this Tap, and on URLs added by hand (`ws://…` endpoints, `http://…` nodes or registries).
- Opens one, walks it with `GetMemberDescriptors(recurse)`, reads `GetControlClass(includeInherited)` for every class, reads every property, subscribes to every object and keeps the notifications. Sets writable properties and invokes methods.
- Checked against AMWA's `nmos-device-control-mock`: the whole tree and every property read, and a gain set.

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

## API (application programming interface) bodies

`GET /api/is12?open=<ws address>` also opens that device. It stays open while the page asks for it.

Each `POST /api/is12` does one action. Send one of these bodies:

| Body | Action |
|---|---|
| `{"advertise": true}` | Advertise the node, or withdraw it |
| `{"control": true}` | Permit controllers to set and Post |
| `{"add": "<address>"}` | Add a device (`ws://`, `wss://`) or a node (`http://`) |
| `{"remove": "<address>"}` | Forget that address |
| `{"set": {"href", "oid", "id": {"level", "index"}, "value"}}` | Set a property of an object on an open device |
| `{"invoke": {"href", "oid", "methodId", "arguments"}}` | Call a method of an object on an open device |

`control` is `true` on a new install. The captured `GET` example above is older and shows `false`.

## Install and deploy

1. Install the [Ward-Beck Audio Tap](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap). On Linux, run `bash install.sh` from its download (see its README for the other systems).
2. IS-12 is built into the Tap. It starts with the Tap on port 9014 (`WBS_IS12_PORT`).
3. The face is part of the XTM (Ward-Beck XTM console) build. There is no separate install for it.
4. To deploy a change, push this repository. Then move the submodule pointer in the XTM and the dependency in the Audio Tap, and build them again.
The Linux install profile `full` opens TCP (Transmission Control Protocol) port 9014 in the firewall.

## MIDI (Musical Instrument Digital Interface) 2.0 profile

See [midi/README.md](midi/README.md) and [midi/profile.json](midi/profile.json). The module publishes no parameters in it.
The profile is a draft under the development manufacturer identifier 7D. It is not registered with the MIDI Association.
The XTM tool `tools/midi2_profiles.py` writes these files. Do not edit them by hand.

## Test this repository alone

A clone of this repository is enough: the shared crates come from git.

```sh
cargo test --locked --manifest-path rust/Cargo.toml
```

## Licence

© 2016 Tony Kuzub. Ward-Beck Systems is a trademark. See LICENSE.
