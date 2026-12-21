# Controller Hub — FiveM Haptic Event Resource

This resource forwards the local player's damage events to Controller Hub over
loopback HTTP. It does not read game memory and does not touch controller input.

## Install

1. Copy this folder into your FiveM server's `resources` directory.
2. Add `ensure fivem-resource` (or the renamed resource folder) to `server.cfg`.
3. Start Controller Hub DEV and enable Haptic Intelligence.
4. Join FiveM and test by taking damage.

Controller Hub listens only on `127.0.0.1:47831`. The bridge accepts only
small JSON POST requests for the `damage` event. If Controller Hub is closed
or Haptic Intelligence is disabled, gameplay continues normally.

## Current scope

- Implemented: local-player damage event forwarding.
- Not included yet: weapon fire, explosions, landings, NPC damage, or adaptive
  damage strength. Those will be added only after the first event is validated
  on real hardware.
