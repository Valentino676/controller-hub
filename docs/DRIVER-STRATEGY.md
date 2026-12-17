# Driver strategy and distribution decision

## Selected development backend

Controller Hub uses the pinned **HIDMaestro v2.4.2** SDK for its experimental virtual Xbox 360 / XInput bridge. The official SDK supplies the `xbox-360-wired` profile and embeds the required UMDF2/XUSB driver payloads. The SDK and its companion uninstaller are retrieved from the official release archive in CI, with the archive SHA-256 checked before extraction.

This is a development integration, not yet a public-release driver-signing decision.

## First-use behavior and security impact

- Starting FiveM mode requires an explicit in-app confirmation and a Windows UAC elevation prompt.
- HIDMaestro's `InstallDriver()` creates and trusts a self-signed certificate in the local Windows certificate stores, signs its driver packages, and registers the packages. This is a machine-wide trust change.
- The Controller Hub helper is not Authenticode-signed in this development build; Windows may show **Unknown publisher** in the UAC prompt. Users should only approve the helper launched from their Controller Hub installation.
- Secure Boot and Windows driver-signature enforcement must remain enabled.
- No driver installation occurs silently or during ordinary app startup.

## Removal and shared ownership

The official `HIDMaestroUninstall.exe` is bundled as a separate user-invoked tool. It previews what will be removed and requests confirmation. It removes HIDMaestro virtual devices, driver packages, and its certificate. HIDMaestro is shared infrastructure: removal can affect other applications embedding HIDMaestro, and the uninstaller refuses to proceed while another such program is running. A later HIDMaestro application can install the driver again.

## Public release gate

Do not publish this integration as production-ready until:
- the helper and installer are Authenticode-signed with a trusted publisher;
- driver deployment and removal have been reviewed on supported Windows versions;
- physical DualSense and FiveM testing passes;
- rollback, failure recovery, and user-facing security disclosures are verified.

## Product limitations

A virtual Xbox/XInput device may make a game accept input, but it does not force PlayStation glyphs. PS glyphs require native game support or a verified, permitted game-specific integration. Do not promise universal PS button prompts.
