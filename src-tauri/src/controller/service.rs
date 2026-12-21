use super::model::{
    ConnectionType, ControllerInput, ControllerSnapshot, ControllerState,
    DetectedController, InputCapabilities,
};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::collections::VecDeque;
use super::model::HidLatencyMetrics;
use crate::haptics::{HapticEngine, HapticEvent, HapticEventKind, HapticOutput, HapticProfile};

#[cfg(target_os = "windows")]
use std::ffi::CString;


#[derive(Clone)]
pub struct ControllerService {
    // Drop the haptic producer before the HID worker it sends commands to.
    haptics: Arc<HapticWorkerHandle>,
    worker: Arc<WorkerHandle>,
    latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    state_cache: Arc<Mutex<ControllerState>>,
    latency_metrics: Arc<Mutex<LatencyAccumulator>>,
}

#[derive(Default)]
struct LatencyAccumulator {
    last_report_at: Option<Instant>,
    intervals_us: VecDeque<u64>,
    report_count: u64,
    delayed_report_intervals: u64,
    forward_count: u64,
    forward_age_total_us: u128,
    maximum_forward_age_us: u64,
    forward_ages_us: VecDeque<u64>,
    pipe_write_total_us: u128,
    maximum_pipe_write_us: u64,
    pipe_write_durations_us: VecDeque<u64>,
    expected_interval_us: Option<f64>,
}

impl LatencyAccumulator {
    const MAX_INTERVALS: usize = 4096;
    const DELAY_THRESHOLD: f64 = 1.5;
    const BASELINE_ALPHA: f64 = 0.05;
    const MAX_STAGE_SAMPLES: usize = 4096;

    fn record_report(&mut self, received_at: Instant) {
        self.report_count = self.report_count.saturating_add(1);
        if let Some(previous) = self.last_report_at {
            let interval = received_at.duration_since(previous).as_micros().min(u64::MAX as u128) as u64;
            let interval_f = interval as f64;

            // This method runs for every USB input report. Keep the hot path O(1):
            // sorting/copying the entire history here used to allocate and sort up
            // to 4096 samples for every packet. Percentiles are sorted only when a
            // diagnostics snapshot is requested.
            match self.expected_interval_us {
                Some(expected) if expected > 0.0 => {
                    if interval_f > expected * Self::DELAY_THRESHOLD {
                        self.delayed_report_intervals = self.delayed_report_intervals.saturating_add(1);
                    } else {
                        self.expected_interval_us = Some(
                            expected + Self::BASELINE_ALPHA * (interval_f - expected)
                        );
                    }
                }
                _ => self.expected_interval_us = Some(interval_f),
            }

            self.intervals_us.push_back(interval);
            if self.intervals_us.len() > Self::MAX_INTERVALS {
                self.intervals_us.pop_front();
            }
        }
        self.last_report_at = Some(received_at);
    }

    fn snapshot(&self) -> HidLatencyMetrics {
        let mut sorted: Vec<u64> = self.intervals_us.iter().copied().collect();
        sorted.sort_unstable();
        let count = sorted.len();
        let average = if count == 0 { None } else {
            Some(sorted.iter().map(|v| *v as f64).sum::<f64>() / count as f64)
        };
        let percentile = |p: f64| -> Option<u64> {
            if count == 0 { None } else {
                Some(sorted[((count as f64 * p).ceil() as usize).saturating_sub(1).min(count - 1)])
            }
        };
        let jitter = average.map(|mean| {
            let variance = sorted.iter().map(|v| (*v as f64 - mean).powi(2)).sum::<f64>() / count as f64;
            variance.sqrt()
        });
        let mut forward_ages: Vec<u64> = self.forward_ages_us.iter().copied().collect();
        forward_ages.sort_unstable();
        let mut pipe_writes: Vec<u64> = self.pipe_write_durations_us.iter().copied().collect();
        pipe_writes.sort_unstable();
        let stage_percentile = |values: &[u64], p: f64| -> Option<u64> {
            (!values.is_empty()).then(|| {
                values[((values.len() as f64 * p).ceil() as usize).saturating_sub(1).min(values.len() - 1)]
            })
        };
        HidLatencyMetrics {
            connected: self.last_report_at.is_some(),
            report_count: self.report_count,
            interval_samples: count,
            recent_intervals_us: self.intervals_us.iter().rev().take(48).copied().collect::<Vec<_>>().into_iter().rev().collect(),
            average_interval_us: average,
            median_interval_us: percentile(0.50).map(|v| v as f64),
            p95_interval_us: percentile(0.95).map(|v| v as f64),
            p99_interval_us: percentile(0.99).map(|v| v as f64),
            maximum_interval_us: sorted.last().copied(),
            jitter_us: jitter,
            last_interval_us: self.intervals_us.back().copied(),
            last_report_age_us: self.last_report_at.map(|t| t.elapsed().as_micros().min(u64::MAX as u128) as u64),
            delayed_report_intervals: self.delayed_report_intervals,
            forward_count: self.forward_count,
            average_forward_age_us: (self.forward_count > 0).then(|| self.forward_age_total_us as f64 / self.forward_count as f64),
            maximum_forward_age_us: (self.forward_count > 0).then_some(self.maximum_forward_age_us),
            p50_forward_age_us: stage_percentile(&forward_ages, 0.50),
            p95_forward_age_us: stage_percentile(&forward_ages, 0.95),
            p99_forward_age_us: stage_percentile(&forward_ages, 0.99),
            average_pipe_write_us: (self.forward_count > 0).then(|| self.pipe_write_total_us as f64 / self.forward_count as f64),
            maximum_pipe_write_us: (self.forward_count > 0).then_some(self.maximum_pipe_write_us),
            p50_pipe_write_us: stage_percentile(&pipe_writes, 0.50),
            p95_pipe_write_us: stage_percentile(&pipe_writes, 0.95),
            p99_pipe_write_us: stage_percentile(&pipe_writes, 0.99),
        }
    }

