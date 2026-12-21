# Local Game Telemetry — FiveM Feasibility and Prototype Plan

## Goal

Provide useful FiveM vehicle telemetry to Controller Hub without requiring server-owner permissions, a server-side resource, ReShade, game-memory reads, DLL injection, process modification, or anti-cheat bypasses.

This document describes a staged local-only prototype. It is not a claim that full-fidelity FiveM telemetry is already available.

## Findings

### Supported local signals

1. **Controller input (already local):** Controller Hub can use its own DualSense input path for trigger position and other physical inputs. These are player inputs, not authoritative game telemetry.
2. **Per-process audio capture:** Windows process loopback can capture audio rendered by a selected process tree, using `ActivateAudioInterfaceAsync` and `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`. Microsoft documents a minimum supported client of Windows 10 build 20348. This gives us FiveM/GTA audio without recording unrelated system audio when process selection works.
3. **Window capture:** A future Windows Graphics Capture adapter can inspect only the selected game window. It must be opt-in, rate-limited, crop-based, and stopped when the game is not focused or the user disables it.
4. **OCR / HUD recognition:** A configurable region-of-interest detector may estimate speed and RPM from visible dashboard/HUD text or needle position. This is a visual estimate, not a native game value; custom HUDs, motion blur, resolution, scaling, and vehicle layouts can make it unavailable or inaccurate.
5. **Game/process lifecycle:** Detecting the FiveM/GTA process and window can activate/deactivate local adapters, but process presence alone does not reveal vehicle state.

### Not currently established

- No supported public external FiveM API has been established that exposes live client natives to a standalone Windows app.
- FiveM client natives such as vehicle, control, speed, RPM, and handling functions are available to client scripts/resources. That does not make them callable from Controller Hub without a loaded client resource.
- Overwolf's game-events API is game-specific. GTA V/FiveM event coverage for vehicle telemetry has not been verified; do not make it a dependency until a concrete provider/event list is confirmed.
- Screen/audio analysis cannot reliably reconstruct all native values (handling fields, damage state, traction, exact throttle/brake) for every server and custom HUD.

## Proposed architecture

```
FiveM process/window
  ├─ Process lifecycle detector
  ├─ Per-process WASAPI loopback capture
  │    └─ audio feature extractor (RMS, spectral bands, periodicity)
  └─ Optional user-configured window capture
       └─ HUD ROI / OCR / gauge estimator
                  |
                  v
       Local Telemetry Fusion
       - timestamp every sample
       - source + confidence + freshness
       - reject stale/contradictory samples
       - never invent missing values
                  |
                  v
       Normalized Game Adapter Protocol
                  |
                  v
       Haptic Intelligence -> DualSense output
```

## Prototype phases

### Phase 0 — Safety and performance boundaries

- Keep all new work on a feature branch; do not modify `main`.
- Do not merge the existing FiveM server-resource-dependent PR as the no-server solution.
- No process memory reads, code injection, game hooks, anti-cheat tampering, or server modifications.
- Capture only after explicit user opt-in and only from the selected game process/window.
- No audio/video is saved by default. Process data in memory and discard immediately.
- No capture or OCR work on the controller USB input thread.
- Stop all inferred vehicle effects when telemetry becomes stale or confidence falls below threshold.

### Phase 1 — Audio feasibility

- Detect the FiveM/GTA process and PID.
- Prototype Windows process-loopback capture for that process tree.
- Compute lightweight rolling features (RMS/envelope, spectral centroid/bands, dominant periodicity) on a dedicated low-priority worker.
- Do not claim RPM from audio until it is calibrated against known engine states and tested across multiple vehicles and custom sound packs.
- Benchmark CPU, memory, capture latency, and impact on controller report timing.

### Phase 2 — Visual feasibility

- Capture the game window only with user permission.
- Allow user to select/crop dashboard regions rather than assuming a fixed HUD.
- Start with OCR for digital speed/RPM. Add analog gauge estimation only if the UI is stable.
- Use low capture frequency and adaptive sampling; never capture every rendered frame.
- Return an unavailable/low-confidence state for unsupported HUDs instead of guessing.

### Phase 3 — Fusion and haptic mapping

- Define normalized telemetry fields with provenance and confidence, e.g. `speed_estimate`, `rpm_estimate`, `engine_load_estimate`, `throttle_input`, `brake_input`.
- Keep estimates distinct from native/authoritative values.
- Only map signals with adequate confidence to haptics.
- Use a watchdog to reset adaptive triggers and stop rumble on stale data, adapter exit, focus loss, or game exit.

### Phase 4 — Optional official integrations

- Re-evaluate Overwolf or any future documented FiveM integration only after verifying a specific supported event/provider and its terms.
- A true client-resource adapter may remain an optional higher-fidelity path for servers that permit it, never a prerequisite for the user's desired no-server setup.

## Initial success criteria

- Controller input report timing is unchanged within measurement noise while telemetry runs.
- Capture is opt-in and can be stopped immediately.
- No video/audio files are written by default.
- Game-specific audio is isolated to the FiveM/GTA process tree where Windows supports it.
- Estimates expose confidence and freshness; unsupported values remain unavailable.
- Adaptive triggers reset safely after stale telemetry.
- The prototype does not claim exact handling, throttle, brake, or damage data unless sourced from a verified native interface.

## References

- Microsoft: Application loopback audio capture sample — process-scoped audio capture.
- Microsoft: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS — process ID and include/exclude process-tree modes.
- Microsoft: Loopback recording / WASAPI — endpoint audio capture model.
- Cfx.re native reference: GetVehicleHandlingFloat — effective handling values exposed to client scripts.
- Cfx.re native reference: GetEntitySpeed — entity speed native.
- Overwolf developer docs: Game Events API — events are specific to supported games and declared features.
