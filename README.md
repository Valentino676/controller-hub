# Controller Hub

Windows 11 DualSense Controller Hub — USB-first development scaffold (v0.1.2).

> **Status:** experimental, not yet validated on Windows hardware. This repository is a development scaffold, not a FiveM-ready release.

## Current milestone
- Tauri 2 + React/TypeScript frontend and Rust backend.
- USB DualSense / DualSense Edge HID detection scaffold.
- Preliminary input report parsing and output report builder.
- Experimental rumble / adaptive-trigger test commands; protocol offsets and effects are unverified.
- Initial game profile scaffolding for GTA V / FiveM and Steam.
- Windows CI build and a separate signed GitHub Releases workflow.

## Not implemented or verified yet
- No verified Windows build or physical controller test.
- No virtual XInput/DS4 controller backend.
- No robust automatic game detection or profile switching.
- No published signed update release yet; the in-app updater foundation is prepared, but requires the permanent signing key.
- No signed driver package or Bluetooth support.
- Adaptive triggers and rumble must be treated as experimental until tested on a real DualSense over USB.

## In-app updates

The app has a manual update-check button and uses the Tauri updater plugin with GitHub Releases as its intended update source. Signed update distribution remains disabled until the permanent updater key is configured and a release has been verified. See `docs/SECURE-UPDATES.md`.

## Development
Requires Node.js, Rust stable with the MSVC toolchain, and the Tauri 2 Windows prerequisites.

```powershell
npm install
npm run tauri dev
```

Builds are intended for Windows x64. See `docs/` for milestone, driver safety, and test plans.

## Safety
Controller Hub will not disable Secure Boot or Windows driver-signature enforcement. Any future driver installation must be explicit, signed, versioned, and removable.
