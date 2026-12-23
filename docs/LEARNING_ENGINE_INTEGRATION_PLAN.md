# Learning Engine Host Integration Plan

Status: PR #47 core, PR #48 host lifecycle, and PR #49 HID completion / learning correlation are implemented on stacked development branches. PR #49 also registers a game-independent Windows process-lifecycle source through the app-owned dispatcher. It reports process/session context only; it is not gameplay telemetry. FiveM remains outside this universal path.

## Current architecture findings

- `games::event_core::GameEventPipeline` validates adapter identity, event metadata, ordering, payload size, trust, and effective confidence. `controller::game_event_runtime::GameEventRuntime` owns the shared pipeline as Tauri-managed application state. Adapter registration and normalized ingestion are currently native Rust APIs; they are not exposed as generic frontend IPC commands.
- `haptics::HapticEngine` is a deterministic bounded event evaluator. It owns no HID handles and does not create threads.
- `controller::HapticWorkerHandle` runs the Haptic Engine on its own thread and forwards compact rumble commands to the separate HID output worker.
- `controller::OutputWorkerHandle` owns HID output and applies rumble / trigger commands. Correlated haptic rumble commands report the actual `write_feedback` result through a bounded, non-blocking completion channel.
- The Windows process-lifecycle source tracks only executable names configured in game profiles. It takes Toolhelp snapshots on a separate worker every two seconds, establishes a complete startup baseline, and emits `process.started` / `process.exited` events with PID and executable name. Failed or incomplete snapshots are discarded rather than interpreted as process exits. An empty allowlist starts no worker. The source never requests haptics.
- The FiveM bridge continues to submit its existing haptic events and vehicle trigger values directly through `ControllerService`. It is deliberately not registered with the universal dispatcher and remains outside this integration.
- The Learning Engine host is explicitly enabled by the user, persists its bounded local store, and attaches its ingress to the controller service. Learning observations are created only after an accepted event has an explicit haptic mapping and the corresponding HID output completes. The process-lifecycle adapter deliberately returns no haptic mapping and therefore creates no Learning observation.

## Required integration boundary

1. A trusted native game adapter registers with the app-owned `GameEventRuntime`, together with a separate explicit haptic mapper, then submits native telemetry through its `ingest` method. Registration must remain inside native code so adapter identity and `SourceTrust` cannot be asserted by an untrusted frontend caller. Do not add a generic frontend command that accepts arbitrary normalized events.
2. Only an event returned as `AcceptedGameEvent` may be considered for learning. Rejected, stale, duplicate, low-trust, or malformed events must never reach the learning ingress.
3. The host passes only `event.event_type` and `effective_confidence` to `LearningIngress`. Do not copy raw payloads, event IDs, process memory, source data, or game-specific objects into the learning store.
4. `GameEventRuntime` invokes the registered mapper only after Event Core acceptance and submits the mapped haptic intent through `ControllerService::submit_accepted_game_event`. The Haptic Engine continues to process haptic events on its existing worker. Learning must not run inside that worker, the USB input worker, the HID output worker, or a FiveM bridge callback.
5. The learning path receives a bounded, non-blocking observation only after the haptic decision/outcome is known. Queue-full or busy results are dropped; they must never back-pressure haptic or controller work.

## Universal process-audio feature source

The universal audio adapter is now registered by native app startup as `windows.process.audio.features` with `SourceTrust::Unverified`. A caller that has explicitly selected a process/session can start `ProcessAudioFeatureMonitor` for that PID; the monitor reuses the existing per-process WASAPI capture implementation and publishes only the newest numeric feature block to Event Core.