    fn record_forward(&mut self, report_age_us: u64, pipe_write_us: u64) {
        self.forward_count = self.forward_count.saturating_add(1);
        self.forward_age_total_us = self.forward_age_total_us.saturating_add(report_age_us as u128);
        self.maximum_forward_age_us = self.maximum_forward_age_us.max(report_age_us);
        self.forward_ages_us.push_back(report_age_us);
        if self.forward_ages_us.len() > Self::MAX_STAGE_SAMPLES {
            self.forward_ages_us.pop_front();
        }
        self.pipe_write_total_us = self.pipe_write_total_us.saturating_add(pipe_write_us as u128);
        self.maximum_pipe_write_us = self.maximum_pipe_write_us.max(pipe_write_us);
        self.pipe_write_durations_us.push_back(pipe_write_us);
        if self.pipe_write_durations_us.len() > Self::MAX_STAGE_SAMPLES {
            self.pipe_write_durations_us.pop_front();
        }
    }

    fn reset_connection(&mut self) {
        *self = Self::default();
    }
}

struct WorkerHandle {
    sender: mpsc::Sender<WorkerCommand>,
    join: Mutex<Option<JoinHandle<()>>>,
}

enum HapticWorkerCommand {
    SetProfile(HapticProfile),
    Event(HapticEvent),
    Shutdown,
}

struct HapticWorkerHandle {
    sender: mpsc::SyncSender<HapticWorkerCommand>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl HapticWorkerHandle {
    fn new(hid_sender: mpsc::Sender<WorkerCommand>) -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel::<HapticWorkerCommand>(32);
        let join = thread::Builder::new()
            .name("controller-hub-haptics".into())
            .spawn(move || {
                let mut engine = HapticEngine::new(HapticProfile::default());
                let clock_origin = Instant::now();
                while let Ok(command) = receiver.recv() {
                    match command {
                        HapticWorkerCommand::SetProfile(profile) => {
                            let disable = !profile.enabled;
                            engine.set_profile(profile);
                            if disable {
                                // Explicitly stop an in-flight motor pulse when the
                                // user disables haptics; clearing the event queue alone
                                // would leave the last rumble running until its timeout.
                                let _ = hid_sender.send(WorkerCommand::HapticRumble {
                                    left: 0,
                                    right: 0,
                                    duration_ms: 1,
                                });
                            }
                        },
                        HapticWorkerCommand::Event(event) => {
                            // Drain only already-queued haptic messages. This lets the
                            // engine rank a burst of events together without adding a
                            // timer/sleep or touching the controller input thread.
                            let now_ms = clock_origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
                            let _ = engine.push(event, now_ms);
                            let mut shutting_down = false;
                            loop {
                                match receiver.try_recv() {
                                    Ok(HapticWorkerCommand::Event(next)) => {
                                        let at_ms = clock_origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
                                        let _ = engine.push(next, at_ms);
                                    }
                                    Ok(HapticWorkerCommand::SetProfile(profile)) => {
                                        let disable = !profile.enabled;
                                        engine.set_profile(profile);
                                        if disable {
                                            let _ = hid_sender.send(WorkerCommand::HapticRumble {
                                                left: 0,
                                                right: 0,
                                                duration_ms: 1,
                                            });
                                        }
                                    },
                                    Ok(HapticWorkerCommand::Shutdown) => {
                                        shutting_down = true;
                                        break;
                                    }
                                    Err(mpsc::TryRecvError::Empty) => break,
                                    Err(mpsc::TryRecvError::Disconnected) => {
                                        shutting_down = true;
                                        break;
                                    }
                                }
                            }

                            let now_ms = clock_origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
                            // Never enqueue a fresh rumble command while shutting down.
                            if !shutting_down {
                                if let Some(output) = engine.next_output(now_ms) {
                                    if !is_silent(output) {
                                        let _ = hid_sender.send(WorkerCommand::HapticRumble {
                                            left: output.left_motor,
                                            right: output.right_motor,
                                            duration_ms: output.duration_ms.min(500),
                                        });
                                    }
                                }
                            }
                            if shutting_down { break; }
                        }
                        HapticWorkerCommand::Shutdown => break,
                    }
                }
            })
            .map_err(|error| format!("Haptik-Worker konnte nicht gestartet werden: {error}"))?;
        Ok(Self { sender, join: Mutex::new(Some(join)) })
    }

