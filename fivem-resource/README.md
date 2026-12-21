# Controller Hub — FiveM Haptic Event Resource

This resource forwards the local player's damage events to Controller Hub over
a small NUI-to-localhost bridge. It does not read game memory and does not
touch controller input.

## Install

1. Copy this folder into your FiveM server's `resources` directory.
2. Add `ensure fivem-resource` (or the renamed resource folder) to `server.cfg`.
3. Start Controller Hub DEV and enable Haptic Intelligence.
4. Join FiveM and test by taking damage.

FiveM client Lua does not expose arbitrary HTTP requests. The client event is
therefore sent to a tiny, hidden NUI page, which posts it to
`http://127.0.0.1:47831/event`. Controller Hub listens on loopback only and
accepts only small JSON POST requests for the `damage` event. If Controller Hub
is closed or Haptic Intelligence is disabled, gameplay continues normally.

## Current scope

- Implemented: local-player damage event forwarding.
- Not included yet: weapon fire, explosions, landings, NPC damage, or adaptive
  damage strength. Those will be added only after the first event is validated
  on real hardware.
