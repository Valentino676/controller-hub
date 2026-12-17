# FiveM XInput bridge

## What it does

Controller Hub reads the DualSense over USB from its existing HID worker and forwards cached 64-byte USB input reports to a self-contained helper. The helper maps PlayStation controls to HIDMaestro's `xbox-360-wired` profile, which exposes a virtual Xbox 360-compatible XInput controller. Reusing the existing HID worker avoids opening the same physical controller twice.

The mapping covers Cross/Circle/Square/Triangle, L1/R1, Create/Options, stick clicks, PS/Guide, D-pad, both sticks, and analog L2/R2. Stick axes use an 8% deadzone and inverted vertical axes.

## Startup behavior

The elevated helper is launched without a visible console window. Starting the bridge runs on a blocking worker thread so driver initialization cannot freeze the Controller Hub interface while Windows processes the UAC request or HIDMaestro setup.

## First start and consent

1. Connect the DualSense using a USB data cable.
2. Open **Controller** and select **FiveM-Modus starten**.
3. Read and accept the in-app security disclosure.
4. Review the Windows UAC prompt. The development helper is not Authenticode-signed and may display **Unknown publisher**. Only approve it when the path belongs to the Controller Hub installation.
5. On first use, HIDMaestro's `InstallDriver()` may add its self-signed certificate to the local Windows Root and Trusted Publishers stores and install its driver packages. This is a machine-wide trust change.
6. Confirm the virtual Xbox controller appears in `joy.cpl`, then test it in FiveM.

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

See [TEST-PLAN.md](TEST-PLAN.md) for the full manual validation procedure.
