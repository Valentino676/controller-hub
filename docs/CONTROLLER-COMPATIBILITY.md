# Controller compatibility modes

Controller Hub provides two explicit, persistent controller routing modes. The selected mode is independent of user-editable game profiles and of the FiveM adapter.

## Universal XInput mode (default)

- The mode is enabled by default and stored in `controller_compatibility.json`.
- When a supported DualSense is connected over USB, Controller Hub starts its virtual Xbox/XInput output without requiring a known executable or a per-game profile.
- The virtual controller is available system-wide to games that support XInput. The router no longer gates compatibility on the small GTA/FiveM executable catalogue.
- The physical DualSense is not yet hidden from games while the virtual device is active. Some titles may therefore enumerate both devices or process duplicate input. Until a supported device-masking layer is integrated and validated, use Native DualSense mode for games with native DualSense support.
- Games that do not implement controller input are not given keyboard/mouse emulation; they remain unchanged for this stage.
- The current helper accepts DualSense USB devices. Bluetooth forwarding is not yet implemented and must not be described as supported.

## Native DualSense mode

- Turn Universal XInput mode off in **Profiles → Controller-Kompatibilitätsmodus**.
- Controller Hub stops the virtual XInput helper and leaves the physical DualSense available to the game.
- Native controller support, PlayStation glyphs and game-provided DualSense features can then be used where the game and its platform support them.
- The setting persists across restarts. If helper shutdown fails, the error is surfaced and the app continues trying to stop the owned session safely.

## Haptics in both modes

The Controller Hub haptic evaluator and its HID output worker are separate from the virtual XInput helper. The worker targets the physical DualSense directly, so Controller Hub effects are not architecturally gated on XInput being enabled.

This does **not** yet prove seamless simultaneous mixing with a game's own native DualSense output. Native games may send their own HID output reports, and concurrent report arbitration/priority has not been validated. Do not claim that game-native haptics and Controller Hub effects are already mixed without conflicts until that work and physical testing are complete. The required next step is a shared output policy that preserves native game effects and schedules Controller Hub effects without blocking input.

## FiveM adapter

FiveM telemetry remains an optional game-specific adapter. It is not responsible for deciding whether the universal XInput helper runs.

## Validation still required

- Windows CI and helper self-tests.
- Integrate and validate physical-device masking for Universal XInput mode.
- Physical DualSense USB input/output tests in both modes.
- Verify that native game input is not duplicated when Universal XInput mode is disabled.
- Verify HID output coexistence and define arbitration for native game haptics.
- Bluetooth input/output support.
- Game start, loading transition, crash and clean-exit lifecycle tests.
