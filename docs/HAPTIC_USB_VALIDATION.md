# DualSense USB output and haptic performance validation

This checklist is for the DEV branch only. It does not certify hardware behavior until run with a physical DualSense over USB.

## 1. Connection and recovery checks

- [ ] Connect a DualSense over USB (Bluetooth is out of scope for this pass).
- [ ] Confirm the input worker reports a connected controller.
- [ ] Confirm the output worker logs `separate_output_handle_opened`.
- [ ] Run the rumble test repeatedly and verify both motors stop after each pulse.
- [ ] Apply and clear each trigger preset; verify input reports continue while output writes occur.
- [ ] Disconnect and reconnect USB; verify the output handle is reopened without restarting Controller Hub.
- [ ] If the output handle cannot open, verify retry attempts back off (0.5s, 1s, 2s, 4s, then 5s) and input remains available.
- [ ] Exit Controller Hub during rumble; verify the output worker sends a zero-rumble report before closing when the device is still available.

## 2. A/B input-latency measurement

Keep the same PC, USB port/cable, controller, power plan, game or repeatable workload, polling settings, and measurement duration for every run.

1. Connect the controller by USB and allow 10 seconds for the connection to settle.
2. With Haptik-Intelligenz disabled, collect a 60-second baseline.
3. Repeat the baseline three times.
4. Enable Haptik-Intelligenz and use the same repeatable event/rumble pattern during the same workload.
5. Collect three more 60-second runs.
6. Record the values from the Controller Hub HID latency diagnostics for every run:
   - report interval average, P95, P99 and jitter
   - delayed report intervals
   - report sample count
7. Record Controller Hub process CPU and private working set/RAM at the end of each run. Also note whether any other heavy process was active.

Use medians across the three runs for the OFF and ON comparison. Do not compare runs with different USB connections or workloads.

## 3. Initial acceptance gates

- No input disconnects, freezes, or missed controller state updates.
- No sustained increase in delayed input-report intervals.
- P95/P99 report intervals should remain within measurement noise; investigate any repeatable increase greater than 1 ms or 5%, whichever is larger.
- Haptics worker and output worker must not block the input worker.
- Haptics CPU target: below 1–2% during the repeatable workload; GPU target: 0%.
- Record actual RAM usage before deciding whether the under-50-MB haptic-core target is met.
- Confirm rumble stops after its deadline, on disconnect, and on application shutdown.

These are validation gates, not claims that the targets have already been achieved. A failed gate must be investigated before the feature is promoted or released.

## 4. Result log

| Run | Haptics | Interval avg | P95 | P99 | Jitter | Delayed reports | CPU | RAM |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 1 | OFF | | | | | | | |
| 2 | OFF | | | | | | | |
| 3 | OFF | | | | | | | |
| 1 | ON | | | | | | | |
| 2 | ON | | | | | | | |
| 3 | ON | | | | | | | |
