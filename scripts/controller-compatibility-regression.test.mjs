import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const read = (path) => readFile(new URL("../" + path, import.meta.url), "utf8");

test("helper IPC failure remains unknown and cannot trigger exit recovery", async () => {
  const app = await read("src/App.tsx");
  assert.match(app, /get_xinput_compatibility_status"\)\.catch\(\(\) => null\)/);
  assert.match(app, /if \(helperAlive !== null\) setCompatibilityRunning\(helperAlive\)/);
  assert.match(app, /if \(helperAlive === false\)/);
  assert.doesNotMatch(app, /get_xinput_compatibility_status"\)\.catch\(\(\) => false\)/);
});

test("FiveM telemetry is stopped independently when its process exits", async () => {
  const app = await read("src/App.tsx");
  assert.match(app, /invoke\("stop_fivem_telemetry"\)/);
  assert.match(app, /FiveM-Telemetrie konnte nicht beendet werden/);
  assert.doesNotMatch(app, /stop_fivem_xinput|start_fivem_xinput/);
});

test("generic game modules do not contain FiveM-specific process logic", async () => {
  const paths = [
    "src-tauri/src/games/compatibility.rs",
    "src-tauri/src/games/detection.rs",
    "src-tauri/src/games/profile.rs",
    "src-tauri/src/games/session_coordinator.rs",
  ];
  for (const path of paths) {
    const source = await read(path);
    assert.doesNotMatch(source, /fivem/i, path);
  }
  const adapter = await read("src-tauri/src/games/fivem_adapter.rs");
  assert.match(adapter, /find_fivem_process_identity/);
  assert.match(adapter, /is_fivem_game_process/);
});

test("FiveM telemetry never starts or stops the universal XInput helper", async () => {
  const app = await read("src/App.tsx");
  const lib = await read("src-tauri/src/lib.rs");
  assert.doesNotMatch(app, /start_fivem_xinput|stop_fivem_xinput|get_fivem_xinput_status/);
  assert.doesNotMatch(lib, /start_fivem_xinput|stop_fivem_xinput|get_fivem_xinput_status/);
  assert.match(app, /start_fivem_telemetry/);
  assert.match(app, /stop_fivem_telemetry/);
  assert.match(lib, /start_xinput_compatibility/);
  assert.match(lib, /stop_xinput_compatibility/);
  assert.match(lib, /#\[cfg\(feature = "xinput-compatibility"\)\][\s\S]*fn remove_xinput_driver/);
  assert.match(lib, /#\[cfg\(feature = "xinput-compatibility"\)\][\s\S]*remove_xinput_driver,/);
});

test("FiveM telemetry feature is independent from universal XInput", async () => {
  const cargo = await read("src-tauri/Cargo.toml");
  const workflow = await read(".github/workflows/build-windows.yml");
  const fivemConfig = await read("src-tauri/tauri.fivem-test.conf.json");
  assert.match(cargo, /^fivem-telemetry = \[\]$/m);
  assert.doesNotMatch(cargo, /^fivem-xinput\s*=/m);
  assert.match(workflow, /--features fivem-telemetry/);
  assert.match(workflow, /--features "xinput-compatibility fivem-telemetry"/);
  assert.match(workflow, /github\.head_ref == 'feature\/universal-controller-compatibility'[\s\S]*VITE_XINPUT_ENABLED/);
  assert.match(workflow, /VITE_XINPUT_ENABLED: "false"[\s\S]*VITE_FIVEM_ENABLED: "true"/);
  assert.doesNotMatch(fivemConfig, /controller-hub-xinput-helper|HidHide_1\.5|HIDMaestro/);
});
