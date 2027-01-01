# Universal Controller Compatibility – Validation Plan

This document is the acceptance checklist for PR #67. It separates automated evidence from observations that require a Windows machine, installed drivers, a physical DualSense, or a real game.

## Evidence levels

| Level | What is proven | What it does not prove |
|---|---|---|
| Process advisory | A known companion process is running | A driver is installed or a virtual controller is producing reports |
| Device / bus presence | Windows reports a matching device instance or HID usage | That the device is virtual, currently sending changing input, or assigned to a game |
| Controller Hub input | Controller Hub receives fresh DualSense HID reports | That the virtual XInput device receives them |
| Pipe transport | Controller Hub writes reports to its authenticated helper pipe | That Windows exposes a working XInput device |
| OS-visible virtual input | A supported Windows input API can read the virtual device and its state changes during a controlled button/axis test | That a particular game consumes the device |
| Game-session consumption | A controlled in-game test observes the expected input | That every game or configuration behaves identically |

Never collapse these levels into a single "controller detected" or "working" status.

## Automated checks

- [ ] Rust tests pass for every supported feature set.
- [ ] Windows-target build compiles the Raw Input and SetupAPI inventory.
- [ ] Frontend build and TypeScript checks pass.
- [ ] Existing fail-closed routing and process-identity regression tests pass.
- [ ] Device classifier tests cover Steam Virtual Gamepad, ViGEmBus, reWASD, SCP Virtual Bus, vJoy, generic HID usage, and non-virtual physical DualSense identifiers.
- [ ] Incomplete enumeration is surfaced as incomplete; it must not be reported as "no conflicts".
- [ ] Manual output-proof protocol validates request generations, verifies the active HIDMaestro XUSB companion PnP node, accepts only a unique XInput slot and neutralizes the virtual controller on completion.
- [ ] No diagnostic scan changes drivers, processes, device state, HidHide configuration, or game profiles.

## Windows hardware matrix

Record the Windows build, Controller Hub commit, driver version, connection mode, and test date for every run. Do not mark a row passed without observed evidence.

| Scenario | Setup | Required observations | Result |
|---|---|---|---|
| DualSense USB baseline | One physical DualSense over USB; no virtual controller software | Device identity, fresh input reports, buttons/sticks/triggers, disconnect/reconnect | NOT RUN |
| DualSense Bluetooth | One physical DualSense over Bluetooth | Device identity, report freshness, reconnect and battery behaviour | NOT RUN |
| Steam Input disabled | Steam game launched with Steam Input disabled for that title | Steam process ancestry, virtual device presence, OS-visible XInput state, in-game input | NOT RUN |
| Steam Input enabled | Same game with Steam Input enabled | Same observations; compare virtual devices and input state without assuming Steam Input from process ancestry | NOT RUN |
| ViGEmBus | Supported virtual device created by a known ViGEm consumer | Driver/bus presence, virtual device presence, changing OS-visible state, in-game input | NOT RUN |
| reWASD | reWASD virtual output enabled and disabled in separate runs | Process advisory vs device evidence vs changing OS-visible state | NOT RUN |
| DS4Windows | Test each available output driver mode separately | Process advisory, selected driver presence, virtual device state, in-game input | NOT RUN |
| BetterJoy | Test with a supported controller and active virtual output | Process advisory, driver evidence, virtual device state, in-game input | NOT RUN |
| SCP Virtual Bus | Driver installed and virtual output enabled | Service/device presence and OS-visible changing state | NOT RUN |
| vJoy | vJoy device enabled | Device presence and changing joystick state; do not classify it as XInput without a separate XInput observation | NOT RUN |
| HIDMaestro USB/IP | HIDMaestro virtual controller created with USB/IP backend | Validate the existing HIDMaestro helper/driver lifecycle and observe the actual OS-visible device and changing state; do not infer HIDMaestro from generic USB/IP identifiers | NOT RUN |
| Multiple devices | Physical DualSense plus at least one virtual controller | No accidental device conflation; deterministic routing and clear diagnostics | NOT RUN |
| Failure / recovery | Unplug, disable virtual output, restart app, then reconnect | Stale state cleared; no false positive; no automatic destructive recovery | NOT RUN |

## Current implementation boundaries

### Process and device inventory

The runtime application inventory is collected from a complete Toolhelp process snapshot and does not use saved game profiles as an allowlist. It reports process identity (PID and executable) separately from application classification and controller capability. Until a trustworthy application catalogue or provider exists, the classification is explicitly `unknown_application` and controller capability is `unknown`; a process name is not treated as a recognized game or as API evidence.

The manual diagnostic currently reports:
- Known companion processes as process advisories only.
- Steam Virtual Gamepad presence through its Raw Input VID/PID.
- Generic HID joystick/gamepad usages as unclassified device presence.
- SetupAPI service/hardware-ID matches for ViGEmBus, reWASD, SCP Virtual Bus and vJoy.
- Windows XInput user-slot visibility and short state-change sampling.

The new SetupAPI inventory does **not** classify HidHide or HIDMaestro. Their existing integrations are separate and remain in the XInput helper lifecycle:
- HidHide uses the existing official CLI integration, protected recovery journal, application allowlisting and restoration logic.
- HIDMaestro uses the existing SDK/helper integration and its explicit driver lifecycle.

