# Game Adapter Event Protocol v1

Controller Hub uses one game-independent event contract. Game adapters translate
native game data into normalized events; the shared event processor validates
ordering, freshness, payload bounds and source confidence. Game-specific haptic
patterns and direct controller/HID output do not belong in adapters.

## Architecture

- `games/event_core.rs` defines the shared event model, adapter contract,
  bounded adapter registry, event processor and reusable `GameEventPipeline`.
- `GameEventPipeline` is the common entry point: it selects the registered
  adapter, normalizes the event and sends it through the same validation,
  freshness, ordering and source-quality checks.
- `GameAdapter` describes an adapter independently of the game-specific
  transport. A new game registers an adapter descriptor and emits
  `NormalizedGameEvent` values; it does not need its own haptic pipeline.
- `AdapterRegistry` supports up to 32 adapters and rejects duplicate IDs or
  descriptors that do not support protocol v1.
- `EventProcessor` is transport-independent. It validates events, rejects
  duplicate IDs, stale/future timestamps and non-monotonic source sequences,
  and caps effective confidence at the trust level assigned by the desktop
  adapter registration.
- FiveM is the first registered adapter (`fivem`, game ID `gta5`).
  Its existing local ingress is a transport implementation, not the universal
  event contract.
- The current desktop transport still accepts only the configured FiveM NUI
  origin. Additional transports require their own explicit local authentication
  and origin policy; do not broaden the FiveM origin allow-list.

## Normalized event model

The internal `NormalizedGameEvent` contains:

| Field | Meaning |
|---|---|
| `schema_version` | Protocol version; currently integer `1`. |
| `event_id` | Optional only for legacy v1 compatibility; new adapters must provide a unique ID. |
| `game_id` | Stable game identifier, e.g. `gta5`. |
| `adapter_id` | Registered adapter identifier, e.g. `fivem`. |
| `source_id` | Stable identity for one independent telemetry stream/instance. |
| `sequence` | Monotonically increasing per source stream. |
| `occurred_at_unix_ms` | Source event time in Unix milliseconds. |
| `event_type` | Namespaced event name, e.g. `vehicle.state`. |
| `quality` | Source confidence and desktop-assigned trust class. |
| `context` | Optional game-session and entity identity/scope shared across event types. |
| `payload` | Event-specific JSON payload, bounded to 1,024 bytes. |

New adapters must send `event_id`, `source_id`, `sequence` and
`occurred_at_unix_ms` together. Partial ordering metadata is rejected.
Existing v1 payloads without these fields remain accepted for compatibility,
but cannot benefit from duplicate or sequence detection.

Trust classes are assigned by the desktop adapter registration, never trusted
from an incoming game payload. Effective confidence is the lower of the
adapter-reported confidence and the trust-class baseline. This is a quality
signal for future fusion, not proof of self-player or self-vehicle identity.

The optional context carries a stable session ID and an entity reference with
an adapter-independent ID, kind and scope (`self_entity`, `other_entity`,
`scene` or `unknown`). It is validated separately from event payload data so
future adapters can correlate observations without inventing game-specific
haptic behavior. FiveM currently leaves this context empty where it cannot
provide a stable entity identity.

## Processor limits and ordering

- Maximum 32 registered adapters and 32 simultaneously tracked source streams.
- Duplicate event IDs are remembered in a bounded 4,096-entry cache with a
  10-second retention window; duplicate keys are scoped to game, adapter and
  source stream.
- New events must have a strictly increasing sequence per source stream.
  Sequence gaps are allowed because adapters may coalesce intermediate state.
- Events older than 2,000 ms are rejected; timestamps more than 500 ms in the
  future are rejected.
- The pipeline exposes inactive-source expiry so a transport/runtime can detect
  dropped streams; sequence state is also bounded and retained for at most
  60 seconds without activity.
- Event IDs are limited to 128 bytes; identifiers to 64 bytes; event types to
  96 bytes. Payloads are limited to 1,024 bytes.
- Confidence must be finite and within 0.0–1.0. Invalid or incomplete events
  fail closed and are not forwarded to consumers.
- Legacy messages without ordering metadata remain accepted but are explicitly
  less observable: their source cannot be deduplicated or sequence-checked.

## FiveM transport

- The listener binds only to `127.0.0.1:47831`.
- HTTP `POST /event` using HTTP/1.1 and UTF-8 JSON.
- Maximum request body: 1,024 bytes.
- A single valid `Content-Length` is required. Duplicate
  `Content-Length` and `Transfer-Encoding` are rejected.
- Request line: maximum 256 bytes. Headers: maximum 8,192 bytes and 32 lines.
- Maximum 30 accepted requests per second and 8 concurrent request workers.
- Only loopback peers and the exact origin
  `https://cfx-nui-fivem-resource` are accepted. CORS is not authentication;
  origin validation is performed by the desktop listener before processing.
- Important security boundary: the Origin allow-list is a browser-origin guard,
  not authentication against another process running as the same local user.
  The current FiveM ingress must not be described as authenticated against
  hostile local processes. Any additional adapter transport requires a
  per-install token or OS-authenticated IPC in addition to its origin policy.
- The FiveM NUI adapter assigns separate ordered source streams for vehicle
  state and damage events. Vehicle state is coalesced to the newest pending
  sample; damage delivery is serialized with at most one request in flight and
  a bounded FIFO of eight pending events. Under overload, the oldest pending
  damage event is discarded to preserve recent feedback without unbounded
  memory growth.
- The FiveM server resource in `fivem-resource/` is optional. It provides
  explicit local-player and vehicle context when a server owner/admin can
  install it. It is not required for local FiveM process/audio telemetry.
  Without authoritative local-player context, the runtime must not claim
  authoritative pedals, speed, RPM or gear and must fail closed for own-vehicle
  haptics when attribution is uncertain.

## Accepted FiveM event types

### `player.damage` (legacy alias: `damage`)

- `intensity`: finite number in the inclusive range 0.0–1.0.
- Accepted from `fivem` and `legacy-fivem`.
- Maps into the central damage event path. The adapter does not generate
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
- Heartbeats are sent every 250 ms while driving. A heartbeat older than 750 ms
  causes adaptive triggers to reset.
- Raw pedal values are telemetry, not direct trigger-strength commands. The
  desktop runtime forwards the sample into the shared telemetry/fusion path.
  Own-vehicle adaptive output is applied only when freshness, self-attribution
  and the fusion authorization gates all permit it; otherwise both triggers
  receive a neutral/reset value.

## Compatibility and extension rules

- Existing v1 field names, legacy aliases and default source/schema behavior
  remain supported for older FiveM payloads.
- New adapters must provide all ordering metadata and register a unique adapter
  ID, game ID, supported protocol version and desktop-assigned trust class.
- Do not silently reinterpret existing v1 fields. Additive event types are
  validated explicitly; incompatible envelope changes require a new protocol
  version and a deliberate compatibility path.
- Each transport must define authentication/origin rules, bounded request and
  queue sizes, rate limits, timeouts and failure behavior before registration.
- Adapter code may collect and normalize telemetry only. It must not write HID
  reports, emulate controller input or implement game-specific haptic patterns.
  Those responsibilities remain in shared Controller Hub processing and output
  layers.
