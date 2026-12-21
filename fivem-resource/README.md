# Controller Hub — FiveM Game Adapter

This is the first game-specific adapter for Controller Hub's normalized game-event
protocol. It translates FiveM client state/events into versioned events; it does
not implement haptic patterns or access controller input.

## Install

1. Copy this folder into your FiveM server's resources directory.
2. Add `ensure fivem-resource` (or the renamed resource folder) to `server.cfg`.
3. Start Controller Hub DEV and enable Haptic Intelligence.
4. Join FiveM and test only after the Windows build and hardware validation pass.

The client sends events to the hidden NUI page, which posts them to
`http://127.0.0.1:47831/event`. Controller Hub listens on loopback only.

## Normalized events currently emitted

- `vehicle.state`: throttle and brake in the inclusive 0.0–1.0 range.
  A heartbeat is sent every 250 ms while the local player is driving.
- `player.damage`: local-player damage event with normalized intensity.

The desktop watchdog resets both adaptive triggers if vehicle heartbeats stop
for 750 ms. The adapter also sends a reset when the player loses driver status
or the resource stops. These resets are best-effort; the watchdog is the fallback
when the resource disappears without running its stop handler.

## Scope

FiveM is the first adapter, not the Haptic Engine itself. Future game adapters
must emit the same versioned event envelope and must not write HID reports,
emulate controller input, or contain game-specific haptic output logic.

See `GAME_ADAPTER_PROTOCOL_V1.md` for the shared event contract.
