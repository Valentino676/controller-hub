# Controller Hub — USB-first Windows milestone

## Scope

The first hardware milestone intentionally accepts only Sony DualSense (VID `054c`,
PID `0ce6`) and DualSense Edge (VID `054c`, PID `0df2`) on USB. Bluetooth devices
are filtered out rather than shown as supported.

## Implemented in this change

- USB-only HID discovery.
- USB input report `0x01` parser retained for sticks, buttons, analog triggers and battery.
- A zero-initialized USB output report `0x02` builder for classic rumble, mute LED control,
  player LEDs and RGB lightbar.
- Unit tests for report length and byte offsets.

## Not yet hardware-verified / not yet implemented

- Rumble, LED and adaptive-trigger test commands are connected to the UI, but the HID
  output protocol and effects remain experimental until verified on a physical DualSense.
- HID devices are opened for each operation; a persistent low-latency input session is not
  implemented yet, so the current diagnostic polling is not a finished gameplay input path.
- HD audio haptics.
- Touchpad finger coordinates and motion sensor data.
- Virtual XInput/DS4 device, HidHide integration, game detection and automatic profile switch.
- Signed virtual-driver packaging, virtual XInput/DS4 output, game detection and automatic profile switching.
- Production signed updater releases and update rollback testing; the updater foundation exists, but requires the permanent signing key.

## Windows 11 validation

Run on a Windows 11 x64 machine with Rust stable (MSVC), Node 22 and Visual Studio
Build Tools (Desktop development with C++):

```powershell
npm install
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
npm run tauri build -- --no-bundle
```

Use a USB-C data cable. Do not install unsigned drivers or disable Secure Boot / driver
signature enforcement. The USB output report should only be enabled after verifying the
controller's HID interface and confirming the write succeeds.


## Windows CI validation

The normal GitHub Actions workflow runs on Windows x64 and validates the frontend build
and Rust tests using the committed `package-lock.json` and `src-tauri/Cargo.lock`
files. It uses `npm ci` and Cargo's `--locked` mode so dependency versions cannot drift
silently during validation.

This validation workflow does **not** create or upload a Windows installer. Signed
development installers and updater packages are produced only by the separate,
manually triggered development-update workflow. Stable signed packages use the
tag-triggered release workflow.

## USB output implementation (0.1.2 development)

- Added a USB output report builder for report ID `0x02`, with explicit update flags so Off and zero-rumble commands are transmitted intentionally.
- Added product-specific report lengths for DualSense (48 wire bytes) and DualSense Edge (64 wire bytes).
- Added conservative Feedback and Weapon adaptive-trigger presets plus Off.
- Added explicit UI actions for a short rumble test and trigger presets.
- Writes are restricted to Sony DualSense/Edge USB HID gamepad interface (usage page
  `0x01`, usage `0x05`); no Bluetooth output path exists.
- The report layout and output flags are covered by unit tests, but rumble, LEDs and trigger effects still require physical-device validation on Windows.
  Games may overwrite trigger effects; do not run the test while a game is controlling
  the controller. HD audio haptics are not implemented by this classic HID rumble path.
