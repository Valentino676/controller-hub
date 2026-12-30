# Universal Game Intelligence and HUD Capture

Status: architecture requirement for Controller Hub. This document defines the target contract for the universal game intelligence path. It does not claim that every game or HUD layout is already supported.

## Product goal

Controller Hub should deliver a consistent PlayStation-first controller experience across supported PC games. A game-specific adapter is an optional high-quality data source, not a prerequisite for useful haptic behavior.

When a game does not expose telemetry, Controller Hub must be able to fall back to locally observed sources such as manually authorized HUD capture/OCR, process audio features, and controller input. The system must expose source quality and uncertainty rather than inventing game state.

**A game catalogue/profile is never a prerequisite for controller operation.** Universal controller input, the shared DualSense output path, and universal XInput compatibility must continue to work for an unknown game without creating or downloading a profile. Known profiles may enrich display names, game-specific mappings, trusted telemetry capabilities, or HUD layout metadata only. Unknown games must remain usable through the generic controller path; they must not be reported as unsupported merely because no profile matches.

## Required architecture

```text
Game adapters ───────────────┐
Universal HUD capture/OCR ───┤
Process audio features ──────┼──> Universal Telemetry Fusion
Controller input context ────┤             |
Other validated sources ─────┘             v
                                  Universal Game Intelligence
                                             |
                                  Haptic Intelligence
                                             |
                                 DualSense HID output path
                                             |
                              Haptic outcome / user feedback
                                             |
                                  Universal Learning Engine
```

All game-specific and generic sources must converge on one shared intelligence and haptic decision path. No game adapter may create a second virtual controller, HID output worker, or independent haptic backend.

## Universal HUD capture contract

HUD capture is a game-independent capability. It must not be compiled, named, consented, or routed as a FiveM-only feature.

- Capture targets a process/window selected by a trusted native game-session resolver. A frontend caller must not be allowed to submit an arbitrary PID and thereby gain a general screen-capture primitive.
- HUD target discovery must not depend solely on catalogue entries. A separate generic process/window discovery layer must identify candidate game windows and validate their process identity. Catalogue matches are optional enrichment, not the discovery allowlist.
- The capture API accepts a verified process identity (PID plus process creation time), not a game name or executable substring.
- The process identity is checked before capture, after capture, and after OCR. PID reuse, process exit, window replacement, or ambiguous windows fail closed.
- The initial capture mode remains manual and one-frame-at-a-time. Continuous capture requires a separate product/security review and explicit opt-in.
- Consent is universal, local, default-deny, revocable immediately, and generation-bound so a stale in-flight capture cannot publish after revoke/re-grant.
- Captured frames remain in memory. Do not persist screenshots by default. Keep strict source-frame and OCR-frame memory bounds, downscale before OCR, and retain the visible Windows capture border.
- OCR output is contextual and confidence-scored. It must not independently prove player identity, driver-seat identity, pedal position, firing, damage, or any other action that it cannot reliably observe.
- HUD layouts vary by game, resolution, scale, localization, mods, and user customization. Use explicit supported layout profiles and calibration where needed; never assume one universal fixed screen coordinate layout.
- OCR backend availability must be reported honestly. The current unpackaged NSIS / Windows.Media.Ocr Package Identity limitation must be resolved through a supported package identity or a separately validated OCR backend before claiming production OCR support.
- If the active game cannot be resolved safely, capture must be unavailable rather than falling back to arbitrary desktop or foreground-window capture.

## Universal source and fusion rules

Every source observation must carry:
- source and adapter identity;
- active process/session identity where applicable;
- observation timestamp and age;
- entity scope (self, scene, unknown);
- confidence and provenance;
- schema/version and bounded payload.

Fusion must reject malformed, stale, contradictory, duplicated, or over-budget observations. Source authority is field-specific: a source may be trusted for speed but not for driver identity or pedal state.

Fallback behavior:
1. Prefer validated native game telemetry for fields it authoritatively provides.
2. Use supported HUD/OCR profiles as contextual observations and corroboration.
3. Use process audio as scene-level evidence unless a separately validated attribution method proves a narrower scope.
4. Use controller input only for physical input values actually observed by Controller Hub; it must not be used to infer unobserved game state.
5. If evidence is insufficient, expose an unavailable/uncertain state and use only safe, non-semantic haptic behavior.

Audio-only or OCR-only observations must not silently unlock high-risk or player-specific effects. Adaptive trigger resistance for self-vehicle actions requires fresh, sufficiently trusted self-vehicle and pedal evidence. A manual assist mode must remain visibly manual and must never be presented as inferred native telemetry.

## Haptic Intelligence and Learning Engine integration

All adapters, including FiveM, must use the shared haptic decision path wherever their event semantics are supported.

- Adapters publish validated normalized observations/events; they do not directly own physical controller output.
- Haptic Intelligence decides whether an accepted event can produce an effect, selects the effect, and applies intensity, timing, priority, and safety limits.
- The universal Learning Engine receives only accepted event metadata and the technical outcome of an actually attempted/delivered haptic effect, plus explicit user feedback where available.
- Learning must not persist raw screenshots, OCR text, audio samples, process memory, or unbounded game payloads.
- Learning is opt-in, disabled by default, bounded, and isolated from HID input/output workers. Queue pressure or budget exhaustion drops or pauses learning; it must never delay controller input or haptic output.
- Game-specific vehicle/audio learning may remain as a specialized estimator, but its validated outputs must enter the universal intelligence path. It must not become a parallel universal learning or haptic backend.
- FiveM may retain its specialized native bridge for authoritative vehicle telemetry, but the adapter must publish into the shared fusion/intelligence contract and the universal DualSense output path remains the only physical output owner.

