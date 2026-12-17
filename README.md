# Controller Hub

Windows 11 DualSense Controller Hub — USB-first development build (v0.1.2).

> **Status:** The FiveM XInput bridge is implemented on the development branch and passes automated build checks. It has not yet been verified with a physical DualSense or inside FiveM.

## Current milestone
- Tauri 2 + React/TypeScript frontend and Rust backend.
- USB DualSense / DualSense Edge HID detection and preliminary input report parsing.
- Experimental rumble / adaptive-trigger test commands; hardware behavior remains unverified.
- HIDMaestro v2.4.2 pinned as the virtual Xbox 360 / XInput backend.
- FiveM bridge: elevated helper, named-pipe transport, USB DualSense report forwarding, XInput mapping, start/stop controls, and a driver-removal entry point.
- Windows CI builds the self-contained helper, runs its parser self-tests, runs Rust tests, builds the frontend, and produces an NSIS installer.

## Important limitations
- Physical DualSense and FiveM gameplay testing is still required. Automated CI cannot verify input latency, game recognition, duplicate input, or button behavior on the user's PC.
- First use requires explicit consent and UAC elevation. HIDMaestro installs a locally trusted self-signed certificate into Windows certificate stores and deploys its driver packages. Windows may show an unknown-publisher UAC prompt for the unsigned helper.
- The HIDMaestro driver is shared with other applications that use HIDMaestro. Its uninstaller can affect those applications and will refuse removal while another HIDMaestro program is running.
- Secure Boot and Windows driver-signature enforcement are never disabled.
- USB only; Bluetooth is not included in this milestone.
- No universal PlayStation glyph guarantee: XInput devices may show Xbox prompts in games.

## In-app updates
The Tauri updater foundation is prepared, but signed update distribution remains disabled until the permanent updater key is configured and a release is verified. See `docs/SECURE-UPDATES.md`.

## Development
Requires Node.js, Rust stable with the MSVC toolchain, .NET 10 SDK for building the helper, and the Tauri 2 Windows prerequisites. End users do not need Visual Studio or a separately installed .NET runtime; the helper is published self-contained.

```powershell
npm install
npm run tauri dev
```

See `docs/FIVEM-XINPUT.md` for driver consent, setup, removal, and the hardware test procedure.
