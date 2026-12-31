# Universal Game Intelligence & Learning Engine — Roadmap

## Status and source of truth

This roadmap describes the next architecture and implementation work for universal game detection, stable game identity, event attribution and game-aware learning.

**The existing Learning Engine on `dev` is the only Learning Engine and the canonical implementation.** This work extends that engine. It must not introduce a second engine, parallel model store, duplicate worker, duplicate learning algorithm, or FiveM-specific learning engine.

Baseline reviewed for this roadmap:
- `dev` HEAD: `560c2581c1cd2bcf12fad3e440d93e04e406cc06`
- `src-tauri/src/learning_engine.rs` blob: `56ced1c21fc90d5c4d6bbc2af8d01861f469dfd6`
- `src-tauri/src/learning_host.rs` blob: `6830eb9a779d79e7c72338d2ba966a67ad359b42`
- `docs/LEARNING_ENGINE_V1.md` blob: `2519ea0c8cd06b7b9975e53bb1e4be4be4ea1cb7`

PR #58 (runtime detection) and PR #57 (FiveM) remain separate workstreams. Neither is to be merged, rewritten, or silently modified as part of this roadmap.

## Product invariants

1. Controller input, universal XInput and the shared DualSense output path work for supported controllers without a game catalogue entry, storefront, profile, or verified game identity.
2. Unknown games are not classified as incompatible. They receive the universal controller fallback.
3. Detection and learning are independent from Steam, Epic, GOG, Xbox and other storefronts. Optional metadata providers cannot become runtime dependencies.
4. A foreground process is only a candidate, not proof of a game.
5. Provisional identity is diagnostic only. It cannot authorize game-specific routing, telemetry, capture, or Learning Engine writes.
6. Learning data must be partitioned by a stable, verified game identity and event key. Events from different games must never aggregate into the same model entry.
7. Only accepted, sufficiently trusted and correctly attributed observations can enter learning. Haptic proposals require real output completion and explicit positive user feedback under the existing rules.
8. Audio/HUD capture remains default-deny and consent is bound to the correct game identity. Consent must never be copied to another game during identity migration.
9. No new work, locks, allocations, filesystem operations, or waits may be added to the controller input/HID hot path.
10. Preserve the existing Learning Engine's bounded queue, worker lifecycle, CPU/RAM/store limits, scoring, feedback semantics and fail-closed behavior unless a separately justified and tested change is approved.

## Current baseline findings

### Existing Learning Engine

The existing implementation already provides:
- one opt-in Learning Engine, disabled by default;
- bounded observation queue (64), model entries (64), batch size (8), and 64 KiB persistence cap;
- dedicated low-priority worker with a coalesced wake channel;
- CPU budget enforcement (1% average / 5% peak per logical CPU) and a 64 MiB engine-owned allocation ceiling;
- confidence filtering, delivery/deadline/latency metrics, explicit positive/neutral/negative feedback;
- proposals only after at least 20 successful, positively confirmed samples.

Current model aggregation is **event-key-only**. The persisted `ModelEntry` and queued `Observation` do not contain a game identity. Consequently, identical event types from different games can currently share an aggregate. This is the primary learning isolation defect to address.

The existing API intentionally strips game/source/session identifiers before enqueueing. That boundary must be evolved carefully: pass a validated, bounded, stable game partition key into the existing engine without copying raw payloads, PIDs, paths, source IDs, session IDs, or other volatile identifiers into the model.

### Integration boundary

The current architecture has Event Core accepted events with `game_id`, source trust and effective confidence, plus haptic completion/feedback plumbing. The implementation must trace the full live path and confirm where identity and confidence are preserved or discarded. In particular:
- `ControllerService::submit_accepted_game_event` currently maps accepted event metadata into haptic learning context; confirm whether game identity survives correlation through output completion and feedback.
- Pending haptic feedback currently retains event type and effective confidence; the game partition must be carried through the same bounded correlation safely.
- Audit the actual effective-confidence calculation and adapter trust registrations. Do not lower the existing learning threshold to mask a provenance/trust mismatch.
- Verify that generic process lifecycle events are not mistaken for per-game events and that adapter descriptors are tied to the verified active game identity.

### Identity and detection

The current identity foundation and foreground/process lifecycle work are incomplete for the target:
- provisional executable-path IDs are installation-scoped, not canonical game identities;
- identity verification needs explicit evidence, provenance, confidence and state transitions;
- installation identity must not require a storefront/provider key;
- process discovery must not depend solely on user-created game profiles;
- multi-process games, launchers, child processes, PID reuse, restarts and stale foreground transitions need explicit handling;
- unknown applications must not be blindly classified as games.

## Delivery plan

### Phase 0 — Baseline and integration audit

- Re-read the latest `dev` Learning Engine, LearningHost, Event Core, identity resolver, detection/session coordinator, haptics and controller service before coding.
- Compare relevant code on `dev` against PR #58's head. Never copy an older PR implementation over newer `dev` work.
- Trace event acceptance → game identity → haptic correlation → output completion → explicit feedback → LearningIngress.
- Confirm actual effective-confidence math, adapter trust registration and all call sites.
- Inventory persisted store schema and migration/rollback behavior.
- Record baseline tests and current gaps.