## Performance requirements

- No continuous HUD capture by default.
- No polling loop while capture or learning is disabled.
- Use bounded queues, bounded frame sizes, one in-flight capture per session, and rate limits.
- Keep OCR and audio inference off HID input/output hot paths.
- Prefer event-driven work and reuse existing process/audio capture owners.
- Expose diagnostics for source age, confidence, capture state, OCR backend availability, and why an effect was gated.

## Acceptance criteria

1. A non-FiveM game can be resolved through the generic native game-session path and can request manual HUD capture without a FiveM runtime.
2. An unknown game with no catalogue/profile entry still receives universal controller input and shared output/XInput behavior; no profile creation or catalogue download is required.
3. Generic game-window discovery can identify an unknown active game without treating every arbitrary process as a game or allowing frontend-supplied PIDs.
2. The capture API cannot be used by the frontend to capture an arbitrary PID/window.
3. Consent defaults to deny; revoke/re-grant invalidates all stale work.
4. Process identity is revalidated at every asynchronous boundary.
5. At least two distinct HUD layout profiles can be tested end-to-end before claiming multi-game OCR support.
6. Native telemetry, HUD/OCR, audio, and controller input remain distinguishable in fusion diagnostics.
7. OCR/audio fallback never fabricates pedal values or self-player attribution.
8. FiveM and non-FiveM adapters converge on the same Haptic Intelligence and physical DualSense output owner.
9. Learning consumes only accepted events and completed haptic outcomes; no raw capture data is persisted.
10. CI covers generic capture/fusion contracts and feature combinations; Windows hardware tests validate actual capture, OCR, output, and latency.

## Current implementation gap

PR #57 currently contains a FiveM-scoped HUD orchestration path: the command, consent persistence, telemetry reservation, and process identity checks are coupled to the FiveM runtime. The low-level Windows Graphics Capture helper accepts a PID, but the complete product path is not yet game-independent.

Therefore, the current PR must not be described as having universal HUD capture or universal OCR fallback. The implementation must be refactored to the contract above before this capability is production-ready.

The FiveM adapter currently uses specialized vehicle learning and adaptive-trigger calculations. The existence of the universal Learning Engine elsewhere in the application does not by itself prove that FiveM events and haptic outcomes are fully connected to it. That integration must be explicit, tested, and observable.


## Implementation status — PR #57

The first code-level extraction is now present on the PR branch:

- Added the independent Cargo feature `game-hud-capture`; FiveM telemetry enables it as a consumer rather than owning the capture primitives.
- Moved the HUD OCR, capture and consent modules behind that game-independent feature gate. The capture API accepts a caller-verified game PID and remains a bounded, one-frame Windows Graphics Capture operation.
- Renamed the persisted consent file to `game_hud_capture_consent.json`. The new generic consent state is default-deny; existing FiveM-specific consent is not silently migrated into broader permission.
- Added CI feature-set test commands for `game-hud-capture` both alone and with universal XInput.

This is a modularization milestone, not completion of universal HUD support. The current Tauri commands and UI still initiate capture through the FiveM session, the current OCR parser still recognizes vehicle dashboard fields only, and the generic process/session resolver plus per-game HUD layout profiles remain to be implemented. The generic feature-set CI commands were added, but no run for the new head commit has yet been observed.

The shared event path already exists for accepted FiveM events: the FiveM adapter is registered with the shared `GameEventRuntime`, accepted damage events use the central `ControllerService` haptic submission path, and the service can associate successful haptic completion with the opt-in Learning Engine and explicit user feedback. Vehicle telemetry remains a specialized trigger estimator and is not yet a general learning signal. Do not treat this existing partial wiring as proof that all HUD-derived events or every game adapter are fully integrated.


## Active game resolver implementation

PR #57 now exposes a game-independent active-session resolver backed by the existing verified Windows process lifecycle monitor:

- The coordinator maintains a bounded snapshot of active process identities (PID + Windows creation time) and the validated game profiles that own them.
- Profile-based HUD target resolution is an optional enrichment path, not a controller-support gate. A no-profile result now explicitly states that universal controller functionality remains independent.
- `resolve_active_game_hud_target` is available behind the independent `game-hud-capture` feature on Windows. It returns a target only when exactly one active process maps to exactly one configured game profile.
- Zero matches, multiple running supported games, and one executable matching multiple profiles all fail closed. Steam is never promoted from launcher to game target.
- Before returning a target, the command reopens the process and verifies that the PID still has the same creation time, preventing stale snapshots and PID-reuse confusion.
- Profile updates flow through the existing coordinator acknowledgement path, so resolver policy changes are synchronized with the same validated profile set used by process discovery.

This resolver is the safe target-selection layer, not the complete HUD workflow. The next integration step is to route the universal consent and one-frame capture command through this target, then publish only game-profile-specific OCR observations into source-aware fusion. The existing FiveM HUD command remains FiveM-specific until that migration is completed.
