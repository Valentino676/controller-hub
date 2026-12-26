# Controller compatibility modes

Controller Hub provides two explicit, persistent controller routing modes. The selected mode is independent of user-editable game profiles and of the FiveM adapter.

## Universal XInput mode (default)

- The mode is enabled by default and stored in `controller_compatibility.json`.
- When a supported DualSense is connected over USB, Controller Hub starts its virtual Xbox/XInput output without requiring a known executable or a per-game profile.
- The virtual controller is available system-wide to games that support XInput. The router no longer gates compatibility on the small GTA/FiveM executable catalogue.
- Controller Hub bundles the official Nefarius HidHide 1.5.230 x64 installer and its MIT license. The Updates page provides an explicit **HidHide installieren** action. During Windows CI packaging, the installer is checked for its valid Nefarius Authenticode signature; at runtime, Controller Hub verifies the exact pinned SHA-256 before launching the vendor setup through Windows UAC. The installer is machine-wide; exit codes that require a reboot are reported and compatibility must wait until Windows has restarted.
- Universal XInput startup requires HidHide to be installed and its CLI/driver to be reachable. The helper discovers the connected USB DualSense instance paths, adds only those paths to HidHide's existing deny-list, and whitelists the Controller Hub executable so its HID input/output workers retain access. The virtual Xbox controller is then exposed to games.
- Routing uses verified executable entries plus explicit user game-profile preferences. A verified native DualSense entry suppresses virtual XInput; a verified generic/XInput entry selects compatibility. For an unlisted executable with a matching user profile, **Kompatibilitätsmodus** explicitly opts into XInput, while **Native Unterstützung bevorzugen** fails closed and suppresses XInput until native support is verified. If multiple recognized games require conflicting routes, XInput is stopped rather than choosing a route based on process-list order.
- The built-in catalogue is currently incomplete: `GTA5_Enhanced.exe` is the one verified native DualSense entry and suppresses virtual XInput; `GTAIV.exe`, `GTAIV_EFLC.exe`, and `GTA5.exe` have generic XInput entries. FiveM-specific process identification is owned by the optional telemetry adapter and is not part of this catalogue. Other executables remain unknown. Unprofiled, unlisted games still follow the global Universal XInput setting; users should switch to Native DualSense or create an explicit game profile when a title's input path is unknown. Duplicate-free behavior cannot be guaranteed for every unknown title, especially Raw Input games.
- If the helper exits unexpectedly, Controller Hub retains the HidHide recovery record. On the next app start, a dedicated elevated `--restore-hidhide` helper mode removes only the recorded entries; it does not require a connected controller. Device-stack restart is skipped for devnodes that are no longer present, so unplugged controllers do not block recovery. A remaining recovery file means restoration is still unconfirmed and a new XInput session must not start.
- Controller Hub records only the HidHide entries it added and removes those entries when the XInput session stops. Existing user device/application entries are preserved. If HidHide's global cloak is already off but other devices are configured, or inverse cloak is enabled, Controller Hub refuses to change the global setting.
- After changing HidHide, the helper validates device instance paths against the supported Sony DualSense USB/HID VID/PID patterns, ignores arbitrary XUSB companion paths, and asks PnPUtil to restart only validated HID child and USB base-container nodes. It checks that every previously present target node re-enumerates. A successful PnP re-enumeration confirms device presence only; it does not prove that every user-mode application can open the controller.
- HidHide cannot block every Raw Input access path. A title using Raw Input may still enumerate the physical controller; such games need separate compatibility validation and must not be advertised as guaranteed duplicate-free.
- DualSense Create maps to Xbox View/Back. Touchpad click is deliberately not mapped to View, so pressing both controls cannot create duplicate Back input. Cross/Circle/Square/Triangle, L1/R1, Options, L3/R3, PS, D-pad, both sticks and analog triggers are mapped. The microphone-mute control has no equivalent Xbox 360 gamepad button.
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
- Exercise crash recovery with forced helper termination, unplugged controller, and Windows restart; verify the UI's pending/restored status against HidHide's actual device list. Recovery status distinguishes removed Controller Hub rules from verified PnP re-enumeration and does not claim user-mode visibility.
- Validate HidHide masking on physical USB DualSense devices, including HID child enumeration, reconnect/re-enumeration, and cleanup after normal and abnormal helper exit.
- Physical DualSense USB input/output tests in both modes, including games that use DirectInput, XInput, and Raw Input.
- Verify that native game input is not duplicated when Universal XInput mode is disabled.
- Game-originated XInput rumble is now relayed from HIDMaestro's `OutputReceived` callback through the helper pipe to the physical DualSense output worker. The protocol and software path have automated tests, but actual game rumble, timing, disconnect behavior and coexistence with native game output still require physical USB validation.
- Verify HID output coexistence and define arbitration for native game haptics.
- Bluetooth input/output support.
- Game start, loading transition, crash and clean-exit lifecycle tests.