**Exit criteria:** a reviewed call graph, confirmed latest source SHAs, a schema migration proposal, and a test matrix. No code change in this phase.

### Phase 1 — Verified, store-independent game identity

- Define canonical `GameId` semantics independent of installation path and storefront.
- Keep `InstallationId` separate from canonical game identity.
- Add explicit identity states (candidate/provisional/verified/ambiguous/revoked as appropriate), evidence provenance and bounded confidence.
- Resolve multiple installations and versions without merging unrelated games.
- Require trusted local evidence and revalidation for process/session attribution.
- Keep uncertain identity provisional; do not write learning data or transfer consent.
- Persist resolver state only after defining integrity, schema versioning and safe migration.

**Exit criteria:** deterministic identity tests for same game/multiple installs, same-name different games, version differences, path changes, launcher handoff, ambiguity, stale process identity and restart.

### Phase 2 — Profile-independent runtime detection and session attribution

- Discover likely game processes without relying on profile lists.
- Distinguish launchers, helpers, child processes and actual game processes using evidence, not filename/title alone.
- Track process creation time with PID to prevent PID-reuse confusion.
- Handle multi-process games, rapid restarts, foreground changes, process exit and session replacement.
- Keep unknown games on universal controller fallback.
- Do not let a UI-supplied PID or unverified candidate authorize privileged capture or telemetry.

**Exit criteria:** Windows tests for baseline discovery, launcher-to-game transition, multi-process ambiguity, PID reuse, rapid restart, foreground switching and clean shutdown. False-positive handling is documented.

### Phase 3 — Extend the existing Learning Engine with game partitioning

- Modify the existing engine in place; do not create a second engine or worker.
- Replace event-only aggregation key with a bounded composite key: verified stable GameId + normalized event key.
- Carry only the minimum validated partition identifier through the existing bounded observation queue and haptic feedback correlation.
- Keep provisional, ambiguous, missing or revoked identities ineligible for model writes.
- Keep source provenance/trust and effective confidence gating explicit; do not lower thresholds as a shortcut.
- Design a versioned store migration. Legacy event-only aggregates cannot be assigned to a game by guesswork; preserve them as isolated legacy data, migrate only when safe, or retain read-only compatibility.
- Bound composite key count and serialized size under existing resource ceilings. Define eviction/overflow behavior without silently mixing games.
- Keep proposal lookup and application game-scoped.

**Exit criteria:** tests prove same event type across two games produces independent aggregates and proposals; invalid/provisional identity cannot enqueue; legacy records cannot leak into a game's model; queue and store limits remain enforced.

### Phase 4 — End-to-end event and haptic integration

- Preserve verified GameId across accepted event, haptic context, output completion and explicit feedback.
- Correlate by bounded request identity and expire stale pending feedback safely.
- Submit only completed output outcomes; do not treat command generation as delivery.
- Keep optional user feedback semantics: missing is unknown, not negative.
- Ensure learning ingress is non-blocking and isolated from HID/input.
- Make FiveM and future adapters use the same Event Core and same Learning Engine.

**Exit criteria:** integration tests cover accepted/rejected events, source trust, delivery success/failure, missed deadlines, late feedback, disconnect, game switch, stale completion and learning disabled.

### Phase 5 — Consent, privacy and migration safety

- Keep audio/HUD capture default-deny.
- Bind explicit consent to verified game identity and the relevant capture capability.
- Never migrate consent automatically across uncertain identity mappings.
- Preserve existing profile data and legacy consent records; provide explicit, reviewable migration only.
- Ensure revocation invalidates in-flight capture generations and pending operations.

**Exit criteria:** tests prove no consent transfer across games, no capture for provisional identity, immediate revocation and rollback on persistence failure.

### Phase 6 — Performance, security and release validation

- Verify no new allocations, blocking calls, locks or filesystem access enter controller/HID hot paths.
- Measure Learning Engine CPU/RAM and controller latency on Windows 11 hardware.
- Test malformed identity/evidence, oversized inputs, spoofed process metadata, PID reuse, replay/stale events, store corruption and migration rollback.
- Run Rust tests for all relevant feature sets and Windows CI.
- Perform real-device tests for controller behavior; CI alone is not proof of physical behavior.
- Keep PRs Draft until all stated gates pass. No merge or publication without review and user approval.

## PR separation and branch policy

- This PR contains roadmap/documentation only.
- A separate implementation PR will be created from the latest `dev` after the baseline audit, with code changes only and a clear dependency/reference to this roadmap.
- PR #57 and PR #58 remain separate and untouched by this roadmap.
- Do not merge or close any PR automatically.
- Before every implementation push, verify the current `dev` head and target branch head. Never force-push over unrelated work.
- Report actual test/CI results only; do not infer Windows or hardware success from source inspection.

## Definition of done

The work is complete only when one shared Learning Engine learns independently per verified game, unknown games retain universal controller support, event provenance and identity are auditable, consent is never cross-assigned, resource limits remain enforced, and Windows/real-device validation passes.
