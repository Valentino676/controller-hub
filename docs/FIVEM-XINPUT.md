# FiveM adapter: architecture, scope and delivery roadmap

## Purpose

FiveM is an optional, game-specific context adapter. It identifies the actual FiveM GTA game process and supplies only additional FiveM-specific context to Controller Hub's universal game-intelligence pipeline.

**Architecture rule:** FiveM supplies game context. Controller Hub owns general intelligence, controller processing, haptics, learning, capture and session infrastructure.

The adapter must not become a parallel controller, haptics, learning, HUD, audio, video or OCR subsystem.

## Responsibility boundaries

| Capability | Owner | FiveM adapter responsibility |
| --- | --- | --- |
| Game/process detection and session lifecycle | Universal Game Detection | Provide a FiveM-specific process signature only where the universal resolver needs an adapter |
| Game identity and profile resolution | Universal Game Identity | Supply a stable FiveM/GTA context identifier through the accepted adapter contract |
| Controller discovery and DualSense processing | Universal Controller Backend | None |
| XInput translation, virtual output and helper lifecycle | Universal Controller Backend | None |
| Rumble and adaptive triggers | Universal Haptics | Supply context only; never calculate or write controller output |
| Haptic learning and model storage | Central Learning Engine | Supply accepted event metadata only; no local model or learning worker |
| HUD, audio, video capture and OCR | Universal Game Intelligence | No duplicate capture, OCR, consent or capture-worker implementation |
| General telemetry transport and session management | Universal Game Intelligence / Detection | Publish validated FiveM-specific context through the existing contract |
| FiveM-specific vehicle and gameplay context | FiveM adapter | Primary responsibility |

These boundaries are architectural targets, not proof that every universal capability is already complete. Each dependency must be verified against the current `dev` implementation before integration. Missing or experimental universal capabilities must be documented as gaps; they must not be silently treated as shipped or rebuilt inside FiveM.

## Adapter responsibilities

The adapter may provide, when a reliable source exists:

- Vehicle speed, RPM, current gear and vehicle state.
- Vehicle damage and other available vehicle parameters.
- Vehicle entry/exit and driving-state transitions.
- Relevant FiveM gameplay events and contextual metadata.
- Source provenance, timestamps, confidence/quality information and session identity.

All incoming data must be bounded, schema-validated and associated with the exact active FiveM session. Unknown, stale, malformed, contradictory or unauthenticated data must fail closed or be discarded with actionable diagnostics.

The adapter publishes context to Universal Game Intelligence. The central intelligence decides whether and how the context is used. The adapter must not decide haptic output, trigger behavior, controller routing or learning strategy.

## Server-independent operation

Normal player functionality must not require server-admin cooperation, server.cfg changes, mandatory server resources or server-side installation.

- Local features must remain usable without server cooperation.
- Optional integrations that require server resources must be explicitly labelled optional and must never be the only data path.
- Missing optional telemetry must degrade gracefully; no values may be fabricated or inferred as authoritative.
- Do not claim that arbitrary multiplayer client state is available through a local resource unless that access path is technically verified.

## Capture and consent boundary

HUD, audio, video and OCR belong to the universal capture/intelligence architecture. FiveM must not maintain a second capture pipeline or duplicate consent state.

Before depending on those capabilities, verify their actual implementation, supported packaging modes, consent behavior, identity revalidation and runtime maturity on `dev`. Record gaps in the universal architecture documentation and keep them outside the FiveM adapter until the shared implementation is ready.

In particular, the known Windows.Media.Ocr / Package Identity limitation in the current unpackaged NSIS build must remain a documented platform limitation. Do not work around it by adding a FiveM-specific OCR backend.

## Data and trust contract

Every FiveM context message should carry:

- A schema/version identifier.
- A canonical game/session identifier supplied by the trusted session resolver.
- Process identity evidence sufficient to distinguish PID reuse and rapid restarts (including process start time where applicable).
- Event type and bounded payload.
- Source/provenance identifier.
- Monotonic or otherwise validated event timestamp and freshness limits.
- Confidence/quality metadata where the source is estimated rather than authoritative.

Security requirements:

- Validate message size, field ranges, enum values, timestamps and numeric finiteness.
- Reject stale messages and events from a previous or mismatched session.
- Do not trust a process name alone as proof of a valid session.
- Avoid untrusted IPC, arbitrary paths, command execution or implicit network access.
- Keep session transitions atomic; clear cached context on exit, restart, identity change or resolver ambiguity.
- Store only data necessary for the feature; avoid personal or sensitive data.
- Use the existing consent system for any capture that requires consent. Do not create a second consent authority.

## Consolidation rules for existing pull requests

This work is tracked in a dedicated FiveM adapter pull request, separate from unrelated Learning Engine and universal runtime-detection work.

