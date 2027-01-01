# Universal Learning Engine v1 — implementation boundary

## Purpose

The Learning Engine is a game-independent, opt-in consumer of accepted Event Core
events and evaluated haptic outcomes. Game-aware submissions carry a bounded stable
partition key derived from the accepted adapter's canonical game ID; raw game IDs,
paths, PIDs, event IDs and payloads are not stored. The engine remains separate from
Haptic Intelligence, controller input, HID output and all game adapters.

## Data flow

1. A game adapter submits an event to the universal Event Core.
2. The Event Core validates and accepts it.
3. The haptics output worker reports technical delivery facts: whether output was
   delivered, whether its deadline was missed, and dispatch latency.
4. The user may optionally rate the effect as positive, neutral or negative.
   Missing feedback is unknown, never negative.
5. An accepted-event consumer submits the compact technical result and optional
   rating through `LearningIngress::submit_for_game` when a trusted game identity is available.
6. The Event Core consumer passes the accepted event-type key, effective confidence
   and stable game partition key to the Learning Engine. Aggregation uses the composite
   (game partition, event key), confidence, applied intensity, combined quality score
   and average dispatch latency. The combined score weights technical delivery at 60%
   and explicit user feedback at 40%; without a rating, only the technical score is recorded.

A proposal is exposed only after at least 20 positive, confidence-weighted
samples where technical delivery succeeded, no deadline was missed, and the
user explicitly rated the effect positively. Neutral, negative or missing user
feedback never counts as a successful sample. Haptic Intelligence must
independently validate and decide whether to apply it.

Raw event payloads, event IDs, source IDs, session IDs and executable paths are not
copied into the learning queue or model. The only game-specific model discriminator
is a domain-separated stable 64-bit partition key derived from a trusted adapter's
canonical game ID. The accepted-event integration only creates this key for
`GameAdapter` or `AuthenticatedAdapter` trust; lower-trust process candidates cannot
enter game-specific learning.

## Resource and lifecycle rules

- The engine starts disabled.
- Disabling it prevents new observations, clears queued observations and keeps
  the learned store.
- Re-enabling requires an explicit call; there is no automatic restart.
- Queue capacity is 64 observations; producer submission uses `try_lock` and
  drops on contention/full capacity instead of waiting.
- A processing call handles at most eight observations and creates no thread,
  timer, filesystem watcher or network task.
- On Windows, the engine sets its dedicated worker to the lowest normal thread
  priority and measures that thread with `GetThreadTimes`. Fixed 100 ms
  buckets provide the 60-second average and two-second peak; an extra oldest
  bucket conservatively covers partial overlap at arbitrary sample times. The
  worker must remain on the same OS thread.
- The worker API checks CPU after each observation. Limits are 1% average CPU
  per logical core, 5% peak CPU per logical core, and 64 MiB of bounded
  engine-owned allocations. Startup measurements use only the elapsed time
  actually observed until each full window is available; the first CPU sample
  establishes a baseline and processes no observations. Missing measurements,
  thread migration or an over-limit sample fail closed and pause learning until
  explicit resume.
- The host must call `process_pending_measured` and `resume` on the same
  dedicated low-priority worker thread. The engine does not create that thread.
- The RAM gate accounts for the engine's bounded owned allocations; it is not
  a measurement of the entire app's working set. Windows runtime profiling is
  still required before activation.
- The v3 model import/export is capped at 64 KiB, well below the absolute 100 MiB
  storage ceiling. The model is bounded to 64 unscoped legacy aggregates plus 64 game-scoped
  aggregates (128 total). Schema-v2 event-only entries are retained in the
  separate legacy partition; they cannot consume game-scoped capacity;
  they are never assigned to a game by inference and cannot appear in game-scoped
  proposals.

## Current integration status and remaining gaps

The existing accepted Event Core → haptic decision → actual HID completion → explicit feedback path now carries a stable game partition key for events registered with `GameAdapter` or `AuthenticatedAdapter` trust. The key is retained in the bounded pending-feedback record and submitted through the existing LearningIngress only after the user explicitly rates the completed effect.

The Learning Engine remains the single canonical engine and worker. Its model key is now the composite (game partition key, normalized event key), and game-scoped proposals use the same composite lookup. Legacy unscoped submissions and imported schema-v2 aggregates remain isolated in a legacy-only partition.

The current Event Core has source trust and adapter-declared game IDs, but it does not yet expose a complete runtime identity-verification state machine. Therefore this integration does not authorize learning from provisional foreground-process candidates. PR #58's runtime candidate remains diagnostic-only until a separate evidence-backed resolver can bind a process/session to a canonical game identity. Adapter trust is not a substitute for that runtime resolver.

Remaining work includes:
- end-to-end integration tests proving the partition survives accepted-event, haptic decision, HID completion and explicit feedback correlation;
- Windows build/test and physical-device validation;
- identity resolver and process/session attribution work, coordinated with PR #58 without copying stale branch code;
- validation of store migration and model capacity behavior under real persisted data;
- ensuring every future proposal consumer uses `proposal_for_game` rather than the legacy unscoped `proposal` API.

No autonomous model application is introduced. Haptic Intelligence must independently validate and decide whether to apply a game-scoped proposal.

## Deliberately excluded

- FiveM, GTA, vehicle profiles, audio telemetry or other game-specific logic.
- Controller input or HID output changes.
- Automatic changes to Haptic Intelligence parameters.
- Cloud services, GPU work, external ML frameworks or new dependencies.
- Event Core, Haptic Intelligence, HID delivery, or FiveM producer integration.
- Automatic activation or startup loading of the learning model.
