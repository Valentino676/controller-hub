# Universal Learning Engine v1 — implementation boundary

## Purpose

The Learning Engine is a game-independent, opt-in consumer of accepted Event Core
events and quality-scored haptic outcomes. It is separate from Haptic Intelligence,
controller input, HID output and all game adapters.

## Data flow

1. A game adapter submits an event to the universal Event Core.
2. The Event Core validates and accepts it.
3. Haptic Intelligence evaluates the event and emits a compact outcome together
   with an explicit quality score.
4. An accepted-event consumer may submit that pair through
   `LearningIngress::submit`.
5. The Learning Engine aggregates only the event-type key, accepted confidence,
   applied intensity and quality score.
6. A proposal is exposed only after at least 20 positive, confidence-weighted
   samples. Haptic Intelligence must independently validate and decide whether
   to apply it.

Raw event payloads, event IDs, source IDs, session IDs and game-specific data are
not copied into the learning queue or model.

## Resource and lifecycle rules

- The engine starts disabled.
- Disabling it prevents new observations, clears queued observations and keeps
  the learned store.
- Re-enabling requires an explicit call; there is no automatic restart.
- Queue capacity is 64 observations; producer submission uses `try_lock` and
  drops on contention/full capacity instead of waiting.
- A processing call handles at most eight observations and creates no thread,
  timer, filesystem watcher or network task.
- A resource snapshot must describe the dedicated learning worker and include
  60-second average CPU, 2-second peak CPU and engine-owned memory.
- Limits are 1% average CPU per logical core, 5% peak CPU per logical core,
  and 64 MiB engine-owned memory. Missing, stale, malformed or over-limit
  snapshots fail closed and pause learning until explicit resume.
- Serialized model import/export is capped at 100 MiB. The model itself is
  further bounded to 64 event-type aggregates.

## Current integration status and explicit gap

This commit adds the isolated learning core and its typed integration boundary.
It does **not** yet start a worker or connect the module to the running
Haptic Intelligence pipeline.

The current Event Core exposes accepted events, but the existing haptics
evaluator does not yet expose a trustworthy quality-feedback signal. A motor
command alone is not evidence that an effect was successful. The host-side
integration must therefore define and validate that signal before it submits
observations.

The host must also provide a real resource sampler for the dedicated learning
worker. The core validates the supplied measurements and pauses on violations;
it does not fabricate CPU or memory measurements. Until worker-level sampling
and the haptic outcome source are integrated and tested, the resource limits
are guarded by the API contract but must not be described as fully measured
runtime enforcement.

## Deliberately excluded

- FiveM, GTA, vehicle profiles, audio telemetry or other game-specific logic.
- Controller input or HID output changes.
- Automatic changes to Haptic Intelligence parameters.
- Cloud services, GPU work, external ML frameworks or new dependencies.
- UI settings and persistence automation; the host can explicitly persist the
  bounded store and wire the enable switch in a later integration step.