| Existing PR | Required disposition |
| --- | --- |
| #57 | Audit every change. Retain only the FiveM-specific process adapter and required integration glue. Move or leave universal controller, helper, capture and intelligence responsibilities in their canonical systems. Do not merge the current broad PR as-is. |
| #55 | Inspect the diff and preserve only unique, still-required FiveM context work. Do not retain a FiveM-owned HUD/OCR/capture implementation. Close only after any required non-duplicate change is accounted for. |
| #46 | Inspect telemetry, consent, session and server-independence requirements. Keep only genuinely FiveM-specific context integration; reuse universal consent/session facilities where implemented. |
| #43, #42, #41, #39, #38, #2 | Review historical changes for unique behavior or regressions. Do not restore old code without checking current `dev`. |
| Other open PRs | Check overlap and dependencies before changing any PR or branch. Do not alter unrelated workstreams. |

No PR may be merged or closed solely because its title or description suggests overlap. Compare its current diff with `dev`, inspect unique behavior, run relevant tests and record the disposition. Preserve all non-redundant behavior. Any superseded PR must link to the replacement PR and state what was transferred or intentionally dropped.

## FiveM adapter roadmap

### Phase 1 — Repository audit and PR consolidation

Tasks:
- Re-check the current `dev` head and all relevant open and historical FiveM PRs.
- Compare each PR's full diff against `dev`; identify unique changes, duplicates, dependencies and conflicts.
- Inspect the current universal detection, identity, session, controller, haptics, learning, capture and consent implementations.
- Produce a file-by-file ownership map and record verified capability maturity.
- Prepare the smallest focused adapter change set and document each PR's disposition.

Acceptance criteria:
- Every relevant PR has a documented keep, transfer, supersede or close decision.
- No unique behavior is lost without an explicit reason.
- No universal subsystem is reimplemented in FiveM.
- Unrelated PRs and branches remain untouched.

Tests/evidence:
- PR diff and commit-history review.
- Current `dev` source inspection.
- Existing tests for all touched integration points.

Risks:
- Historical PR descriptions may overstate what was actually implemented.
- Similar functionality may differ in trust, consent or lifecycle semantics.

### Phase 2 — Minimal adapter contract

Tasks:
- Define the narrow process/context adapter interface required by the existing universal resolver.
- Define versioned FiveM event and vehicle-context schemas.
- Reuse canonical game identity and session lifecycle.
- Define bounded payload sizes, freshness, provenance and validation behavior.
- Keep feature flags optional and ensure non-FiveM builds do not gain FiveM-only workers.

Acceptance criteria:
- The adapter contains only FiveM-specific identification and context mapping.
- Universal core modules do not gain FiveM process-name branches.
- No duplicate controller, haptic, learning, capture or consent service is introduced.
- Unknown or ambiguous identity fails closed.

Tests:
- Schema/range/finiteness validation.
- Unknown event and unsupported schema rejection.
- Stale session, PID reuse and rapid restart cases.
- Feature-disabled and adapter-only build/test configurations.

Risks:
- Existing universal contracts may not yet support all required metadata; document gaps instead of widening the adapter.

### Phase 3 — FiveM-specific context integration

Tasks:
- Identify reliable, locally available sources for vehicle and gameplay context.
- Implement only sources that work without mandatory server cooperation.
- Label optional integrations and source quality explicitly.
- Publish structured events into Universal Game Intelligence.
- Gracefully handle absent, delayed or contradictory data.

Acceptance criteria:
- Every exposed value has a verified source and provenance.
- No fabricated vehicle values or unsupported server dependency.
- Context is bound to the active FiveM session and cannot leak across sessions.

Tests:
- Valid/invalid vehicle-state payloads.
- Vehicle enter/exit and state transitions.
- Missing optional source and source failure.
- Session switch and stale event rejection.

Risks:
- FiveM may not expose some multiplayer context locally without an optional resource; such fields remain unavailable rather than guessed.

### Phase 4 — Universal intelligence integration

Tasks:
- Route accepted FiveM context through the existing Universal Game Intelligence contract.
- Reuse universal capture/OCR/audio only after implementation and packaging support are verified.
- Reuse the central Learning Engine and Haptics path; do not add FiveM-specific learning profiles or output decisions.
- Preserve provenance and confidence through fusion and downstream consumers.

Acceptance criteria:
- One canonical intelligence, learning and haptics path.
- No FiveM-specific capture or OCR implementation.
- No raw screenshot/audio data used as authoritative vehicle telemetry.
- Untrusted or low-confidence observations cannot authorize controller output or learning.

Tests:
- Context-to-intelligence contract tests.
- Provenance/confidence propagation.
- Consent denial/revocation where shared capture is involved.
- Regression tests proving no duplicate haptic or learning path.

Risks:
- Universal capture or learning integration may still be incomplete; release claims must reflect actual maturity.

### Phase 5 — Lifecycle, resilience and performance

Tasks:
- Test process start/exit, rapid restart, PID reuse and ambiguous multiple-process states.
- Ensure all context caches and workers are session-bound and shut down deterministically.
- Verify IPC framing, authentication/authorization where applicable, timeout and recovery behavior.
- Bound queues and avoid blocking controller/HID hot paths.
- Measure CPU and memory overhead under normal and failure conditions.

