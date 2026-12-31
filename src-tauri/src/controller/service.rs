use super::model::{
    ConnectionType, ControllerInput, ControllerSnapshot, ControllerState,
    DetectedController, InputCapabilities,
};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::collections::{HashSet, VecDeque};
use serde::Serialize;
use super::model::HidLatencyMetrics;
use crate::haptics::{HapticEngine, HapticEvent, HapticEventKind, HapticLearningContext, HapticOutput, HapticProfile};
use crate::learning_engine::{HapticOutcome, HapticTechnicalMetrics, LearningIngress, SubmitResult, UserFeedback};
use crate::games::event_core::AcceptedGameEvent;
use super::output_worker::{OutputCommand, OutputWorkerHandle};

#[cfg(target_os = "windows")]
use std::ffi::{CStr, CString};


#[derive(Clone)]
pub struct ControllerService {
    // Drop producers first, then input discovery, then the independent output worker.
    haptics: Arc<HapticWorkerHandle>,
    haptics_enabled: Arc<AtomicBool>,
    haptics_intensity: Arc<AtomicU8>,
    learning_enabled: Arc<AtomicBool>,
    learning_ingress: Arc<Mutex<Option<LearningIngress>>>,
    pending_haptic_feedback: Arc<Mutex<Option<PendingHapticFeedback>>>,
    worker: Arc<WorkerHandle>,
    latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    state_cache: Arc<Mutex<ControllerState>>,
    latency_metrics: Arc<Mutex<LatencyAccumulator>>,
    #[cfg(feature = "manual-trigger-assist")]
    local_drive_assist_enabled: Arc<AtomicBool>,
    #[cfg(feature = "manual-trigger-assist")]
    local_assist_output_lock: Arc<Mutex<()>>,
    // Drop after the HID input worker but before the output worker so its
    // disconnect path can send a final neutral trigger command.
    #[cfg(feature = "manual-trigger-assist")]
    local_assist_worker: Arc<LocalDriveAssistWorkerHandle>,
    output: Arc<OutputWorkerHandle>,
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

#[cfg(feature = "manual-trigger-assist")]
struct LocalDriveAssistWorkerHandle {
    join: Mutex<Option<JoinHandle<()>>>,
}

#[cfg(feature = "manual-trigger-assist")]
impl Drop for LocalDriveAssistWorkerHandle {
    fn drop(&mut self) {
        if let Ok(join) = self.join.get_mut() {
            if let Some(handle) = join.take() { let _ = handle.join(); }
        }
    }
}

pub(super) enum HapticWorkerCommand {
    SetProfile(HapticProfile),
    Event(HapticEvent, Option<HapticLearningContext>),
    OutputCompleted(HapticOutputCompletion),
    Shutdown,
}

#[derive(Debug, Clone)]
pub(super) struct HapticOutputCompletion {
    pub request_id: u64,
    pub delivered: bool,
    pub deadline_missed: bool,
    pub dispatch_latency_ms: f32,
    pub error: Option<String>,
    pub learning_context: Option<HapticLearningContext>,
    pub applied_intensity: f32,
}

const HAPTIC_OUTPUT_DEADLINE: Duration = Duration::from_millis(500);
const HAPTIC_FEEDBACK_TTL: Duration = Duration::from_secs(30);
static LEARNING_OBSERVATION_DROPS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[derive(Debug, Clone)]
struct PendingHapticFeedback {
    request_id: u64,
    event_type: String,
    effective_confidence: f32,
    applied_intensity: f32,
    technical: HapticTechnicalMetrics,
    created_at: Instant,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingHapticFeedbackStatus {
    pub request_id: u64,
    pub event_type: String,
    pub expires_in_ms: u64,
}

fn record_haptic_completion(
    completion: HapticOutputCompletion,
    pending_feedback: &Arc<Mutex<Option<PendingHapticFeedback>>>,
    learning_enabled: &AtomicBool,
) {
    // The latest correlated completion is kept briefly for an explicit rating.
    // Re-check consent while holding the mailbox lock so disabling cannot race
    // with a late completion and resurrect a feedback candidate.
    let mut pending_feedback = pending_feedback.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let pending = if learning_enabled.load(Ordering::Acquire) {
        completion.learning_context.map(|context| PendingHapticFeedback {
            request_id: completion.request_id,
            event_type: context.event_type,
            effective_confidence: context.effective_confidence,
            applied_intensity: completion.applied_intensity,
            technical: HapticTechnicalMetrics {
                delivered: completion.delivered,
                deadline_missed: completion.deadline_missed,
                dispatch_latency_ms: completion.dispatch_latency_ms,
            },
            created_at: Instant::now(),
        })
    } else {
        None
    };
    *pending_feedback = pending;
    drop(pending_feedback);

    // Successful rumble completions are the normal hot path. Diagnostics only
    // retain exceptional delivery outcomes; no raw game payload is persisted.
    if !completion.delivered || completion.deadline_missed {
        crate::diagnostics::record_async(
            "haptics_output",
            &format!(
                "completion id={} delivered={} deadline_missed={} dispatch_latency_ms={:.3} error={}",
                completion.request_id,
                completion.delivered,
                completion.deadline_missed,
                completion.dispatch_latency_ms,
                completion.error.as_deref().unwrap_or("none"),
            ),
        );
    }
}

struct HapticWorkerHandle {
    sender: mpsc::SyncSender<HapticWorkerCommand>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl HapticWorkerHandle {
    fn new(
        output_sender: mpsc::SyncSender<OutputCommand>,
        learning_enabled: Arc<AtomicBool>,
        pending_feedback: Arc<Mutex<Option<PendingHapticFeedback>>>,
    ) -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel::<HapticWorkerCommand>(32);
        let worker_learning_enabled = Arc::clone(&learning_enabled);
        let worker_pending_feedback = Arc::clone(&pending_feedback);
        let completion_sender = sender.clone();
        let join = thread::Builder::new()
            .name("controller-hub-haptics".into())
            .spawn(move || {
                let mut engine = HapticEngine::new(HapticProfile::default());
                let clock_origin = Instant::now();
                let mut next_request_id = 1u64;
                while let Ok(command) = receiver.recv() {
                    match command {
                        HapticWorkerCommand::OutputCompleted(completion) => {
                            let _ = record_haptic_completion(
                                completion,
                                &worker_pending_feedback,
                                &worker_learning_enabled,
                            );
                        },
                        HapticWorkerCommand::SetProfile(profile) => {
                            let disable = !profile.enabled;
                            engine.set_profile(profile);
                            if disable {
                                // Explicitly stop an in-flight motor pulse when the
                                // user disables haptics; clearing the event queue alone
                                // would leave the last rumble running until its timeout.
                                let request_id = next_request_id;
                                next_request_id = next_request_id.wrapping_add(1).max(1);
                                let queued_at = Instant::now();
                                send_output_command(&output_sender, OutputCommand::HapticRumble {
                                    left: 0, right: 0, duration_ms: 1, request_id, queued_at,
                                    deadline: queued_at + HAPTIC_OUTPUT_DEADLINE,
                                    completion_sender: completion_sender.clone(),
                                    learning_context: None,
                                    applied_intensity: 0.0,
                                }, "haptics_disable");
                            }
                        },
                        HapticWorkerCommand::Event(event, learning_context) => {
                            // Drain only already-queued haptic messages. This lets the
                            // engine rank a burst of events together without adding a
                            // timer/sleep or touching the controller input thread.
                            let now_ms = clock_origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
                            let _ = engine.push_correlated(event, learning_context, now_ms);
                            let mut shutting_down = false;
                            loop {
                                match receiver.try_recv() {
                                    Ok(HapticWorkerCommand::Event(next, context)) => {
                                        let at_ms = clock_origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
                                        let _ = engine.push_correlated(next, context, at_ms);
                                    }
                                    Ok(HapticWorkerCommand::OutputCompleted(completion)) => {
                                        let _ = record_haptic_completion(
                                            completion,
                                            &worker_pending_feedback,
                                            &worker_learning_enabled,
                                        );
                                    },
                                    Ok(HapticWorkerCommand::SetProfile(profile)) => {
                                        let disable = !profile.enabled;
                                        engine.set_profile(profile);
                                        if disable {
                                            let request_id = next_request_id;
                                            next_request_id = next_request_id.wrapping_add(1).max(1);
                                            let queued_at = Instant::now();
                                            send_output_command(&output_sender, OutputCommand::HapticRumble {
                                                left: 0, right: 0, duration_ms: 1, request_id, queued_at,
                                                deadline: queued_at + HAPTIC_OUTPUT_DEADLINE,
                                                completion_sender: completion_sender.clone(),
                                                learning_context: None,
                                                applied_intensity: 0.0,
                                            }, "haptics_disable");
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
                                if let Some(decision) = engine.next_decision(now_ms) {
                                    if !is_silent(decision.output) {
                                        let request_id = next_request_id;
                                        next_request_id = next_request_id.wrapping_add(1).max(1);
                                        let queued_at = Instant::now();
                                        send_output_command(&output_sender, OutputCommand::HapticRumble {
                                            left: decision.output.left_motor,
                                            right: decision.output.right_motor,
                                            duration_ms: decision.output.duration_ms.min(500),
                                            request_id,
                                            queued_at,
                                            deadline: queued_at + HAPTIC_OUTPUT_DEADLINE,
                                            completion_sender: completion_sender.clone(),
                                            learning_context: decision.learning_context,
                                            applied_intensity: decision.applied_intensity,
                                        }, "haptics_event");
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
        self.submit_correlated(event, None)
    }

    fn submit_correlated(
        &self,
        event: HapticEvent,
        context: Option<HapticLearningContext>,
    ) -> Result<(), String> {
        self.sender.try_send(HapticWorkerCommand::Event(event, context))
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

static OUTPUT_CHANNEL_FAILURE_REPORTED: AtomicBool = AtomicBool::new(false);

/// Report a disconnected output worker once rather than silently dropping
/// feedback or flooding diagnostics on repeated haptic events.
fn send_output_command(
    sender: &mpsc::SyncSender<OutputCommand>,
    command: OutputCommand,
    source: &'static str,
) {
    match sender.try_send(command) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(_)) => {
            if !OUTPUT_CHANNEL_FAILURE_REPORTED.swap(true, Ordering::Relaxed) {
                crate::diagnostics::record_async(
                    "hid_output",
                    &format!("output_worker_queue_full source={source}"),
                );
            }
        }
        Err(mpsc::TrySendError::Disconnected(_)) => {
            if !OUTPUT_CHANNEL_FAILURE_REPORTED.swap(true, Ordering::Relaxed) {
                crate::diagnostics::record_async(
                    "hid_output",
                    &format!("output_worker_channel_disconnected source={source}"),
                );
            }
        }
    }
}

fn set_pending_output_connection(
    state: &Arc<Mutex<Option<OutputCommand>>>,
    sender: &mpsc::SyncSender<OutputCommand>,
    command: OutputCommand,
    source: &'static str,
) {
    super::output_worker::replace_pending_output_command(state, command);
    match sender.try_send(OutputCommand::Wake) {
        Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
        Err(mpsc::TrySendError::Disconnected(_)) => {
            crate::diagnostics::record_async(
                "hid_output",
                &format!("output_worker_channel_disconnected source={source}"),
            );
        }
    }
}

fn is_silent(output: HapticOutput) -> bool {
    output.duration_ms == 0 || (output.left_motor == 0 && output.right_motor == 0)
}

enum WorkerCommand {
    Shutdown,
}

impl ControllerService {
    pub fn new() -> Result<Self, String> {
        // Initialize file-backed diagnostics before HID workers start. Their
        // subsequent log calls use only a bounded, non-blocking queue.
        crate::diagnostics::initialize_async();
        let output = Arc::new(OutputWorkerHandle::new()?);
        let output_sender = output.sender.clone();
        let worker_output_sender = output_sender.clone();
        let worker_connection_state = output.connection_state();
        let (sender, receiver) = mpsc::channel();
        let latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)> =
            Arc::new((Mutex::new(None), Condvar::new()));
        let worker_report = Arc::clone(&latest_report);
        let state_cache = Arc::new(Mutex::new(ControllerState { devices: Vec::new(), input: None, last_error: None }));
        let worker_state_cache = Arc::clone(&state_cache);
        let latency_metrics = Arc::new(Mutex::new(LatencyAccumulator::default()));
        let worker_latency_metrics = Arc::clone(&latency_metrics);
        let haptics_enabled = Arc::new(AtomicBool::new(false));
        let haptics_intensity = Arc::new(AtomicU8::new(70));
        #[cfg(feature = "manual-trigger-assist")]
        let local_drive_assist_enabled = Arc::new(AtomicBool::new(false));
        #[cfg(feature = "manual-trigger-assist")]
        let local_assist_output_lock = Arc::new(Mutex::new(()));
        let learning_enabled = Arc::new(AtomicBool::new(false));
        let learning_ingress = Arc::new(Mutex::new(None));
        let pending_haptic_feedback = Arc::new(Mutex::new(None));
        // Construct every fallible output producer before starting input workers.
        // If haptics initialization fails, no detached HID/assist thread is left behind.
        let haptics = Arc::new(HapticWorkerHandle::new(
            output_sender,
            Arc::clone(&learning_enabled),
            Arc::clone(&pending_haptic_feedback),
        )?);
        #[cfg(feature = "manual-trigger-assist")]
        let (worker_local_assist_sender, worker_local_assist_enabled, local_assist_worker) = {
            let (local_assist_sender, local_assist_receiver) = mpsc::sync_channel::<ControllerInput>(1);
            let assist_join = thread::Builder::new()
                .name("controller-hub-local-drive-assist".into())
                .spawn({
                    let enabled = Arc::clone(&local_drive_assist_enabled);
                    let haptics = Arc::clone(&haptics_enabled);
                    let intensity = Arc::clone(&haptics_intensity);
                    let assist_output = Arc::clone(&output);
                    let output_lock = Arc::clone(&local_assist_output_lock);
                    move || local_drive_assist_loop(local_assist_receiver, assist_output, output_lock, enabled, haptics, intensity)
                })
                .map_err(|error| format!("Lokaler Fahrassistenz-Worker konnte nicht gestartet werden: {error}"))?;
            (
                Some(local_assist_sender),
                Some(Arc::clone(&local_drive_assist_enabled)),
                Arc::new(LocalDriveAssistWorkerHandle { join: Mutex::new(Some(assist_join)) }),
            )
        };
        #[cfg(not(feature = "manual-trigger-assist"))]
        let (worker_local_assist_sender, worker_local_assist_enabled) = (None, None);
        let join = thread::Builder::new()
            .name("controller-hub-hid".into())
            .spawn(move || worker_loop(
                receiver, worker_output_sender, worker_connection_state, worker_report,
                worker_state_cache, worker_latency_metrics, worker_local_assist_sender,
                worker_local_assist_enabled,
            ))
            .map_err(|error| format!("HID-Controller-Dienst konnte nicht gestartet werden: {error}"))?;

        Ok(Self {
            latest_report,
            state_cache,
            latency_metrics,
            haptics,
            haptics_enabled,
            haptics_intensity,
            learning_enabled,
            learning_ingress,
            pending_haptic_feedback,
            worker: Arc::new(WorkerHandle {
                sender,
                join: Mutex::new(Some(join)),
            }),
            output,
            #[cfg(feature = "manual-trigger-assist")]
            local_drive_assist_enabled,
            #[cfg(feature = "manual-trigger-assist")]
            local_assist_output_lock,
            #[cfg(feature = "manual-trigger-assist")]
            local_assist_worker,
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
                    received_at.elapsed() > Duration::from_millis(250)
                        || last_seen.is_some_and(|seen| *received_at <= seen)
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
        let mut snapshot = self.state_cache.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let report_is_fresh = self.latest_report.0.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|(_, received_at)| received_at.elapsed() <= Duration::from_millis(250));
        if !report_is_fresh {
            snapshot.input = None;
        }
        Ok(snapshot)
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

    /// Diagnostic counters are read on demand, never from the HID worker.
    pub fn dropped_haptic_completions(&self) -> u64 {
        super::output_worker::dropped_haptic_completions()
    }

    pub fn dropped_learning_observations(&self) -> u64 {
        LEARNING_OBSERVATION_DROPS.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> Result<ControllerSnapshot, String> {
        let state = self.state()?;
        Ok(snapshot_from_state(&state))
    }

    pub fn apply_trigger_preset(&self, name: String) -> Result<(), String> {
        let (reply, response) = mpsc::sync_channel(1);
        self.output
            .sender
            .try_send(OutputCommand::ApplyTriggerPreset { name, reply })
            .map_err(|error| format!("HID-Controller-Dienst ist nicht erreichbar oder ausgelastet: {error}"))?;
        response
            .recv_timeout(Duration::from_secs(2))
            .map_err(|error| format!("Zeitüberschreitung beim Senden des Trigger-Befehls: {error}"))?
    }

    /// Apply the persisted UI profile to the isolated haptic evaluator.
    pub fn set_haptic_profile(&self, enabled: bool, intensity_percent: u8) -> Result<(), String> {
        #[cfg(feature = "manual-trigger-assist")]
        let _assist_guard = self.local_assist_output_lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if intensity_percent > 100 { return Err("Haptik-Intensität muss zwischen 0 und 100 liegen.".into()); }
        // Complete the physical safety reset before publishing the disabled
        // profile. If the HID output worker is unavailable, keep the previous
        // logical profile rather than reporting a partially applied change.
        if !enabled {
            self.output.set_vehicle_triggers(0, 0)
                .map_err(|error| format!("Trigger-Reset beim Deaktivieren fehlgeschlagen: {error}"))?;
        }
        self.haptics.set_profile(HapticProfile {
            enabled,
            intensity: f32::from(intensity_percent) / 100.0,
            ..HapticProfile::default()
        })?;
        self.haptics_enabled.store(enabled, Ordering::Release);
        self.haptics_intensity.store(intensity_percent, Ordering::Release);
        #[cfg(feature = "manual-trigger-assist")]
        if !enabled {
            self.local_drive_assist_enabled.store(false, Ordering::Release);
        }
        Ok(())
    }

    /// Attach the optional learning ingress for explicit user-rated completions.
    pub fn set_learning_ingress(&self, ingress: Option<LearningIngress>) -> Result<(), String> {
        if let Some(ingress) = ingress {
            *self.learning_ingress.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(ingress);
            self.learning_enabled.store(true, Ordering::Release);
        } else {
            self.learning_enabled.store(false, Ordering::Release);
            *self.learning_ingress.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            *self.pending_haptic_feedback.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        }
        Ok(())
    }

    pub fn pending_haptic_feedback(&self) -> Option<PendingHapticFeedbackStatus> {
        let mut pending = self.pending_haptic_feedback
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let item = pending.as_ref()?;
        let elapsed = item.created_at.elapsed();
        if elapsed >= HAPTIC_FEEDBACK_TTL {
            *pending = None;
            return None;
        }
        Some(PendingHapticFeedbackStatus {
            request_id: item.request_id,
            event_type: item.event_type.clone(),
            expires_in_ms: HAPTIC_FEEDBACK_TTL.saturating_sub(elapsed).as_millis() as u64,
        })
    }

    pub fn submit_haptic_feedback(&self, request_id: u64, feedback: UserFeedback) -> Result<(), String> {
        if !self.learning_enabled.load(Ordering::Acquire) {
            return Err("Learning ist deaktiviert.".into());
        }
        let ingress = self.learning_ingress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .ok_or("Learning-Verbindung ist nicht verfügbar.")?;
        let mut pending = self.pending_haptic_feedback
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.learning_enabled.load(Ordering::Acquire) {
            *pending = None;
            return Err("Learning ist deaktiviert.".into());
        }
        let item = pending.as_ref().ok_or("Es gibt keine offene Haptik-Bewertung.")?;
        if item.request_id != request_id {
            return Err("Diese Haptik-Bewertung ist nicht mehr aktuell.".into());
        }
        if item.created_at.elapsed() >= HAPTIC_FEEDBACK_TTL {
            *pending = None;
            return Err("Das Zeitfenster für diese Haptik-Bewertung ist abgelaufen.".into());
        }
        let item = pending.take().expect("pending feedback checked above");
        let result = ingress.submit(
            &item.event_type,
            item.effective_confidence,
            HapticOutcome {
                applied_intensity: item.applied_intensity,
                technical: item.technical,
                user_feedback: Some(feedback),
            },
        );
        match result {
            SubmitResult::Queued => Ok(()),
            SubmitResult::QueueFull | SubmitResult::QueueBusy => {
                *pending = Some(item);
                LEARNING_OBSERVATION_DROPS.fetch_add(1, Ordering::Relaxed);
                Err("Learning-Warteschlange ist gerade ausgelastet. Bitte erneut versuchen.".into())
            }
            other => {
                LEARNING_OBSERVATION_DROPS.fetch_add(1, Ordering::Relaxed);
                Err(format!("Haptik-Feedback konnte nicht übernommen werden: {other:?}"))
            }
        }
    }

    /// Non-blocking legacy event entry point.
    pub fn submit_haptic_event(&self, kind: HapticEventKind, intensity: f32) -> Result<(), String> {
        self.haptics.submit(HapticEvent { kind, intensity, occurred_at_ms: 0 })
    }

    /// Forward an accepted universal Event Core event with an explicit haptic mapping.
    /// Adapter IDs and raw payloads are intentionally not forwarded to learning.
    pub fn submit_accepted_game_event(
        &self,
        accepted: &AcceptedGameEvent,
        kind: HapticEventKind,
        intensity: f32,
    ) -> Result<(), String> {
        let context = self.learning_enabled.load(Ordering::Acquire).then(|| HapticLearningContext {
            event_type: accepted.event.event_type.clone(),
            effective_confidence: accepted.effective_confidence,
        });
        self.haptics.submit_correlated(
            HapticEvent { kind, intensity, occurred_at_ms: 0 },
            context,
        )
    }

    /// Update the independent R2 accelerator and L2 brake resistance from normalized FiveM controls.
    pub fn set_vehicle_trigger_input(&self, throttle: f32, brake: f32) -> Result<(), String> {
        #[cfg(feature = "manual-trigger-assist")]
        let _assist_guard = self.local_assist_output_lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !throttle.is_finite() || !brake.is_finite() {
            return Err("Ungültige Fahrzeug-Triggerdaten.".into());
        }
        #[cfg(feature = "manual-trigger-assist")]
        if self.local_drive_assist_enabled.load(Ordering::Acquire) {
            // The explicitly armed local assist worker is the sole trigger writer
            // while active; native telemetry cannot race it with a second output.
            return Ok(());
        }
        if !self.haptics_enabled.load(Ordering::Acquire) {
            self.output.set_vehicle_triggers(0, 0)
                .map_err(|error| format!("Trigger-Reset fehlgeschlagen: {error}"))?;
            return Ok(());
        }
        let intensity = f32::from(self.haptics_intensity.load(Ordering::Acquire)) / 100.0;
        let throttle = (throttle.clamp(0.0, 1.0) * intensity * 255.0).round() as u8;
        let brake = (brake.clamp(0.0, 1.0) * intensity * 255.0).round() as u8;
        self.output.set_vehicle_triggers(throttle, brake)
    }

    #[cfg(feature = "manual-trigger-assist")]
    /// Arm a clearly-labelled local assist mode for servers that do not provide
    /// native vehicle telemetry. R2/L2 are treated as accelerator/brake axes;
    /// this is not proof that the player is in a vehicle.
    pub fn set_local_drive_assist(&self, enabled: bool) -> Result<(), String> {
        if enabled {
            if !self.haptics_enabled.load(Ordering::Acquire) {
                return Err("Aktiviere zuerst Haptic Intelligence.".into());
            }
            let state = self.state()?;
            if state.devices.is_empty() || state.input.is_none() {
                return Err("Für die lokale Fahrassistenz muss ein DualSense per USB verbunden sein.".into());
            }
            if self.latest_input_report_with_age().is_none_or(|(_, age_us)| age_us > 150_000) {
                return Err("Die DualSense-Eingabe ist nicht aktuell genug, um die Fahrassistenz sicher zu starten.".into());
            }
            let worker = self.local_assist_worker.join.lock()
                .map_err(|_| "Fahrassistenz-Worker-Sperre beschädigt.".to_owned())?;
            if worker.as_ref().is_none_or(|handle| handle.is_finished()) {
                return Err("Der lokale Fahrassistenz-Worker ist nicht verfügbar.".into());
            }
            drop(worker);
            let _assist_guard = self.local_assist_output_lock.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !self.haptics_enabled.load(Ordering::Acquire) {
                return Err("Haptic Intelligence wurde während der Aktivierung deaktiviert.".into());
            }
            self.output.set_vehicle_triggers(0, 0)
                .map_err(|error| format!("Trigger-Reset vor Aktivierung fehlgeschlagen: {error}"))?;
            self.local_drive_assist_enabled.store(true, Ordering::Release);
        } else {
            let _assist_guard = self.local_assist_output_lock.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            self.local_drive_assist_enabled.store(false, Ordering::Release);
            self.output.set_vehicle_triggers(0, 0)
                .map_err(|error| format!("Lokaler Trigger-Reset fehlgeschlagen: {error}"))?;
        }
        Ok(())
    }

    #[cfg(feature = "manual-trigger-assist")]
    pub fn local_drive_assist_enabled(&self) -> bool {
        self.local_drive_assist_enabled.load(Ordering::Acquire)
    }

    /// Forward game-originated XInput vibration directly to the physical
    /// DualSense output worker. This bypasses the Haptic Intelligence queue.
    pub fn forward_game_rumble(&self, left: u8, right: u8) -> Result<(), String> {
        self.output.set_game_rumble(left, right)
    }

    pub fn test_rumble(&self) -> Result<(), String> {
        let (reply, response) = mpsc::sync_channel(1);
        self.output
            .sender
            .try_send(OutputCommand::TestRumble(reply))
            .map_err(|error| format!("HID-Controller-Dienst ist nicht erreichbar oder ausgelastet: {error}"))?;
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
    output_sender: mpsc::SyncSender<OutputCommand>,
    output_connection_state: Arc<Mutex<Option<OutputCommand>>>, 
    latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    state_cache: Arc<Mutex<ControllerState>>,
    latency_metrics: Arc<Mutex<LatencyAccumulator>>,
    local_assist_sender: Option<mpsc::SyncSender<ControllerInput>>,
    local_assist_enabled: Option<Arc<AtomicBool>>,
) {
    crate::diagnostics::record_async("hid", "worker_started");
    let mut runtime = HidRuntime::new(
        latest_report, Arc::clone(&latency_metrics), output_sender, output_connection_state,
        local_assist_sender, local_assist_enabled,
    );

    loop {
        #[cfg(target_os = "windows")]
        {
            // Always service the next input report before optional output commands.
            // A rumble/trigger write must never sit in front of a pending HID read.
            runtime.tick();

            // When no controller is attached, read_input_report() returns
            // immediately. Park briefly between scans instead of spinning at
            // full CPU while waiting for a device. Active HID reads retain
            // their short timeout and are never delayed by this idle wait.
            if let Some(wait) = worker_idle_wait(runtime.has_active_device()) {
                match receiver.recv_timeout(wait) {
                    Ok(WorkerCommand::Shutdown) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match receiver.try_recv() {
                    Ok(WorkerCommand::Shutdown) => break,
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => break,
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            // Non-Windows builds do not run the HID polling tick. Keep the
            // command worker parked instead of spinning without a device backend.
            match receiver.recv_timeout(Duration::from_millis(10)) {
                Ok(WorkerCommand::Shutdown) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            runtime.tick();
        }

        *state_cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = runtime.state();
    }
}

const HID_NO_DEVICE_IDLE_WAIT: Duration = Duration::from_millis(50);
// DualSense USB reports arrive at up to 250 Hz. A 4 ms blocking HID read
// preserves that cadence while preventing a 1 ms timeout/retry wake-up loop.
const HID_INPUT_READ_TIMEOUT_MS: i32 = 4;

fn worker_idle_wait(active_device: bool) -> Option<Duration> {
    (!active_device).then_some(HID_NO_DEVICE_IDLE_WAIT)
}

fn clear_hid_input_state(
    input: &mut Option<ControllerInput>,
    latest_report: &Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    latency_metrics: &Arc<Mutex<LatencyAccumulator>>,
) {
    *input = None;
    *latest_report.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    latest_report.1.notify_all();
    latency_metrics.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).reset_connection();
}

/// Apply one complete HID report through the same path used by the live worker.
/// Invalid reports clear the previous input so stale controls are never retained.
fn apply_hid_input_report(
    report: &[u8],
    input: &mut Option<ControllerInput>,
    latest_report: &Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    latency_metrics: &Arc<Mutex<LatencyAccumulator>>,
    received_at: Instant,
) -> bool {
    let Some(parsed) = parse_usb_input_report(report) else {
        clear_hid_input_state(input, latest_report, latency_metrics);
        return false;
    };

    let mut fixed_report = [0u8; 64];
    fixed_report.copy_from_slice(&report[..64]);
    *latest_report.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
        Some((fixed_report, received_at));
    latest_report.1.notify_one();
    latency_metrics.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
        .record_report(received_at);
    *input = Some(parsed);
    true
}

/// A failed HID read invalidates the device snapshot and every cached input datum.
/// Kept platform-neutral so the production failure transition can be regression-tested.
fn clear_hid_connection_state(
    devices: &mut Vec<DetectedController>,
    input: &mut Option<ControllerInput>,
    latest_report: &Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    latency_metrics: &Arc<Mutex<LatencyAccumulator>>,
) {
    devices.clear();
    clear_hid_input_state(input, latest_report, latency_metrics);
}

#[cfg(target_os = "windows")]
fn remember_device_path(seen: &mut HashSet<CString>, path: &CStr) -> bool {
    seen.insert(path.to_owned())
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
    output_sender: mpsc::SyncSender<OutputCommand>,
    output_connection_state: Arc<Mutex<Option<OutputCommand>>>,
    latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
    latency_metrics: Arc<Mutex<LatencyAccumulator>>,
    local_assist_sender: Option<mpsc::SyncSender<ControllerInput>>,
    local_assist_enabled: Option<Arc<AtomicBool>>,
}

impl HidRuntime {
    fn new(
        latest_report: Arc<(Mutex<Option<([u8; 64], std::time::Instant)>>, Condvar)>,
        latency_metrics: Arc<Mutex<LatencyAccumulator>>,
        output_sender: mpsc::SyncSender<OutputCommand>,
        output_connection_state: Arc<Mutex<Option<OutputCommand>>>,
        local_assist_sender: Option<mpsc::SyncSender<ControllerInput>>,
        local_assist_enabled: Option<Arc<AtomicBool>>,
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
            output_sender,
            output_connection_state,
            latest_report,
            latency_metrics,
            local_assist_sender,
            local_assist_enabled,
        }
    }

    #[cfg(target_os = "windows")]
    fn has_active_device(&self) -> bool {
        self.active_device.is_some()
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
        }
    }

    #[cfg(target_os = "windows")]
    fn scan_devices(&mut self) {
        let scan_started = Instant::now();
        crate::diagnostics::record_async("hid", "device_scan_started");
        self.next_scan = Instant::now() + Duration::from_secs(1);

        if self.api.is_none() {
            match hidapi::HidApi::new() {
                Ok(api) => self.api = Some(api),
                Err(error) => {
                    self.last_error = Some(format!("HIDAPI konnte nicht initialisiert werden: {error}"));
                    crate::diagnostics::record_async("hid", &format!("hidapi_init_failed: {error}"));
                    return;
                }
            }
        }

        let scan_result = (|| -> Result<(Vec<DetectedController>, Option<(CString, u16)>), String> {
            let api = self.api.as_mut().expect("HIDAPI was initialized above");
            api.refresh_devices().map_err(|error| error.to_string())?;

            let mut found = Vec::new();
            let mut seen = HashSet::new();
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

                let device_path = info.path().to_owned();
                if !remember_device_path(&mut seen, info.path()) {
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
                    selected = Some((device_path, product_id));
                }
            }

            Ok((found, selected))
        })();

        let (found, selected) = match scan_result {
            Ok(result) => result,
            Err(error) => {
                crate::diagnostics::record_async("hid", &format!("device_scan_failed: {error}"));
                // Do not keep reporting a stale device as connected after enumeration fails.
                self.devices.clear();
                self.clear_active_device();
                self.last_error = Some(format!("USB-Controller-Erkennung fehlgeschlagen: {error}"));
                return;
            }
        };

        self.devices = found;
        if self.devices.len() > 1 {
            self.clear_active_device();
            self.last_error = Some(
                "Mehrere DualSense-Controller wurden erkannt. Diese Version verarbeitet derzeit nur einen aktiven Controller; bitte bis zur expliziten Geräteauswahl nur einen Controller angeschlossen lassen.".into(),
            );
            crate::diagnostics::record_async("hid", "multiple_dualsense_devices_detected_fail_closed");
            return;
        }
        self.last_error = None;
        crate::diagnostics::record_async(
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

        crate::diagnostics::record_async("hid", "open_device_started");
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
                crate::diagnostics::record_async("hid", "open_device_succeeded");

                // The output worker opens its own handle; this input worker never writes.
                set_pending_output_connection(
                    &self.output_connection_state,
                    &self.output_sender,
                    OutputCommand::Connect {
                        path: self.active_path.as_ref().expect("path set above").clone(),
                        product_id,
                    },
                    "controller_connected",
                );
            }
            Err(error) => {
                crate::diagnostics::record_async("hid", &format!("open_device_failed: {error}"));
                // A listed HID interface is not a usable controller until open_path succeeds.
                self.devices.clear();
                self.clear_active_device();
                self.last_error = Some(format!("DualSense konnte nicht geöffnet werden: {error}"));
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn read_input_report(&mut self) {
        let read_result = {
            let Some(device) = self.active_device.as_ref() else {
                return;
            };

            let mut buffer = [0u8; 128];
            device
                .read_timeout(&mut buffer, HID_INPUT_READ_TIMEOUT_MS)
                .map(|count| (count, buffer))
                .map_err(|error| error.to_string())
        };

        match read_result {
            Ok((0, _)) => {}
            Ok((count, buffer)) => {
                if apply_hid_input_report(
                    &buffer[..count],
                    &mut self.input,
                    &self.latest_report,
                    &self.latency_metrics,
                    Instant::now(),
                ) {
                    self.last_error = None;
                    if let (Some(enabled), Some(sender)) = (&self.local_assist_enabled, &self.local_assist_sender) {
                        if enabled.load(Ordering::Acquire) {
                            if let Some(input) = self.input.as_ref() {
                                // Bounded handoff; the HID input path never blocks.
                                let _ = sender.try_send(input.clone());
                            }
                        }
                    }
                }
            }
            Err(error) => {
                self.last_error = Some(format!("DualSense-Eingabe fehlgeschlagen: {error}"));
                // Invalidate the published connection and cached input before
                // scheduling an immediate scan. The same transition is covered
                // by the platform-neutral reconnect regression test.
                clear_hid_connection_state(
                    &mut self.devices,
                    &mut self.input,
                    &self.latest_report,
                    &self.latency_metrics,
                );
                self.clear_active_device_handles();
                self.next_scan = Instant::now();
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn clear_active_device_handles(&mut self) {
        if self.active_path.take().is_some() {
            set_pending_output_connection(
                &self.output_connection_state,
                &self.output_sender,
                OutputCommand::Disconnect,
                "controller_disconnected",
            );
        }
        self.active_device = None;
        self.active_product_id = None;
        if let (Some(enabled), Some(sender)) = (&self.local_assist_enabled, &self.local_assist_sender) {
            disarm_local_drive_assist(enabled, sender);
        }
    }

    #[cfg(target_os = "windows")]
    fn clear_active_device(&mut self) {
        self.clear_active_device_handles();
        clear_hid_input_state(&mut self.input, &self.latest_report, &self.latency_metrics);
    }
}

fn disarm_local_drive_assist(
    enabled: &AtomicBool,
    sender: &mpsc::SyncSender<ControllerInput>,
) {
    enabled.store(false, Ordering::Release);
    let _ = sender.try_send(ControllerInput::neutral());
}

/// Isolated event-driven fallback. Only physical R2/L2 axes are mirrored after
/// explicit user arming; this does not infer driver identity or vehicle state.
#[cfg(feature = "manual-trigger-assist")]
fn local_drive_assist_loop(
    receiver: mpsc::Receiver<ControllerInput>,
    output: Arc<OutputWorkerHandle>,
    output_lock: Arc<Mutex<()>>,
    enabled: Arc<AtomicBool>,
    haptics_enabled: Arc<AtomicBool>,
    intensity: Arc<AtomicU8>,
) {
    let mut last_input_at: Option<Instant> = None;
    let mut last_output: Option<(u8, u8)> = None;
    let mut reset_sent = false;
    loop {
        // While disarmed the worker sleeps on the channel without periodic wakeups.
        // Once armed, the bounded timeout is the stale-input watchdog.
        let message = if enabled.load(Ordering::Acquire) && haptics_enabled.load(Ordering::Acquire) {
            receiver.recv_timeout(Duration::from_millis(50))
        } else {
            match receiver.recv() {
                Ok(input) => Ok(input),
                Err(_) => Err(mpsc::RecvTimeoutError::Disconnected),
            }
        };
        match message {
            Ok(input) => {
                last_input_at = Some(Instant::now());
                let _output_guard = output_lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if enabled.load(Ordering::Acquire) && haptics_enabled.load(Ordering::Acquire) {
                    let scale = u16::from(intensity.load(Ordering::Acquire).min(100));
                    let values = (
                        ((u16::from(input.right_trigger) * scale) / 100) as u8,
                        ((u16::from(input.left_trigger) * scale) / 100) as u8,
                    );
                    if last_output != Some(values) {
                        if output.set_vehicle_triggers(values.0, values.1).is_err() { break; }
                        last_output = Some(values);
                        reset_sent = false;
                    }
                } else if !reset_sent {
                    if output.set_vehicle_triggers(0, 0).is_err() { break; }
                    last_output = Some((0, 0));
                    reset_sent = true;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _output_guard = output_lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let stale = last_input_at.is_none_or(|at| at.elapsed() > Duration::from_millis(150));
                if (!enabled.load(Ordering::Acquire) || !haptics_enabled.load(Ordering::Acquire) || stale)
                    && !reset_sent
                {
                    if output.set_vehicle_triggers(0, 0).is_err() { break; }
                    last_output = Some((0, 0));
                    reset_sent = true;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _output_guard = output_lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let _ = output.set_vehicle_triggers(0, 0);
                break;
            }
        }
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

/// Parse the fixed 64-byte Sony DualSense USB input report (report ID 0x01).
/// Transport filtering belongs to HID discovery; keeping this parser platform-neutral
/// lets the exact byte layout be regression-tested on every CI platform.
fn parse_usb_input_report(data: &[u8]) -> Option<ControllerInput> {
    if data.len() < 64 || data[0] != 0x01 {
        return None;
    }
    let payload = &data[1..];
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
mod usb_input_report_parser_tests {
    use super::parse_usb_input_report;

    #[test]
    fn parses_sticks_triggers_buttons_and_battery_from_usb_report() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        report[1..7].copy_from_slice(&[11, 22, 33, 44, 55, 66]);
        report[8] = 0xf3; // all face buttons plus D-pad direction 3
        report[9] = 0xff; // L1/R1/L2/R2/Create/Options/L3/R3
        report[10] = 0x07; // PS, touchpad click, mute
        report[53] = 0x12; // charging, battery level 2

        let parsed = parse_usb_input_report(&report).expect("valid USB report");
        assert_eq!((parsed.left_stick_x, parsed.left_stick_y), (11, 22));
        assert_eq!((parsed.right_stick_x, parsed.right_stick_y), (33, 44));
        assert_eq!((parsed.left_trigger, parsed.right_trigger), (55, 66));
        assert_eq!(parsed.dpad, 3);
        assert!(parsed.square && parsed.cross && parsed.circle && parsed.triangle);
        assert!(parsed.l1 && parsed.r1 && parsed.l2_pressed && parsed.r2_pressed);
        assert!(parsed.create && parsed.options && parsed.l3 && parsed.r3);
        assert!(parsed.ps && parsed.touchpad_click && parsed.mute);
        assert_eq!(parsed.battery_percent, Some(25));
        assert_eq!(parsed.charging, Some(true));
    }

    #[test]
    fn parses_a_published_neutral_dualsense_usb_report_fixture() {
        // 64-byte neutral USB report documented at:
        // https://github.com/nondebug/dualsense#input-reports
        let report = [
            0x01, 0x7e, 0x81, 0x84, 0x84, 0x00, 0x00, 0x4b,
            0x08, 0x00, 0x00, 0x00, 0xac, 0x0a, 0xaf, 0x14,
            0xf2, 0xff, 0x0a, 0x00, 0xf2, 0xff, 0xb8, 0xff,
            0xff, 0x1d, 0x9e, 0x08, 0xda, 0x8f, 0xe8, 0xae,
            0x1b, 0xfc, 0x3e, 0x00, 0x26, 0xf9, 0x7f, 0x87,
            0x0b, 0xbd, 0x09, 0x09, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x92, 0xa0, 0xe8, 0xae, 0x29, 0x08, 0x00,
            0xb0, 0x7e, 0xc8, 0x76, 0xf8, 0xcc, 0xa2, 0x2b,
        ];

        let parsed = parse_usb_input_report(&report).expect("published USB fixture should parse");
        assert_eq!((parsed.left_stick_x, parsed.left_stick_y), (0x7e, 0x81));
        assert_eq!((parsed.right_stick_x, parsed.right_stick_y), (0x84, 0x84));
        assert_eq!((parsed.left_trigger, parsed.right_trigger), (0, 0));
        assert_eq!(parsed.dpad, 8, "neutral D-pad must remain neutral");
        assert!(!parsed.square && !parsed.cross && !parsed.circle && !parsed.triangle);
        assert_eq!(parsed.battery_percent, Some(100));
        assert_eq!(parsed.charging, Some(false));
    }

    #[test]
    fn rejects_truncated_or_unexpected_reports() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        assert!(parse_usb_input_report(&report[..63]).is_none());
        report[0] = 0x31;
        assert!(parse_usb_input_report(&report).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::{worker_idle_wait, ControllerService, LatencyAccumulator, HID_INPUT_READ_TIMEOUT_MS};
    use std::collections::HashSet;
    use std::ffi::CStr;
    use std::thread;
    use std::time::Duration;

    fn completion(delivered: bool, context: Option<crate::haptics::HapticLearningContext>) -> super::HapticOutputCompletion {
        super::HapticOutputCompletion {
            request_id: 17,
            delivered,
            deadline_missed: false,
            dispatch_latency_ms: 2.5,
            error: (!delivered).then(|| "simulated HID write failure".to_string()),
            learning_context: context,
            applied_intensity: 0.72,
        }
    }

    fn enabled_learning() -> (crate::learning_engine::LearningEngine, crate::learning_engine::LearningIngress) {
        let (mut engine, ingress, receiver) = crate::learning_engine::LearningEngine::new_with_worker_wake();
        engine.set_enabled(true);
        drop(receiver);
        (engine, ingress)
    }

    fn damage_context() -> crate::haptics::HapticLearningContext {
        crate::haptics::HapticLearningContext {
            event_type: "player.damage".into(),
            effective_confidence: 0.9,
        }
    }

    #[test]
    fn usb_disconnect_and_reconnect_rebuilds_live_state_without_stale_data() {
        use super::{apply_hid_input_report, clear_hid_connection_state, snapshot_from_state};
        use crate::controller::model::{ConnectionType, DetectedController};

        let device = || DetectedController {
            name: "Wireless Controller".into(),
            model: "DualSense".into(),
            connection: ConnectionType::Usb,
            transport: "USB".into(),
            vendor_id: 0x054c,
            product_id: 0x0ce6,
            interface_number: 3,
        };
        let report = || {
            let mut bytes = [0u8; 64];
            bytes[0] = 0x01;
            bytes[1..7].copy_from_slice(&[11, 22, 33, 44, 55, 66]);
            bytes[8] = 0xf3;
            bytes[9] = 0xff;
            bytes[10] = 0x07;
            bytes[53] = 0x12;
            bytes
        };

        let latest_report = std::sync::Arc::new((
            std::sync::Mutex::new(None),
            std::sync::Condvar::new(),
        ));
        let latency_metrics = std::sync::Arc::new(std::sync::Mutex::new(LatencyAccumulator::default()));
        let mut devices = vec![device()];
        let mut input = None;

        // Initial USB attach and a real parsed report enter the production input path.
        assert!(apply_hid_input_report(
            &report(), &mut input, &latest_report, &latency_metrics, std::time::Instant::now(),
        ));
        assert_eq!(input.as_ref().map(|value| value.left_stick_x), Some(11));
        assert_eq!(latency_metrics.lock().unwrap().report_count, 1);
        assert!(snapshot_from_state(&super::ControllerState {
            devices: devices.clone(), input: input.clone(), last_error: None,
        }).connected);

        // A read failure uses the same production transition as HidRuntime.
        clear_hid_connection_state(&mut devices, &mut input, &latest_report, &latency_metrics);
        assert!(devices.is_empty());
        assert!(input.is_none());
        assert!(latest_report.0.lock().unwrap().is_none());
        assert_eq!(latency_metrics.lock().unwrap().report_count, 0);
        let disconnected = snapshot_from_state(&super::ControllerState {
            devices: devices.clone(), input: input.clone(), last_error: Some("simulated read failure".into()),
        });
        assert!(!disconnected.connected);
        assert_eq!(disconnected.battery_percent, None);

        // Re-enumeration and the next valid report establish a fresh session.
        devices.push(device());
        assert!(apply_hid_input_report(
            &report(), &mut input, &latest_report, &latency_metrics, std::time::Instant::now(),
        ));
        assert_eq!(input.as_ref().map(|value| value.left_stick_x), Some(11));
        assert_eq!(latency_metrics.lock().unwrap().report_count, 1);
        let reconnected = snapshot_from_state(&super::ControllerState {
            devices, input, last_error: None,
        });
        assert!(reconnected.connected);
        assert_eq!(reconnected.battery_percent, Some(25));
        assert_eq!(reconnected.charging, Some(true));
    }

    #[test]
    fn disconnect_reset_clears_input_report_and_connection_latency_before_reconnect() {
        let mut input = Some(super::parse_usb_input_report(&{
            let mut report = [0u8; 64];
            report[0] = 0x01;
            report[1] = 128;
            report
        }).expect("valid neutral report"));
        let latest_report = std::sync::Arc::new((
            std::sync::Mutex::new(Some(([0x01; 64], std::time::Instant::now()))),
            std::sync::Condvar::new(),
        ));
        let latency_metrics = std::sync::Arc::new(std::sync::Mutex::new(LatencyAccumulator::default()));
        latency_metrics.lock().unwrap().record_report(std::time::Instant::now());
        latency_metrics.lock().unwrap().record_report(std::time::Instant::now() + Duration::from_millis(4));
        assert!(latest_report.0.lock().unwrap().is_some());
        assert_eq!(latency_metrics.lock().unwrap().report_count, 2);

        super::clear_hid_input_state(&mut input, &latest_report, &latency_metrics);

        assert!(input.is_none(), "disconnected controller input must not remain visible");
        assert!(latest_report.0.lock().unwrap().is_none(), "old HID report must not be forwarded after disconnect");
        let metrics = latency_metrics.lock().unwrap();
        assert_eq!(metrics.report_count, 0, "a reconnect must start a fresh latency sample window");
        assert!(metrics.last_report_at.is_none());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn identical_controller_models_on_distinct_hid_paths_are_not_deduplicated() {
        let mut seen = HashSet::new();
        let first = CStr::from_bytes_with_nul(b"HID\\VID_054C&PID_0CE6&MI_03\\7&ONE\0").unwrap();
        let second = CStr::from_bytes_with_nul(b"HID\\VID_054C&PID_0CE6&MI_03\\7&TWO\0").unwrap();
        assert!(super::remember_device_path(&mut seen, first));
        assert!(super::remember_device_path(&mut seen, second));
        assert!(!super::remember_device_path(&mut seen, first));
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn successful_hid_completion_waits_for_explicit_feedback() {
        let pending = std::sync::Arc::new(std::sync::Mutex::new(None));
        super::record_haptic_completion(completion(true, Some(damage_context())), &pending, &std::sync::atomic::AtomicBool::new(true));
        let item = pending.lock().unwrap();
        assert_eq!(item.as_ref().map(|value| value.request_id), Some(17));
        assert_eq!(item.as_ref().map(|value| value.event_type.as_str()), Some("player.damage"));
    }

    #[test]
    fn failed_hid_write_can_be_rated_but_is_not_positive_delivery() {
        let pending = std::sync::Arc::new(std::sync::Mutex::new(None));
        super::record_haptic_completion(completion(false, Some(damage_context())), &pending, &std::sync::atomic::AtomicBool::new(true));
        let item = pending.lock().unwrap();
        assert_eq!(item.as_ref().map(|value| value.technical.delivered), Some(false));
    }

    #[test]
    fn disabled_learning_does_not_retain_a_completion_for_feedback() {
        let pending = std::sync::Arc::new(std::sync::Mutex::new(None));
        super::record_haptic_completion(completion(true, Some(damage_context())), &pending, &std::sync::atomic::AtomicBool::new(false));
        assert!(pending.lock().unwrap().is_none());
    }

    #[test]
    fn missing_event_context_never_creates_a_feedback_candidate() {
        let pending = std::sync::Arc::new(std::sync::Mutex::new(None));
        super::record_haptic_completion(completion(true, None), &pending, &std::sync::atomic::AtomicBool::new(true));
        assert!(pending.lock().unwrap().is_none());
    }

    #[test]
    fn explicit_feedback_creates_one_learning_observation() {
        let (_engine, ingress) = enabled_learning();
        let service = ControllerService::new().expect("controller service should start");
        service.set_learning_ingress(Some(ingress.clone())).unwrap();
        super::record_haptic_completion(
            completion(true, Some(damage_context())),
            &service.pending_haptic_feedback,
            &std::sync::atomic::AtomicBool::new(true),
        );
        service.submit_haptic_feedback(17, crate::learning_engine::UserFeedback::Positive)
            .expect("explicit feedback should enter learning");
        assert_eq!(ingress.pending_observation_count(), 1);
    }

    #[test]
    fn stale_feedback_request_is_rejected_without_consuming_newer_completion() {
        let (_engine, ingress) = enabled_learning();
        let service = ControllerService::new().expect("controller service should start");
        service.set_learning_ingress(Some(ingress.clone())).unwrap();
        super::record_haptic_completion(
            completion(true, Some(damage_context())),
            &service.pending_haptic_feedback,
            &std::sync::atomic::AtomicBool::new(true),
        );
        assert!(service.submit_haptic_feedback(16, crate::learning_engine::UserFeedback::Positive).is_err());
        assert_eq!(service.pending_haptic_feedback().map(|item| item.request_id), Some(17));
    }

    #[test]
    fn disabling_learning_discards_unrated_feedback() {
        let (_engine, ingress) = enabled_learning();
        let service = ControllerService::new().expect("controller service should start");
        service.set_learning_ingress(Some(ingress)).unwrap();
        super::record_haptic_completion(
            completion(true, Some(damage_context())),
            &service.pending_haptic_feedback,
            &std::sync::atomic::AtomicBool::new(true),
        );
        assert!(service.pending_haptic_feedback().is_some());
        service.set_learning_ingress(None).unwrap();
        assert!(service.pending_haptic_feedback().is_none());
    }

    #[test]
    fn expired_feedback_candidate_is_not_exposed() {
        let service = ControllerService::new().expect("controller service should start");
        service.set_learning_ingress(Some(enabled_learning().1)).unwrap();
        *service.pending_haptic_feedback.lock().unwrap() = Some(super::PendingHapticFeedback {
            request_id: 17,
            event_type: "player.damage".into(),
            effective_confidence: 0.9,
            applied_intensity: 0.7,
            technical: crate::learning_engine::HapticTechnicalMetrics {
                delivered: true,
                deadline_missed: false,
                dispatch_latency_ms: 2.5,
            },
            created_at: std::time::Instant::now() - super::HAPTIC_FEEDBACK_TTL,
        });
        assert!(service.pending_haptic_feedback().is_none());
    }

    #[test]
    fn full_learning_queue_keeps_feedback_available_for_retry() {
        let (_engine, ingress) = enabled_learning();
        let outcome = crate::learning_engine::HapticOutcome {
            applied_intensity: 0.5,
            technical: crate::learning_engine::HapticTechnicalMetrics {
                delivered: true,
                deadline_missed: false,
                dispatch_latency_ms: 1.0,
            },
            user_feedback: None,
        };
        for _ in 0..crate::learning_engine::MAX_PENDING_OBSERVATIONS {
            assert_eq!(ingress.submit("player.damage", 0.9, outcome), crate::learning_engine::SubmitResult::Queued);
        }
        let service = ControllerService::new().expect("controller service should start");
        service.set_learning_ingress(Some(ingress)).unwrap();
        super::record_haptic_completion(
            completion(true, Some(damage_context())),
            &service.pending_haptic_feedback,
            &std::sync::atomic::AtomicBool::new(true),
        );
        assert!(service.submit_haptic_feedback(17, crate::learning_engine::UserFeedback::Positive).is_err());
        assert_eq!(service.pending_haptic_feedback().map(|item| item.request_id), Some(17));
    }

    struct TestGameAdapter;

    impl crate::games::event_core::GameAdapter for TestGameAdapter {
        fn descriptor(&self) -> crate::games::event_core::AdapterDescriptor {
            crate::games::event_core::AdapterDescriptor {
                adapter_id: "test.adapter".into(),
                game_id: "test.game".into(),
                protocol_versions: vec![crate::games::event_core::EVENT_SCHEMA_VERSION],
            }
        }
    }

    #[test]
    fn accepted_event_reaches_hid_completion_and_learning_ingress() {
        use crate::games::event_core::{
            AdapterInput, EventContext, GameEventPipeline, SourceTrust,
        };
        use serde_json::json;
        use std::time::{Duration, Instant};

        let mut pipeline = GameEventPipeline::default();
        pipeline.register_adapter(
            std::sync::Arc::new(TestGameAdapter),
            SourceTrust::AuthenticatedAdapter,
        ).expect("test adapter should register");
        let accepted = pipeline.ingest("test.adapter", AdapterInput {
            event_id: Some("test-event-1".into()),
            source_id: "test-source".into(),
            sequence: Some(1),
            occurred_at_unix_ms: Some(10_000),
            event_type: "player.damage".into(),
            confidence: 1.0,
            context: EventContext::default(),
            payload: json!({"amount": 12}),
        }, 10_000).expect("Event Core should accept the fresh event");

        let (mut engine, ingress, receiver) =
            crate::learning_engine::LearningEngine::new_with_worker_wake();
        engine.set_enabled(true);
        drop(receiver);

        let service = ControllerService::new().expect("controller service should start");
        service.set_learning_ingress(Some(ingress.clone()))
            .expect("learning ingress should attach");
        service.set_haptic_profile(true, 70)
            .expect("haptics should enable");
        service.submit_accepted_game_event(
            &accepted,
            crate::haptics::HapticEventKind::Damage,
            0.8,
        ).expect("accepted event should enter the haptic worker");

        let deadline = Instant::now() + Duration::from_secs(2);
        let pending = loop {
            if let Some(pending) = service.pending_haptic_feedback() {
                break Some(pending);
            }
            if Instant::now() >= deadline { break None; }
            thread::sleep(Duration::from_millis(5));
        };
        let pending = pending.expect("HID completion should expose a short-lived feedback candidate");
        assert_eq!(ingress.pending_observation_count(), 0, "completion alone must not train the model");
        service.submit_haptic_feedback(pending.request_id, crate::learning_engine::UserFeedback::Positive)
            .expect("explicit user feedback should create the learning observation");
        assert_eq!(ingress.pending_observation_count(), 1);
        service.set_learning_ingress(None)
            .expect("learning ingress should detach cleanly");
    }

    #[test]
    fn hid_worker_uses_report_cadence_timeout_and_parks_without_a_device() {
        assert_eq!(HID_INPUT_READ_TIMEOUT_MS, 4);
        assert_eq!(worker_idle_wait(false), Some(Duration::from_millis(50)));
        assert_eq!(worker_idle_wait(true), None);
    }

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
    fn report_waiter_does_not_spin_on_an_expired_cached_report() {
        use std::time::{Duration, Instant};

        let service = ControllerService::new().expect("worker should start");
        let stale_report = [0x01; 64];
        *service.latest_report.0.lock().unwrap() =
            Some((stale_report, Instant::now() - Duration::from_secs(1)));

        let publisher = service.clone();
        let waiter = thread::spawn(move || {
            publisher.wait_for_input_report_with_age(None, Duration::from_secs(1))
        });
        thread::sleep(Duration::from_millis(20));
        let fresh_report = [0x02; 64];
        let received_at = Instant::now();
        *service.latest_report.0.lock().unwrap() = Some((fresh_report, received_at));
        service.latest_report.1.notify_one();

        let received = waiter.join().expect("waiter thread should finish")
            .expect("fresh report should wake waiter");
        assert_eq!(received.0, fresh_report);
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

    #[test]
    fn service_starts_without_a_controller_and_reports_no_stale_device() {
        let service = ControllerService::new().expect("controller service should start without a device");
        let state = service.state().expect("service state should be available");
        assert!(state.devices.is_empty(), "no USB controller must not be reported as connected");
        assert!(state.input.is_none(), "no controller must not expose input values");
        let snapshot = super::snapshot_from_state(&state);
        assert!(!snapshot.connected);
        assert_eq!(snapshot.name, None);
        assert_eq!(snapshot.battery_percent, None);
    }

    #[test]
    fn controller_service_can_be_started_and_stopped_repeatedly() {
        // Exercise the real worker ownership and Drop/join path repeatedly.
        // Hardware discovery is intentionally not mocked: this validates
        // service lifecycle and shutdown without requiring a physical controller.
        for _ in 0..5 {
            let service = ControllerService::new().expect("controller service should start");
            let clone = service.clone();
            assert!(service.state().is_ok());
            assert!(clone.state().is_ok());
            drop(clone);
            drop(service);
        }
    }

    #[test]
    fn disconnect_snapshot_does_not_retain_input_or_battery_state() {
        let connected = super::ControllerState {
            devices: vec![super::DetectedController {
                name: "DualSense".into(),
                model: "DualSense".into(),
                connection: super::ConnectionType::Usb,
                transport: "USB".into(),
                vendor_id: 0x054c,
                product_id: 0x0ce6,
                interface_number: 0,
            }],
            input: Some(super::ControllerInput {
                battery_percent: Some(80),
                charging: Some(true),
                ..super::ControllerInput::neutral()
            }),
            last_error: None,
        };
        let connected_snapshot = super::snapshot_from_state(&connected);
        assert!(connected_snapshot.connected);
        assert_eq!(connected_snapshot.battery_percent, Some(80));

        let disconnected = super::ControllerState {
            devices: Vec::new(),
            input: None,
            last_error: None,
        };
        let disconnected_snapshot = super::snapshot_from_state(&disconnected);
        assert!(!disconnected_snapshot.connected);
        assert_eq!(disconnected_snapshot.name, None);
        assert_eq!(disconnected_snapshot.battery_percent, None);
        assert_eq!(disconnected_snapshot.charging, None);
        assert!(!disconnected_snapshot.capabilities.buttons);
        assert!(!disconnected_snapshot.capabilities.sticks);
        assert!(!disconnected_snapshot.capabilities.triggers);
    }

}

#[cfg(all(test, target_os = "windows"))]
mod input_report_tests {
    use super::parse_usb_input_report;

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

        let parsed = parse_usb_input_report(&report)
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
        assert!(parse_usb_input_report(&report).is_none());

        report[0] = 0x01;
        assert!(parse_usb_input_report(&report[..20]).is_none());
    }
}
