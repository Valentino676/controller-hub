# Game Discovery and Runtime Adapter Boundaries

## Purpose

Controller Hub has two independent concepts that must not be coupled:

1. **Platform/storefront discovery** inventories locally installed games from launchers or stores.
2. **Runtime adapters** recognize game-specific live processes and translate validated game data into the shared game-intelligence contract.

They solve different problems and must remain separate.

## Platform discovery

The provider-neutral `GamePlatformProvider` contract is only for local installation inventories. The initial provider is Steam:

- reads local Steam library metadata and app manifests;
- produces provider-scoped game and installation identities;
- does not launch games or inspect runtime telemetry;
- does not decide controller compatibility or whether controller input is enabled;
- never executes data from manifests.

Future Epic, GOG, and Xbox inventory providers can implement the same contract without depending on game-specific runtime adapters.

## Runtime adapters

FiveM is a runtime adapter, **not** a Steam provider and not a storefront discovery source.

- The FiveM adapter owns FiveM process identification and launcher exclusions.
- It publishes a neutral adapter match to shared detection/routing.
- It does not enumerate Steam libraries, parse Steam manifests, or own a second controller/XInput/HID output path.
- Its telemetry-specific behavior remains behind the FiveM feature gates.
- The adapter may use shared Controller Hub interfaces for events, haptics, and learning, but those interfaces do not create a dependency on Steam discovery.

Other game-specific adapters follow the same runtime contract. A game can be launched from Steam, Epic, GOG, Xbox, or directly; its runtime adapter must not care which storefront installed it.

## Shared identity and controller path

The identity layer records game identity, installation identity, and process identity (PID plus process creation time). Storefront identity is optional metadata and must not be required to resolve an unknown runtime game.

All adapters converge on the shared event/fusion, Haptic Intelligence, Learning Engine, and single DualSense output owner. No adapter may create a parallel virtual controller or physical output backend.

Universal controller input and virtual XInput operation remain independent of storefront discovery, game catalog entries, and FiveM.

## Dependency direction

```text
Steam / Epic / GOG / Xbox providers
              |
              v
    GamePlatformProvider
              |
              v
     Game Identity Store <----- Generic process/session identity
              ^
              |
      Runtime game adapters
       (FiveM, others)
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
```

The diagram represents independent inputs converging on shared services. Runtime adapters do not depend on Steam discovery; storefront providers do not depend on FiveM.

## Security and performance

- Treat provider metadata as untrusted input; parse with strict bounds and validate paths.
- Do not follow manifest symlinks into arbitrary filesystem locations.
- Do not execute provider metadata or discovered executables.
- Keep discovery off the HID hot path and run it only as a bounded background/on-demand inventory operation.
- Validate process identity using PID plus creation timestamp at asynchronous boundaries.
- Never let discovery or catalog status block universal controller operation.


## Automatic controller intelligence — target architecture

Controller Hub must not require a user-managed profile for every game. Per-game profile creation is not the target architecture. The universal controller path must work for an unknown or unlisted game without creating, selecting, or maintaining a profile.

### Separate the concepts

- **Global user preferences** hold settings that genuinely belong to the user or controller, such as preferred overall behavior and accessibility choices. They are not duplicated per game.
- **Game identity** is a stable identifier used to associate runtime observations with the correct title. It is not a profile and does not itself enable a controller mode.
- **Runtime session state** is temporary information about the currently running process and detected capabilities. It is not persisted as a user profile.
- **Learning evidence** is optional, bounded data keyed strictly by stable Game ID. It records observations, confidence, provenance, and validation state. It is not a profile and must never become a manually managed profile catalogue.
- **Controller policy** is evaluated at runtime from global preferences, verified capabilities, current session evidence, and safe universal defaults.

### Runtime decision flow

1. Start with the universal controller baseline. No catalogue entry or stored game data is required.
2. Identify the running process only when evidence is sufficient. Keep unknown or ambiguous processes unknown; never guess based on a launcher, helper, anti-cheat process, or filename alone.
3. Detect available input capabilities and select a safe route through the shared Controller Core. Do not create a game-specific backend.
4. Apply verified game-specific capabilities when available. Otherwise retain universal behavior.
5. Let the Learning Engine collect permitted observations for the stable Game ID, with confidence and provenance. New or uncertain observations must not silently become verified facts or alter safety-critical routing.
6. Apply learned adjustments only after validation and within bounded safe limits. Learning must never be required for basic controller operation.

