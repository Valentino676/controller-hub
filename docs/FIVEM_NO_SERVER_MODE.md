# FiveM without server-side installation

## Supported baseline

Controller Hub's local FiveM mode must not require a FiveM server resource,
server.cfg edits, server-owner permissions, process memory access, DLL
injection, game hooks or anti-cheat bypasses.

The local baseline is process-scoped Windows audio loopback against the FiveM
GTA process tree. It runs on its own low-priority worker with bounded buffering.
The estimator may infer coarse engine/audio activity and load trends. It must
not label those estimates as actual RPM, speed, gear, throttle or brake values.

## Optional high-fidelity adapter

The `fivem-resource` folder is an optional path for servers where an owner/admin
can install a client resource. It supplies authoritative client-side throttle,
brake and damage events through the localhost event bridge. Users without
server permissions skip it; no core UI or startup flow may block on its
presence.

## Local input is not game telemetry

DualSense R2/L2 HID values describe the user's physical trigger positions.
They may correlate with vehicle controls when the game is configured that way,
but they do not prove that the game accepted those controls or that the player
is driving. They must never be silently relabelled as game throttle/brake data.

A future local-input fallback may be offered as a separately named, explicitly
opt-in control-feel mode. It must be isolated from the HID input hot path,
must never feed adaptive output reports back into input parsing, and must reset
on controller disconnect, stale input, mode exit or Haptic Intelligence off.

## Source priority and fail-safe behavior

1. Supported native game telemetry / SDK / official local interface.
2. Optional game adapter with validated event schema and heartbeat.
3. Local HUD/OCR signals where available, with confidence and freshness.
4. Process-scoped audio as a coarse fallback only.

All sources should normalize into the shared telemetry model with source,
timestamp, confidence and freshness. Prefer higher-authority fresh samples;
reject stale or contradictory samples. Never fabricate missing pedal values.
If no valid source remains, clear adaptive trigger effects.

## Performance boundaries

- Never block controller input reads on audio, OCR, telemetry parsing or learning.
- Keep audio capture low priority, bounded and drop-on-backpressure.
- Keep expensive learning/classification off the HID worker.
- Use bounded sample history and avoid unbounded queues or per-report allocations.
