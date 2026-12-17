# Driver strategy and distribution decision

## Development backend

The experimental FiveM XInput bridge uses the pinned **HIDMaestro v2.4.2** SDK and its `xbox-360-wired` profile. CI downloads the official release archive and verifies its SHA-256 before building the self-contained helper. The helper is bundled with the Windows app; end users do not need to install .NET separately.

This is a development integration only. The helper is not Authenticode-signed, and first use may add HIDMaestro's self-signed certificate to the local Windows Root and Trusted Publishers stores and install its driver packages. This is a machine-wide trust change.

## Consent and security

- FiveM mode requires an explicit in-app confirmation before the helper starts.
- Windows UAC elevation is required. The helper may show **Unknown publisher** because it is not Authenticode-signed; only approve it when the path belongs to the Controller Hub installation.
- No driver installation occurs during normal app startup.
- Secure Boot and Windows driver-signature enforcement must remain enabled.
- Do not disable anti-cheat, Windows security, or driver-signature enforcement to make the virtual device work.

## Removal and shared ownership

The official `HIDMaestroUninstall.exe` is bundled as a separate user-invoked tool. It previews what will be removed and requests confirmation. HIDMaestro is shared infrastructure: removal can affect other applications embedding HIDMaestro, and the uninstaller may refuse to proceed while another such program is running. Review the uninstaller's preview before confirming.

## Public release gate

Do not publish this integration as production-ready until all of the following are complete:

- The helper is Authenticode-signed by a trusted publisher.
- Driver certificate trust, installation, update, and removal have undergone security review.
- Physical DualSense tests pass for USB connection, disconnect/reconnect, latency, and all controls.
- The virtual controller is confirmed in `joy.cpl` and real FiveM gameplay tests pass.
- Failure recovery and rollback are verified on supported Windows versions.
- License and redistribution terms for the pinned HIDMaestro release are approved.

## Product limitations

A virtual Xbox/XInput device may make a game accept input, but it does not force PlayStation glyphs. PS glyphs require native game support or a verified, permitted game-specific integration. Do not promise universal PS button prompts.
