# Game Adapter Event Protocol v1

Controller Hub uses a game-independent event contract. Game-specific integrations
belong in separate adapters; this protocol defines only how normalized gameplay
events are represented and validated before they reach shared processing.

## Architecture

- `src-tauri/src/games/event_core.rs` contains the shared event model, adapter
  interface, bounded registry, event processor and reusable pipeline.
- The core has no dependency on a specific game, game runtime, transport,
  controller device, HID implementation or haptic pattern.
- An adapter translates its game's native telemetry into the common event
  envelope. It does not decide how an event should feel and does not write
  controller output.
- A transport is responsible for delivering adapter input to Controller Hub.
  Transport authentication, origin checks, rate limits, timeouts and queue
  limits are defined by that transport, not by this game-independent contract.
- Shared processing validates the normalized event and forwards accepted events
  to downstream Controller Hub systems. Haptic Intelligence and controller
  output remain centralized.

## Normalized event model

The internal `NormalizedGameEvent` contains:

| Field | Meaning |
|---|---|
| `schema_version` | Protocol version; currently integer `1`. |
| `event_id` | Unique event identity; optional only for legacy v1 compatibility. |
| `game_id` | Stable, game-independent identifier assigned by the adapter. |
| `adapter_id` | Stable identifier of the adapter implementation. |
| `source_id` | Identity of one independent telemetry stream or source instance. |
| `sequence` | Monotonically increasing sequence number for that source stream. |
| `occurred_at_unix_ms` | Source event time in Unix milliseconds. |
| `event_type` | Namespaced event name, such as `player.state` or `world.entity`. |
| `quality` | Source confidence and trust class assigned by the registered adapter. |
| `context` | Optional session and entity identity/scope shared across event types. |
| `payload` | Event-specific JSON data, bounded to 1,024 bytes. |

New adapters must provide `event_id`, `source_id`, `sequence` and
`occurred_at_unix_ms` together. Partial ordering metadata is rejected.
Legacy v1 events without ordering metadata remain accepted for compatibility,
but cannot benefit from duplicate or sequence detection.

Trust classes are assigned explicitly by the desktop registration call, not by
adapter descriptors or incoming event data. The registry overwrites any trust
value produced by an adapter with the registration-assigned value. Effective
confidence is the lower of the adapter-reported confidence and the trust-class
baseline. This is a source quality signal, not proof of player, entity or session
identity.

The optional context carries a stable session ID and an entity reference with
an adapter-independent ID, kind and scope (`self_entity`, `other_entity`,
`scene` or `unknown`). An adapter must supply a session ID whenever its
sequence numbers or event IDs can restart for a new game/process session;
without a session ID, the source continues in the same sequence and
deduplication scope until its inactive state expires. Adapters should leave
identity unknown rather than claiming self-attribution when their source
cannot establish it reliably.

## Validation and resource bounds

- Maximum 32 registered adapters and 32 simultaneously tracked source streams.
- Duplicate event IDs are remembered in a bounded 4,096-entry cache for up to
  10 seconds; under high event rates, the capacity bound may evict older IDs
  sooner. Duplicate keys are scoped to game, adapter, source stream and session.
- New events must have a strictly increasing sequence per source stream and
  session. A new session starts a fresh sequence scope. Sequence gaps are allowed
  because adapters may coalesce intermediate state.
- Events older than 2,000 ms are rejected; timestamps more than 500 ms in the
  future are rejected.
- Inactive source sequence state expires after 60 seconds without activity.
- Event IDs are limited to 128 bytes; identifiers to 64 bytes; event types to
  96 bytes. Payloads are limited to 1,024 bytes.
- Confidence must be finite and within 0.0–1.0. Invalid events fail closed.
- The core uses bounded state and does not perform controller I/O or blocking
  game-specific work in the event-processing path.

## Adapter and transport requirements

- Every adapter registers a unique adapter ID, game ID and supported protocol
  version. The desktop registration call supplies its trust class separately.
- The adapter interface exposes metadata only; the shared registry performs
  normalization so adapters cannot override schema, game/adapter identity,
  source metadata or trust assignment.
- Each adapter maps native telemetry into the common input model and validates
  game-specific payload semantics before submission.
- Each transport must define authentication, resource limits, timeouts and
  failure behavior before it is enabled.
- Adapters may collect and normalize telemetry only. They must not write HID
  reports, emulate controller input or implement game-specific haptic patterns.
- Haptic decisions, cross-source fusion and DualSense output stay in shared
  Controller Hub systems.
- Adding support for a new game must not require changing this protocol or
  adding that game's dependencies to the universal core unless a genuine,
  game-independent protocol change is required.
