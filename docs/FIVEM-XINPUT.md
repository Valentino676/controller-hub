# FiveM XInput bridge

## What it does
Controller Hub reads the DualSense over USB and forwards its 64-byte USB input reports to a self-contained helper. The helper maps PlayStation controls to the HIDMaestro `xbox-360-wired` profile, which exposes a virtual Xbox 360-compatible XInput controller.

The mapping follows the standard face-button layout (Cross→A, Circle→B, Square→X, Triangle→Y), shoulder buttons, Create/Options, stick clicks, PS/Guide, D-pad, both sticks, and analog L2/R2 triggers. The stick mapping applies an 8% deadzone and inverts vertical axes.

## First start
1. Connect the DualSense using a USB data cable.
2. Select **FiveM-Modus starten** in Controller Hub.
3. Read and accept the in-app warning.
4. Approve the Windows UAC prompt only if the helper path belongs to the Controller Hub installation. The development helper is not Authenticode-signed, so Windows may display **Unknown publisher**.
5. Wait for the app to report that the virtual controller is active.

HIDMaestro's first driver installation adds a self-signed certificate to the local Windows Root and Trusted Publishers stores and installs its driver packages. This is a machine-wide trust change. Secure Boot and Windows driver-signature enforcement are not disabled.

## Stop and remove
- **FiveM-Modus stoppen** closes the input pipe, sends a neutral controller state, and disposes the virtual controller.
- **HIDMaestro-Treiber entfernen** opens the official HIDMaestro uninstaller with UAC. Review its preview before confirming. The driver and certificate are shared with other HIDMaestro applications, so removing them can affect those programs. The uninstaller refuses removal while another HIDMaestro application is running.

## Limitations
- USB only; Bluetooth is not supported by this bridge.
- Automated builds and mapping self-tests do not prove physical hardware compatibility or FiveM gameplay.
- Steam Input, DS4Windows, or another mapper may create duplicate gamepad input.
- The virtual controller presents Xbox/XInput semantics; PlayStation button glyphs are not guaranteed.
- The development helper is unsigned. Do not distribute this build as a public release until code-signing and driver deployment are reviewed.

## Validation checklist
See [TEST-PLAN.md](TEST-PLAN.md) for the full manual Windows and FiveM test procedure.
