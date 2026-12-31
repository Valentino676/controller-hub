# Game Detection and Runtime Adapter Boundaries

## Purpose

Controller Hub identifies running games independently of storefronts, installation libraries, or manually maintained game profiles. Steam, Epic, GOG, Xbox and other launchers are not prerequisites and are not part of the Controller Core.

The primary source for runtime detection is the running process and validated runtime evidence. A storefront may be considered as an optional future metadata source, but it must never be required for detection, controller operation, or learning.

## Runtime game detection

- Detect processes through the existing bounded process lifecycle monitor.
- Resolve a stable Game Identity only when evidence is sufficient and trustworthy.
- Use process identity (PID plus process creation time) and validated executable/image-path evidence at asynchronous boundaries.
- Treat launcher, helper, anti-cheat and crash-handler processes as non-authoritative unless a dedicated, verified adapter establishes otherwise.
- Keep ambiguous processes unknown. Never infer a game's identity from a filename or launcher association alone.
- Unknown or unlisted games continue through the universal controller path without waiting for identity resolution.

Game Identity describes a title; it is not an installation record or a user profile. Runtime session state is temporary and must not become persistent per-game configuration.

### Provisional foreground detection

The Windows runtime exposes a lightweight foreground-window candidate independently of profile matching:

- Resolve the foreground top-level window to a PID, then read the process creation time and full image path from the same verified process handle.
- Ignore Controller Hub itself and common Windows shell processes.
- Derive a stable provisional ID from the normalized executable image path. It is installation-scoped, not a canonical cross-store game ID.
- Bound and sanitize the foreground window title; never execute or trust it as metadata.
- Mark every such result as \`provisional\` and \`verified=false\`. A foreground process may be a browser, launcher, utility or game.
- Provisional candidates are diagnostic context only. They must not authorize telemetry, HUD/audio capture, controller route changes, or Learning Engine writes/updates.
- Verified game classification and cross-installation title resolution require separate evidence and must be added without turning storefront discovery into a prerequisite.

## Storefront independence

No storefront discovery is required or started during application launch.

- Controller Hub must not scan Steam libraries or parse Steam manifests as part of normal startup.
- Steam AppIDs, Steam installation paths and Steam-specific executable hints must not be required by Game Identity or the Learning Engine.
- The same running game must be handled consistently whether it was installed through Steam, Epic, GOG, Xbox, another launcher, or directly.
- A future provider may supply optional, validated metadata behind a provider-neutral interface. Such a provider must be isolated, bounded, disabled by default unless explicitly enabled, and must not change the universal controller baseline.
- Provider metadata is evidence only. It must not grant controller capabilities, telemetry permission, HUD capture consent, or learning permission.

## Runtime adapters and FiveM

FiveM is a separate runtime/game adapter, not a storefront provider.

- The FiveM adapter owns FiveM-specific process identification and launcher exclusions.
- It publishes validated, neutral adapter evidence to shared detection/routing.
- It does not enumerate storefront libraries or depend on any store-specific installation inventory.
- FiveM-specific telemetry and haptics remain behind their existing feature gates and consent boundaries.
- Other game-specific adapters follow the same runtime contract.

## Shared identity and controller path

All verified runtime adapters converge on the shared event/fusion, Haptic Intelligence, Learning Engine and single DualSense output owner. No adapter may create a parallel controller, virtual XInput or physical output backend.

```text
Existing process lifecycle monitor
              |
              v
    Generic Game Detection
              |
      verified evidence only
              |
              v
       Stable Game Identity
              |
       Runtime session state
              |
              v
    Shared Detection / Event Core
              |
              v
   Fusion -> Haptic Intelligence
              |
              v
       Learning Engine
              |
              v
  Single DualSense output owner

 Optional future metadata providers
 (isolated; never a prerequisite)
