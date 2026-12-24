# Controller compatibility routing

Controller Hub separates game detection from user-editable controller profiles. The compatibility router is a small capability catalogue used only to decide which input path is safe for a running executable.

## Routing rules

1. **Verified native DualSense support**: use the physical controller and suppress the virtual XInput device.
2. **Verified generic gamepad / XInput support**: start the virtual Xbox-compatible device and forward DualSense input.
3. **Unknown or unsupported capability**: do not create a virtual device. This avoids duplicate input in games that already consume native controller input.

The executable catalogue lives in `src-tauri/src/games/compatibility.rs`. Add a title only after its controller input path has been verified. Detection is independent of editable user profiles.

## Current verified XInput targets

- `GTAIV.exe`
- `GTAIV_EFLC.exe`
- `GTA5.exe`
- `GTA5_Enhanced.exe`
- FiveM's actual `FiveM_b..._GTAProcess.exe` process

The FiveM launcher process by itself is not a game session and does not start XInput.

## Session lifecycle

The generic session manager starts the virtual device when a verified XInput target appears. It tolerates three consecutive missing process snapshots before stopping, so a transient Windows process-list miss does not immediately tear down the controller.

FiveM-specific telemetry remains an optional game adapter. It does not own or decide the generic XInput session.

## Explicit non-goal for this stage

Games that do not provide controller input are intentionally left unchanged. Keyboard/mouse emulation or per-game input translation needs a separate design and must not be mixed into the generic XInput compatibility path.

## Validation still required

- Windows CI and helper self-tests.
- Physical DualSense USB and Bluetooth input validation.
- Native-input duplicate checks for games added to the catalogue.
- Game start, loading transition, crash, and clean-exit lifecycle tests.
