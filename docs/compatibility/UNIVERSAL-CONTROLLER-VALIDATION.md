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

The manual diagnostic currently reports:
- Known companion processes as process advisories only.
- Steam Virtual Gamepad presence through its Raw Input VID/PID.
- Generic HID joystick/gamepad usages as unclassified device presence.
- SetupAPI service/hardware-ID matches for ViGEmBus, reWASD, SCP Virtual Bus and vJoy.
- Windows XInput user-slot visibility and short state-change sampling.

The new SetupAPI inventory does **not** classify HidHide or HIDMaestro. Their existing integrations are separate and remain in the XInput helper lifecycle:
- HidHide uses the existing official CLI integration, protected recovery journal, application allowlisting and restoration logic.
- HIDMaestro uses the existing SDK/helper integration and its explicit driver lifecycle.

The diagnostic inventory must not duplicate those integrations using guessed service names or hardware identifiers. Process presence, driver/device presence, XInput API visibility and active input delivery remain separate evidence levels.

### 1. Broader device inventory

Remaining work:
- Add further virtual controller drivers only from verified vendor/service/hardware identifiers.
- Validate existing identifiers on real installations.
- Distinguish device instance presence from active virtual gamepad presence.
- Keep unknown devices visible as unclassified evidence, never as a confirmed conflict.
- Treat missing registry properties as unknown; do not silently infer that a device is absent.

### 2. Live virtual input delivery

The existing DualSense receive and pipe-write counters measure upstream input and transport only. They are not proof that Windows exposes a changing virtual XInput state.

Required next stage:
- Add a bounded, manual Windows input observation while a Controller Hub virtual-output session is active.
- Record baseline and changing state observations with a short timeout and no raw input persistence.
- Separate "XInput slot/device visible", "state changed during controlled input", and "game consumed input".
- Do not use a fixed slot assumption; inspect all supported user slots and identify ambiguous/multiple devices.
- Stop observation immediately when the virtual-output session ends.
- Never claim game consumption from an XInput API read.

### 3. Steam Input per-game evidence

A Steam process in the ancestry chain is only a launch-path hint. A Steam virtual gamepad in Raw Input is only a device-presence hint.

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
- virtual input delivery has an OS-visible state-change observation, or the limitation is explicitly scoped and the feature remains labelled as unverified;
- Steam Input remains fail-closed/unknown where no authoritative per-game evidence exists;
- hardware matrix results are recorded, with unsupported combinations explicitly marked unsupported rather than passed.

FiveM-specific adapters and telemetry remain outside this PR. The separately tracked XInput Named-Pipe lifecycle issue is not part of this validation scope.