```

Universal controller input and virtual XInput operation remain independent of game identity, storefront availability, catalog entries, and FiveM.

## Automatic controller intelligence — target architecture

Controller Hub must not require a user-managed profile for every game. Per-game profile creation is not the target architecture. The universal controller path must work for an unknown or unlisted game without creating, selecting, or maintaining a profile.

### Separate the concepts

- **Global user preferences** hold settings that genuinely belong to the user or controller, such as preferred overall behavior and accessibility choices. They are not duplicated per game.
- **Game identity** is a stable identifier used to associate runtime observations with the correct title. It is not a profile and does not itself enable a controller mode.
- **Runtime session state** is temporary information about the currently running process and detected capabilities. It is not persisted as a user profile.
- **Learning evidence** is optional, bounded data keyed strictly by stable Game ID. It records observations, confidence, provenance and validation state. It is not a profile or manually managed game catalogue.
- **Controller policy** is evaluated at runtime from global preferences, verified capabilities, current session evidence and safe universal defaults.

### Runtime decision flow

1. Start with the universal controller baseline. No catalogue entry, storefront or stored game data is required.
2. Identify the running process only when evidence is sufficient. Keep unknown or ambiguous processes unknown; never guess based on a launcher, helper, anti-cheat process or filename alone.
3. Detect available input capabilities and select a safe route through the shared Controller Core. Do not create a game-specific backend.
4. Apply verified game-specific capabilities when available. Otherwise retain universal behavior.
5. Let the Learning Engine collect permitted observations for the stable Game ID, with confidence and provenance. New or uncertain observations must not silently become verified facts or alter safety-critical routing.
6. Apply learned adjustments only after validation and within bounded safe limits. Learning must never be required for basic controller operation.

### Profile deprecation and compatibility

The existing per-game profile system is legacy compatibility infrastructure, not the long-term source of truth.

- Do not automatically create a profile when a game is detected or launched.
- Do not create one profile per storefront installation.
- Do not make Game Identity depend on profiles or use profiles as the game identity store.
- Preserve existing user data during the transition. Existing profiles may temporarily be read as legacy overrides, but must not be silently deleted, rewritten or copied into new per-game records.
- Before retiring profile-backed behavior, move genuinely global settings into the global settings model and migrate any still-needed legacy override through an explicit, tested compatibility path.
- New functionality must target shared runtime policy and Learning Engine interfaces rather than adding more per-game profile fields.
- Audio/HUD capture consent remains an explicit privacy permission and must not be inferred from game identity, discovery or learning confidence. It must be represented independently of a per-game controller profile.

### Adapter and backend constraints

FiveM remains a separate runtime adapter. It may contribute validated game-specific signals to shared intelligence services, but it must not become a storefront provider or a second controller backend. FiveM-specific telemetry and haptics continue to respect their feature gates and consent boundaries.

The shared Controller Core remains responsible for physical controller ownership and any virtual XInput output. Game-specific adapters, optional metadata providers and learning components may provide evidence or policy inputs, but none may open a parallel output path.

### Performance constraints

- Keep process detection and learning off the HID hot path.
- Use bounded, event-driven or already-existing worker infrastructure; do not add one polling worker per game.
- Persist only compact, useful evidence. Avoid storing repeated raw telemetry when derived bounded features are sufficient.
- Cache identity and capability lookups where safe, and invalidate them on process/session changes.
- A cold start, missing catalog entry, unavailable storefront or disabled Learning Engine must not delay or block universal controller operation.

## Security and privacy

- Treat all external metadata as untrusted input; parse with strict bounds and validate paths.
- Do not follow manifest symlinks or arbitrary reparse points into unrelated filesystem locations.
- Do not execute provider metadata or discovered executables.
- Validate process identity using PID plus creation timestamp at asynchronous boundaries.
- Keep optional metadata work off the HID hot path and do not add per-game polling workers.
- Never let discovery or catalog status block universal controller operation.
- Identity or storefront metadata never grants telemetry, HUD capture, audio capture or learning consent.
