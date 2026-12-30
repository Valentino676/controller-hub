# FiveM telemetry adapter

## Responsibility and architecture

FiveM has two deliberately separate integrations:

1. **Controller input compatibility** uses the universal DualSense-to-XInput backend. The built-in GTA V profile recognizes the actual build-specific FiveM game process (`FiveM_b*_GTAProcess.exe`) and routes FiveM Legacy to the generic XInput path. The launcher (`FiveM.exe`) is not treated as the game process.
2. **FiveM telemetry** is an optional game-specific adapter. It identifies the actual FiveM GTA process and provides process/audio telemetry and vehicle-analysis data.

FiveM does **not** own or control the universal XInput helper:

- There is no FiveM-specific XInput start or stop command.
- FiveM process detection does not start or stop the universal controller service.
- FiveM telemetry starts and stops independently when the actual FiveM process is detected or exits.
- Universal XInput is controlled only by the user's global controller-compatibility setting and the generic controller lifecycle. It can be used by FiveM like any other XInput-capable game, but FiveM cannot change that setting or lifecycle.
- The telemetry-only Cargo feature is independent from `xinput-compatibility`. The FiveM telemetry test installer does not bundle the XInput helper or controller-driver installers.

## Controller input expectations

- Connect one supported DualSense or DualSense Edge over USB for the current virtual XInput path.
- Install/enable the required virtual-controller backend and HidHide components through the explicit Controller Hub driver workflow.
- FiveM Legacy should see one Xbox-compatible virtual controller, not both the physical DualSense and virtual device.
- The controller input path must remain independent from optional telemetry, HUD capture, OCR, and audio analysis. If telemetry is unavailable, controller input must continue to work.
- The process matcher is intentionally narrow: it matches `FiveM_b*_GTAProcess.exe`, not arbitrary FiveM executables.

## Telemetry behavior

The optional adapter identifies the FiveM GTA process rather than treating the launcher as the game process. Telemetry uses the detected process identity, including its PID and start time, so a fast process restart can be distinguished from the previous session.

Audio capture remains subject to the user's explicit per-profile consent. Revoking consent must prevent new capture from starting. Telemetry stop also resets adaptive-trigger input and reports reset and shutdown failures rather than silently claiming success.

## Build and validation

The FiveM test build uses the telemetry-only feature:

```powershell
$env:VITE_FIVEM_ENABLED = "true"
$env:VITE_XINPUT_ENABLED = "false"
npm run tauri build -- --config src-tauri/tauri.fivem-test.conf.json --features fivem-telemetry --bundles nsis
```

The universal controller build is separate and uses `xinput-compatibility`. CI also tests both features together to verify they can coexist without a dependency from the universal core to FiveM.

## Limitations and release gate

- Bluetooth controller support is outside the current audit scope.
- Automated builds and telemetry tests do not prove physical controller compatibility, FiveM gameplay behavior, audio attribution accuracy, or real-world latency.
- Telemetry values are technical estimates and must not be presented as authoritative game telemetry unless validated.
- Physical Windows/FiveM tests remain outstanding.

The universal routing policy is documented in [CONTROLLER-COMPATIBILITY.md](CONTROLLER-COMPATIBILITY.md). See [TEST-PLAN.md](TEST-PLAN.md) for manual validation requirements.
