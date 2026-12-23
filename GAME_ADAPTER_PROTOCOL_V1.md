# Game Adapter Event Protocol v1

Controller Hub accepts normalized gameplay events through a local HTTP ingress.
Game-specific code belongs in adapters; event validation, telemetry fusion,
Haptic Intelligence decisions and DualSense output remain inside Controller Hub.

## Runtime scope

- The listener binds only to `127.0.0.1:47831`.
- The current ingress is wired to the optional FiveM NUI adapter. Its accepted
  browser origin is exactly `https://cfx-nui-fivem-resource`; wildcard
  `cfx-nui-*` origins are not accepted.
- The event envelope is versioned and game-independent in structure, but the
  current runtime does not yet expose a public adapter-registration mechanism.
  A future adapter needs an explicit origin/authentication policy and tests.
- The FiveM server resource in `fivem-resource/` is optional. It provides
  explicit local-player and vehicle context when a server owner/admin can install
  it. It is not required for Controller Hub's local FiveM process/audio telemetry.
  Without the resource, the local path must not claim authoritative pedal, speed,
  RPM or gear values, and must fail closed for own-vehicle haptics when attribution
  is uncertain.

## Transport and limits

- HTTP `POST /event` to `127.0.0.1:47831`, using HTTP/1.1.
- UTF-8 JSON request body, with a maximum size of 1,024 bytes.
- A single valid `Content-Length` is required. Duplicate
  `Content-Length` and `Transfer-Encoding` are rejected.
- Request line: maximum 256 bytes. Headers: maximum 8,192 bytes and 32 lines.
- Maximum 30 accepted requests per second.
- Only loopback peers and the exact FiveM NUI origin above are accepted.
  CORS is not treated as authentication; origin validation is performed by the
  desktop listener before the event is processed.
- Unknown JSON fields are rejected. Unsupported schema versions are rejected.
- Responses use HTTP status codes: `204` accepted, `400` malformed/invalid,
  `403` disallowed origin/source, `413` body size invalid,
  `422` unsupported event type, `429` rate limit exceeded,
  `503` local processing unavailable.

## Event envelope

Every current adapter request sends these fields explicitly:

```json
{
  "schema_version": 1,
  "source": "fivem",
  "event": "player.damage",
  "intensity": 0.65
}
```

- `schema_version`: integer; currently exactly `1`. It defaults to `1`
  only for compatibility with older payloads; new adapters must send it.
- `source`: currently `fivem` or `legacy-fivem`. It defaults to
  `legacy-fivem` only for older payloads; new adapters must send `fivem`.
- `event`: required; one of the event names listed below (legacy aliases are
  retained for compatibility).
- Fields not defined for an event are not accepted.

## Normalized events

### `player.damage` (legacy alias: `damage`)

- `intensity`: finite number in the inclusive range 0.0–1.0.
- Accepted from `fivem` and `legacy-fivem`.
- Maps to the central `Damage` haptic event. The adapter does not generate
  controller output or define a game-specific haptic pattern.

### `vehicle.state` (legacy alias: `vehicle`)

- Accepted only when `source` is `fivem`.
- `throttle`, `brake`: finite numbers in the inclusive range 0.0–1.0.
- `speed_kmh` (optional): finite number, 0–600.
- `rpm` (optional): finite number, 0–30,000.
- `gear` (optional): integer, -1–16.
- `vehicle_model_hash` (optional): signed or unsigned representation of a
  32-bit GTA model hash; accepted numeric range -2,147,483,648–4,294,967,295.
- `engine_rev_ratio` (optional): finite number, 0.0–1.0.
- `is_driver`, `driving_vehicle`, `seated_vehicle` (optional): booleans.
- The adapter sends a heartbeat every 250 ms while the local player occupies
  a vehicle. A heartbeat older than 750 ms causes adaptive triggers to reset.
- Raw pedal values are telemetry, not direct trigger-strength commands. The
  desktop runtime forwards the sample into the shared telemetry/fusion path.
  Own-vehicle adaptive output is applied only when freshness, self-attribution
  and the fusion authorization gates all permit it; otherwise both triggers
  receive a neutral/reset value.

## Adapter contract

Adapters translate game-specific APIs, telemetry, Lua/native events or plugins
into this schema. They must not write HID reports, emulate controller input, or
implement game-specific haptic output patterns. Those responsibilities remain
inside Controller Hub's shared telemetry, Haptic Intelligence and DualSense
output layers.

The protocol is versioned. Adding an event or field requires explicit schema
validation, bounded payload and rate-limit review, origin/authentication review,
and automated tests. Do not silently reinterpret existing v1 fields.
