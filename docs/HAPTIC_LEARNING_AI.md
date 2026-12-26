# Controller Hub — Haptic Learning AI

Status: architecture and implementation roadmap. This document is the persistent reference for the Haptic Learning AI workstream and must be updated as decisions and implementation change.

## Vision

Build a small, local, opt-in adaptive learning system that improves Controller Hub's haptic experience over time. It should learn from trustworthy game events, actual controller-output results, and deliberate player feedback. The goal is to propose better haptic and adaptive-trigger parameters without compromising controller input, HID output, application stability, privacy, or performance.

This is not intended to be a cloud AI, a large neural network, or a GPU workload. Start with bounded, explainable, deterministic/statistical learning. Add complexity only when measured evidence shows it is necessary.

## Product goals

1. **Adaptive triggers:** improve accelerator and brake resistance and response using validated vehicle/game context and player feedback.
2. **Rumble and haptics:** learn suitable intensity, duration, balance, and response for distinct event types.
3. **Context-aware behavior:** distinguish event categories and relevant contexts without mixing unrelated games or sources.
4. **Personalization:** allow the player's explicit ratings and preferences to influence future proposals.
5. **Safe improvement:** learned values are proposals, not commands. Validate, clamp, review, and apply them through the existing Haptic Intelligence / trigger output path.
6. **Persistence:** keep a small bounded local model that survives application restarts and can be reset by the user.
7. **Performance:** remain independent of controller input and HID hot paths; fail closed when resource measurements or data quality are unavailable.

## Existing foundation (verified in the current code)

- `src-tauri/src/learning_engine.rs` contains an opt-in bounded statistical learning core.
- `src-tauri/src/learning_host.rs` provides explicit host lifecycle, worker management, and bounded local persistence.
- `src-tauri/src/games/event_core.rs` validates and accepts normalized game events before they can be considered for learning.
- `src-tauri/src/haptics.rs` carries accepted event provenance with the selected haptic decision.
- The HID output completion path reports actual write success, deadline status, and dispatch latency; queued commands alone are not treated as delivered effects.
- `src-tauri/src/games/adaptive_haptics.rs` currently calculates throttle and brake trigger resistance from live vehicle inputs and handling references. Its present calculation is rule-based, not trained by the Learning Engine.
- Learning proposals currently describe event-key quality, successful samples, latency, and suggested intensity. The proposal is not yet a general parameter-learning interface for adaptive triggers.

## Learning rules and safety boundaries

- Learning is disabled by default and starts only after an explicit user action.
- No raw event payloads, process memory, personal data, or unnecessary game-specific identifiers are stored in the learning model.
- Only accepted, sufficiently trusted Event Core events may enter the learning path.
- A sample is not considered a successful haptic experience merely because a command was generated or queued. Use the actual HID completion result and deadline measurement.
- Missing player feedback means unknown, not positive or negative.
- Positive-success thresholds must remain conservative. The current core requires at least 20 positive, confidence-weighted successful samples before exposing a proposal.
- Learning must never block or run on controller input, haptic evaluation, or HID output workers.
- Keep queues, batches, model entries, persistence size, CPU, and memory bounded.
- If measurements are missing, invalid, over budget, or the worker fails, pause/disable learning safely. Never silently resume.
- Learned proposals must be independently validated and clamped by the consuming Haptic Intelligence or adaptive-trigger component. The model must never write directly to HID.
- Universal learning stays game-independent. FiveM-specific telemetry and mappings remain in a separate adapter and must not become hidden universal assumptions.
- Audio features are scene context only unless a separately validated adapter proves semantic attribution. Do not infer damage, firing, vehicle state, or other gameplay events from raw audio features.

## Target architecture

