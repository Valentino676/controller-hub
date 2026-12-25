# Controller Hub — FiveM Game Adapter

This adapter is an **optional high-fidelity integration** for servers where a
server owner/admin can install resources. It is not required to run Controller
Hub's local FiveM telemetry.

The adapter translates FiveM client state/events into versioned events. It does
not implement haptic patterns or access controller input.

## Optional install (requires server-owner/admin access)

1. Copy this folder into the FiveM server's resources directory.
2. Keep the resource folder named `fivem-resource` and add `ensure fivem-resource` to `server.cfg`. The fixed name is required for the local-origin security allowlist.
3. Start Controller Hub DEV and enable Haptic Intelligence.
4. Join FiveM.

If you do not have permission to change the server, **skip this adapter**.
Controller Hub's local process-audio telemetry can still run without a server
resource. The local path reports mixed-scene engine/audio activity only; it does
not authorize own-vehicle haptics, self-learning, or claim pedal/speed/RPM/gear
values. The optional adapter is the only current source of explicit local-player
vehicle context. When it is active, Controller Hub also compares fresh native
engine-RPM changes with the captured audio spectrum over a bounded time window.
Self-vehicle audio learning is enabled only when that relationship is strong,
continuous and recent; otherwise the sample remains mixed-scene and learning
fails closed. This is conservative correlation-based attribution, not guaranteed
physical source separation. Ambient-vehicle audio learning remains disabled until
independent ambient audio sources can be identified.

## Normalized events emitted by this optional adapter

- `vehicle.state`: normalized throttle/brake plus optional speed, gear and the game-provided
  `GetEntityModel` hash (resolved locally against `modelName`), with explicit `driving_vehicle`, `is_driver` and `seated_vehicle` flags.
  A heartbeat is sent every 250 ms while the player occupies a vehicle. Only a
  confirmed driver-seat event can authorize own-vehicle haptics; passenger
  occupancy is retained as anonymous ambient scene presence.
- `player.damage`: local-player damage event with normalized intensity.

The client sends events to the hidden NUI page, which posts them to
`http://127.0.0.1:47831/event`. Controller Hub listens on loopback only.

The fixed NUI origin is a browser CORS/CSRF filter only, **not authentication**.
A native local process can forge the HTTP `Origin` header. The desktop currently
registers this adapter with unverified source trust and applies a reduced
confidence ceiling; do not treat the loopback endpoint as protected against
other software running as the same Windows user. A credentialed pairing
handshake is still required before this boundary can be considered authenticated.

The desktop watchdog resets both adaptive triggers if vehicle heartbeats stop
for 750 ms. The adapter also sends a reset when the player loses driver status
or the resource stops. These resets are best-effort; the watchdog is the fallback
when the resource disappears without running its stop handler.

## Scope and limitations

FiveM is the first adapter, not the Haptic Engine itself. Future game adapters
must emit the same versioned event envelope and must not write HID reports,
emulate controller input, or contain game-specific haptic output logic.

Do not treat audio-derived estimates or physical controller trigger positions
as authoritative in-game pedal telemetry. The local no-server path must remain
honest about source, confidence and freshness; when evidence is stale or
uncertain, adaptive effects must reset rather than persist.

See `GAME_ADAPTER_PROTOCOL_V1.md` for the shared event contract.