The diagnostic inventory must not duplicate those integrations using guessed service names or hardware identifiers. Process presence, application classification, controller-capability evidence, driver/device presence, XInput API visibility and active input delivery remain separate evidence levels. Profile preferences never count as technical capability evidence and cannot authorize automatic XInput.

### 1. Broader device inventory

Remaining work:
- Add further virtual controller drivers only from verified vendor/service/hardware identifiers.
- Validate existing identifiers on real installations.
- Distinguish device instance presence from active virtual gamepad presence.
- Keep unknown devices visible as unclassified evidence, never as a confirmed conflict.
- Treat missing registry properties as unknown; do not silently infer that a device is absent.

### 2. Live virtual input delivery

A manual, user-confirmed output challenge is now implemented in the elevated HIDMaestro helper:
- The user must explicitly trigger it from the Controller Hub conflict-check panel while a compatibility session is running.
- The UI warns that a short synthetic A/B/X sequence is sent to the virtual controller and must not be run during active gameplay.
- The helper reads the active HIDMaestro controller's public `TransportIndex` and derives the XUSB companion instance ID used by the pinned HIDMaestro.Core 2.4.2 `xbox-360-wired` profile (`SWD\HIDMAESTRO\HM_<transport-index>`). It verifies through Configuration Manager that this exact PnP node exists, is started, and has no `DN_HAS_PROBLEM` flag before the challenge; it repeats the check before reporting success.
- The helper submits the sequence through that same HIDMaestro controller instance, then queries all four Windows XInput user slots from the helper process.
- One slot must match the complete A/B/X sequence in order. Zero matches is a failed proof; multiple matching slots are ambiguous and fail closed.
- The virtual controller is returned to neutral in a finally path, including timeout/error paths.
- The Rust bridge pauses forwarding live HID reports while the short challenge runs, preventing a backlog of queued controller input.
- The request/response is generation-tagged; late responses cannot satisfy a later diagnostic request.

This combines two separate observations: the exact HIDMaestro XUSB companion PnP node is present and started, and a controlled state sequence submitted through the corresponding active HIDMaestro controller is visible through one unique Windows XInput slot. The XInput API itself does not return the PnP instance ID for a user slot, so the slot-to-device relation is a controlled temporal correlation, not a direct API-provided identity mapping. Middleware that mirrors the same output can still create ambiguity; multiple matching slots fail closed. The test also does not prove that a particular game consumes the slot.

Remaining validation:
- Run the challenge on real Windows hardware with the HIDMaestro driver installed.
- Verify that the challenge is observed on exactly one slot in a clean configuration and fails safely when output is disabled or the driver is unavailable.
- Repeat with competing middleware enabled to confirm that multiple/mirrored slots are reported as ambiguous rather than attributed to Controller Hub.
- Keep the user warning and manual-only invocation; never run the synthetic challenge automatically at startup or during game routing.
- Continue to separate "XInput slot/device visible", "state changed during controlled input", and "game consumed input".

### 3. Steam Input per-game evidence

A Steam process in the ancestry chain is only a launch-path hint. A Steam virtual gamepad in Raw Input is only a device-presence hint.

The official Steamworks `ISteamInput::GetSessionInputConfigurationSettings` API reports the effective controller-configuration settings for the calling game's Steam Input session, and `SteamInputConfigurationLoaded_t` reports configuration-load events. These are game-side Steamworks APIs: Controller Hub cannot call them inside an arbitrary third-party game process. They can provide authoritative evidence only when the game itself (or an explicitly installed, supported game-side integration) exposes the result. See the [ISteamInput API reference](https://partner.steamgames.com/doc/api/ISteamInput) and [Steam Input developer guide](https://partner.steamgames.com/doc/features/steam_controller/getting_started_for_devs).

Required next stage:
- Correlate a configured game profile with a Steam AppID and an observed launch session where reliable launch metadata exists.
- Represent Steam Input state as UNKNOWN unless a supported authoritative signal is available.
- Do not infer the per-game Steam Input toggle from undocumented config parsing, process ancestry, or the presence of a Steam virtual device.
- If authoritative per-game activation cannot be obtained outside the game process, document that limitation and provide an explicit user-visible diagnostic instead of fabricating certainty.

### 4. Physical validation

The matrix above requires actual Windows hardware and installed third-party software. CI cannot execute these tests. Results must be attached to this PR with environment details and logs that exclude device serial numbers, account identifiers, and other unnecessary personal data.

## Release gate

PR #67 is not complete until:
- automated checks are green on the latest head;
- Windows device inventory has been validated against real installations;
- the manual output challenge has been exercised on real Windows hardware and its clean, unavailable-driver and competing-middleware outcomes are recorded; game consumption remains a separate claim;
- Steam Input remains fail-closed/unknown where no authoritative per-game evidence exists;
- hardware matrix results are recorded, with unsupported combinations explicitly marked unsupported rather than passed.

FiveM-specific adapters and telemetry remain outside this PR. The separately tracked XInput Named-Pipe lifecycle issue is not part of this validation scope.
