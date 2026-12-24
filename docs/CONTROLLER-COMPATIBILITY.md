# Controller compatibility modes

Controller Hub provides two explicit, persistent controller routing modes. The selected mode is independent of user-editable game profiles and of the FiveM adapter.

## Universal XInput mode (default)

- The mode is enabled by default and stored in `controller_compatibility.json`.
- When a supported DualSense is connected over USB, Controller Hub starts its virtual Xbox/XInput output without requiring a known executable or a per-game profile.
- The virtual controller is available system-wide to games that support XInput. The router no longer gates compatibility on the small GTA/FiveM executable catalogue.
- Controller Hub bundles the official Nefarius HidHide 1.5.230 x64 installer and its MIT license. The Updates page provides an explicit **HidHide installieren** action. During Windows CI packaging, the installer is checked for its valid Nefarius Authenticode signature; at runtime, Controller Hub verifies the exact pinned SHA-256 before launching the vendor setup through Windows UAC. The installer is machine-wide; exit codes that require a reboot are reported and compatibility must wait until Windows has restarted.
- Universal XInput startup requires HidHide to be installed and its CLI/driver to be reachable. The helper discovers the connected USB DualSense instance paths, adds only those paths to HidHide's existing deny-list, and whitelists the Controller Hub executable so its HID input/output workers retain access. The virtual Xbox controller is then exposed to games.
- Controller Hub records only the HidHide entries it added and removes those entries when the XInput session stops. Existing user device/application entries are preserved. If HidHide's global cloak is already off but other devices are configured, or inverse cloak is enabled, Controller Hub refuses to change the global setting.
- After changing HidHide, the helper asks Windows PnPUtil to restart only the exact DualSense HID child and USB base-container nodes returned by HidHide's device inventory. It does not restart unrelated devices. If Windows cannot restart a node, the helper reports that the controller must be unplugged and reconnected.
- HidHide cannot block every Raw Input access path. A title using Raw Input may still enumerate the physical controller; such games need separate compatibility validation and must not be advertised as guaranteed duplicate-free.
- DualSense Cross/Circle/Square/Triangle, L1/R1, Options, L3/R3, PS, touchpad click (Xbox View/Back), D-pad, both sticks and analog triggers are mapped. The DualSense microphone-mute control has no equivalent Xbox 360 gamepad button and is not forwarded as an XInput button.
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

- Windows CI, bundled HidHide installer hash/signature verification, and helper self-tests.
- Validate HidHide masking on physical USB DualSense devices, including HID child enumeration, reconnect/re-enumeration, and cleanup after normal and abnormal helper exit.
- Physical DualSense USB input/output tests in both modes, including games that use DirectInput, XInput, and Raw Input.
- Verify that native game input is not duplicated when Universal XInput mode is disabled.
- Verify HID output coexistence and define arbitration for native game haptics.
- Bluetooth input/output support.
- Game start, loading transition, crash and clean-exit lifecycle tests.
