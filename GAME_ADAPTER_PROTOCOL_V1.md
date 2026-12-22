# Game Adapter Event Protocol v1

Controller Hub exposes a loopback-only ingress for normalized gameplay events.
Game-specific code belongs in adapters; haptic decisions and DualSense output
remain inside Controller Hub.

## Transport

- HTTP POST /event to 127.0.0.1:47831
- UTF-8 JSON body, maximum 1,024 bytes
- schema_version must be 1
- source identifies the adapter (for example: fivem)
- Unknown event types and unknown JSON fields are rejected
- The ingress is loopback-only, header/body bounded, and rate-limited

## Event envelope

    {
      "schema_version": 1,
      "source": "fivem",
      "event": "player.damage",
      "intensity": 0.65
    }

## Initial normalized events

### player.damage
- intensity: finite number from 0.0 through 1.0
- Maps to the existing central Damage haptic event.

### vehicle.state
- throttle and brake: finite numbers from 0.0 through 1.0
- Adapters send a heartbeat every 250 ms while driving.
- If heartbeats stop for 750 ms, Controller Hub resets both adaptive triggers.

## Adapter contract

Adapters translate game-specific APIs, telemetry, Lua/native events, or plugins
into this schema. They must not write HID reports, emulate controller input, or
implement game-specific haptic patterns. Those responsibilities remain in the
shared Haptic Intelligence and DualSense output layers.

The protocol is versioned. New event types require validation, bounded payloads,
rate-limit review, and tests before they are enabled.
