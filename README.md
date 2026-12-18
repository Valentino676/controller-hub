# Controller Hub

Windows 11 DualSense companion for USB-first controller support, game profiles and an experimental FiveM XInput bridge.

> **Status: Experimental development build.** The current application includes a native USB HID service and a bundled elevated XInput helper. Real-world DualSense, virtual-controller and FiveM gameplay behavior still requires validation on Windows hardware. A successful CI build is not proof of runtime compatibility.

## Current implementation

- Tauri 2 desktop application with React/TypeScript UI and Rust backend.
- USB detection and input-report handling for DualSense and DualSense Edge.
- Controller input state, battery parsing, profile storage and experimental output-report commands.
- Experimental FiveM XInput bridge using a bundled, self-contained HIDMaestro helper.
- Versioned helper runtime copy in the per-user AppData directory to avoid replacing an executable loaded from the installation directory.
- Separate signed development and stable updater feeds.
- Windows CI checks for frontend compilation, Rust tests, helper self-tests and signed NSIS updater packaging.

## Known limitations

- The FiveM bridge is experimental and is not yet confirmed as reliable in live FiveM gameplay on all systems.
- USB is required for the current FiveM bridge. Bluetooth support is not implemented for that path.
- The elevated helper and named-pipe lifecycle require further Windows runtime validation, especially across app shutdown, interrupted startup and updates.
- Adaptive-trigger effects and rumble output are experimental; hardware behavior has not been fully validated.
- Automatic game detection and profile switching are not implemented.
- The bundled helper is a development component and is not Authenticode-signed. Do not treat this development integration as production-ready.
- Driver installation is system-wide and requires explicit user consent and Windows elevation.

## Updates

Controller Hub uses separate signed update feeds:

- **Development:** the `dev` prerelease feed, intended for development installations.
- **Stable:** the latest published stable release feed.

After a development-channel installation has been bootstrapped, compatible signed updates can be checked and installed from inside Controller Hub. The development publishing workflow is intentionally separate from ordinary source validation. Updates must not interrupt an active FiveM session; if the helper cannot be confirmed stopped and its resources released, the update must be blocked.

See [Secure Updates](docs/SECURE-UPDATES.md) for signing, channels and publishing details.

## Development requirements

- Windows 11 x64
- Node.js (see the repository's package configuration)
- Rust stable with the MSVC toolchain
- .NET 10 SDK for the FiveM helper
- Tauri 2 Windows prerequisites

```powershell
npm install
npm run tauri dev
```

The signed development installer is produced by the dedicated GitHub Actions workflow. Normal pushes to `main` validate source code; they do not automatically publish a development installer.

## Safety

- Controller Hub must not disable Secure Boot, Windows driver-signature enforcement or other Windows security protections.
- Never silently install or update a system driver. Explain the component and obtain explicit consent before elevation.
- Driver installation and removal must use a verified, pinned package and provide a clear rollback/uninstall path.
- Never forcibly terminate the elevated helper while a FiveM session may be active. If session state or helper shutdown is uncertain, preserve the process and block the update.
- Do not use the development helper as a production driver distribution mechanism.

See [Driver Strategy](docs/DRIVER-STRATEGY.md) and [Secure Updates](docs/SECURE-UPDATES.md).
