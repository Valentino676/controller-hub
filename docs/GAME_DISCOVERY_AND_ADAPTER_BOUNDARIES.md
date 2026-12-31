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


## Local inventory to runtime-session integration

The first runtime bridge performs a bounded Steam inventory refresh silently at application startup:

- `discover_steam_games` scans the standard Steam installation locations and persists results in `local_game_installations.json`; the scan runs in the background and has no user-facing control.
- The local installation store is separate from `profiles.json` and from any signed/verified compatibility catalog. It stores provider-scoped game identities, distinct installation identities, and bounded executable-name hints.
- Executable names are collected by a bounded directory walk that does not follow symlinks. They are untrusted candidates, not identity proof. Discovery never asks the user to manage installations or select an executable. Runtime attribution is enabled only when a primary executable is established from trusted catalogue/provider metadata or equivalent verified evidence; launchers, helpers, anti-cheat tools, and crash handlers are never guessed as the game.
- The process monitor reads each candidate process's full image path and creation time from the same Windows process handle. Session resolution then canonicalizes the image path and requires component-aware containment inside exactly one discovered installation root.
- PID plus creation timestamp is revalidated by the Tauri command immediately before returning a resolved installed-game session. Similar directory-name prefixes do not match.
- The monitor continues to use its existing polling worker and bounded process allowlist; discovery does not add a second polling loop or any work to the HID hot path.
- FiveM remains an independent runtime adapter. It is not a storefront provider and is not called by Steam discovery or installed-game path resolution.

Discovery is an internal, bounded background capability and must not introduce a visible Game Library screen, menu item, manual scan workflow, or executable-selection UI. Local installation records remain separate from local controller profiles and the verified compatibility catalogue. A process is only attributed to an installation when its executable basename matches a trusted primary-executable mapping and its full verified image path is inside that installation root. Discovered executable candidates remain untrusted hints until trusted metadata or equivalent verified evidence resolves them. Multiple matches fail closed. Unknown games continue through the universal controller path; catalogue absence must never block controller operation. Automatic creation and migration of per-game local profiles remains a separate follow-up requirement and is not claimed as implemented by this PR. Learning data is strictly keyed by stable Game ID and must not bleed across games. Uncertain OCR/audio observations cannot upgrade compatibility confidence or become verified catalogue facts. Local installation identity does not enable a controller backend, native support, telemetry, HUD capture, or learning consent.

Known boundary: this initial bridge recognizes installations under the standard Steam locations. It does not yet infer a game's canonical main executable when a title ships several launchers/helpers in the same folder; multiple active candidate processes intentionally produce an ambiguous result rather than guessing. Custom Steam library roots outside the standard locations are not yet discovered automatically.
