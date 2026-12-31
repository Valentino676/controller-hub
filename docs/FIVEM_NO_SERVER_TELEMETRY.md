# FiveM telemetry without a server resource

> **Non-negotiable product requirement:** Every FiveM feature intended for ordinary players must work without server-owner/server-admin cooperation. No server.cfg edits, no server-side resource installation, no permission request to the RP server team, and no dependency on a server operator. A server resource may exist only as an optional high-fidelity enhancement; it must never be the sole path or a prerequisite for core FiveM controller functionality.

## Goal and release gate

A normal Controller Hub user must not need server-owner permissions, a server.cfg change, or a resource installed by a roleplay server. The desktop app must continue to work when the server does not cooperate. **This is a release requirement for FiveM support, not merely a nice-to-have or a fallback experiment.** Any feature that cannot meet this constraint must be optional and clearly separated from the server-independent core.

## Verified platform boundary

FiveM exposes game natives such as player/vehicle state to client scripts. Those scripts are delivered and started as FiveM resources. The official resource documentation describes resources as server-managed collections, and the documented `localGame` command loads a local resource only into a single-player local game; it is not a supported way to inject a client resource into an arbitrary multiplayer server session.

Therefore the existing `fivem-resource` adapter cannot be silently re-labelled as a local-only feature. On ordinary multiplayer servers it still requires the server to provide/start that resource. Do not promise otherwise.

## Data-source contract

All candidate sources must be explicit, timestamped, bounded, and independently scored:

1. **Controller Hub's own input path** — may provide the player's physical trigger/axis values only if they are already observed by the app. It must not be used to claim that the player is in a vehicle. Reading must be passive and must never add work to or block the HID forwarding path.
2. **FiveM process loopback audio** — scene-level evidence only. It may estimate engine-like activity, but cannot provide reliable RPM, speed, gear, throttle, brake, or identify which vehicle produced a sound.
3. **HUD evidence (future, opt-in)** — possible corroboration for supported HUD layouts only. OCR must never be treated as proof of driver-seat identity by itself. Custom RP HUDs and occlusion make a universal fixed layout impossible.
4. **Static GTA vehicle references** — priors for a candidate vehicle only; never live telemetry or proof of the user's current vehicle.
5. **Official FiveM client resource telemetry** — authoritative when available, but remains an optional integration and must not be required for the no-server mode.

## Safe no-server mode: staged implementation

### Stage 1 — passive diagnostics

Expose the actual source state in the app: process detected, audio capture state, controller input availability, source age/confidence, and the exact reason self-vehicle haptics are gated. No invented pedal or vehicle values.

### Stage 2 — explicit local driving session

**Prototype implemented on this feature branch:**

- A visible, explicit "Ich fahre – Fahrassistenz aktivieren" control is available in the FiveM telemetry panel.
- It requires FiveM running, a connected USB DualSense, and Haptic Intelligence enabled.
- R2 input is mapped to accelerator resistance; L2 input is mapped to brake resistance. Output is scaled by the existing haptic intensity.
- Input reports are handed off with a bounded, non-blocking `try_send` to a separate worker. No calculations or output writes run on the HID input hot path.
- The worker sends only changed values and resets both triggers when disabled, when input becomes stale (>150 ms), when haptics are disabled, or when the input worker disconnects.
- FiveM telemetry shutdown and the app's close action explicitly disable the assist mode.

This is deliberately a **manual assisted mode**, not native telemetry. It does not know whether the user is actually in a vehicle, does not identify the driver seat, and does not infer RPM, speed, gear, throttle or brake from audio. The R2/L2 mapping is fixed in this first prototype; profile-based remapping is future work.

**Not yet verified:** Windows CI/build, real DualSense adaptive-trigger output, perceived progressive resistance, and behavior under actual FiveM gameplay. Do not mark the feature production-ready until these tests pass.

The mode must fail closed on game exit, controller disconnect, stale input, haptic master-off, or loss of the user's explicit driving-session state. It must reset both triggers immediately. No background polling beyond the existing bounded workers.

### Stage 3 — optional corroboration

Add low-cost, opt-in HUD recognition only for explicitly supported layouts, with visible confidence and calibration. It can corroborate a manually armed drive session; it cannot silently unlock self-learning or claim universal compatibility. Do not capture/store raw screenshots by default.

### Stage 4 — per-game adapter interface

Keep the existing versioned adapter contract for games that expose a supported client API/plugin. Each adapter declares capabilities and provenance. The universal fusion layer must distinguish authoritative game telemetry from inferred/assisted signals. No process-memory scraping, DLL injection, hooks, anti-cheat bypass, or server-event abuse.

## Acceptance criteria

- **Mandatory:** Core FiveM controller functionality works on ordinary multiplayer servers without server-owner/admin changes, server.cfg edits, or server-side resource installation.
- No-server mode is labelled as assisted/inferred, never as native/authoritative telemetry.
- No false claim of RPM, speed, gear, throttle, brake, or self-vehicle identity from mixed audio.
- Adaptive triggers respond progressively to configured controller input only while the user has explicitly armed driving mode.
- Both triggers reset on every exit/disconnect/stale-data/error path.
- HID input forwarding latency and the existing automatic FiveM detection are unchanged.
- CPU/RAM cost is measured; inference is event-driven and bounded.
- The existing server-resource adapter remains optional and may provide higher-fidelity telemetry when present.

## Important limitation

There is no documented, supported desktop API in the reviewed FiveM client documentation that lets an unrelated external process query arbitrary live client natives from a multiplayer session. The no-server solution must therefore be an honest assisted/inference mode unless Cfx exposes a supported local telemetry interface. Do not work around this limitation with undocumented memory access or injection.
