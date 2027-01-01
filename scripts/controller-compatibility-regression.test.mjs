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

test("XInput masking requires exactly one supported USB DualSense", async () => {
  const app = await read("src/App.tsx");
  const helper = await read("src-tauri/src/controller/virtual_output.rs");
  assert.match(app, /const usbDualSenseCount = controllerState\.devices\.filter/);
  assert.match(app, /const usbDualSenseConnected = usbDualSenseCount === 1/);
  assert.match(app, /Mehrere DualSense-Controller erkannt/);
  assert.match(helper, /fn validate_single_usb_dualsense/);
  assert.match(helper, /validate_single_usb_dualsense\(&controller_state\)\?/);
});

test("profile errors remain optional while controller and capability query failures stay fail-closed", async () => {
  const app = await read("src/App.tsx");
  assert.match(app, /get_running_game_profile"\)\.catch\(\(error\) =>/);
  assert.match(app, /get_controller_state"\)\.catch\(\(error\) => \(\{\s*devices: \[\],\s*input: null,/s);
  assert.match(app, /get_running_compatibility_target"[\s\S]*?\.catch\(\(error\) => \{/);
  assert.match(app, /compatibilityTargetQueryFailed = true/);
  assert.match(app, /applicationQueryFailed = true/);
  assert.match(app, /if \(compatibilityTargetQueryFailed \|\| applicationQueryFailed\) return/);
  assert.doesNotMatch(app, /profileQueryFailed/);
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

test("signed updater checks for updates on startup without installing automatically", async () => {
  const app = await read("src/App.tsx");
  const startupCheck = app.match(/\/\/ Check the configured channel[\s\S]*?}, \[\]\);/);
  assert.ok(startupCheck, "startup updater check must be present");
  assert.match(startupCheck[0], /if \(!UPDATER_ENABLED\) return/);
  assert.match(startupCheck[0], /void checkForUpdates\(\)/);
  assert.doesNotMatch(startupCheck[0], /installAvailableUpdate|downloadAndInstall/);
  assert.match(app, /await availableUpdate\.downloadAndInstall/);
  assert.match(app, /await relaunch\(\)/);
});


test("automatic XInput requires one explicitly verified running XInput target", async () => {
  const app = await read("src/App.tsx");
  assert.match(app, /const targetBlocksXInput = compatibilityTarget === null \|\|/);
  assert.match(app, /compatibilityTarget\.strategy !== "xinput_compatibility"/);
  assert.match(app, /const shouldRunXInput = universalMode && !targetBlocksXInput && usbDualSenseConnected/);
});

test("running application discovery is independent from optional saved profiles", async () => {
  const detection = await read("src-tauri/src/games/detection.rs");
  const processAdapter = await read("src-tauri/src/games/process_lifecycle_adapter.rs");
  const lib = await read("src-tauri/src/lib.rs");
  assert.match(detection, /pub fn detect_running_applications/);
  assert.match(detection, /ApplicationClassification::UnknownApplication/);
  assert.match(detection, /controller_capability: super::compatibility::CapabilityEvidence::Unknown/);
  assert.match(processAdapter, /snapshot_process_candidates/);
  assert.match(lib, /async fn get_running_applications/);
  assert.match(lib, /async fn get_running_compatibility_target\(\s*\)/);
  assert.doesNotMatch(detection, /profile_fallback_decision|ExplicitXInputConsent/);
});

test("profile deletion or corrupt profile storage cannot authorize or disable process discovery", async () => {
  const lib = await read("src-tauri/src/lib.rs");
  const app = await read("src/App.tsx");
  const routeCommandStart = lib.indexOf("async fn get_running_compatibility_target");
  assert.notEqual(routeCommandStart, -1, "profile-independent compatibility routing command must exist");
  const nextCommandStart = lib.indexOf("#[tauri::command]", routeCommandStart + 1);
  const routeCommand = lib.slice(
    routeCommandStart,
    nextCommandStart === -1 ? lib.length : nextCommandStart,
  );
  assert.match(routeCommand, /detect_running_compatibility_target/);
  assert.doesNotMatch(routeCommand, /get_game_profiles|load_game_profiles/);
  assert.match(app, /Profile enthalten nur optionale Einstellungen und Audio-Einwilligungen/);
  assert.doesNotMatch(app, /profileQueryFailed/);
});

test("unknown applications and multiple running applications fail closed without technical evidence", async () => {
  const detection = await read("src-tauri/src/games/detection.rs");
  const compatibility = await read("src-tauri/src/games/compatibility.rs");
  assert.match(detection, /unknown_application_never_gets_automatic_xinput_without_technical_evidence/);
  assert.match(detection, /multiple_running_applications_fail_closed/);
  assert.doesNotMatch(compatibility, /ExplicitXInputConsent/);
  assert.match(compatibility, /CapabilityEvidence::Unknown/);
});


test("profiles contain optional tuning and audio consent, never automatic XInput authorization", async () => {
  const compatibility = await read("src-tauri/src/games/compatibility.rs");
  const detection = await read("src-tauri/src/games/detection.rs");
  const app = await read("src/App.tsx");
  assert.match(compatibility, /pub enum CapabilityEvidence/);
  assert.doesNotMatch(compatibility, /ExplicitXInputConsent/);
  assert.match(compatibility, /VerifiedNativeDualSense/);
  assert.match(compatibility, /VerifiedGenericGamepad/);
  assert.match(compatibility, /process identity alone cannot prove/);
  assert.doesNotMatch(detection, /profile_fallback_decision|ExplicitXInputConsent/);
  assert.match(app, /Eine Profileinstellung ist kein technischer Kompatibilitätsnachweis/);
  assert.match(app, /Audio-Analyse für dieses Spiel erlauben/);
});


test("compatibility validation installer stays on the signed dev channel without producing updater artifacts", async () => {
  const validator = await read("scripts/validate-updater-config.mjs");
  const compatibilityConfig = JSON.parse(await read("src-tauri/tauri.compatibility-test.conf.json"));
  assert.match(validator, /tauri\.compatibility-test\.conf\.json/);
  assert.match(validator, /compatibilityTest\.bundle\?\.createUpdaterArtifacts !== false/);
  assert.match(validator, /compatibilityTestEndpoints\[0\] !== devEndpoints\[0\]/);
  assert.equal(compatibilityConfig.bundle.createUpdaterArtifacts, false);
  assert.equal(compatibilityConfig.plugins.updater.requireSignedVersion, true);
  assert.equal(compatibilityConfig.plugins.updater.endpoints[0], "https://github.com/Valentino676/controller-hub/releases/download/dev/latest.json");
});