- Publication is capped at 10 Hz; the publisher polls its bounded capture queue every 25 ms and discards superseded blocks.
- PCM remains in the capture worker and is never placed in Event Core payloads.
- Events are `audio.scene.features` with `EntityScope::Scene`; they describe sound texture only, not a player, vehicle, weapon, damage, or other gameplay action.
- The adapter is registered as `Unverified`, and its mapper always returns no haptic intent. These observations cannot trigger haptics or become Learning samples.
- The monitor is an explicit native API, not an automatic always-on capture. The game/session owner starts it only after the user has authorized audio features for that process, retains the monitor handle for the lifetime of that game session, and calls `stop()` when the process/session ends or consent is revoked. Process discovery alone must never start audio capture.
- Startup failures (including publisher-thread creation and WASAPI device/client initialization) are returned to the caller. `ProcessAudioCapture::start` waits up to five seconds for the capture worker to initialize WASAPI and start the stream; it does not report success merely because the thread was created. Runtime capture/Event Core failures terminate the publisher, are recorded once in diagnostics, and can be queried through `last_error()`; `is_running()` lets the session owner detect an unexpectedly stopped publisher. The owner must not silently restart capture in a loop.
- The capture and publisher workers are joined on stop/drop. The source remains separate from the HID input/output workers. A game adapter that already owns a WASAPI loopback capture must reuse/fan out that capture rather than start a second capture for the same PID.
- This is a reusable universal source boundary, not a semantic audio classifier. Any future game adapter must supply its own independently validated attribution before treating audio as evidence about a specific entity or gameplay event.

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
4. Connect accepted Event Core metadata and completed haptic outcomes to the separate learning worker using bounded, non-blocking ingress. **Implemented in PR #49 branch:** the app-owned `GameEventRuntime` is managed at startup; adapters register an explicit mapper; accepted events are routed to the controller service; actual HID completions feed Learning. The process-lifecycle adapter is a context-only source: it proves process presence, not gameplay actions, and its no-haptics mapper means it is not a Learning training source. Existing FiveM telemetry and vehicle-learning sources are game-specific and must not be repackaged as a universal adapter. Generic audio features can provide scene-level measurements but are not semantic events; do not infer damage, firing, or vehicle state from audio without a separately validated attribution layer.
5. Add explicit user-feedback UI and storage only after the technical outcome path is verified.
6. Measure CPU, RAM, storage, and controller input / HID latency on Windows under idle, event bursts, disable, pause, and resume conditions.

## Non-goals

- No FiveM-specific learning logic in the universal engine.
- No changes to controller input polling, input forwarding, or hot-path locks.
- No synchronous learning calls from haptic or HID output code.
- No network dependency, GPU work, or automatic activation.
- No release or merge without explicit approval.


## Generic game-session lifecycle and explicit audio consent

- The Windows process lifecycle monitor forwards process start/exit changes to a separate \`GameSessionCoordinator\`; process discovery and session management remain game-independent.
- Existing processes found in the initial baseline establish active session state without emitting synthetic Event Core process-start events.
- Game profiles carry an \`audioCaptureEnabled\` opt-in flag. Missing flags in older profile files deserialize as \`false\`; default profiles also keep audio capture disabled.
- Audio capture starts only for an exact executable-name match whose profile explicitly enables audio capture. The user-facing/native consent command is \`set_game_audio_capture_consent(profileId, enabled)\`; disabling consent stops and joins the active capture session.
- Generic process features and FiveM telemetry subscribe to a shared per-PID capture owner. At most one WASAPI stream is opened for a process; consumers receive separate bounded feature queues with timestamps normalized to their own session start. The stream is stopped and joined after the final subscriber releases it. FiveM's audio path is governed by the same GTA profile consent and remains optional; native FiveM telemetry continues without audio.
- The coordinator uses its own bounded message queue and worker. WASAPI startup never runs on the process polling thread, HID worker, or UI thread. Process exits remove the associated audio monitor.
- Process detection alone does not authorize haptics or claim gameplay semantics. Audio remains Unverified scene context and has no haptic mapper. Games with telemetry adapters do not need audio capture.
- Saving unrelated profile settings preserves the dedicated audio consent choice; the consent command is the only path that changes it.
