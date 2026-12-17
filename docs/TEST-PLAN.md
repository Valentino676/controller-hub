# Controller Hub – Windows / FiveM test plan

## Automated checks
- Download the pinned HIDMaestro v2.4.2 release and verify its SHA-256.
- Build the self-contained .NET helper and run its report/mapping self-tests.
- Build the React frontend.
- Run Rust tests.
- Build and upload the Windows x64 NSIS installer.

## Manual hardware validation still required
1. Install Controller Hub on a supported Windows 11 x64 PC.
2. Connect a DualSense (VID 054c, PID 0ce6) or DualSense Edge (PID 0df2) with a USB data cable.
3. Start FiveM mode and read the in-app driver disclosure before approving it.
4. Review the Windows UAC prompt. The development helper may appear as **Unknown publisher**; only approve it when the executable path is the installed Controller Hub helper.
5. Confirm the virtual Xbox controller appears in `joy.cpl`.
6. Test all sticks, triggers, face buttons, shoulders, D-pad, Start/Back, and stick clicks.
7. Launch GTA V / FiveM and confirm that the game receives the virtual XInput device.
8. Check for duplicate input if Steam Input, DS4Windows, or another controller mapper is active. Do not disable anti-cheat or security features.
9. Stop FiveM mode and confirm the virtual device disappears.
10. Test disconnect/reconnect behavior and app shutdown.

## Driver removal
- Stop FiveM mode first.
- Use **HIDMaestro-Treiber entfernen** to open the official uninstaller with UAC.
- Review its preview carefully. Removal affects all applications using HIDMaestro and is blocked while another HIDMaestro program is running.
- Confirm the virtual device and driver package are removed as reported by the uninstaller.

## Not covered / not yet verified
- Physical latency and in-game behavior.
- Bluetooth.
- Adaptive triggers and rumble protocol correctness.
- Universal PlayStation glyphs or automatic game detection.

## Safety
Secure Boot and Windows driver-signature enforcement must stay enabled. Never approve a UAC prompt for a helper outside the Controller Hub installation directory.
