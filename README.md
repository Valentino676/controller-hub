# Controller Hub

Windows 11 DualSense Controller Hub — development build.

> **Status:** FiveM XInput integration and signed development updater are part of the Dev branch. Automated validation is required before publishing a Dev update. Physical DualSense and in-game FiveM behavior still require manual testing.

## Current development scope
- Tauri 2 + React/TypeScript frontend and Rust backend.
- USB DualSense / DualSense Edge detection and experimental input/output.
- FiveM XInput bridge using the pinned HIDMaestro v2.4.2 backend.
- Elevated helper, named-pipe transport, DualSense USB report forwarding, and virtual Xbox 360 controller mapping.
- Explicit user consent before driver installation; Secure Boot and Windows driver-signature enforcement remain enabled.
- Signed development updates use the dedicated `dev` release channel. Stable updates use the stable release endpoint.

## Validation and limitations
- CI verifies the HIDMaestro archive hash, builds the self-contained helper, runs helper self-tests, frontend build, Rust tests, and Windows installer build.
- Physical controller behavior, latency, disconnect/reconnect, and FiveM gameplay still require manual testing.
- USB only; Bluetooth is not included.
- XInput may show Xbox button prompts. Universal PlayStation glyphs are not guaranteed.
- The development helper is not Authenticode-signed. Do not treat this as a public production release.

## Development
Requires Node.js, Rust stable with the MSVC toolchain, .NET 10 SDK to build the helper, and Tauri 2 Windows prerequisites. End users do not need Visual Studio or a separately installed .NET runtime; the helper is published self-contained.

```powershell
npm ci
npm run tauri dev
```

See `docs/FIVEM-XINPUT.md`, `docs/DRIVER-STRATEGY.md`, and `docs/TEST-PLAN.md`.
