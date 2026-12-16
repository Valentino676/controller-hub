# Driver strategy and distribution decision

## User requirement

The end user should not need to find or separately install a driver package. If a signed component is required, Controller Hub's installer may carry it and request consent/elevation before installation.

## Current research decision (2026-12-16)

Do not start a new kernel-mode virtual gamepad driver from scratch for the first release.

Candidates to evaluate:
- HIDMaestro: user-mode/UMDF-oriented virtual device framework; verify exact release, licensing, support contract, packaging rights, and API before adopting.
- libvirtualhid: Windows package includes a UMDF driver and broker, but current docs describe source-available/licensing and service/entitlement constraints. Do not bundle until legal and technical review is complete.
- Microsoft VHF: framework for a custom kernel-mode HID source driver. This still requires a custom driver, WDK work, and Microsoft driver signing for public distribution.

## Signing and installer rules

- Never disable Secure Boot, driver signature enforcement, or Windows security features.
- Never ship a test-signed driver in a public release.
- Never silently install a driver. Explain purpose, publisher, version, permissions, and reboot requirement; ask for explicit consent.
- Verify Authenticode/catalog signature and expected publisher before installation.
- Stage driver package with Windows-supported installation APIs and log the result.
- Provide a clean uninstall path and rollback.
- Keep driver package version pinned and update it independently from app code when necessary.

Microsoft states that public kernel-mode driver packages on modern Windows require Microsoft signing; dashboard submission requires an EV certificate. Prefer a supported user-mode virtual-device approach where its license and API allow it.

## Important product limitation

A virtual Xbox/XInput device may make a game accept input, but it does not force PlayStation glyphs. PS glyphs require native game support or a verified, permitted game-specific integration. Do not promise universal PS button prompts.
