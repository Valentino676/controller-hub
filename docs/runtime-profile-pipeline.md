# Runtime- und Profilpipeline

## Scope

This document describes the existing Rust/Tauri runtime path for USB DualSense and DualSense Edge devices. Bluetooth is out of scope. The FiveM adapter remains optional and does not own the universal controller runtime.

## Runtime path

`USB HID → ControllerService HID worker → latest input-report mailbox → XInput stream worker → named-pipe helper`

The HID worker owns device discovery and input reads. It uses a 4 ms `read_timeout` while a device is active and parks for 50 ms when no device is connected. Device discovery is not performed while an active device is streaming. Disconnect, read failure, or malformed reports clear the cached input and latest report; connection-scoped latency samples are reset.

The process monitor uses complete Windows process snapshots. A configured executable whose PID/start-time/image identity cannot be verified makes that snapshot incomplete. Incomplete snapshots are ignored, preserving the last confirmed process context instead of generating false exits.

## Profile routing

The profile store is validated before use. Process-to-profile matching is case-insensitive and exact or uses the validated single-wildcard executable patterns. Overlapping matches fail closed. When more than one distinct compatibility profile is active, the XInput route is disabled because the controller cannot safely choose one profile's deadzones and inversion settings.

A failed profile or compatibility-target query is not treated as an empty process list. The frontend retains the last confirmed profile and helper route until a complete query succeeds.

The running XInput session uses a one-slot profile mailbox. Rapid updates coalesce to the latest pending mapping instead of creating an unbounded queue. Each live profile update carries a monotonically increasing generation; the elevated helper acknowledges that generation only after parsing and applying the mapping. The caller waits for the matching acknowledgement with a bounded timeout. Pipe failures, helper protocol errors, and stream termination wake pending callers with an explicit failure instead of reporting a successful enqueue.

## Diagnostics and measurement boundaries

The current HID diagnostics expose these internal measurements:

- HID report receive intervals: average, median, p95, p99, maximum, jitter, and recent samples.
- Report age when the XInput stream worker takes the latest report.
- Named-pipe write duration for the forwarding operation.
- Counts of received reports, forwarded reports, and delayed report intervals.

The 4 ms HID read timeout is a polling/read bound, not a measured report interval and not a latency promise. Report intervals are measured between successful HID report returns. Report age is measured from the HID receive timestamp until the stream worker takes the report. Pipe-write duration covers the local write call only.

These measurements are **internal stage measurements**, not end-to-end controller latency. They do not measure physical button actuation to in-game response, game frame scheduling, display scan-out, or monitor response. End-to-end latency requires a separate physical hardware measurement with an external timing method.

CPU and RAM consumption are not currently exposed as runtime telemetry. No idle or active-load CPU/RAM figures are claimed here. They must be collected in a controlled Windows 11 hardware session before setting quantitative performance limits.

## Validation

Automated tests cover worker reuse/start-stop, disconnect/reconnect state reset, stale report clearing, bounded telemetry samples, process identity/PID reuse, incomplete process snapshots, profile ambiguity, and profile mailbox coalescing. Windows CI validates compilation and the automated test suite. Real USB device behavior, physical report cadence, DualSense Edge parity, actual helper pipe recovery, and end-to-end latency remain hardware validation items.

## Elevated helper result transport

The Windows elevated-helper broker writes its structured result to a protected result file as UTF-8 without a byte-order mark. The unelevated PowerShell process no longer pipes that JSON through console stdout, which could transcode non-ASCII Windows error messages using the active console code page. Rust reads and deserializes the result file bytes directly. The helper's redirected stdout and stderr are explicitly UTF-8, and the broker decodes those files with strict UTF-8 validation. This keeps localized diagnostics intact and prevents corrupted text from making an otherwise valid JSON response unparsable.
