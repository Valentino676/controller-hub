# Controller Hub

Windows 11 DualSense Controller Hub — USB-first development scaffold (v0.1.2).

> **Status:** experimental, not yet validated on Windows hardware. This repository is a development scaffold, not a FiveM-ready release.

## Current milestone
- Tauri 2 + React/TypeScript frontend and Rust backend.
- USB DualSense / DualSense Edge HID detection scaffold.
- Preliminary USB input report parsing and tested output-report layout generation.
- Experimental rumble / adaptive-trigger test commands; physical controller behavior remains unverified.
- Initial game profile scaffolding for GTA V / FiveM and Steam.
- Windows CI validation (frontend build and Rust tests) plus a separate signed GitHub Releases workflow.

## Not implemented or verified yet
- No validated standalone Windows installer or physical controller test.
- No virtual XInput/DS4 controller backend.
- No robust automatic game detection or profile switching.
- No published signed update release yet; the in-app updater foundation is prepared, but requires the permanent signing key.
- No signed driver package or Bluetooth support.
- Adaptive triggers and rumble must be treated as experimental until tested on a real DualSense over USB.

## In-app updates

Controller Hub has separate signed development and stable update feeds. Normal pushes to `main` validate the frontend and Rust code against the committed npm/Cargo dependency lockfiles; they do not build a Windows installer. A manually triggered GitHub Actions workflow publishes a signed development update to the `dev` prerelease; the installed development app can then install it in place. Stable releases remain separate. See `docs/SECURE-UPDATES.md`.

## Development
Requires Node.js, Rust stable with the MSVC toolchain, and the Tauri 2 Windows prerequisites.

```powershell
npm install
npm run tauri dev
```

Builds are intended for Windows x64. See `docs/` for milestone, driver safety, and test plans.

## Safety
Controller Hub will not disable Secure Boot or Windows driver-signature enforcement. Any future driver installation must be explicit, signed, versioned, and removable.
