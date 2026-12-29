# Test: NMOS IS-12

## Automated test

From a clone of this repository alone: `node test/run.mjs` (it fetches the shell that
[module-interface.json](module-interface.json) names and writes `test/results/`; the guide is "Test a module" in the XTM's
[docs/SDK.md](https://github.com/WardBeckSystems/XTM.WBSps.ca/blob/main/docs/SDK.md#test-a-module)).

Run this command in the XTM ([XTM.WBSps.ca](https://github.com/WardBeckSystems/XTM.WBSps.ca)):

```sh
node tools/module-test.mjs NMOS-IS-12.WBSps.ca
```

The command uses [test/module-test.json](test/module-test.json). It checks these items:

| Check | What it checks |
|---|---|
| `cargo test -p wbs-is12` | The devices list (node and controller). The node serves only this machine unless the profile announces, and takes its port again when it is free. A foreign web page gets no session. Later plugins and parameters show, and their ids stay. |
| `cargo test -p wbs-nmos-model` (not in the command above) | The AMWA MS-05-02 and BCP-008 models are bundled. A parameter is an object: Get, and Set only under CONTROL. The BCP-008 monitors are objects in blocks. The tree: Get, Set and Post. |
| The face | The NMOS IS-12 tab of DISCOVERY shows N9014 at the top right, and nothing reaches past a module. With `--golden`: the same as `test/golden/` |
| `GET /api/is12` (only when the Tap answers) | The keys `transmit`, `receive`, `events`, `dry_run`, `announce` |

## Test by hand

1. Open NMOS → NMOS IS-12. Make sure that each module shows N9014 at the top right and IS-12 at its foot. Push ADVERTISE. Make sure that NODE shows REGISTERED or PEER TO PEER and `:9014`.
2. Make sure that MODULES lists one row for each Tap module. Click one. Make sure that DEVICE shows its tree (root,
   DeviceManager, ClassManager, the API blocks and the parameters).
3. Click an API block. Make sure that `value` shows what its GET answers. With CONTROL off, make sure that a POST
   answers 401.
4. Run the NMOS toolkit (TOOLKIT key). Open TESTING and run IS-12-01 against `ws://<host>:9014/x-nmos/ncp/v1.0/<module>`.
   Make sure that no test fails.
5. Add the URL of a second IS-12 device (for example AMWA `nmos-device-control-mock`). Make sure that HEARD lists it.
   Open it, and set a writable property. Make sure that the value changes and that OK stays below the list.

Last test by hand: per the README, AMWA nmos-testing IS-12-01 (2026-12-09, v1.0) gave 106 pass, 0 fail (109 pass with
invasive MS-05 testing). Against `…/ncp/v1.0/bcp008` (2026-12-12, 409 monitors): 119 pass, 0 fail.

## Test this repository alone

A clone of this repository is enough: the shared crates come from git.

```sh
cargo test --locked --manifest-path rust/Cargo.toml
```