### Profile deprecation and compatibility

The existing per-game profile system is legacy compatibility infrastructure, not the long-term source of truth.

- Do not automatically create a profile when a game is discovered or launched.
- Do not create one profile per Steam/Epic/GOG/Xbox installation.
- Do not make the Game Catalog depend on profiles or use profiles as the game identity store.
- Preserve existing user data during the transition. Existing profiles may temporarily be read as legacy overrides, but must not be silently deleted, rewritten, or copied into new per-game records.
- Before retiring profile-backed behavior, move genuinely global settings into the global settings model and migrate any still-needed legacy override through an explicit, tested compatibility path.
- New functionality must target shared runtime policy and Learning Engine interfaces rather than adding more per-game profile fields.
- Audio/HUD capture consent remains an explicit privacy permission and must not be inferred from game identity, discovery, or learning confidence. It should be represented independently of a per-game controller profile.

### Adapter and backend constraints

FiveM remains a separate runtime adapter. It may contribute validated game-specific signals to the shared intelligence services, but it must not become a storefront provider or a second controller backend. FiveM-specific telemetry and haptics continue to respect their feature gates and consent boundaries.

The shared Controller Core remains responsible for physical controller ownership and any virtual XInput output. Game-specific adapters, storefront providers, and learning components may provide evidence or policy inputs, but none may open a parallel output path.

### Performance constraints

- Keep process detection and learning off the HID hot path.
- Use bounded, event-driven or already-existing worker infrastructure; do not add one polling worker per game.
- Persist only compact, useful evidence. Avoid storing repeated raw telemetry when derived bounded features are sufficient.
- Cache identity and capability lookups where safe, and invalidate them on process/session changes.
- A cold start, missing catalog entry, unavailable storefront, or disabled Learning Engine must not delay or block universal controller operation.

## Local inventory to runtime-session integration

The first runtime bridge performs a bounded Steam inventory refresh silently at application startup:

- `discover_steam_games` scans the standard Steam installation locations and persists results in `local_game_installations.json`; the scan runs in the background and has no user-facing control.
- The local installation store is separate from `profiles.json` and from any signed/verified compatibility catalog. It stores provider-scoped game identities, distinct installation identities, and bounded executable-name hints.
- Executable names are collected by a bounded directory walk that does not follow symlinks. They are untrusted candidates, not identity proof. Discovery never asks the user to manage installations or select an executable. Runtime attribution is enabled only when a primary executable is established from trusted catalogue/provider metadata or equivalent verified evidence; launchers, helpers, anti-cheat tools, and crash handlers are never guessed as the game.
- The process monitor reads each candidate process's full image path and creation time from the same Windows process handle. Session resolution then canonicalizes the image path and requires component-aware containment inside exactly one discovered installation root.
- PID plus creation timestamp is revalidated by the Tauri command immediately before returning a resolved installed-game session. Similar directory-name prefixes do not match.
- The monitor continues to use its existing polling worker and bounded process allowlist; discovery does not add a second polling loop or any work to the HID hot path.
- FiveM remains an independent runtime adapter. It is not a storefront provider and is not called by Steam discovery or installed-game path resolution.

Discovery is an internal, bounded background capability and must not introduce a visible Game Library screen, menu item, manual scan workflow, or executable-selection UI. Unknown games continue through the universal controller path; catalogue absence must never block controller operation. Learning data is strictly keyed by stable Game ID and must not bleed across games. Uncertain OCR/audio observations cannot upgrade compatibility confidence or become verified catalogue facts. Local installation identity does not enable a controller backend, native support, telemetry, HUD capture, or learning consent.

Known boundary: this initial bridge recognizes installations under the standard Steam locations. It does not yet infer a game's canonical main executable when a title ships several launchers/helpers in the same folder; multiple active candidate processes intentionally produce an ambiguous result rather than guessing. Custom Steam library roots outside the standard locations are not yet discovered automatically.
