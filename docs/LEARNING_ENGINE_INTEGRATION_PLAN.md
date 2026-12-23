# Learning Engine Host Integration Plan

Status: PR #47 core, PR #48 host lifecycle, and PR #49 HID completion / learning correlation are implemented on stacked development branches. PR #49 now registers a game-independent Windows process-lifecycle source through the app-owned dispatcher. It reports only process start/exit context; it is not gameplay telemetry. FiveM gameplay telemetry remains outside this universal path.

## Current architecture findings

- `games::event_core::GameEventPipeline` validates adapter identity, event metadata, ordering, payload size, trust, and effective confidence. `controller::game_event_runtime::GameEventRuntime` owns the shared pipeline as Tauri-managed application state. Adapter registration and normalized ingestion are currently native Rust APIs; they are not exposed as generic frontend IPC commands.
- `haptics::HapticEngine` is a deterministic bounded event evaluator. It owns no HID handles and does not create threads.
- `controller::HapticWorkerHandle` runs the Haptic Engine on its own thread and forwards compact rumble commands to the separate HID output worker.
- `controller::OutputWorkerHandle` owns HID output and applies rumble / trigger commands. For correlated haptic rumble, it now reports the actual `write_feedback` result through a bounded, non-blocking completion channel.
- The FiveM bridge continues to submit its existing haptic events and vehicle trigger values directly through `ControllerService`. It is deliberately not registered with the universal dispatcher and remains outside this integration.
- The Learning Engine host is explicitly enabled by the user, persists its bounded local store, and attaches its ingress to the controller service. The process-lifecycle adapter is registered at startup with `LocalProcess` trust and a mapper that always returns no haptic action. It emits process context only for executable names in the configured game profiles; it cannot infer in-game actions.

## Required integration boundary

1. A trusted native game adapter registers with the app-owned `GameEventRuntime`, together with a separate explicit haptic mapper, then submits native telemetry through its `ingest` method. Registration must remain inside native code so adapter identity and `SourceTrust` cannot be asserted by an untrusted frontend caller. Do not add a generic frontend command that accepts arbitrary normalized events.
2. Only an event returned as `AcceptedGameEvent` may be considered for learning. Rejected, stale, duplicate, low-trust, or malformed events must never reach the learning ingress.
3. The host passes only `event.event_type` and `effective_confidence` to `LearningIngress`. Do not copy raw payloads, event IDs, process memory, source data, or game-specific objects into the learning store.
4. `GameEventRuntime` invokes the registered mapper only after Event Core acceptance and submits the mapped haptic intent through `ControllerService::submit_accepted_game_event`. The process-lifecycle mapper intentionally returns no haptic mapping. The Haptic Engine continues to process haptic events on its existing worker. Learning must not run inside that worker, the USB input worker, the HID output worker, or a FiveM bridge callback.
5. The learning path receives a bounded, non-blocking observation only after the haptic decision/outcome is known. Queue-full or busy results are dropped; they must never back-pressure haptic or controller work.

## Technical outcome measurement gap

The Haptic Worker now attaches a request ID, enqueue timestamp, 500 ms dispatch deadline, and bounded completion sender to each rumble command. The HID output worker acknowledges the actual `write_feedback` result, records dispatch latency, and marks completions that finish after the deadline. The completion callback uses `try_send`; a full or disconnected receiver drops the sample rather than blocking the HID output worker. The 500 ms budget is aligned with the existing Haptic Engine event freshness window, but remains a separate output-dispatch deadline.

The bounded completion path from the HID output worker reports:
- whether the HID write succeeded (not merely whether the command was queued),
- whether the output deadline was missed,
- dispatch latency measured at the output boundary.

The completion path is asynchronous and non-blocking for the Haptic Worker. It does not wait for the HID worker or hold any lock used by controller input. If completion cannot be delivered, learning discards that sample rather than inferring success.

## Worker lifecycle and off switch

- Learning starts disabled and must not collect events while disabled.
- To honor the no-background-activity requirement, the host must not leave a polling or timer-driven learning worker running while learning is disabled. Start the low-priority worker only on explicit enable; stop it on explicit disable and preserve the bounded model store.
- The worker owns CPU accounting and model updates. It uses bounded batches and the existing resource gates; it never creates additional worker threads.
- A budget pause is not an implicit re-enable. Only an explicit user action may resume learning.
- The worker must be independent from the Haptic Worker so a learning stall or budget pause cannot delay rumble generation or HID output.

## User feedback

Technical delivery metrics and explicit user feedback remain separate inputs. No positive feedback may be inferred from silence, a successful HID write, or the absence of a complaint. Until a deliberate UI exists, missing user feedback remains `None`; it is not negative feedback.

## Implementation sequence

1. Complete PR #47 CI and review the game-independent ingress changes. **Complete:** PR #47 CI passed; the follow-on branch is stacked on its exact head.
2. Add a host-owned lifecycle/controller for explicit enable/disable and bounded local store persistence, without connecting to haptics yet. **Implemented in this follow-on:** explicit Settings switch, no startup activation, a dedicated low-priority worker that blocks on coalesced event notifications, explicit stop/join, bounded 64 KiB local model persistence, and persistence on disable or budget pause.
3. Add an asynchronous HID output completion acknowledgement. **Implemented in PR #49 branch:** successful/failed write classification, dispatch latency, 500 ms deadline tracking, and non-blocking handling of full/disconnected completion queues are covered by unit tests. Physical-device disconnect and Windows HID runtime behavior still require real-controller validation.
4. Connect accepted Event Core metadata and completed haptic outcomes to the separate learning worker using bounded, non-blocking ingress. **Implemented in PR #49 branch:** the app-owned `GameEventRuntime` is managed at startup; the Windows process-lifecycle adapter registers with `LocalProcess` trust and emits `process.started` / `process.exited` events for configured profile executables. Its mapper never generates haptics. The source uses Toolhelp process snapshots on a separate worker with a two-second polling interval and a startup baseline, so it does not create a burst of synthetic start events. This is process/session context only, not semantic gameplay telemetry. Existing FiveM telemetry and vehicle-learning sources are game-specific and must not be repackaged as a universal adapter. The current generic audio-feature modules are not, by themselves, a trustworthy source of semantic game events; do not infer events such as damage, firing, or vehicle state from audio without a separately validated attribution layer.
5. Add explicit user-feedback UI and storage only after the technical outcome path is verified.
6. Measure CPU, RAM, storage, and controller input / HID latency on Windows under idle, event bursts, disable, pause, and resume conditions.

## Non-goals

- No FiveM-specific learning logic in the universal engine.
- No changes to controller input polling, input forwarding, or hot-path locks.
- No synchronous learning calls from haptic or HID output code.
- No network dependency, GPU work, or automatic activation.
- No release or merge without explicit approval.