    fn set_profile(&self, profile: HapticProfile) -> Result<(), String> {
        self.sender.try_send(HapticWorkerCommand::SetProfile(profile))
            .map_err(|error| format!("Haptik-Worker ist ausgelastet oder nicht erreichbar: {error}"))
    }

    fn submit(&self, event: HapticEvent) -> Result<(), String> {
        self.sender.try_send(HapticWorkerCommand::Event(event))
            .map_err(|error| format!("Haptik-Ereignis verworfen (Warteschlange voll oder Worker beendet): {error}"))
    }
}

impl Drop for HapticWorkerHandle {
    fn drop(&mut self) {
        let _ = self.sender.send(HapticWorkerCommand::Shutdown);
        if let Ok(join) = self.join.get_mut() {
            if let Some(handle) = join.take() { let _ = handle.join(); }
        }
    }
}

fn is_silent(output: HapticOutput) -> bool {
    output.duration_ms == 0 || (output.left_motor == 0 && output.right_motor == 0)
}

enum WorkerCommand {
    ApplyTriggerPreset {
        name: String,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
    TestRumble(mpsc::SyncSender<Result<(), String>>),
    HapticRumble { left: u8, right: u8, duration_ms: u16 },
    Shutdown,
}

impl ControllerService {
    pub fn new() -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel();
        let latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)> =
            Arc::new((Mutex::new(None), Condvar::new()));
        let worker_report = Arc::clone(&latest_report);
        let state_cache = Arc::new(Mutex::new(ControllerState { devices: Vec::new(), input: None, last_error: None }));
        let worker_state_cache = Arc::clone(&state_cache);
        let latency_metrics = Arc::new(Mutex::new(LatencyAccumulator::default()));
        let worker_latency_metrics = Arc::clone(&latency_metrics);
        let join = thread::Builder::new()
            .name("controller-hub-hid".into())
            .spawn(move || worker_loop(receiver, worker_report, worker_state_cache, worker_latency_metrics))
            .map_err(|error| format!("HID-Controller-Dienst konnte nicht gestartet werden: {error}"))?;

        let haptics = Arc::new(HapticWorkerHandle::new(sender.clone())?);

