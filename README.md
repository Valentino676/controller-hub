# Controller Hub

Windows 11 DualSense Controller Hub — experimental USB-first development channel.

**Status:** Experimental. The USB DualSense path and FiveM XInput bridge require physical Windows hardware and in-game validation; automated CI alone does not establish compatibility.

## Current milestone
- Tauri 2 + React/TypeScript frontend and Rust backend.
- USB DualSense / DualSense Edge HID detection and a shared input-report worker.
- Preliminary USB input report parsing and tested output-report layout generation.
- Experimental rumble / adaptive-trigger test commands; physical controller behavior remains unverified.
- Experimental FiveM XInput bridge using a bundled, self-contained HIDMaestro helper; USB only.
- Windows CI validation (frontend build and Rust tests) plus a separate signed GitHub Releases workflow.

## Not implemented or verified yet
- The FiveM XInput bridge is not yet confirmed in real gameplay; virtual-device installation and reconnect behavior need manual testing.
- No robust automatic game detection or profile switching.
- Bluetooth is not supported by the FiveM bridge.
- The development helper is not Authenticode-signed; do not treat the integration as production-ready.
- Adaptive triggers and rumble must be treated as experimental until tested on a real DualSense over USB.

## In-app updates

Controller Hub has separate signed development and stable update feeds. The signed development updater uses a key-pair preflight before publishing to the `dev` prerelease. The FiveM build workflow verifies the pinned HIDMaestro archive, builds and self-tests the helper, then packages it with the app. A successful CI build still requires physical USB and in-game FiveM testing. Stable releases remain separate. See `docs/SECURE-UPDATES.md`.

## Development

Requires Node.js, Rust stable with the MSVC toolchain, .NET 10 SDK for the FiveM helper, and the Tauri 2 Windows prerequisites.

```powershell
npm install
npm run tauri dev
```

Builds are intended for Windows x64. See `docs/` for milestone, driver safety, and test plans.

## Safety

Controller Hub will not disable Secure Boot or Windows driver-signature enforcement. FiveM mode asks for explicit consent and Windows UAC before its development helper installs the HIDMaestro driver. This is a machine-wide trust change; read `docs/DRIVER-STRATEGY.md` before enabling it. Secure Boot and Windows driver-signature enforcement remain enabled.
