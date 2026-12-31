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


## Universal game identity and game-aware learning extension

This section extends the existing Haptic Learning AI roadmap. It does not create a second workstream or a second Learning Engine. The existing Learning Engine and Learning Host remain the single canonical implementation; all game-aware learning work must extend them in place.

### Product and architecture invariants

1. Controller input, universal XInput and the shared DualSense output path must work for unknown or unlisted games without a catalogue entry, storefront, profile or verified game identity.
2. Unknown games are not incompatible. They continue through the universal controller fallback.
3. Detection and learning must not depend on Steam, Epic, GOG, Xbox or another storefront. Optional metadata providers may add evidence but cannot become runtime prerequisites.
4. A foreground process is a candidate, not proof that it is a game.
5. Provisional, ambiguous, missing or revoked identity is diagnostic only and cannot authorize game-specific routing, telemetry, capture or Learning Engine writes.
6. Learning aggregates must be partitioned by a stable, verified game identity and normalized event key. Identical event types from different games must never share an aggregate.
7. Only accepted, sufficiently trusted and correctly attributed observations may enter learning. Preserve actual HID completion and explicit positive-feedback requirements.
8. Audio/HUD capture remains default-deny. Consent is bound to the correct verified game identity and must never transfer across uncertain identity mappings.
9. No locks, allocations, filesystem operations or waits may be added to controller-input or HID hot paths.
10. Preserve the existing queue, worker lifecycle, CPU/RAM/store limits, scoring, feedback semantics and fail-closed behavior unless a separately justified and tested change is approved.

### Audited baseline and known gaps

- The existing engine is bounded, opt-in and disabled by default; its worker and persistence remain the canonical implementation.
- The current model aggregation key is event-key-only. ModelEntry and queued observations do not yet carry a verified game partition, so identical event types can currently aggregate across games.
- The accepted Event Core event contains a game identity and effective confidence, but the complete path through haptic context, output completion, pending feedback and Learning ingress must be traced to verify that identity is preserved.
- Pending haptic feedback must carry the same bounded verified game partition through its existing request correlation and expiry behavior.
- Effective-confidence calculation and adapter trust registrations must be audited directly. Do not lower the learning threshold to hide a provenance or trust mismatch.
- Generic process lifecycle events must not be mistaken for per-game events. Adapter descriptors must be tied to the verified active game identity.
- Provisional executable-path identifiers are installation-scoped, not canonical cross-installation game identities.
- Identity verification needs explicit evidence, provenance, confidence and state transitions. Installation identity must remain separate from canonical GameId and must not require a storefront key.
- Process discovery must not depend solely on user-created profiles. Launcher handoff, child processes, multi-process games, PID reuse, restarts and stale foreground transitions need explicit handling.

### Delivery phases for universal game intelligence

#### Phase A — Baseline and integration audit (no code changes)

- Re-read the latest dev Learning Engine, Learning Host, Event Core, identity resolver, detection/session coordinator, haptics and controller service before coding.
- Compare current dev against the latest PR #58 head. Never copy an older PR implementation over newer dev work.
- Trace accepted event → verified game identity → haptic correlation → actual output completion → explicit feedback → Learning ingress.
- Confirm effective-confidence math, adapter trust registration, call sites and generic process-event handling.
- Inventory persisted store schema and migration/rollback behavior.

Exit criteria: reviewed call graph, confirmed source SHAs, schema migration proposal and test matrix. No code change in this phase.

#### Phase B — Verified, storefront-independent game identity

- Define canonical GameId semantics independently of installation path and storefront.
- Keep InstallationId separate from canonical game identity.
- Add explicit candidate/provisional/verified/ambiguous/revoked states, evidence provenance and bounded confidence.
- Resolve multiple installations and versions without merging unrelated games.
- Require trusted local evidence and revalidation for process/session attribution.
- Keep uncertain identity provisional; do not write learning data or transfer consent.
- Persist resolver state only after defining integrity, schema versioning and safe migration.

Exit criteria: deterministic tests for same game/multiple installs, same-name different games, version differences, path changes, launcher handoff, ambiguity, stale process identity and restart.

#### Phase C — Profile-independent runtime detection and session attribution

- Discover likely game processes without relying on profile lists.
- Distinguish launchers, helpers, child processes and actual game processes using evidence, not filename/title alone.
- Track process creation time with PID to prevent PID-reuse confusion.
- Handle multi-process games, rapid restarts, foreground changes, process exit and session replacement.
- Keep unknown games on the universal controller fallback.
- Do not let a UI-supplied PID or unverified candidate authorize privileged capture or telemetry.

