# FiveM adapter and universal XInput

## Architecture

FiveM is an adapter, not a controller backend. The controller path is shared:

```text
DualSense USB
    -> Controller Core
    -> Universal XInput backend
    -> one virtual Xbox controller
    -> FiveM Legacy / other XInput games

FiveM process adapter
    -> identifies FiveM_b*_GTAProcess.exe
    -> maps the process to the shared GTA V profile
    -> reports verified generic-gamepad capability to universal routing
```

The universal controller core does not contain FiveM executable names or FiveM-specific routing branches. The adapter owns the FiveM process signature and publishes a neutral adapter-process match (executable identity, shared profile ID and verified input capability). Universal detection resolves that match through the same profile and compatibility decision path used by other games.

The adapter does not implement, start, stop, or own a second XInput backend. It never creates a virtual device. All DualSense input, button/axis mapping, trigger conversion, virtual-controller output, game-rumble forwarding and helper lifecycle remain in the universal controller stack.

## Feature boundaries

- `xinput-compatibility`: universal XInput backend.
- `fivem-adapter`: FiveM process identification and neutral routing integration; does not require FiveM telemetry.
- `fivem-telemetry`: optional FiveM vehicle/audio telemetry and learning; enables `fivem-adapter` but does not replace or fork universal controller output.

The adapter recognizes only the actual build-specific game process `FiveM_b*_GTAProcess.exe`. The launcher `FiveM.exe` is not a game session. The adapter maps the detected process to the shared `gta-v` profile; the universal profile itself contains only GTA executable names and no FiveM-specific matcher.

If a legacy saved profile still contains the old FiveM executable pattern, the routing layer deduplicates that same process against the adapter match rather than treating it as a second active game. If a separate game context is active at the same time and profile settings could conflict, routing fails closed instead of arbitrarily selecting a profile.

## Input and device expectations

- Connect one supported DualSense or DualSense Edge over USB for the current virtual XInput path.
- Install/enable the required virtual-controller backend and HidHide components through the explicit Controller Hub driver workflow.
- FiveM Legacy should see one Xbox-compatible virtual controller, not both the physical DualSense and virtual device.
- Input must remain independent from optional telemetry, HUD capture, OCR and audio analysis.
- Process matching must not classify the FiveM launcher as the game process.

## Telemetry

The optional telemetry runtime consumes the process identity supplied by the adapter, including PID and process start time. It remains separate from the universal XInput output path. Audio capture requires explicit per-profile consent. Telemetry stop resets adaptive-trigger input and reports reset and shutdown failures rather than silently claiming success.

## Build and validation

The Windows integration workflow tests:
- universal XInput without FiveM telemetry;
- FiveM adapter through the telemetry feature;
- combined universal XInput and FiveM telemetry features;
- a non-publishing Windows installer with the combined feature set.

Physical Windows 11 / FiveM Legacy validation is still required for USB input, single virtual-device visibility, buttons, axes, triggers, rumble, reconnect/recovery and sustained-play latency. CI success alone does not prove hardware behavior.

## Server-free local drive assist and HUD context

The FiveM adapter remains process-only and never owns a controller output backend. The universal XInput core remains the only virtual Xbox-controller path.

The optional local drive-assist mode is a separate, explicitly armed physical DualSense feature:
- R2 input is mapped to accelerator trigger resistance; L2 input to brake resistance.
- HID reports are handed to an isolated worker through a capacity-one non-blocking channel. No calculations or output writes are performed on the HID report hot path.
- The worker emits only changed trigger values, uses the configured Haptic Intelligence intensity, and resets both triggers on stale input, disconnect, haptics-off, mode-off, FiveM shutdown, and application/update shutdown.
- While this mode is armed, it is the sole writer for vehicle-trigger output; native telemetry cannot race it with a second trigger command.
- This is manual assistance only. It does not identify the driver seat or infer authoritative vehicle state, and it requires no server resource or server-admin permission.

Optional HUD capture is a manual, consent-gated single-frame operation:
- Capture is limited to the verified FiveM GTA process identity and fails closed if the process identity changes or multiple matching windows are found.
- Windows Graphics Capture keeps the system capture border enabled. Frames stay in memory, are downscaled to a bounded 1080p / 8 MiB budget, and are not written to disk.
- OCR contributes read-only speed/RPM/gear context at low confidence. It never supplies throttle/brake values, proves driver identity, authorizes self-learning, or enables adaptive triggers.
- Consent defaults to deny, is persisted locally, can be revoked immediately, and is checked again after capture and OCR.
- **Known packaging limitation:** Microsoft documents Windows.Media.Ocr as supported for desktop apps with Package Identity. The current NSIS build is unpackaged, so OCR initialization may fail until an MSIX/package-identity build or an alternative OCR backend is provided. HUD capture itself remains a separately testable component.

Neither local drive assist nor HUD OCR changes the universal XInput architecture or creates a second virtual controller.

## Universal game intelligence boundary

The HUD capture implementation described above is currently FiveM-scoped. It is not yet the universal fallback for games without native telemetry. The required cross-game architecture, including trusted process resolution, generic consent, HUD layout profiles, source-aware fusion, Haptic Intelligence and Learning Engine integration, is specified in [UNIVERSAL_GAME_INTELLIGENCE.md](UNIVERSAL_GAME_INTELLIGENCE.md).

FiveM remains a specialized source adapter: its verified native vehicle events and any permitted HUD/audio context must feed the shared intelligence contract. The universal Learning Engine must learn from accepted event metadata and completed haptic outcomes, not raw screenshots or audio. The current specialized vehicle-learning store is not a substitute for that shared integration.

Until the generic capture path and shared learning/haptic path meet the acceptance criteria in that specification, universal HUD fallback and full FiveM-to-universal-learning integration are not release claims.
