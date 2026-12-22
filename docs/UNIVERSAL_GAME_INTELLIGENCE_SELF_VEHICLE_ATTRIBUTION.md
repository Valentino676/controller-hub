# Universal Game Intelligence: Self-Vehicle Attribution & Ambient Vehicle Separation

## Requirement

Controller Hub must distinguish the user's own controlled vehicle from other vehicles audible or visible in the game world. A passing, approaching, idling, or accelerating vehicle belonging to another player must never be interpreted as the user's own throttle, engine-load, acceleration, braking, or gear-change behavior.

This is a first-class requirement of the Universal Game Intelligence architecture, not a later cosmetic feature.

## Separate scene entities

The scene model must support multiple concurrent vehicle observations, with at least these roles:

- **Self vehicle**: the vehicle currently controlled by the local player, when attribution is sufficiently supported.
- **Ambient vehicle**: another vehicle observed in the surrounding game scene.
- **Unattributed vehicle source**: a vehicle-like signal that cannot yet be reliably assigned to self or ambient.
- **Unknown / mixed scene**: overlapping sources or insufficient evidence to separate individual vehicles.

Each observation should retain its own timestamps, source provenance, confidence, freshness, and learned profile association. Do not merge ambient observations into the self-vehicle history.

## Attribution and evidence

Attribution must be based on converging evidence rather than loudness or a single audio feature. Candidate evidence includes:

- Local-player / active-vehicle context from a supported game interface, where available.
- HUD or gauge OCR and other local visual cues, added as a corroborating source when implemented.
- Audio timing, continuity, spatial or channel cues where available, and changes relative to the local vehicle's established sound.
- Temporal consistency between a candidate source and independently observed self-vehicle state.

The local process-audio path remains a fallback signal. It can identify likely engine activity and scene changes, but audio alone must not be treated as authoritative proof that a sound belongs to the user's vehicle. Static GTA V Legacy reference data may inform vehicle priors; it does not identify which audible source is the local player's vehicle.

## Haptics safety gate

Only sufficiently attributed **Self vehicle** telemetry may drive vehicle-specific adaptive trigger or rumble effects.

- Ambient vehicle observations must not change the user's throttle/brake trigger effects.
- Unattributed or mixed observations must not be promoted to self telemetry.
- If attribution confidence falls below the configured threshold, evidence becomes stale, or sources conflict, suspend vehicle-specific haptics and reset to the safe neutral state.
- Do not learn self-vehicle control behavior from ambient vehicle observations.
- Ambient observations may be learned separately as ambient profiles, with provenance and confidence preserved.

## Learning behavior

Learning must be partitioned by entity role and evidence quality:

1. Self-vehicle samples update only the self-vehicle profile when attribution is reliable.
2. Ambient samples update only ambient vehicle observations/profiles.
3. Unattributed samples remain provisional and must not contaminate either profile.
4. Corrections and later corroborating evidence may reclassify provisional observations, but historical records must retain their original source and attribution history.
5. Vehicle identity/classification and self-vs-ambient attribution are separate questions; recognizing a model does not prove that the local player is driving it.

## Performance and privacy

- Keep source processing bounded and off the controller's HID/input hot path.
- Do not retain raw audio or screenshots by default; persist only the minimal derived features and metadata needed for local learning, subject to user controls.
- No process-memory reading, DLL injection, game hooks, or anti-cheat bypasses.
- Keep the baseline local and independent of server-side resource installation.

## Initial implementation sequence

1. Introduce a multi-entity scene representation with explicit self / ambient / unattributed roles.
2. Add a conservative attribution state machine and confidence/freshness handling.
3. Gate existing FiveM vehicle haptics on reliable self attribution only.
4. Keep current process-audio inference as a scene-level fallback, not proof of self control.
5. Add HUD/OCR as an optional corroborating source in a later increment.
6. Add isolated ambient profile learning without contaminating self-vehicle calibration.

## Acceptance criteria

- A vehicle passing the player does not change the player's own throttle/brake trigger effects.
- A nearby vehicle accelerating does not get recorded as the player's acceleration.
- Simultaneous or overlapping engine sounds produce an uncertain/mixed state rather than a false self attribution.
- Loss of reliable self attribution causes vehicle-specific haptics to reset safely.
- Ambient observations can be recorded separately without modifying the self-vehicle profile.
- The system never claims exact identity, speed, RPM, or pedal values when the available sources only support an estimate.
