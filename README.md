# Controller Hub

**A Windows companion for the PlayStation DualSense controller.**

Controller Hub is a Windows desktop application focused on USB-first DualSense support and carefully isolated compatibility features. The project is currently in active development; hardware behavior and FiveM gameplay compatibility are still being validated.

<p align="center">
  <strong>Windows · Tauri 2 · Rust · React · TypeScript</strong>
</p>

---

## Project status

| Area | Status |
| --- | --- |
| Windows desktop application | Implemented |
| DualSense / DualSense Edge USB detection | Implemented; hardware validation ongoing |
| Input-report handling | Implemented; device testing ongoing |
| Battery and controller state | Implemented; hardware validation ongoing |
| Rumble and adaptive-trigger commands | Experimental; physical behavior not yet fully verified |
| FiveM XInput compatibility | Experimental; requires real FiveM testing |
| Bluetooth FiveM support | Not implemented |
| Profile editing and persistence | Implemented; end-to-end profile application still under validation |
| Automatic game detection and active profile selection | Implemented for configured Windows process names; hardware/input effects require validation |

> **Important:** A successful automated build confirms that the code compiles and the configured tests pass. It does not prove that every controller, driver, or FiveM setup works correctly on a physical Windows PC.

## Features

- **DualSense-focused design** — built around the PlayStation controller experience.
- **USB-first device support** — detection and input handling for DualSense and DualSense Edge.
- **Controller state** — input and battery information exposed by the connected device.
- **Editable game profiles** — process names, input strategy, deadzones and axis inversion can be saved.
- **Automatic process detection** — the matching saved profile is selected and highlighted while a configured game process is running.
- **Experimental output support** — rumble and adaptive-trigger commands remain under hardware validation.
- **Optional FiveM compatibility path** — a separate development-only XInput bridge for testing with FiveM.
- **Separate update channels** — development builds and public builds use different application identities and update feeds.

## Download

Controller Hub is under active development. Installers are made available through the project's [GitHub Releases](https://github.com/Valentino676/controller-hub/releases) when a build has been approved for distribution.

Do not install experimental development builds unless you understand that they may contain incomplete or unverified functionality.

## Development and release channels

The project maintains two separate application channels:

| Channel | Purpose | FiveM integration |
| --- | --- | --- |
| **Public** | Alpha builds intended for general testing | Disabled |
| **Dev** | Internal development and hardware validation | Enabled in designated development builds |

The channels use separate application identifiers and updater endpoints so that a development installation can coexist with the public application. Changes are developed and tested on the `dev` branch. Only reviewed and successfully tested changes are eligible to be promoted to `main` and included in a public update.

Version numbers for public Alpha releases and development builds are maintained independently.

## System requirements

The current development target is:

- Windows 11, 64-bit
- A USB connection for the current DualSense and FiveM development path
- A Sony DualSense or DualSense Edge controller for device testing

The development toolchain requires:

- Node.js
- Rust stable with the MSVC toolchain
- .NET 10 SDK for the bundled FiveM helper
- Tauri 2 Windows prerequisites

Exact runtime compatibility remains subject to testing on physical Windows systems.

## Build from source

Clone the repository and install the frontend dependencies:

```powershell
git clone https://github.com/Valentino676/controller-hub.git
cd controller-hub
npm install
```

Start the Tauri development application:

```powershell
npm run tauri dev
```

The standard development command runs without the optional virtual XInput backend; its XInput controls stay hidden unless the matching Rust feature and frontend flag are both enabled. The elevated helper intentionally rejects binaries outside a protected per-machine installation under Program Files, so running `tauri dev` directly is not a supported way to test virtual XInput.

To build a local universal USB XInput test installer, use PowerShell, install the resulting NSIS package per-machine, and launch the installed application:

```powershell
$env:VITE_XINPUT_ENABLED = "true"
npm run tauri build -- --config src-tauri/tauri.compatibility-test.conf.json --features xinput-compatibility --bundles nsis
```

For the separate FiveM development adapter, use its dedicated test installer:

```powershell
$env:VITE_FIVEM_ENABLED = "true"
$env:VITE_XINPUT_ENABLED = "true"
npm run tauri build -- --config src-tauri/tauri.fivem-test.conf.json --features fivem-xinput --bundles nsis
```

The dedicated development build workflows configure the backend features and matching frontend visibility explicitly.

## Safety and driver handling

Controller Hub does not disable Secure Boot or Windows driver-signature enforcement.

The experimental FiveM integration may require an elevated, system-wide driver installation. Driver checking and installation are an explicit action in Controller Hub > Updates; starting the FiveM bridge checks the installed driver and reports its active version without initiating a separate driver deployment. It must only proceed after the user has been informed and has explicitly approved the operation. Do not interrupt or forcibly terminate the helper while a FiveM session may be active. If the helper's state is uncertain, updates and shutdown actions must be blocked rather than forced.

**Elevated helper requirement:** Windows driver, HidHide, recovery, and virtual-controller operations are permitted only from a per-machine installation under `Program Files`. The NSIS installer therefore uses per-machine installation and requires administrator approval. Running from `npm run tauri dev` or from an older per-user installation is deliberately blocked before the UAC prompt. Existing per-user installations must be uninstalled and reinstalled with the per-machine installer; the application does not silently migrate them.

The bundled development helper is not Authenticode-signed. Program Files and ProgramData ACL checks protect the installed/staged helper from standard-user replacement, but a production release still requires a trusted Windows code-signing certificate and a signed installer/helper.

Read the [Driver Strategy](docs/DRIVER-STRATEGY.md) before enabling the experimental driver path.

## Documentation

- [FiveM XInput integration](docs/FIVEM-XINPUT.md)
- [Driver strategy and safety](docs/DRIVER-STRATEGY.md)
- [Secure updates and release channels](docs/SECURE-UPDATES.md)
- [Windows test plan](docs/TEST-PLAN.md)
- [USB-first milestone](docs/USB-FIRST-MILESTONE.md)
- [Product rules](docs/PRODUCT-RULES.md)

## Reporting issues

When reporting a problem, include:

- Windows version and system architecture
- Controller model and connection type (USB or Bluetooth)
- Controller Hub version and update channel (Public or Dev)
- The steps that reproduce the issue
- Relevant application logs or screenshots, with personal information removed

Please do not publish private signing keys, credentials, or other secrets in issues or logs.

## Project

- **Repository:** [Valentino676/controller-hub](https://github.com/Valentino676/controller-hub)
- **Issues:** [Report a bug or request a feature](https://github.com/Valentino676/controller-hub/issues)
- **Releases:** [Available builds](https://github.com/Valentino676/controller-hub/releases)

---

*Controller Hub is an independent community project and is not affiliated with or endorsed by Sony Interactive Entertainment.*
