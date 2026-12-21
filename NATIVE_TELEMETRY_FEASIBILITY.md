# Native FiveM Telemetry — Feasibility Assessment

## Executive result

The native values exist, but the official documented access path is through FiveM client scripts/resources. We have not identified a supported standalone Windows API, named pipe, shared-memory feed, localhost endpoint, or external plugin contract that exposes the live client native context to an unrelated companion application.

Therefore, do not implement a process-memory reader, native invoker, injected DLL, runtime hook, or anti-cheat workaround as a substitute. These would cross the game-process boundary without a documented supported contract and could create security, stability, and anti-cheat risks.

## Native values that would be useful

A client resource can obtain values such as:
- Current vehicle / player seat
- Entity speed and velocity
- Current vehicle RPM
- Throttle/brake control values
- Effective handling fields
- Engine/body health and damage-related state

Examples in Cfx.re documentation:
- `GET_ENTITY_SPEED`
- `GET_VEHICLE_CURRENT_RPM`
- `GET_VEHICLE_HANDLING_FLOAT`
- Client native functions are explicitly documented as running in client scripts.

## Access paths evaluated

| Path | Native fidelity | No server permission | Supported / safe status |
|---|---:|---:|---|
| Server-provided client resource | High | No, server must provide/load it | Official documented route |
| User-installed local resource on a connected RP server | Not established | Not established | No supported general mechanism found |
| `localGame` local resource | High in local game | Yes | Local game/singleplayer only; not a solution for a connected RP server |
| ReShade add-on | Low for gameplay state | Potentially local install | Rendering API, not native game-state API; multiplayer/anti-cheat compatibility must be verified |
| Overwolf Game Events | Unknown for FiveM | Potentially | No verified FiveM vehicle event provider found |
| Standalone Windows companion API | None documented | Yes | No supported FiveM native telemetry API found |
| Process memory / injected native invoker / runtime hooks | Potentially high | Technically may appear local | Rejected: unsupported, unsafe, and anti-cheat-sensitive |

## Important runtime distinction

Cfx.re documents a script runtime host interface with an `InvokeNative` method. This is part of the script runtime integration contract, not evidence of a public external companion API. It expects a native context and RAGE native ABI arguments inside the host runtime. Do not treat this as authorization to load an external runtime, inject a DLL, or call the game's native context from Controller Hub.

## Viable architecture

1. Keep the normalized adapter protocol and Haptic Intelligence independent of FiveM.
2. Keep local estimates (audio/HUD/controller) in a separate telemetry tier with explicit confidence/provenance.
3. Define a native-telemetry adapter contract now, but mark it unavailable unless a documented and permitted provider exists.
4. Support an optional server-provided client resource for users/servers that allow it, without making it mandatory.
5. Revisit native direct access only if Cfx.re publishes or confirms a supported client-side companion/plugin API or if a supported third-party provider explicitly documents FiveM telemetry.

## Acceptance criteria for any future native provider

- Publicly documented or explicitly approved by Cfx.re/provider.
- Works on a connected RP server without requiring server-owner changes.
- No injection, process-memory reading/writing, runtime patching, or anti-cheat bypass.
- Exposes sample timestamps and source identity.
- Does not block or alter controller input.
- Has a reliable shutdown/reset path.
- Tested against FiveM updates and common anti-cheat configurations before release.

## References

- Cfx.re: Understanding and Using Native Functions — client natives execute in client scripts.
- Cfx.re: Client Functions — native functions are available in client-side scripting runtimes.
- Cfx.re: GET_VEHICLE_HANDLING_FLOAT — client API set and effective handling data.
- Cfx.re: Script Runtimes — `IScriptHost::InvokeNative` is a runtime-host interface, not an external app API.
- Cfx.re: Introduction to Resources — resources are loaded and managed by FiveM resource infrastructure.