Exit criteria: Windows tests for baseline discovery, launcher-to-game transition, multi-process ambiguity, PID reuse, rapid restart, foreground switching and clean shutdown. Document false-positive handling.

#### Phase D — Extend the existing Learning Engine with game partitioning

- Modify the existing engine in place; do not create a second engine, worker, model store or learning algorithm.
- Replace event-only aggregation with a bounded composite key: verified stable GameId + normalized event key.
- Carry only the minimum validated partition identifier through the existing bounded observation queue and haptic feedback correlation.
- Keep provisional, ambiguous, missing or revoked identities ineligible for model writes.
- Keep source provenance/trust and effective-confidence gating explicit; do not lower thresholds as a shortcut.
- Design a versioned store migration. Legacy event-only aggregates cannot be assigned to a game by guesswork; preserve them as isolated legacy data, migrate only when safe, or retain read-only compatibility.
- Bound composite-key count and serialized size under existing resource ceilings. Define eviction/overflow behavior without silently mixing games.
- Keep proposal lookup and application game-scoped.

Exit criteria: tests prove the same event type across two games produces independent aggregates and proposals; invalid/provisional identity cannot enqueue; legacy records cannot leak into a game's model; queue and store limits remain enforced.

#### Phase E — End-to-end event and haptic integration

- Preserve verified GameId across accepted event, haptic context, output completion and explicit feedback.
- Correlate by the existing bounded request identity and expire stale pending feedback safely.
- Submit only completed output outcomes; do not treat command generation as delivery.
- Missing player feedback remains unknown, not negative.
- Keep learning ingress non-blocking and isolated from HID/input.
- FiveM and future adapters use the same Event Core and the same Learning Engine; FiveM-specific acquisition remains in its separate adapter.

Exit criteria: integration tests cover accepted/rejected events, source trust, delivery success/failure, missed deadlines, late feedback, disconnect, game switch, stale completion and learning disabled.

#### Phase F — Consent, privacy and migration safety

- Keep audio/HUD capture default-deny.
- Bind explicit consent to verified game identity and the relevant capture capability.
- Never migrate consent automatically across uncertain identity mappings.
- Preserve existing profile data and legacy consent records; provide explicit, reviewable migration only.
- Ensure revocation invalidates in-flight capture generations and pending operations.

Exit criteria: tests prove no consent transfer across games, no capture for provisional identity, immediate revocation and rollback on persistence failure.

#### Phase G — Performance, security and release validation

- Verify no new allocations, blocking calls, locks or filesystem access enter controller/HID hot paths.
- Measure Learning Engine CPU/RAM and controller latency on Windows 11 hardware.
- Test malformed identity/evidence, oversized inputs, spoofed process metadata, PID reuse, replay/stale events, store corruption and migration rollback.
- Run Rust tests for relevant feature sets and Windows CI.
- Perform real-device tests for controller behavior; CI alone is not proof of physical behavior.
- Keep implementation PRs Draft until stated gates pass. Report actual test/CI results only; do not infer Windows or hardware success from source inspection.

### PR and branch separation

- This document remains the single roadmap and architecture anchor for Haptic Learning AI and universal game-aware learning.
- Implementation belongs in a separate focused PR based on the latest dev, linked to this roadmap.
- PR #57 (FiveM adapter) and PR #58 (runtime detection) remain separate workstreams; do not silently rewrite or merge their scopes into the roadmap.
- Before every implementation push, verify the current dev and target branch heads. Never force-push over unrelated work.
- No merge, release or automatic application of learned settings without explicit review/approval.

### Additional definition of done

The universal game intelligence extension is complete only when one shared Learning Engine learns independently per verified game, unknown games retain universal controller support, event provenance and identity are auditable, consent is never cross-assigned, resource limits remain enforced, and Windows plus real-device validation passes.


## Current implementation status — 2026-12-31

- Baseline audit confirmed that the existing Learning Engine aggregates by event key only and therefore needs a game partition in its model key.
- The accepted-event to haptic completion/feedback path has been traced in the current `dev` baseline. The first implementation extension is tracked separately in PR #60.
- PR #60 adds trusted-adapter game partition propagation, composite game/event aggregation, game-scoped proposal lookup and schema-v2 legacy isolation. It remains Draft; tests, Windows CI and physical-device validation are pending.
- The current Event Core exposes source trust and adapter-declared game IDs, but not a complete process/session identity verification state machine. Provisional foreground candidates from PR #58 remain diagnostic-only and are not authorized for learning.
- No implementation PR is considered complete until its tests and validation gates pass. This status is a tracking note, not a claim of runtime or hardware validation.
