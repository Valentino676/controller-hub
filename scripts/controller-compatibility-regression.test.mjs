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

test("FiveM shutdown attempts both components and preserves partial state", async () => {
  const app = await read("src/App.tsx");
  const stop = app.slice(app.indexOf("const stopFiveM = async"), app.indexOf("const removeFiveMDriver"));
  assert.match(stop, /Promise\.allSettled/);
  assert.match(stop, /invoke<void>\("stop_fivem_telemetry"\)/);
  assert.doesNotMatch(stop, /catch\(\(\) => undefined\)/);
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
  assert.match(lib, /fn remove_xinput_driver/);
});