1. **Trusted input:** a native game adapter emits normalized events through Event Core with source trust, confidence, ordering, and freshness validation.
2. **Haptic decision:** Haptic Intelligence evaluates accepted events and creates the output decision with exact event provenance.
3. **Measured outcome:** the HID output worker reports actual delivery, deadline status, and dispatch latency through a bounded non-blocking completion path.
4. **Player feedback:** a deliberate UI lets the player rate a recent effect or tune a preference. No feedback is inferred from silence.
5. **Learning:** the dedicated low-priority Learning Engine aggregates compact observations locally.
6. **Proposal:** the engine produces a bounded, explainable proposal with sample count, confidence/quality, and measured latency.
7. **Validation and application:** the relevant consumer validates the proposal against hard safety limits and the active profile. Applying or rejecting a proposal is explicit and observable.
8. **Persistence and reset:** save the bounded local model atomically; provide a user-controlled reset and clear status.

## Implementation roadmap

### Phase 0 — Preserve the foundation
- Keep the existing Learning Engine and host lifecycle as the starting point.
- Verify that the current dev branch contains the merged universal Event Core / HID completion integration.
- Document the exact current integration status and any remaining gaps before extending behavior.

### Phase 1 — Close the current learning loop
- Verify end-to-end accepted Event Core event → haptic decision → actual HID completion → Learning ingress.
- Add diagnostics for accepted, rejected, dropped, and processed learning samples without logging sensitive payloads.
- Add user feedback UI for a recent haptic effect (positive / neutral / negative or a similarly clear rating).
- Make enabled/disabled/paused/error state, model status, and reset action visible to the user.
- Test disable, restart, corrupt store, worker failure, and resource-budget pause/resume behavior.

### Phase 2 — Learn haptic parameters
- Define a typed parameter proposal rather than applying raw model output.
- Learn only parameters that can be tied to a validated event category and measured outcome.
- Start with a small, explainable set such as intensity and duration; keep motor balance and event-specific behavior behind separate validation.
- Compare proposals against the current baseline and reject regressions.
- Provide deterministic tests for confidence, sample thresholds, bounds, and invalid data.

### Phase 3 — Adaptive-trigger learning
- Define separate throttle and brake learning contexts and parameter bounds.
- Use validated live telemetry as the primary signal; handling metadata is a prior/reference, not ground truth.
- Incorporate player feedback about trigger feel and measured consistency, not just vehicle speed or pedal input.
- Learn conservative corrections to the existing rule-based output rather than replacing it with an opaque model.
- Validate per game/profile and prevent one vehicle or game context from contaminating another.
- Keep FiveM-specific acquisition in its adapter; the learning interface remains universal.

### Phase 4 — Personalization and broader context
- Add explicit per-user preference controls and profile-scoped learning where appropriate.
- Evaluate whether event/context-specific models materially improve outcomes.
- Only consider more complex models after collecting sufficient high-quality data and benchmarking accuracy, CPU, RAM, latency, storage, and stability.

### Phase 5 — Release readiness
- Run Windows runtime profiling on supported hardware.
- Test real controller delivery and adaptive-trigger behavior with physical devices.
- Verify no measurable regression to controller input latency, HID output reliability, game compatibility, or application startup.
- Document model versioning, migration, reset, and rollback.
- Do not claim autonomous AI improvements until repeatable measurements demonstrate them.

## Definition of done

A phase is complete only when:
- its scope and behavior are documented;
- automated tests cover success, invalid input, boundaries, and failure paths;
- the feature is opt-in and has a working off switch;
- resource and hot-path isolation are verified;
- proposals are validated before application;
- Windows/device runtime validation is completed where hardware behavior is involved;
- the observed improvement is compared against a baseline.

## Working agreement

- This PR is the long-lived tracking and architecture anchor for Haptic Learning AI.
- Implement later phases as focused commits or follow-up PRs linked back to this document.
- Update this document whenever architecture, thresholds, data sources, safety rules, or phase status changes.
- Do not merge unrelated controller compatibility or FiveM work into this learning workstream.
- No release, merge, or automatic application of learned settings without explicit review/approval.