Acceptance criteria:
- No stale context after session end or identity change.
- No orphan worker/process and no cross-session data leakage.
- Adapter failure cannot interrupt universal controller input/output.
- Resource use remains bounded and documented.

Tests:
- Process/session lifecycle and recovery tests.
- Malformed/oversized IPC input and timeout tests.
- Worker shutdown and queue saturation tests.
- Regression/performance measurements with reproducible environment details.

Risks:
- CI cannot prove real Windows process timing or physical controller behavior.

### Phase 6 — Release readiness

Tasks:
- Run Windows 11 build and test matrix for default, adapter-only and combined supported features.
- Validate FiveM Legacy process identification and session transitions on a real Windows system.
- Verify DualSense/XInput behavior only through the universal backend.
- Verify helper lifecycle, reconnect and recovery using the existing universal test plan.
- Review privacy, consent, dependency and security boundaries.
- Record hardware and gameplay evidence separately from CI evidence.

Acceptance criteria:
- CI and all required software tests pass.
- No unresolved critical/high security or session-isolation issues.
- Physical Windows/FiveM tests are documented; untested capabilities remain explicitly experimental.
- No stable/public release claim is made from CI-only evidence.

Tests/evidence:
- Windows CI run and exact commit SHA.
- Manual Windows 11 / FiveM Legacy test report.
- Security and privacy review.
- Recovery and sustained-session results.

Risks:
- Physical device, driver and gameplay behavior cannot be established by source inspection or CI alone.

## Current release limitations

The following must not be represented as complete without evidence:
- Universal capture/OCR availability in the unpackaged NSIS build.
- Complete FiveM-to-universal-learning integration.
- Reliable native availability of every proposed vehicle/gameplay field.
- Physical DualSense output, rumble, adaptive-trigger behavior and end-to-end latency.
- Sustained-session stability and helper recovery on real Windows 11 hardware.

## Validation record

Record only tests actually executed. For each run, include commit SHA, command/workflow, platform, result and relevant limitations. Pending tests must be marked pending; CI success must not be presented as proof of physical hardware behavior.

## Related documentation

- [Universal controller compatibility](CONTROLLER-COMPATIBILITY.md)
- [Universal Game Intelligence](UNIVERSAL_GAME_INTELLIGENCE.md)
- [Windows and FiveM validation plan](TEST-PLAN.md)

## Phase 1 audit findings — PR #46 and PR #55

The current `dev` tree was inspected directly. The shared process-audio pipeline and telemetry/fusion runtime exist, but there is no general-purpose Windows HUD/window-capture service in the current `dev` source tree. This distinction must remain explicit: an audio source is not proof that a universal video-capture service already exists.

### PR #46 — superseded; do not merge

- The PR adds a frontend-supplied pixel-buffer command (`process_fivem_hud_frame`). This makes the UI the source of frame bytes rather than using a shared, trusted capture service.
- It adds a FiveM-specific HUD OCR parser/consent path and modifies `controller/service.rs` with a separate local drive-assist worker.
- The `controller/service.rs` branch version is materially older than current `dev` and would overwrite newer universal haptic-learning, HID-completion and learning-ingress changes if merged as-is.
- The drive-assist prototype is not native vehicle telemetry and must not be presented as such. Its user-armed R2/L2 fallback is deferred for a separate review in the universal haptics architecture; it is not transferred into the FiveM adapter.
- The no-server requirements are already represented in `docs/FIVEM_NO_SERVER_MODE.md`. The additional PR document does not justify retaining the stale runtime implementation.

**Disposition:** close as superseded/out of scope. No runtime code from #46 is merged. Preserve the manual drive-assist idea as a deferred universal-haptics design item, not as FiveM adapter code.

### PR #55 — superseded; do not merge

- The PR improves the capture trust boundary compared with #46: it captures a frame from the verified FiveM process window, keeps frames in memory, bounds/downscales the image, and revalidates process identity and consent generation.
- However, it still introduces a FiveM-only Windows Graphics Capture implementation, FiveM-specific consent state and a FiveM OCR pipeline. That directly violates the ownership rule that capture, OCR and consent are universal services.
- The OCR implementation also has a known Windows.Media.Ocr / Package Identity limitation in the current unpackaged NSIS build. A FiveM-only workaround is not acceptable.
- The useful security properties (default-deny consent, generation invalidation, process identity checks, bounded frame size, no disk persistence, visible OS capture border and deterministic worker shutdown) should be treated as requirements for the future shared capture service. They are not a reason to keep a duplicate FiveM subsystem.

**Disposition:** close as superseded/out of scope. No FiveM-specific capture or OCR code is merged. Revisit these safeguards only as part of the universal capture/intelligence implementation.

### Consolidated workstream

- #62 remains the architecture and roadmap record.
- #63 remains the narrow process-adapter implementation.
- #46 and #55 are not dependencies of #63 and must not be merged into it.
- #57 remains open until its remaining non-duplicate changes are audited against #63 and the universal systems.
- The deferred manual drive-assist idea requires a separate universal-haptics review before implementation.