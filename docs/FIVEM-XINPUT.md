# XInput compatibility bridge — FiveM test notes

## What it does

Controller Hub reads the DualSense over USB from its existing HID worker and forwards cached 64-byte USB input reports to a self-contained helper. The helper maps PlayStation controls to HIDMaestro's `xbox-360-wired` profile, which exposes a virtual Xbox 360-compatible XInput controller. Reusing the existing HID worker avoids opening the same physical controller twice.

The mapping covers Cross/Circle/Square/Triangle, L1/R1, Create/Options, stick clicks, PS/Guide, D-pad, both sticks, and analog L2/R2. Stick axes use an 8% deadzone and preserve the standard vertical orientation.

## Startup behavior

The elevated helper is launched without a visible console window. Starting the bridge runs on a blocking worker thread. Driver deployment is a separate, explicitly consented action in Controller Hub > Updates; bridge startup checks that a driver is present and reports the active driver version instead of invoking InstallDriver().

## First start and consent

1. Connect the DualSense using a USB data cable.
2. Open **Updates** and select **Treiber prüfen / aktualisieren**. Review the Windows UAC prompt and the machine-wide trust/driver changes.
3. HIDMaestro compares the installed driver with the bundled SDK and reports whether it installed, upgraded, kept a newer version or found the current version.
4. Open **Profile** and select **FiveM-Modus starten**. The generic XInput helper is shared with the universal compatibility layer; FiveM-specific telemetry remains a separate adapter.
5. Review the helper's Windows UAC prompt. The development helper is not Authenticode-signed and may display **Unknown publisher**. Only approve it when the path belongs to the Controller Hub installation.
6. Startup verifies the installed driver and reports the active driver version. It does not run a separate driver deployment.
7. Confirm the virtual Xbox controller appears in `joy.cpl`, then test it in FiveM.

Secure Boot and Windows driver-signature enforcement are not disabled. Driver installation is not performed during normal app startup.

## Stop and remove

- **FiveM-Modus stoppen** sends a neutral controller state, closes the input pipe, and disposes the virtual controller.
- **Treiber entfernen …** opens the official HIDMaestro uninstaller with UAC. Review its preview before confirming. The driver and certificate are shared with other HIDMaestro applications, so removal can affect those programs.

## Limitations and release gate

- USB only; Bluetooth is not supported by this bridge.
- Automated builds and mapping self-tests do not prove physical hardware compatibility, latency, reconnect behavior, or FiveM gameplay.
- Steam Input, DS4Windows, or another mapper may create duplicate gamepad input.
- The virtual controller presents Xbox/XInput semantics; PlayStation button glyphs are not guaranteed.
- The development helper is unsigned. This integration is experimental and must not be presented as production-ready until helper signing, driver deployment review, and real Windows/FiveM tests pass.

The generic routing policy and its current verified-title scope are documented in [CONTROLLER-COMPATIBILITY.md](CONTROLLER-COMPATIBILITY.md). See [TEST-PLAN.md](TEST-PLAN.md) for the full manual validation procedure.