        Ok(Self {
            latest_report,
            state_cache,
            latency_metrics,
            haptics,
            worker: Arc::new(WorkerHandle {
                sender,
                join: Mutex::new(Some(join)),
            }),
        })
    }

    pub fn latest_input_report(&self) -> Option<[u8; 64]> {
        self.latest_report.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|(report, received_at)| {
                (received_at.elapsed() <= Duration::from_millis(250)).then_some(*report)
            })
    }

    pub fn latest_input_report_with_age(&self) -> Option<([u8; 64], u64)> {
        self.latest_report.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref().and_then(|(report, received_at)| {
                let age = received_at.elapsed();
                (age <= Duration::from_millis(250)).then_some((*report, age.as_micros().min(u64::MAX as u128) as u64))
            })
    }

    /// Wait for a newer HID report instead of polling the shared report slot.
    /// The timeout exists only to service the bridge heartbeat and shutdown checks.
    pub fn wait_for_input_report_with_age(
        &self,
        last_seen: Option<Instant>,
        timeout: Duration,
    ) -> Option<([u8; 64], u64, Instant)> {
        let (lock, changed) = &*self.latest_report;
        let guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (guard, _) = changed
            .wait_timeout_while(guard, timeout, |current| {
                current.as_ref().is_none_or(|(_, received_at)| {
                    last_seen.is_some_and(|seen| *received_at <= seen)
                })
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().and_then(|(report, received_at)| {
            let age = received_at.elapsed();
            (age <= Duration::from_millis(250)).then_some((
                *report,
                age.as_micros().min(u64::MAX as u128) as u64,
                *received_at,
            ))
        })
    }

    pub fn record_output_forward(&self, report_age_us: u64, pipe_write_us: u64) {
        self.latency_metrics.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
            .record_forward(report_age_us, pipe_write_us);
    }

    pub fn state(&self) -> Result<ControllerState, String> {
        // UI polling reads an immutable snapshot. It never waits behind HID discovery,
        // device I/O or output-report operations on the worker thread.
        Ok(self.state_cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone())
    }

    pub fn latency_metrics(&self) -> HidLatencyMetrics {
        let connected = !self.state_cache.lock().unwrap_or_else(|p| p.into_inner()).devices.is_empty();
        let mut snapshot = self.latency_metrics.lock().unwrap_or_else(|p| p.into_inner()).snapshot();
        snapshot.connected = connected && snapshot.last_report_age_us.is_some_and(|age| age <= 250_000);
        snapshot
    }

    pub fn reset_latency_metrics(&self) {
        *self.latency_metrics.lock().unwrap_or_else(|p| p.into_inner()) = LatencyAccumulator::default();
    }

    pub fn snapshot(&self) -> Result<ControllerSnapshot, String> {
        let state = self.state()?;
        Ok(snapshot_from_state(&state))
    }

    pub fn apply_trigger_preset(&self, name: String) -> Result<(), String> {
        let (reply, response) = mpsc::sync_channel(1);
        self.worker
            .sender
            .send(WorkerCommand::ApplyTriggerPreset { name, reply })
            .map_err(|error| format!("HID-Controller-Dienst ist nicht erreichbar: {error}"))?;
        response
            .recv_timeout(Duration::from_secs(2))
            .map_err(|error| format!("Zeitüberschreitung beim Senden des Trigger-Befehls: {error}"))?
    }

    /// Apply the persisted UI profile to the isolated haptic evaluator.
    pub fn set_haptic_profile(&self, enabled: bool, intensity_percent: u8) -> Result<(), String> {
        if intensity_percent > 100 { return Err("Haptik-Intensität muss zwischen 0 und 100 liegen.".into()); }
        self.haptics.set_profile(HapticProfile {
            enabled,
            intensity: f32::from(intensity_percent) / 100.0,
            ..HapticProfile::default()
        })
    }

    /// Non-blocking event entry point for future game integrations.
    pub fn submit_haptic_event(&self, kind: HapticEventKind, intensity: f32) -> Result<(), String> {
        self.haptics.submit(HapticEvent { kind, intensity, occurred_at_ms: 0 })
    }

    pub fn test_rumble(&self) -> Result<(), String> {
        let (reply, response) = mpsc::sync_channel(1);
        self.worker
            .sender
            .send(WorkerCommand::TestRumble(reply))
            .map_err(|error| format!("HID-Controller-Dienst ist nicht erreichbar: {error}"))?;
        response
            .recv_timeout(Duration::from_secs(2))
            .map_err(|error| format!("Zeitüberschreitung beim Starten des Rumble-Tests: {error}"))?
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        let _ = self.sender.send(WorkerCommand::Shutdown);
        if let Ok(join) = self.join.get_mut() {
            if let Some(handle) = join.take() {
                let _ = handle.join();
            }
        }
    }
}

fn worker_loop(
    receiver: mpsc::Receiver<WorkerCommand>,
    latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    state_cache: Arc<Mutex<ControllerState>>,
    latency_metrics: Arc<Mutex<LatencyAccumulator>>,
) {
    crate::diagnostics::record("hid", "worker_started");
    let mut runtime = HidRuntime::new(latest_report, Arc::clone(&latency_metrics));

    loop {
        #[cfg(target_os = "windows")]
        {
            // Always service the next input report before optional output commands.
            // A rumble/trigger write must never sit in front of a pending HID read.
            runtime.tick();

            match receiver.try_recv() {
                Ok(WorkerCommand::ApplyTriggerPreset { name, reply }) => {
                    let result = runtime.apply_trigger_preset(&name);
                    let _ = reply.send(result);
                }
                Ok(WorkerCommand::TestRumble(reply)) => {
                    let result = runtime.start_rumble_test();
                    let _ = reply.send(result);
                }
                Ok(WorkerCommand::HapticRumble { left, right, duration_ms }) => {
                    runtime.start_haptic_rumble(left, right, duration_ms);
                }
                Ok(WorkerCommand::Shutdown) => break,
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            // Non-Windows builds do not run the HID polling tick. Keep the
            // command worker parked instead of spinning without a device backend.
            match receiver.recv_timeout(Duration::from_millis(10)) {
                Ok(WorkerCommand::ApplyTriggerPreset { name, reply }) => {
                    let result = runtime.apply_trigger_preset(&name);
                    let _ = reply.send(result);
                }
                Ok(WorkerCommand::TestRumble(reply)) => {
                    let result = runtime.start_rumble_test();
                    let _ = reply.send(result);
                }
                Ok(WorkerCommand::HapticRumble { left, right, duration_ms }) => {
                    runtime.start_haptic_rumble(left, right, duration_ms);
                }
                Ok(WorkerCommand::Shutdown) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            runtime.tick();
        }

        *state_cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = runtime.state();
    }
}

struct HidRuntime {
    devices: Vec<DetectedController>,
    input: Option<ControllerInput>,
    last_error: Option<String>,

    #[cfg(target_os = "windows")]
    api: Option<hidapi::HidApi>,
    #[cfg(target_os = "windows")]
    active_device: Option<hidapi::HidDevice>,
    #[cfg(target_os = "windows")]
    active_path: Option<CString>,
    #[cfg(target_os = "windows")]
    active_product_id: Option<u16>,
    #[cfg(target_os = "windows")]
    next_scan: Instant,
    #[cfg(target_os = "windows")]
    rumble_stop_at: Option<Instant>,
    latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    latency_metrics: Arc<Mutex<LatencyAccumulator>>,
}

impl HidRuntime {
    fn new(
        latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
        latency_metrics: Arc<Mutex<LatencyAccumulator>>,
    ) -> Self {
        Self {
            devices: Vec::new(),
            input: None,
            last_error: None,
            #[cfg(target_os = "windows")]
            api: None,
            #[cfg(target_os = "windows")]
            active_device: None,
            #[cfg(target_os = "windows")]
            active_path: None,
            #[cfg(target_os = "windows")]
            active_product_id: None,
            #[cfg(target_os = "windows")]
            // Let the Tauri window finish initializing before touching Windows HID APIs.
            // Some USB/HID drivers can stall during enumeration or device open.
            next_scan: Instant::now() + Duration::from_secs(3),
            #[cfg(target_os = "windows")]
            rumble_stop_at: None,
            latest_report,
            latency_metrics,
        }
    }

    fn state(&self) -> ControllerState {
        ControllerState {
            devices: self.devices.clone(),
            input: self.input.clone(),
            last_error: self.last_error.clone(),
        }
    }

    fn tick(&mut self) {
        #[cfg(target_os = "windows")]
        {
            // Device enumeration calls HidApi::refresh_devices(), which can block
            // while Windows refreshes the HID device list. Never run that discovery
            // while a controller is actively streaming: it shares this worker with
            // read_timeout() and would stall every input report during enumeration.
            // An active device is monitored by read_input_report(); on a read error
            // it is cleared and next_scan is moved to now for immediate reconnect.
            if self.active_device.is_none() && Instant::now() >= self.next_scan {
                self.scan_devices();
            }
            self.read_input_report();
            self.stop_rumble_when_due();
        }
    }

    fn apply_trigger_preset(&mut self, name: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            let feedback = super::output::preset(name)?;
            self.write_feedback(feedback)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = name;
            Err("DualSense-Ausgabe ist nur unter Windows verfügbar.".into())
        }
    }

    fn start_haptic_rumble(&mut self, left: u8, right: u8, duration_ms: u16) {
        #[cfg(target_os = "windows")]
        {
            if duration_ms == 0 { return; }
            let mut feedback = super::output::UsbFeedback::default();
            feedback.update_rumble = true;
            feedback.rumble_left = left;
            feedback.rumble_right = right;
            if self.write_feedback(feedback).is_ok() {
                self.rumble_stop_at = Some(Instant::now() + Duration::from_millis(u64::from(duration_ms.min(500))));
            }
        }
        #[cfg(not(target_os = "windows"))]
        { let _ = (left, right, duration_ms); }
    }

    fn start_rumble_test(&mut self) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            let mut feedback = super::output::UsbFeedback::default();
            feedback.update_rumble = true;
            feedback.rumble_left = 150;
            feedback.rumble_right = 210;
            self.write_feedback(feedback)?;
            // The worker schedules the stop command; it does not sleep and block
            // input sampling or other queued controller commands for 350 ms.
            self.rumble_stop_at = Some(Instant::now() + Duration::from_millis(350));
            Ok(())
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err("DualSense-Ausgabe ist nur unter Windows verfügbar.".into())
        }
    }

    #[cfg(target_os = "windows")]
    fn scan_devices(&mut self) {
        let scan_started = Instant::now();
        crate::diagnostics::record("hid", "device_scan_started");
        self.next_scan = Instant::now() + Duration::from_secs(1);

        if self.api.is_none() {
            match hidapi::HidApi::new() {
                Ok(api) => self.api = Some(api),
                Err(error) => {
                    self.last_error = Some(format!("HIDAPI konnte nicht initialisiert werden: {error}"));
                    crate::diagnostics::record("hid", &format!("hidapi_init_failed: {error}"));
                    return;
                }
            }
        }

        let scan_result = (|| -> Result<(Vec<DetectedController>, Option<(CString, u16)>), String> {
            let api = self.api.as_mut().expect("HIDAPI was initialized above");
            api.refresh_devices().map_err(|error| error.to_string())?;

            let mut found = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut selected = None;

            for info in api.device_list() {
                if info.vendor_id() != 0x054c {
                    continue;
                }

                let product_id = info.product_id();
                let model = match product_id {
                    0x0ce6 => "DualSense",
                    0x0df2 => "DualSense Edge",
                    _ => continue,
                };

                // First supported milestone is USB-only. Ignore auxiliary HID
                // collections and keep only the actual gamepad interface.
                if !matches!(info.bus_type(), hidapi::BusType::Usb)
                    || info.usage_page() != 0x01
                    || info.usage() != 0x05
                {
                    continue;
                }

                if !seen.insert((product_id, info.interface_number())) {
                    continue;
                }

                let name = info.product_string().unwrap_or(model).to_string();
                found.push(DetectedController {
                    name,
                    model: model.to_string(),
                    connection: ConnectionType::Usb,
                    transport: "USB".into(),
                    vendor_id: info.vendor_id(),
                    product_id,
                    interface_number: info.interface_number(),
                });

                if selected.is_none() {
                    selected = Some((info.path().to_owned(), product_id));
                }
            }

            Ok((found, selected))
        })();

        let (found, selected) = match scan_result {
            Ok(result) => result,
            Err(error) => {
                crate::diagnostics::record("hid", &format!("device_scan_failed: {error}"));
                // Do not keep reporting a stale device as connected after enumeration fails.
                self.devices.clear();
                self.clear_active_device();
                self.last_error = Some(format!("USB-Controller-Erkennung fehlgeschlagen: {error}"));
                return;
            }
        };

        self.devices = found;
        self.last_error = None;
        crate::diagnostics::record(
            "hid",
            &format!("device_scan_completed elapsed_ms={} devices={}", scan_started.elapsed().as_millis(), self.devices.len()),
        );

        let Some((path, product_id)) = selected else {
            self.clear_active_device();
            return;
        };

        let same_device = self.active_device.is_some()
            && self.active_path.as_ref() == Some(&path)
            && self.active_product_id == Some(product_id);

        if same_device {
            return;
        }

        self.clear_active_device();

        crate::diagnostics::record("hid", "open_device_started");
        let open_result = self
            .api
            .as_ref()
            .expect("HIDAPI remains initialized")
            .open_path(&path);

        match open_result {
            Ok(device) => {
                self.active_path = Some(path);
                self.active_product_id = Some(product_id);
                self.active_device = Some(device);
                self.input = None;
                crate::diagnostics::record("hid", "open_device_succeeded");

                // The DualSense USB lightbar is off by default. Reset its LED
                // ownership first, then apply our blue lightbar/player LED state.
                if let Err(error) = self.initialize_default_leds() {
                    if self.last_error.is_none() {
                        self.last_error = Some(format!(
                            "DualSense-LEDs konnten nicht initialisiert werden: {error}"
                        ));
                    }
                }
            }
            Err(error) => {
                crate::diagnostics::record("hid", &format!("open_device_failed: {error}"));
                // A listed HID interface is not a usable controller until open_path succeeds.
                self.devices.clear();
                self.clear_active_device();
                self.last_error = Some(format!("DualSense konnte nicht geöffnet werden: {error}"));
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn initialize_default_leds(&mut self) -> Result<(), String> {
        self.write_feedback(super::output::lightbar_setup_reset())?;
        self.write_feedback(super::output::startup_leds())
    }

    #[cfg(target_os = "windows")]
    fn read_input_report(&mut self) {
        let read_result = {
            let Some(device) = self.active_device.as_ref() else {
                return;
            };

            let mut buffer = [0u8; 128];
            device
                .read_timeout(&mut buffer, 1)
                .map(|count| (count, buffer))
                .map_err(|error| error.to_string())
        };

        match read_result {
            Ok((0, _)) => {}
            Ok((count, buffer)) => {
                if count >= 64 && buffer[0] == 0x01 {
                    let mut report = [0u8; 64];
                    report.copy_from_slice(&buffer[..64]);
                    let received_at = std::time::Instant::now();
                    *self.latest_report.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((report, received_at));
                    self.latest_report.1.notify_one();
                    self.latency_metrics.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).record_report(received_at);
                }
                if let Some(parsed) = parse_input_report(&buffer[..count], hidapi::BusType::Usb) {
                    self.input = Some(parsed);
                    self.last_error = None;
                }
            }
            Err(error) => {
                self.last_error = Some(format!("DualSense-Eingabe fehlgeschlagen: {error}"));
                self.clear_active_device();
                self.next_scan = Instant::now();
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn write_feedback(&mut self, feedback: super::output::UsbFeedback) -> Result<(), String> {
        let product_id = self
            .active_product_id
            .ok_or_else(|| "Kein unterstützter DualSense per USB verbunden.".to_string())?;

        let report = super::output::build_usb_output_report_for_product(feedback, product_id)?;
        let result = match self.active_device.as_ref() {
            Some(device) => device
                .write(&report)
                .map_err(|error| error.to_string())
                .and_then(|written| {
                    if written == report.len() {
                        Ok(())
                    } else {
                        Err(format!(
                            "Unvollständiger HID-Ausgabereport: {written}/{} Bytes",
                            report.len()
                        ))
                    }
                }),
            None => Err("Der DualSense ist nicht geöffnet.".into()),
        };

        if let Err(error) = &result {
            self.last_error = Some(format!("DualSense-Ausgabe fehlgeschlagen: {error}"));
            self.clear_active_device();
            self.next_scan = Instant::now();
        }

        result
    }

    #[cfg(target_os = "windows")]
    fn stop_rumble_when_due(&mut self) {
        let Some(deadline) = self.rumble_stop_at else {
            return;
        };
        if Instant::now() < deadline {
            return;
        }

        self.rumble_stop_at = None;
        let mut feedback = super::output::UsbFeedback::default();
        feedback.update_rumble = true;
        if let Err(error) = self.write_feedback(feedback) {
            self.last_error = Some(format!("Rumble-Stopp konnte nicht bestätigt werden: {error}"));
        }
    }

    #[cfg(target_os = "windows")]
    fn clear_active_device(&mut self) {
        self.active_device = None;
        self.active_path = None;
        self.active_product_id = None;
        self.input = None;
        self.rumble_stop_at = None;
        *self.latest_report.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        self.latency_metrics.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).reset_connection();
    }
}

fn snapshot_from_state(state: &ControllerState) -> ControllerSnapshot {
    if let Some(device) = state.devices.first() {
        ControllerSnapshot {
            connected: true,
            name: Some(device.name.clone()),
            connection: Some(device.connection.clone()),
            battery_percent: state.input.as_ref().and_then(|input| input.battery_percent),
            charging: state.input.as_ref().and_then(|input| input.charging),
            capabilities: InputCapabilities {
                buttons: state.input.is_some(),
                sticks: state.input.is_some(),
                triggers: state.input.is_some(),
                battery: state.input.as_ref().is_some_and(|input| input.battery_percent.is_some()),
                // Output capabilities remain unverified until physical testing.
                rumble_output: false,
                adaptive_triggers: false,
            },
            backend_state: if state.input.is_some() {
                "hid_worker_active".into()
            } else {
                "hid_connected_waiting_for_input".into()
            },
        }
    } else {
        ControllerSnapshot::unavailable("waiting_for_dualsense")
    }
}

#[cfg(target_os = "windows")]
fn parse_input_report(data: &[u8], bus: hidapi::BusType) -> Option<ControllerInput> {
    let payload = match bus {
        hidapi::BusType::Usb if data.len() >= 64 && data[0] == 0x01 => &data[1..],
        _ => return None,
    };
    if payload.len() < 53 {
        return None;
    }

    let face = payload[7];
    let shoulder = payload[8];
    let special = payload[9];
    let battery_raw = payload[52];
    let battery_level = battery_raw & 0x0f;
    let charging_state = (battery_raw >> 4) & 0x0f;
    let battery_percent = match charging_state {
        0x0 | 0x1 => Some(((battery_level.min(10) as u16 * 10 + 5).min(100)) as u8),
        0x2 => Some(100),
        _ => None,
    };
    let charging = match charging_state {
        0x0 => Some(false),
        0x1 => Some(true),
        0x2 => Some(false),
        _ => None,
    };

    Some(ControllerInput {
        left_stick_x: payload[0],
        left_stick_y: payload[1],
        right_stick_x: payload[2],
        right_stick_y: payload[3],
        left_trigger: payload[4],
        right_trigger: payload[5],
        dpad: payload[7] & 0x0f,
        square: (face & 0x10) != 0,
        cross: (face & 0x20) != 0,
        circle: (face & 0x40) != 0,
        triangle: (face & 0x80) != 0,
        l1: (shoulder & 0x01) != 0,
        r1: (shoulder & 0x02) != 0,
        l2_pressed: (shoulder & 0x04) != 0,
        r2_pressed: (shoulder & 0x08) != 0,
        create: (shoulder & 0x10) != 0,
        options: (shoulder & 0x20) != 0,
        l3: (shoulder & 0x40) != 0,
        r3: (shoulder & 0x80) != 0,
        ps: (special & 0x01) != 0,
        touchpad_click: (special & 0x02) != 0,
        mute: (special & 0x04) != 0,
        battery_percent,
        charging,
        report_age_ms: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{ControllerService, LatencyAccumulator};
    use std::thread;

    #[test]
    fn one_worker_services_parallel_status_requests() {
        let service = ControllerService::new().expect("worker should start");

        let requests: Vec<_> = (0..8)
            .map(|_| {
                let service = service.clone();
                thread::spawn(move || service.state().expect("worker should return state"))
            })
            .collect();

        for request in requests {
            let _state = request.join().expect("request thread should finish");
        }
    }

    #[test]
    fn service_clones_share_one_worker() {
        let service = ControllerService::new().expect("worker should start");
        let clone = service.clone();

        assert!(service.state().is_ok());
        assert!(clone.state().is_ok());
    }

    #[test]
    fn latency_stage_percentiles_report_p50_p95_and_p99() {
        let mut metrics = LatencyAccumulator::default();
        for value in [10, 20, 30, 40] {
            metrics.record_forward(value, value * 2);
        }

        let snapshot = metrics.snapshot();
        assert_eq!(snapshot.p50_forward_age_us, Some(20));
        assert_eq!(snapshot.p95_forward_age_us, Some(40));
        assert_eq!(snapshot.p99_forward_age_us, Some(40));
        assert_eq!(snapshot.p50_pipe_write_us, Some(40));
        assert_eq!(snapshot.p95_pipe_write_us, Some(80));
        assert_eq!(snapshot.p99_pipe_write_us, Some(80));
    }

    #[test]
    fn latency_stage_samples_remain_bounded() {
        let mut metrics = LatencyAccumulator::default();
        for value in 0..(LatencyAccumulator::MAX_STAGE_SAMPLES as u64 + 100) {
            metrics.record_forward(value, value);
        }

        assert_eq!(metrics.forward_ages_us.len(), LatencyAccumulator::MAX_STAGE_SAMPLES);
        assert_eq!(metrics.pipe_write_durations_us.len(), LatencyAccumulator::MAX_STAGE_SAMPLES);
    }

    #[test]
    fn report_waiter_wakes_when_hid_report_is_published() {
        use std::time::{Duration, Instant};

        let service = ControllerService::new().expect("worker should start");
        let publisher = service.clone();
        let waiter = thread::spawn(move || {
            publisher.wait_for_input_report_with_age(None, Duration::from_secs(2))
        });

        // Allow the waiter to enter the condition-variable wait before publishing.
        thread::sleep(Duration::from_millis(20));
        let report = [0x01; 64];
        let received_at = Instant::now();
        *service.latest_report.0.lock().unwrap() = Some((report, received_at));
        service.latest_report.1.notify_one();

        let received = waiter.join().expect("waiter thread should finish")
            .expect("published report should wake waiter");
        assert_eq!(received.0, report);
        assert!(received.1 < 100_000, "report should be returned without a polling delay");
        assert_eq!(received.2, received_at);
    }
}

#[cfg(all(test, target_os = "windows"))]
mod input_report_tests {
    use super::parse_input_report;

    #[test]
    fn parses_usb_axes_buttons_and_battery_from_documented_offsets() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        report[1] = 0x11;
        report[2] = 0x22;
        report[3] = 0x33;
        report[4] = 0x44;
        report[5] = 0x55;
        report[6] = 0x66;
        report[8] = 0x92;
        report[9] = 0xff;
        report[10] = 0x07;
        report[53] = 0x12;

        let parsed = parse_input_report(&report, hidapi::BusType::Usb)
            .expect("valid DualSense USB report should parse");

        assert_eq!(parsed.left_stick_x, 0x11);
        assert_eq!(parsed.left_stick_y, 0x22);
        assert_eq!(parsed.right_stick_x, 0x33);
        assert_eq!(parsed.right_stick_y, 0x44);
        assert_eq!(parsed.left_trigger, 0x55);
        assert_eq!(parsed.right_trigger, 0x66);
        assert_eq!(parsed.dpad, 2);
        assert!(parsed.square);
        assert!(!parsed.cross);
        assert!(!parsed.circle);
        assert!(parsed.triangle);
        assert!(parsed.l1 && parsed.r1 && parsed.l2_pressed && parsed.r2_pressed);
        assert!(parsed.create && parsed.options && parsed.l3 && parsed.r3);
        assert!(parsed.ps && parsed.touchpad_click && parsed.mute);
        assert_eq!(parsed.battery_percent, Some(25));
        assert_eq!(parsed.charging, Some(true));
        assert_eq!(parsed.report_age_ms, None);
    }

    #[test]
    fn rejects_wrong_report_id_and_short_usb_report() {
        let mut report = [0u8; 64];
        report[0] = 0x02;
        assert!(parse_input_report(&report, hidapi::BusType::Usb).is_none());

        report[0] = 0x01;
        assert!(parse_input_report(&report[..20], hidapi::BusType::Usb).is_none());
    }
}
