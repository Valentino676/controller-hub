//! Universal, opt-in learning core for accepted game events and haptic outcomes.
//!
//! This module is deliberately separate from Haptic Intelligence and controller I/O.
//! Producers submit compact observations through a bounded, non-blocking queue.
//! Processing is caller-driven and must run on a low-priority worker, never on the
//! controller input or HID path. No thread, timer, filesystem or network task is
//! created here.
use serde::{Deserialize, Serialize};
use std::mem::size_of;
use std::sync::atomic::{AtomicU8, Ordering};
use std::collections::{HashMap, VecDeque};
use std::sync::{mpsc::{sync_channel, Receiver, SyncSender}, Arc, Mutex, TryLockError};
use std::time::Instant;
use crate::learning_types::{CombatActionKind, GameContextKind, InputControl, LearningModelKey, LearningModuleId, LearningObservation, ObservationData};
use crate::learning_modules::LearningModuleManager;
use crate::learning_vehicle::{VehicleProfileScope, VehicleProfileStore};

pub const MAX_PENDING_OBSERVATIONS: usize = 64;
const MAX_EVENT_TYPE_BYTES: usize = 96;
pub const MAX_MODEL_ENTRIES: usize = 64;
pub const MAX_BATCH_SIZE: usize = 8;
pub const MAX_ENGINE_RAM_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_STORE_BYTES: usize = 64 * 1024;
pub const CPU_AVERAGE_LIMIT_PERCENT: f32 = 1.0;
pub const CPU_PEAK_LIMIT_PERCENT: f32 = 5.0;
pub const CPU_AVERAGE_WINDOW_MS: u32 = 60_000;
pub const CPU_PEAK_WINDOW_MS: u32 = 2_000;
const CPU_AVERAGE_WINDOW_TICKS: u64 = 600_000_000;
const CPU_PEAK_WINDOW_TICKS: u64 = 20_000_000;
// 100 ms buckets preserve the 2 s peak window without the up-to-1 s blind spot
// caused by summing only two coarse 1 s buckets. One extra bucket covers the
// partially overlapping oldest bucket conservatively at arbitrary sample times.
const CPU_BUCKET_TICKS: u64 = 1_000_000;
const CPU_AVERAGE_BUCKETS: usize = 601;
const CPU_PEAK_BUCKETS: usize = 21;
pub const MIN_SUCCESSFUL_SAMPLES: u32 = 20;
const MIN_EVENT_CONFIDENCE: f32 = 0.65;
const MIN_POSITIVE_FEEDBACK: f32 = 0.65;
const STATE_DISABLED: u8 = 0;
const STATE_ENABLED: u8 = 1;
const STATE_PAUSED_BY_BUDGET: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearningState {
    Disabled,
    Enabled,
    PausedByBudget,
}

impl LearningState {
    fn from_raw(value: u8) -> Self {
        match value {
            STATE_ENABLED => Self::Enabled,
            STATE_PAUSED_BY_BUDGET => Self::PausedByBudget,
            _ => Self::Disabled,
        }
    }
}

/// Optional explicit user rating for a recently delivered haptic effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserFeedback {
    Positive,
    Neutral,
    Negative,
}

/// Technical delivery facts reported by the haptics output worker.
/// A command being generated is not the same as the output being delivered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HapticTechnicalMetrics {
    pub delivered: bool,
    pub deadline_missed: bool,
    pub dispatch_latency_ms: f32,
}

/// Compact evaluation of one effect. User feedback is optional; missing feedback
/// is never interpreted as negative. Technical and user signals remain distinct.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HapticOutcome {
    pub applied_intensity: f32,
    pub technical: HapticTechnicalMetrics,
    pub user_feedback: Option<UserFeedback>,
}

impl HapticOutcome {
    fn quality_score(self) -> f32 {
        let technical_score = if self.technical.delivered && !self.technical.deadline_missed {
            1.0
        } else if self.technical.delivered {
            0.25
        } else {
            0.0
        };
        match self.user_feedback {
            Some(UserFeedback::Positive) => technical_score * 0.6 + 0.4,
            Some(UserFeedback::Neutral) => technical_score * 0.6 + 0.2,
            Some(UserFeedback::Negative) => technical_score * 0.6,
            None => technical_score,
        }
    }

    fn has_positive_confirmation(self) -> bool {
        self.technical.delivered
            && !self.technical.deadline_missed
            && self.user_feedback == Some(UserFeedback::Positive)
    }
}

/// A fresh resource sample measured for the dedicated learning worker.
/// CPU percentages are relative to one logical CPU core. The provider must calculate
/// the stated rolling windows from worker CPU time, not total machine CPU load.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResourceSnapshot {
    pub sample_age_ms: u32,
    pub average_window_ms: u32,
    pub peak_window_ms: u32,
    pub cpu_average_percent: f32,
    pub cpu_peak_percent: f32,
    /// Bytes attributable to the Learning Engine, not the whole Controller Hub process.
    pub engine_memory_bytes: usize,
}

impl ResourceSnapshot {
    pub fn is_valid(self) -> bool {
        self.sample_age_ms <= 1_000
            && self.average_window_ms == CPU_AVERAGE_WINDOW_MS
            && self.peak_window_ms == CPU_PEAK_WINDOW_MS
            && self.cpu_average_percent.is_finite()
            && self.cpu_peak_percent.is_finite()
            && self.cpu_average_percent >= 0.0
            && self.cpu_peak_percent >= 0.0
    }

    pub fn within_limits(self) -> bool {
        self.is_valid()
            && self.cpu_average_percent <= CPU_AVERAGE_LIMIT_PERCENT
            && self.cpu_peak_percent <= CPU_PEAK_LIMIT_PERCENT
            && self.engine_memory_bytes <= MAX_ENGINE_RAM_BYTES
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitResult {
    Queued,
    Disabled,
    Paused,
    LowConfidence,
    InvalidOutcome,
    InvalidEvent,
    QueueFull,
    QueueBusy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessResult {
    Processed(usize),
    Disabled,
    Paused,
    ResourceLimitReached,
    InvalidResourceSample,
    QueueBusy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LearningProposal {
    pub model_key: LearningModelKey,
    pub event_key: u64,
    pub successful_samples: u32,
    pub confidence: f32,
    pub quality_score: f32,
    pub average_dispatch_latency_ms: f32,
    pub suggested_intensity: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ModelEntry {
    #[serde(default = "legacy_haptic_model_key")]
    model_key: LearningModelKey,
    event_key: u64,
    total_samples: u32,
    successful_samples: u32,
    quality_ema: f32,
    latency_ema_ms: f32,
    successful_intensity_ema: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LearningStore {
    schema_version: u32,
    entries: Vec<ModelEntry>,
    #[serde(default)]
    typed_entries: Vec<TypedModelEntry>,
    #[serde(default)]
    vehicle_profiles: Option<VehicleProfileStore>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TypedModelEntry {
    model_key: LearningModelKey,
    event_key: u64,
    total_samples: u32,
    confidence_ema: f32,
    quality_ema: f32,
    #[serde(default)]
    value_ema: Option<f32>,
    #[serde(default)]
    deadzone_ema: Option<f32>,
    #[serde(default)]
    latency_ema_ms: Option<f32>,
    #[serde(default)]
    magnitude_ema: Option<f32>,
    #[serde(default)]
    active_samples: u32,
    #[serde(default)]
    inactive_samples: u32,
}

impl Default for LearningStore {
    fn default() -> Self {
        Self {
            schema_version: 2,
            entries: Vec::with_capacity(MAX_MODEL_ENTRIES),
            typed_entries: Vec::with_capacity(MAX_MODEL_ENTRIES),
            vehicle_profiles: None,
        }
    }
}

#[derive(Debug, Clone)]
struct Observation {
    model_key: LearningModelKey,
    event_key: u64,
    confidence: f32,
    applied_intensity: f32,
    quality_score: f32,
    dispatch_latency_ms: f32,
    positive_confirmation: bool,
}

enum QueuedObservation {
    Haptic(Observation),
    Typed(LearningObservation),
    VehicleLabel { scope: VehicleProfileScope, label: String, features: [f32; 7], confidence: f32 },
}

/// Fixed-size CPU accounting for the dedicated learning worker. Windows thread
/// CPU time is used instead of total machine load; no polling thread is created.
struct WorkerCpuMonitor {
    origin: Option<Instant>,
    current_bucket: u64,
    last_cpu_ticks: Option<u64>,
    thread_id: Option<u32>,
    buckets: [u64; CPU_AVERAGE_BUCKETS],
}

impl Default for WorkerCpuMonitor {
    fn default() -> Self {
        Self {
            origin: None,
            current_bucket: 0,
            last_cpu_ticks: None,
            thread_id: None,
            buckets: [0; CPU_AVERAGE_BUCKETS],
        }
    }
}

impl WorkerCpuMonitor {
    fn peak_window_ticks(&self, bucket: u64) -> u64 {
        // Before the ring has accumulated 2.1 s, include only buckets that
        // actually exist. Saturating subtraction here would count bucket zero
        // repeatedly and falsely inflate startup CPU usage.
        let available = bucket.saturating_add(1).min(CPU_PEAK_BUCKETS as u64) as usize;
        (0..available).fold(0u64, |sum, offset| {
            let index = (bucket - offset as u64) as usize % CPU_AVERAGE_BUCKETS;
            sum.saturating_add(self.buckets[index])
        })
    }

    fn record_cpu_delta(&mut self, bucket: u64, cpu_delta_ticks: u64) {
        let elapsed_buckets = bucket.saturating_sub(self.current_bucket);
        if elapsed_buckets >= CPU_AVERAGE_BUCKETS as u64 {
            self.buckets.fill(0);
        } else {
            for step in 1..=elapsed_buckets {
                let expired = ((self.current_bucket + step) % CPU_AVERAGE_BUCKETS as u64) as usize;
                self.buckets[expired] = 0;
            }
        }
        self.current_bucket = bucket;
        let current_index = (bucket % CPU_AVERAGE_BUCKETS as u64) as usize;
        self.buckets[current_index] =
            self.buckets[current_index].saturating_add(cpu_delta_ticks);
    }

    fn snapshot(&mut self, engine_memory_bytes: usize) -> Option<ResourceSnapshot> {
        if self.thread_id.is_none() && !set_current_thread_low_priority() {
            return None;
        }
        let (thread_id, cpu_ticks) = current_thread_cpu_usage()?;
        if self.thread_id.is_some_and(|known| known != thread_id) {
            return None;
        }
        self.thread_id = Some(thread_id);
        let now = Instant::now();
        let origin = *self.origin.get_or_insert(now);
        let elapsed_ticks = (now.duration_since(origin).as_nanos() / 100)
            .min(u64::MAX as u128) as u64;
        let bucket = elapsed_ticks / CPU_BUCKET_TICKS;

        let Some(previous_ticks) = self.last_cpu_ticks.replace(cpu_ticks) else {
            self.current_bucket = bucket;
            return Some(ResourceSnapshot {
                sample_age_ms: 0,
                average_window_ms: CPU_AVERAGE_WINDOW_MS,
                peak_window_ms: CPU_PEAK_WINDOW_MS,
                cpu_average_percent: 0.0,
                cpu_peak_percent: 0.0,
                engine_memory_bytes,
            });
        };

        self.record_cpu_delta(bucket, cpu_ticks.saturating_sub(previous_ticks));

        let total_ticks = self.buckets.iter().copied().fold(0u64, u64::saturating_add);
        // Sum the current 100 ms bucket plus the 20 preceding buckets. This
        // includes every part of the trailing 2 s interval; the oldest bucket
        // may include up to 100 ms outside it, which is intentionally conservative.
        let peak_ticks = self.peak_window_ticks(bucket);

        // During startup, divide by the time actually observed instead of
        // pretending that the not-yet-collected part of either window was idle.
        // Once a full window has elapsed, the denominator naturally caps at
        // the configured 60s / 2s window lengths.
        let average_denominator = elapsed_ticks.min(CPU_AVERAGE_WINDOW_TICKS).max(1);
        let peak_denominator = elapsed_ticks.min(CPU_PEAK_WINDOW_TICKS).max(1);
        Some(ResourceSnapshot {
            sample_age_ms: 0,
            average_window_ms: CPU_AVERAGE_WINDOW_MS,
            peak_window_ms: CPU_PEAK_WINDOW_MS,
            cpu_average_percent: (total_ticks as f64 / average_denominator as f64 * 100.0) as f32,
            cpu_peak_percent: (peak_ticks as f64 / peak_denominator as f64 * 100.0) as f32,
            engine_memory_bytes,
        })
    }
}

#[cfg(windows)]
fn set_current_thread_low_priority() -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }
    unsafe { SetThreadPriority(GetCurrentThread(), -2) != 0 }
}

#[cfg(not(windows))]
fn set_current_thread_low_priority() -> bool {
    false
}

#[cfg(windows)]
fn current_thread_cpu_usage() -> Option<(u32, u64)> {
    use std::ffi::c_void;
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn GetCurrentThreadId() -> u32;
        fn GetThreadTimes(
            thread: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }

    let mut creation = FileTime { low: 0, high: 0 };
    let mut exit = FileTime { low: 0, high: 0 };
    let mut kernel = FileTime { low: 0, high: 0 };
    let mut user = FileTime { low: 0, high: 0 };
    let success = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if success == 0 {
        return None;
    }
    let kernel_ticks = ((kernel.high as u64) << 32) | kernel.low as u64;
    let user_ticks = ((user.high as u64) << 32) | user.low as u64;
    Some((unsafe { GetCurrentThreadId() }, kernel_ticks.saturating_add(user_ticks)))
}

#[cfg(not(windows))]
fn current_thread_cpu_usage() -> Option<(u32, u64)> {
    None
}

#[derive(Clone)]
pub struct LearningIngress {
    queue: Arc<Mutex<VecDeque<QueuedObservation>>>,
    state: Arc<AtomicU8>,
    wake: SyncSender<()>,
    proposals: Arc<Mutex<HashMap<u64, LearningProposal>>>,
    modules: Option<Arc<LearningModuleManager>>,
}

impl LearningIngress {
    #[cfg(test)]
    pub(crate) fn pending_observation_count(&self) -> usize {
        self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).len()
    }

    pub fn module_enabled(&self, module: LearningModuleId) -> bool {
        self.modules.as_ref().map_or(true, |modules| modules.is_enabled(module))
    }

    /// Return a learned intensity cap only after the engine has collected the
    /// required number of successful, explicitly positive user ratings.
    pub fn confirmed_intensity_cap(&self, game_id: &str, adapter_id: &str, event_type: &str) -> Option<f32> {
        if self.modules.as_ref().is_some_and(|modules| !modules.is_enabled(LearningModuleId::Haptic)) {
            return None;
        }
        let event_key = stable_event_key(event_type);
        let key = stable_scoped_event_key(game_id, adapter_id, event_key);
        let proposals = self.proposals.try_lock().ok()?;
        let proposal = proposals.get(&key)?;
        (proposal.model_key.game_id == game_id
            && proposal.model_key.adapter_id == adapter_id
            && proposal.event_key == event_key)
            .then_some(proposal.suggested_intensity)
    }

    /// Drop queued observations for a module immediately after the user disables it.
    pub fn discard_module(&self, module: LearningModuleId) -> usize {
        let mut queue = match self.queue.lock() {
            Ok(queue) => queue,
            Err(poisoned) => poisoned.into_inner(),
        };
        let before = queue.len();
        queue.retain(|queued| match queued {
            QueuedObservation::Haptic(observation) => observation.model_key.module_id != module,
            QueuedObservation::Typed(observation) => observation.module_id != module,
            QueuedObservation::VehicleLabel { .. } => module != LearningModuleId::Vehicle,
        });
        before - queue.len()
    }

    /// Wake the dedicated host worker after an explicit stop request.
    /// This is non-blocking and does not enqueue a learning observation.
    pub fn wake_worker(&self) {
        let _ = self.wake.try_send(());
    }

    /// Fail closed if the dedicated worker terminates unexpectedly.
    /// This is host-side cleanup, never part of the controller hot path.
    pub fn disable_after_worker_failure(&self) {
        self.state.store(STATE_DISABLED, Ordering::Release);
        match self.queue.lock() {
            Ok(mut queue) => queue.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
    }

    /// Submit a validated, game-scoped observation from an enabled learning module.
    /// The full payload is bounded by the shared queue and processed only on the
    /// existing low-priority worker.
    pub fn submit_typed(&self, observation: LearningObservation, model_key: &LearningModelKey) -> SubmitResult {
        if self.modules.as_ref().is_some_and(|modules| !modules.is_enabled(observation.module_id)) {
            return SubmitResult::Disabled;
        }
        match self.state.load(Ordering::Acquire) {
            STATE_DISABLED => return SubmitResult::Disabled,
            STATE_PAUSED_BY_BUDGET => return SubmitResult::Paused,
            _ => {}
        }
        if observation.validate().is_err()
            || LearningModelKey::from_game(&observation.game, observation.module_id) != *model_key
        {
            return SubmitResult::InvalidEvent;
        }
        if observation.confidence < 0.20 || observation.quality < MIN_EVENT_CONFIDENCE {
            return SubmitResult::LowConfidence;
        }
        let mut queue = match self.queue.try_lock() {
            Ok(queue) => queue,
            Err(TryLockError::WouldBlock) => return SubmitResult::QueueBusy,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        };
        match self.state.load(Ordering::Acquire) {
            STATE_DISABLED => return SubmitResult::Disabled,
            STATE_PAUSED_BY_BUDGET => return SubmitResult::Paused,
            _ => {}
        }
        if queue.len() >= MAX_PENDING_OBSERVATIONS {
            return SubmitResult::QueueFull;
        }
        queue.push_back(QueuedObservation::Typed(observation));
        drop(queue);
        let _ = self.wake.try_send(());
        SubmitResult::Queued
    }

    /// Queue a user-confirmed vehicle label for mutation by the central worker.
    /// No profile centroid or sample count is changed on the producer thread.
    pub fn submit_vehicle_label(
        &self,
        scope: VehicleProfileScope,
        label: String,
        features: [f32; 7],
        confidence: f32,
    ) -> SubmitResult {
        if self.modules.as_ref().is_some_and(|modules| !modules.is_enabled(LearningModuleId::Vehicle)) {
            return SubmitResult::Disabled;
        }
        match self.state.load(Ordering::Acquire) {
            STATE_DISABLED => return SubmitResult::Disabled,
            STATE_PAUSED_BY_BUDGET => return SubmitResult::Paused,
            _ => {}
        }
        if scope.validate().is_err() || label.trim().is_empty() || label.trim().len() > 64
            || !confidence.is_finite() || !(0.25..=1.0).contains(&confidence)
            || features.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return SubmitResult::InvalidEvent;
        }
        let mut queue = match self.queue.try_lock() {
            Ok(queue) => queue,
            Err(TryLockError::WouldBlock) => return SubmitResult::QueueBusy,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        };
        match self.state.load(Ordering::Acquire) {
            STATE_DISABLED => return SubmitResult::Disabled,
            STATE_PAUSED_BY_BUDGET => return SubmitResult::Paused,
            _ => {}
        }
        if queue.len() >= MAX_PENDING_OBSERVATIONS { return SubmitResult::QueueFull; }
        queue.push_back(QueuedObservation::VehicleLabel {
            scope, label: label.trim().to_owned(), features, confidence,
        });
        drop(queue);
        let _ = self.wake.try_send(());
        SubmitResult::Queued
    }

    /// Submit a haptic outcome with game/adapter provenance. Models are isolated
    /// by game and adapter so one game's learned intensity never tunes another.
    pub fn submit_scoped(
        &self,
        game_id: &str,
        adapter_id: &str,
        event_type: &str,
        effective_confidence: f32,
        outcome: HapticOutcome,
    ) -> SubmitResult {
        if self.modules.as_ref().is_some_and(|modules| !modules.is_enabled(LearningModuleId::Haptic)) {
            return SubmitResult::Disabled;
        }
        match self.state.load(Ordering::Acquire) {
            STATE_DISABLED => return SubmitResult::Disabled,
            STATE_PAUSED_BY_BUDGET => return SubmitResult::Paused,
            _ => {}
        }
        let model_key = LearningModelKey {
            game_id: game_id.to_owned(),
            adapter_id: adapter_id.to_owned(),
            module_id: LearningModuleId::Haptic,
        };
        if model_key.validate().is_err()
            || event_type.is_empty()
            || event_type.len() > MAX_EVENT_TYPE_BYTES
            || !event_type.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
            || !effective_confidence.is_finite()
            || !(0.0..=1.0).contains(&effective_confidence)
        {
            return SubmitResult::InvalidEvent;
        }
        if effective_confidence < MIN_EVENT_CONFIDENCE { return SubmitResult::LowConfidence; }
        if !outcome.applied_intensity.is_finite()
            || !(0.0..=1.0).contains(&outcome.applied_intensity)
            || !outcome.technical.dispatch_latency_ms.is_finite()
            || !(0.0..=10_000.0).contains(&outcome.technical.dispatch_latency_ms)
        { return SubmitResult::InvalidOutcome; }

        let observation = QueuedObservation::Haptic(Observation {
            model_key,
            event_key: stable_event_key(event_type),
            confidence: effective_confidence,
            applied_intensity: outcome.applied_intensity,
            quality_score: outcome.quality_score(),
            dispatch_latency_ms: outcome.technical.dispatch_latency_ms,
            positive_confirmation: outcome.has_positive_confirmation(),
        });
        let mut queue = match self.queue.try_lock() {
            Ok(queue) => queue,
            Err(TryLockError::WouldBlock) => return SubmitResult::QueueBusy,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        };
        match self.state.load(Ordering::Acquire) {
            STATE_DISABLED => return SubmitResult::Disabled,
            STATE_PAUSED_BY_BUDGET => return SubmitResult::Paused,
            _ => {}
        }
        if queue.len() >= MAX_PENDING_OBSERVATIONS { return SubmitResult::QueueFull; }
        queue.push_back(observation);
        drop(queue);
        let _ = self.wake.try_send(());
        SubmitResult::Queued
    }

    /// Compatibility path for legacy callers. These observations stay in a
    /// dedicated legacy model and are never applied to a game-scoped adapter.
    pub fn submit(&self, event_type: &str, effective_confidence: f32, outcome: HapticOutcome) -> SubmitResult {
        self.submit_scoped("legacy", "legacy", event_type, effective_confidence, outcome)
    }
}

/// Caller-driven learning engine. It starts disabled and creates no worker thread.
/// The host must invoke process_pending_measured from one dedicated low-priority
/// worker thread before any model update is allowed.
pub struct LearningEngine {
    queue: Arc<Mutex<VecDeque<QueuedObservation>>>,
    ingress: LearningIngress,
    state: Arc<AtomicU8>,
    store: LearningStore,
    resource_monitor: WorkerCpuMonitor,
    vehicle_profiles: Arc<Mutex<VehicleProfileStore>>,
    proposals: Arc<Mutex<HashMap<u64, LearningProposal>>>,
}

impl Default for LearningEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LearningEngine {
    pub fn new() -> Self {
        let (engine, _ingress, receiver) = Self::new_with_worker_wake();
        drop(receiver);
        engine
    }

    /// Create an engine and a coalescing wake receiver for an explicitly started
    /// host worker. The receiver blocks without polling while no events arrive.
    pub fn new_with_worker_wake() -> (Self, LearningIngress, Receiver<()>) {
        Self::new_with_vehicle_profiles(Arc::new(Mutex::new(VehicleProfileStore::default())))
    }

    pub fn new_with_vehicle_profiles(
        vehicle_profiles: Arc<Mutex<VehicleProfileStore>>,
    ) -> (Self, LearningIngress, Receiver<()>) {
        Self::new_with_shared_modules(vehicle_profiles, None)
    }

    pub fn new_with_shared_modules(
        vehicle_profiles: Arc<Mutex<VehicleProfileStore>>,
        modules: Option<Arc<LearningModuleManager>>,
    ) -> (Self, LearningIngress, Receiver<()>) {
        let queue = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_PENDING_OBSERVATIONS)));
        let state = Arc::new(AtomicU8::new(STATE_DISABLED));
        let (wake, receiver) = sync_channel(1);
        let proposals = Arc::new(Mutex::new(HashMap::with_capacity(MAX_MODEL_ENTRIES)));
        let ingress = LearningIngress {
            queue: Arc::clone(&queue),
            state: Arc::clone(&state),
            wake,
            proposals: Arc::clone(&proposals),
            modules,
        };
        let engine = Self {
            queue,
            ingress: ingress.clone(),
            state,
            store: LearningStore::default(),
            resource_monitor: WorkerCpuMonitor::default(),
            vehicle_profiles,
            proposals,
        };
        (engine, ingress, receiver)
    }

    /// Returns a cloneable ingress handle for accepted-event consumers.
    pub fn ingress(&self) -> LearningIngress {
        self.ingress.clone()
    }

    pub fn new_with_ingress() -> (Self, LearningIngress) {
        let engine = Self::new();
        let ingress = engine.ingress();
        (engine, ingress)
    }

    pub fn state(&self) -> LearningState {
        LearningState::from_raw(self.state.load(Ordering::Acquire))
    }

    /// Explicit user action only. Disabling drops queued observations but preserves
    /// the learned store. Enabling never happens automatically.
    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled {
            if self.state() != LearningState::PausedByBudget {
                self.state.store(STATE_ENABLED, Ordering::Release);
            }
        } else {
            self.state.store(STATE_DISABLED, Ordering::Release);
            self.clear_pending();
        }
    }

    /// Resume after a resource-triggered pause only after a fresh sample is safe.
    /// This is intentionally explicit; the engine never self-reactivates.
    pub fn resume(&mut self) -> Result<(), ProcessResult> {
        if self.state() != LearningState::PausedByBudget {
            return Err(ProcessResult::Disabled);
        }
        let memory_bytes = self.estimated_memory_bytes();
        let snapshot = self.resource_monitor.snapshot(memory_bytes)
            .ok_or(ProcessResult::InvalidResourceSample)?;
        self.resume_with_snapshot(snapshot)
    }

    fn resume_with_snapshot(&mut self, snapshot: ResourceSnapshot) -> Result<(), ProcessResult> {
        if self.state() != LearningState::PausedByBudget {
            return Err(ProcessResult::Disabled);
        }
        if !snapshot.is_valid() {
            return Err(ProcessResult::InvalidResourceSample);
        }
        if !snapshot.within_limits() {
            return Err(ProcessResult::ResourceLimitReached);
        }
        self.state.store(STATE_ENABLED, Ordering::Release);
        Ok(())
    }

    /// Process at most eight compact observations. The caller must schedule this
    /// only when spare resources are available and must measure the worker itself.
    fn process_pending_with_snapshot(
        &mut self,
        snapshot: ResourceSnapshot,
        max_items: usize,
    ) -> ProcessResult {
        match self.state() {
            LearningState::Disabled => return ProcessResult::Disabled,
            LearningState::PausedByBudget => return ProcessResult::Paused,
            LearningState::Enabled => {}
        }
        if !snapshot.is_valid() {
            self.pause_and_clear();
            return ProcessResult::InvalidResourceSample;
        }
        if !snapshot.within_limits() {
            self.pause_and_clear();
            return ProcessResult::ResourceLimitReached;
        }

        let limit = max_items.min(MAX_BATCH_SIZE);
        let mut batch: [Option<QueuedObservation>; MAX_BATCH_SIZE] = std::array::from_fn(|_| None);
        let mut processed = 0;
        // This method runs only on the dedicated low-priority learning worker.
        // Producers use try_lock and therefore never wait on this lock; allowing
        // the worker to wait briefly here avoids abandoning accepted observations
        // during shutdown just because a producer momentarily owns the queue.
        let mut queue = match self.queue.lock() {
            Ok(queue) => queue,
            Err(poisoned) => poisoned.into_inner(),
        };
        while processed < limit {
            let Some(observation) = queue.pop_front() else { break; };
            batch[processed] = Some(observation);
            processed += 1;
        }
        drop(queue);
        for observation in batch[..processed].iter_mut().filter_map(Option::take) {
            match observation {
                QueuedObservation::Haptic(haptic) => self.update_model(haptic),
                QueuedObservation::Typed(typed) => self.update_typed_model(typed),
                QueuedObservation::VehicleLabel { scope, label, features, confidence } => {
                    let mut profiles = match self.vehicle_profiles.lock() {
                        Ok(profiles) => profiles,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    let _ = profiles.label_sample(scope, &label, features, confidence);
                },
            }
        }
        ProcessResult::Processed(processed)
    }

    /// Measure this worker's own CPU time and process a small batch. Must be called
    /// repeatedly from one dedicated low-priority worker thread on Windows.
    /// Thread migration or unavailable measurements fail closed.
    pub fn process_pending_measured(&mut self, max_items: usize) -> ProcessResult {
        if self.state() == LearningState::Disabled {
            return ProcessResult::Disabled;
        }
        if self.state() == LearningState::PausedByBudget {
            return ProcessResult::Paused;
        }
        let limit = max_items.min(MAX_BATCH_SIZE);
        let mut processed = 0;
        while processed < limit {
            let memory_bytes = self.estimated_memory_bytes();
            let had_cpu_baseline = self.resource_monitor.last_cpu_ticks.is_some();
            let Some(snapshot) = self.resource_monitor.snapshot(memory_bytes) else {
                self.pause_and_clear();
                return ProcessResult::InvalidResourceSample;
            };
            if !snapshot.within_limits() {
                self.pause_and_clear();
                return ProcessResult::ResourceLimitReached;
            }
            // The first successful sample only establishes the CPU-time
            // baseline. Never process observations using a zero-length window.
            if !had_cpu_baseline {
                return ProcessResult::Processed(0);
            }
            let result = self.process_pending_with_snapshot(snapshot, 1);
            match result {
                ProcessResult::Processed(0) => break,
                ProcessResult::Processed(count) => processed += count,
                other => return other,
            }
            let memory_bytes = self.estimated_memory_bytes();
            let Some(after_work) = self.resource_monitor.snapshot(memory_bytes) else {
                self.pause_and_clear();
                return ProcessResult::InvalidResourceSample;
            };
            if !after_work.within_limits() {
                self.pause_and_clear();
                return ProcessResult::ResourceLimitReached;
            }
        }
        ProcessResult::Processed(processed)
    }

    pub fn proposal(&self, event_key: u64) -> Option<LearningProposal> {
        self.proposal_for(&legacy_haptic_model_key(), event_key)
    }

    pub fn proposal_for(&self, model_key: &LearningModelKey, event_key: u64) -> Option<LearningProposal> {
        let entry = self.store.entries.iter().find(|entry|
            entry.model_key == *model_key && entry.event_key == event_key
        )?;
        if entry.successful_samples < MIN_SUCCESSFUL_SAMPLES
            || entry.quality_ema < MIN_POSITIVE_FEEDBACK
        {
            return None;
        }
        Some(LearningProposal {
            model_key: model_key.clone(),
            event_key,
            successful_samples: entry.successful_samples,
            confidence: (entry.successful_samples as f32 / MIN_SUCCESSFUL_SAMPLES as f32).min(1.0),
            quality_score: entry.quality_ema,
            average_dispatch_latency_ms: entry.latency_ema_ms,
            suggested_intensity: entry.successful_intensity_ema.clamp(0.0, 1.0),
        })
    }

    pub fn export_store(&self) -> Result<Vec<u8>, &'static str> {
        let mut store = self.store.clone();
        store.vehicle_profiles = Some(self.vehicle_profiles.lock()
            .map_err(|_| "vehicle profile store lock failed")?.clone());
        let bytes = serde_json::to_vec(&store).map_err(|_| "learning store serialization failed")?;
        if bytes.len() > MAX_STORE_BYTES {
            return Err("learning store exceeds the configured storage limit");
        }
        Ok(bytes)
    }

    pub fn import_store(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        if bytes.len() > MAX_STORE_BYTES {
            return Err("learning store exceeds the configured storage limit");
        }
        let parsed: LearningStore =
            serde_json::from_slice(bytes).map_err(|_| "learning store is invalid")?;
        if parsed.schema_version != 2 || parsed.entries.len() > MAX_MODEL_ENTRIES || parsed.typed_entries.len() > MAX_MODEL_ENTRIES {
            return Err("learning store schema or entry count is unsupported");
        }
        for (index, entry) in parsed.entries.iter().enumerate() {
            entry.model_key.validate()?;
            if entry.total_samples == 0
                || entry.successful_samples > entry.total_samples
                || !entry.quality_ema.is_finite()
                || !(0.0..=1.0).contains(&entry.quality_ema)
                || !entry.latency_ema_ms.is_finite()
                || !(0.0..=10_000.0).contains(&entry.latency_ema_ms)
                || !entry.successful_intensity_ema.is_finite()
                || !(0.0..=1.0).contains(&entry.successful_intensity_ema)
                || parsed.entries[..index].iter().any(|other| other.model_key == entry.model_key && other.event_key == entry.event_key)
            {
                return Err("learning store contains invalid model data");
            }
        }
        if let Some(profiles) = parsed.vehicle_profiles.as_ref() {
            profiles.validate()?;
        }
        for (index, entry) in parsed.typed_entries.iter().enumerate() {
            entry.model_key.validate()?;
            if entry.total_samples == 0
                || !entry.confidence_ema.is_finite()
                || !(0.0..=1.0).contains(&entry.confidence_ema)
                || !entry.quality_ema.is_finite()
                || !(0.0..=1.0).contains(&entry.quality_ema)
                || parsed.typed_entries[..index].iter().any(|other|
                    other.model_key == entry.model_key && other.event_key == entry.event_key)
            {
                return Err("learning store contains invalid typed model data");
            }
        }
        if let Some(profiles) = parsed.vehicle_profiles.as_ref() {
            *self.vehicle_profiles.lock().map_err(|_| "vehicle profile store lock failed")? = profiles.clone();
        }
        self.store = parsed;
        match self.proposals.lock() {
            Ok(mut proposals) => proposals.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
        let event_keys: Vec<(LearningModelKey, u64)> = self.store.entries.iter()
            .map(|entry| (entry.model_key.clone(), entry.event_key)).collect();
        for (model_key, event_key) in event_keys {
            self.refresh_proposal(&model_key, event_key);
        }
        Ok(())
    }

    /// Conservative upper-bound estimate for memory owned by the fixed-capacity
    /// queue and model. The host still supplies the measured worker snapshot.
    pub fn estimated_memory_bytes(&self) -> usize {
        let vehicle_profile_bytes = self.vehicle_profiles.lock().map(|store| {
            store.profiles.iter().map(|profile|
                size_of::<crate::learning_vehicle::VehicleProfile>()
                    + profile.label.len() + profile.scope.game_id.len() + profile.scope.adapter_id.len()
            ).sum::<usize>()
        }).unwrap_or(MAX_STORE_BYTES);
        MAX_PENDING_OBSERVATIONS * size_of::<QueuedObservation>()
            + MAX_MODEL_ENTRIES * (size_of::<ModelEntry>() + size_of::<TypedModelEntry>() + size_of::<LearningProposal>())
            + MAX_PENDING_OBSERVATIONS * size_of::<LearningObservation>()
            + size_of::<Mutex<VecDeque<QueuedObservation>>>()
            + size_of::<AtomicU8>()
            + size_of::<WorkerCpuMonitor>()
            + size_of::<Self>()
            + vehicle_profile_bytes
            + 4 * 1024
    }

    fn update_model(&mut self, observation: Observation) {
        let index = match self.store.entries.iter().position(|entry|
            entry.model_key == observation.model_key && entry.event_key == observation.event_key
        ) {
            Some(index) => index,
            None if self.store.entries.len() < MAX_MODEL_ENTRIES => {
                self.store.entries.push(ModelEntry {
                    model_key: observation.model_key.clone(),
                    event_key: observation.event_key,
                    total_samples: 0,
                    successful_samples: 0,
                    quality_ema: 0.0,
                    latency_ema_ms: 0.0,
                    successful_intensity_ema: 0.0,
                });
                self.store.entries.len() - 1
            }
            None => return,
        };
        {
            let entry = &mut self.store.entries[index];
            let weighted_quality = (observation.quality_score * observation.confidence).clamp(0.0, 1.0);
            let alpha = 1.0 / (entry.total_samples.min(31) as f32 + 1.0);
            entry.quality_ema += alpha * (weighted_quality - entry.quality_ema);
            entry.latency_ema_ms += alpha * (observation.dispatch_latency_ms - entry.latency_ema_ms);
            entry.total_samples = entry.total_samples.saturating_add(1);

            // Intensity proposals require both a successful technical delivery and
            // an explicit positive user rating. Missing feedback never counts as success.
            if observation.positive_confirmation && weighted_quality >= MIN_POSITIVE_FEEDBACK {
                let success_alpha = 1.0 / (entry.successful_samples.min(31) as f32 + 1.0);
                entry.successful_intensity_ema +=
                    success_alpha * (observation.applied_intensity - entry.successful_intensity_ema);
                entry.successful_samples = entry.successful_samples.saturating_add(1);
            }
        }
        self.refresh_proposal(&observation.model_key, observation.event_key);
    }

    fn refresh_proposal(&self, model_key: &LearningModelKey, event_key: u64) {
        let cache_key = stable_scoped_event_key(&model_key.game_id, &model_key.adapter_id, event_key);
        let proposal = self.proposal_for(model_key, event_key);
        if let Ok(mut proposals) = self.proposals.lock() {
            if let Some(proposal) = proposal {
                proposals.insert(cache_key, proposal);
            } else {
                proposals.remove(&cache_key);
            }
        }
    }

    fn update_typed_model(&mut self, observation: LearningObservation) {
        let model_key = LearningModelKey::from_game(&observation.game, observation.module_id);
        let event_key = typed_event_key(&observation);
        let index = match self.store.typed_entries.iter().position(|entry|
            entry.model_key == model_key && entry.event_key == event_key
        ) {
            Some(index) => index,
            None if self.store.typed_entries.len() < MAX_MODEL_ENTRIES => {
                self.store.typed_entries.push(TypedModelEntry {
                    model_key,
                    event_key,
                    total_samples: 0,
                    confidence_ema: 0.0,
                    quality_ema: 0.0,
                    value_ema: None,
                    deadzone_ema: None,
                    latency_ema_ms: None,
                    magnitude_ema: None,
                    active_samples: 0,
                    inactive_samples: 0,
                });
                self.store.typed_entries.len() - 1
            }
            None => return,
        };
        let entry = &mut self.store.typed_entries[index];
        let alpha = 1.0 / (entry.total_samples.min(31) as f32 + 1.0);
        entry.confidence_ema += alpha * (observation.confidence - entry.confidence_ema);
        entry.quality_ema += alpha * (observation.quality - entry.quality_ema);
        match observation.data {
            ObservationData::Input { value, deadzone, latency_ms, .. } => {
                update_optional_ema(&mut entry.value_ema, value, alpha);
                if let Some(value) = deadzone { update_optional_ema(&mut entry.deadzone_ema, value, alpha); }
                if let Some(value) = latency_ms { update_optional_ema(&mut entry.latency_ema_ms, value, alpha); }
            }
            ObservationData::CombatAction { magnitude, .. } => {
                if let Some(value) = magnitude { update_optional_ema(&mut entry.magnitude_ema, value, alpha); }
            }
            ObservationData::GameContext { active, .. } => {
                if active { entry.active_samples = entry.active_samples.saturating_add(1); }
                else { entry.inactive_samples = entry.inactive_samples.saturating_add(1); }
            }
            _ => {}
        }
        entry.total_samples = entry.total_samples.saturating_add(1);
    }

    fn pause_and_clear(&mut self) {
        self.state.store(STATE_PAUSED_BY_BUDGET, Ordering::Release);
        self.clear_pending();
    }

    fn clear_pending(&mut self) {
        match self.queue.lock() {
            Ok(mut queue) => queue.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
    }
}

fn update_optional_ema(target: &mut Option<f32>, sample: f32, alpha: f32) {
    *target = Some(target.map_or(sample, |current| current + alpha * (sample - current)));
}

fn typed_event_key(observation: &LearningObservation) -> u64 {
    let suffix = match &observation.data {
        ObservationData::CombatAction { action, .. } => match action {
            CombatActionKind::Shot => "shot",
            CombatActionKind::Hit => "hit",
            CombatActionKind::Reload => "reload",
            CombatActionKind::WeaponChanged => "weapon_changed",
            CombatActionKind::Interaction => "interaction",
            CombatActionKind::Other => "other",
        },
        ObservationData::Input { control, .. } => match control {
            InputControl::LeftStickX => "left_stick_x",
            InputControl::LeftStickY => "left_stick_y",
            InputControl::RightStickX => "right_stick_x",
            InputControl::RightStickY => "right_stick_y",
            InputControl::LeftTrigger => "left_trigger",
            InputControl::RightTrigger => "right_trigger",
            InputControl::Button => "button",
        },
        ObservationData::GameContext { context, .. } => match context {
            GameContextKind::OnFoot => "on_foot",
            GameContextKind::InVehicle => "in_vehicle",
            GameContextKind::Combat => "combat",
            GameContextKind::Menu => "menu",
            GameContextKind::Exploration => "exploration",
            GameContextKind::Unknown => "unknown",
        },
        _ => "general",
    };
    stable_event_key(&format!("{}:{suffix}", observation.context.event_type))
}

fn stable_scoped_event_key(game_id: &str, adapter_id: &str, event_key: u64) -> u64 {
    // Delimit each identifier and append the already-normalized event hash.
    // A cache hit is still checked against the full model key before use.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in game_id.bytes().chain([0xff]).chain(adapter_id.bytes()).chain([0xfe])
        .chain(event_key.to_le_bytes())
    {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn legacy_haptic_model_key() -> LearningModelKey {
    LearningModelKey {
        game_id: "legacy".into(),
        adapter_id: "legacy".into(),
        module_id: LearningModuleId::Haptic,
    }
}

pub fn stable_event_key(event_type: &str) -> u64 {
    // Stable FNV-1a key: no randomized hash seed and no persisted raw event name.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in event_type.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learning_vehicle::VehicleProfileRole;
    fn safe_snapshot() -> ResourceSnapshot {
        ResourceSnapshot {
            sample_age_ms: 0,
            average_window_ms: CPU_AVERAGE_WINDOW_MS,
            peak_window_ms: CPU_PEAK_WINDOW_MS,
            cpu_average_percent: 0.2,
            cpu_peak_percent: 1.0,
            engine_memory_bytes: 1024,
        }
    }

    #[test]
    fn shared_module_manager_gates_haptic_and_vehicle_ingress_independently() {
        let modules = Arc::new(LearningModuleManager::new());
        let profiles = Arc::new(Mutex::new(VehicleProfileStore::default()));
        let (mut engine, ingress, _) =
            LearningEngine::new_with_shared_modules(profiles, Some(Arc::clone(&modules)));
        engine.set_enabled(true);
        let outcome = HapticOutcome {
            applied_intensity: 0.4,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 3.0 },
            user_feedback: Some(UserFeedback::Positive),
        };
        assert_eq!(ingress.submit_scoped("game-a", "adapter-a", "impact", 0.9, outcome), SubmitResult::Disabled);
        modules.set_enabled(LearningModuleId::Haptic, true);
        assert_eq!(ingress.submit_scoped("game-a", "adapter-a", "impact", 0.9, outcome), SubmitResult::Queued);
        let scope = VehicleProfileScope {
            game_id: "game-a".into(), adapter_id: "adapter-a".into(), role: crate::learning_vehicle::VehicleProfileRole::SelfVehicle,
        };
        assert_eq!(ingress.submit_vehicle_label(scope.clone(), "Car".into(), [0.2; 7], 0.9), SubmitResult::Disabled);
        modules.set_enabled(LearningModuleId::Vehicle, true);
        assert_eq!(ingress.submit_vehicle_label(scope, "Car".into(), [0.2; 7], 0.9), SubmitResult::Queued);
        assert_eq!(ingress.discard_module(LearningModuleId::Haptic), 1);
        assert_eq!(ingress.pending_observation_count(), 1);
        assert_eq!(ingress.discard_module(LearningModuleId::Vehicle), 1);
        assert_eq!(ingress.pending_observation_count(), 0);
    }

    #[test]
    fn vehicle_profile_mutation_runs_only_on_the_central_worker_and_persists() {
        let profiles = Arc::new(Mutex::new(VehicleProfileStore::default()));
        let (mut engine, ingress, _receiver) =
            LearningEngine::new_with_vehicle_profiles(Arc::clone(&profiles));
        engine.set_enabled(true);
        let scope = VehicleProfileScope {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            role: VehicleProfileRole::SelfVehicle,
        };
        let features = [0.2, 0.1, 0.3, 0.4, 0.7, 0.2, 0.1];
        assert_eq!(
            ingress.submit_vehicle_label(scope.clone(), "Coupe".into(), features, 0.9),
            SubmitResult::Queued,
        );
        assert!(profiles.lock().unwrap().profiles.is_empty(),
            "producer must not mutate the vehicle model");
        assert_eq!(
            engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE),
            ProcessResult::Processed(1),
        );
        assert_eq!(profiles.lock().unwrap().profiles.len(), 1);
        assert_eq!(profiles.lock().unwrap().classify(&scope, features).label.as_deref(), Some("Coupe"));

        let bytes = engine.export_store().unwrap();
        let restored_profiles = Arc::new(Mutex::new(VehicleProfileStore::default()));
        let (mut restored, _, _) = LearningEngine::new_with_vehicle_profiles(Arc::clone(&restored_profiles));
        restored.import_store(&bytes).unwrap();
        assert_eq!(*restored_profiles.lock().unwrap(), *profiles.lock().unwrap());
    }

    #[test]
    fn vehicle_profile_queue_rejects_invalid_data_and_respects_shared_capacity() {
        let (mut engine, ingress, _receiver) = LearningEngine::new_with_worker_wake();
        engine.set_enabled(true);
        let scope = VehicleProfileScope {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            role: VehicleProfileRole::SelfVehicle,
        };
        assert_eq!(
            ingress.submit_vehicle_label(scope.clone(), " ".into(), [0.2; 7], 0.9),
            SubmitResult::InvalidEvent,
        );
        assert_eq!(
            ingress.submit_vehicle_label(scope.clone(), "Coupe".into(), [f32::NAN; 7], 0.9),
            SubmitResult::InvalidEvent,
        );
        for _ in 0..MAX_PENDING_OBSERVATIONS {
            assert_eq!(ingress.submit_vehicle_label(scope.clone(), "Coupe".into(), [0.2; 7], 0.9), SubmitResult::Queued);
        }
        assert_eq!(ingress.submit_vehicle_label(scope, "Coupe".into(), [0.2; 7], 0.9), SubmitResult::QueueFull);
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(MAX_BATCH_SIZE));
    }

    #[test]
    fn ingress_wakes_worker_without_blocking_or_unbounded_notifications() {
        let (mut engine, ingress, receiver) = LearningEngine::new_with_worker_wake();
        engine.set_enabled(true);
        let outcome = HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        };
        assert_eq!(ingress.submit("impact", 0.9, outcome), SubmitResult::Queued);
        assert!(receiver.try_recv().is_ok());
        // A burst coalesces into one pending wake token instead of growing a second queue.
        assert_eq!(ingress.submit("impact", 0.9, outcome), SubmitResult::Queued);
        assert_eq!(ingress.submit("impact", 0.9, outcome), SubmitResult::Queued);
        assert!(receiver.try_recv().is_ok());
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn worker_failure_disables_ingress_and_clears_pending_observations() {
        let (mut engine, ingress, _receiver) = LearningEngine::new_with_worker_wake();
        engine.set_enabled(true);
        let outcome = HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        };
        assert_eq!(ingress.submit("impact", 0.9, outcome), SubmitResult::Queued);
        ingress.disable_after_worker_failure();
        assert_eq!(engine.state(), LearningState::Disabled);
        assert_eq!(ingress.submit("impact", 0.9, outcome), SubmitResult::Disabled);
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), 8), ProcessResult::Disabled);
    }

    #[test]
    fn starts_disabled_and_does_not_capture_events() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        assert_eq!(engine.state(), LearningState::Disabled);
        assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::Disabled);
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), 8), ProcessResult::Disabled);
    }

    #[test]
    fn explicit_enable_and_disable_preserve_model_but_clear_pending_queue() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::Queued);
        engine.set_enabled(false);
        assert_eq!(engine.state(), LearningState::Disabled);
        engine.set_enabled(true);
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), 8), ProcessResult::Processed(0));
    }

    #[test]
    fn invalid_event_metadata_is_rejected_without_queueing() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        let outcome = HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        };
        assert_eq!(ingress.submit("", 0.9, outcome), SubmitResult::InvalidEvent);
        assert_eq!(ingress.submit("bad event", 0.9, outcome), SubmitResult::InvalidEvent);
        assert_eq!(ingress.submit("impact", f32::NAN, outcome), SubmitResult::InvalidEvent);
        assert_eq!(ingress.submit("impact", 1.1, outcome), SubmitResult::InvalidEvent);
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), 8), ProcessResult::Processed(0));
    }

    #[test]
    fn low_confidence_and_invalid_feedback_are_rejected() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        assert_eq!(ingress.submit("impact", 0.2, HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::LowConfidence);
        assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
            applied_intensity: f32::NAN,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::InvalidOutcome);
    }

    #[test]
    fn only_positive_user_feedback_and_successful_delivery_count_as_learning_success() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);

        for outcome in [
            HapticOutcome {
                applied_intensity: 0.7,
                technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 5.0 },
                user_feedback: None,
            },
            HapticOutcome {
                applied_intensity: 0.7,
                technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 6.0 },
                user_feedback: Some(UserFeedback::Negative),
            },
            HapticOutcome {
                applied_intensity: 0.7,
                technical: HapticTechnicalMetrics { delivered: false, deadline_missed: false, dispatch_latency_ms: 0.0 },
                user_feedback: Some(UserFeedback::Positive),
            },
        ] {
            assert_eq!(ingress.submit("impact", 0.9, outcome), SubmitResult::Queued);
        }

        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(3));
        assert!(engine.proposal(stable_event_key("impact")).is_none());
    }

    #[test]
    fn technical_and_user_feedback_are_combined_and_latency_is_aggregated() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        for _ in 0..MIN_SUCCESSFUL_SAMPLES {
            assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
                applied_intensity: 0.7,
                technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 12.0 },
                user_feedback: Some(UserFeedback::Positive),
            }), SubmitResult::Queued);
        }
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(MAX_BATCH_SIZE));
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(MAX_BATCH_SIZE));
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(4));
        let proposal = engine.proposal(stable_event_key("impact")).unwrap();
        assert_eq!(proposal.successful_samples, MIN_SUCCESSFUL_SAMPLES);
        assert!((proposal.quality_score - 0.9).abs() < 0.001);
        assert!((proposal.average_dispatch_latency_ms - 12.0).abs() < 0.001);
    }

    #[test]
    fn haptic_proposals_are_isolated_by_game_and_adapter() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        for _ in 0..MIN_SUCCESSFUL_SAMPLES {
            assert_eq!(ingress.submit_scoped("game-a", "adapter-a", "player.damage", 0.95, HapticOutcome {
                applied_intensity: 0.35,
                technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
                user_feedback: Some(UserFeedback::Positive),
            }), SubmitResult::Queued);
            assert_eq!(ingress.submit_scoped("game-b", "adapter-b", "player.damage", 0.95, HapticOutcome {
                applied_intensity: 0.8,
                technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
                user_feedback: Some(UserFeedback::Positive),
            }), SubmitResult::Queued);
        }
        while engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE) == ProcessResult::Processed(MAX_BATCH_SIZE) {}
        let a = ingress.confirmed_intensity_cap("game-a", "adapter-a", "player.damage").unwrap();
        let b = ingress.confirmed_intensity_cap("game-b", "adapter-b", "player.damage").unwrap();
        assert!((a - 0.35).abs() < 0.001);
        assert!((b - 0.8).abs() < 0.001);
        assert!(ingress.confirmed_intensity_cap("game-a", "adapter-b", "player.damage").is_none());
        let bytes = engine.export_store().unwrap();
        let (mut restored, restored_ingress) = LearningEngine::new_with_ingress();
        restored.import_store(&bytes).unwrap();
        assert_eq!(restored_ingress.confirmed_intensity_cap("game-a", "adapter-a", "player.damage"), Some(a));
        assert_eq!(restored_ingress.confirmed_intensity_cap("game-b", "adapter-b", "player.damage"), Some(b));
    }

    #[test]
    fn queue_is_bounded_and_never_blocks_when_full() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        for _ in 0..MAX_PENDING_OBSERVATIONS {
            assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::Queued);
        }
        assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::QueueFull);
    }

    #[test]
    fn resource_limit_pauses_learning_until_explicit_resume() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        let mut overloaded = safe_snapshot();
        overloaded.cpu_average_percent = CPU_AVERAGE_LIMIT_PERCENT + 0.1;
        assert_eq!(engine.process_pending_with_snapshot(overloaded, 8), ProcessResult::ResourceLimitReached);
        assert_eq!(engine.state(), LearningState::PausedByBudget);
        engine.set_enabled(true);
        assert_eq!(engine.state(), LearningState::PausedByBudget);
        assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
            applied_intensity: 0.5,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::Paused);
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), 8), ProcessResult::Paused);
        engine.resume_with_snapshot(safe_snapshot()).unwrap();
        assert_eq!(engine.state(), LearningState::Enabled);
    }

    #[test]
    fn peak_cpu_and_memory_limits_also_pause_learning() {
        for overloaded in [
            ResourceSnapshot { cpu_peak_percent: CPU_PEAK_LIMIT_PERCENT + 0.1, ..safe_snapshot() },
            ResourceSnapshot { engine_memory_bytes: MAX_ENGINE_RAM_BYTES + 1, ..safe_snapshot() },
        ] {
            let (mut engine, _) = LearningEngine::new_with_ingress();
            engine.set_enabled(true);
            assert_eq!(engine.process_pending_with_snapshot(overloaded, 8), ProcessResult::ResourceLimitReached);
            assert_eq!(engine.state(), LearningState::PausedByBudget);
        }
    }

    #[test]
    fn explicit_disable_preserves_an_already_learned_model() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        for _ in 0..MIN_SUCCESSFUL_SAMPLES {
            ingress.submit("impact", 0.9, HapticOutcome {
                applied_intensity: 0.7,
                technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
                user_feedback: Some(UserFeedback::Positive),
            });
        }
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(8));
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(8));
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(4));
        let before = engine.proposal(stable_event_key("impact")).unwrap();
        engine.set_enabled(false);
        assert_eq!(engine.state(), LearningState::Disabled);
        assert_eq!(engine.proposal(stable_event_key("impact")), Some(before));
    }

    #[test]
    fn invalid_or_stale_resource_samples_fail_closed() {
        let (mut engine, _) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        let mut stale = safe_snapshot();
        stale.sample_age_ms = 1_001;
        assert_eq!(engine.process_pending_with_snapshot(stale, 8), ProcessResult::InvalidResourceSample);
        assert_eq!(engine.state(), LearningState::PausedByBudget);
    }

    #[test]
    fn model_requires_twenty_positive_outcomes_before_proposing() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        for _ in 0..MIN_SUCCESSFUL_SAMPLES {
            assert_eq!(ingress.submit("impact", 0.9, HapticOutcome {
            applied_intensity: 0.7,
            technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
            user_feedback: Some(UserFeedback::Positive),
        }), SubmitResult::Queued);
        }
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(MAX_BATCH_SIZE));
        assert!(engine.proposal(stable_event_key("impact")).is_none());
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(MAX_BATCH_SIZE));
        assert!(engine.proposal(stable_event_key("impact")).is_none());
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(4));
        let proposal = engine.proposal(stable_event_key("impact")).unwrap();
        assert_eq!(proposal.successful_samples, MIN_SUCCESSFUL_SAMPLES);
        assert!((proposal.suggested_intensity - 0.7).abs() < 0.001);
        assert_eq!(ingress.confirmed_intensity_cap("legacy", "legacy", "impact"), Some(proposal.suggested_intensity));
    }

    #[test]
    fn export_import_is_bounded_and_validated() {
        let (mut engine, ingress) = LearningEngine::new_with_ingress();
        engine.set_enabled(true);
        for _ in 0..MIN_SUCCESSFUL_SAMPLES {
            ingress.submit("impact", 0.9, HapticOutcome {
                applied_intensity: 0.6,
                technical: HapticTechnicalMetrics { delivered: true, deadline_missed: false, dispatch_latency_ms: 4.0 },
                user_feedback: Some(UserFeedback::Positive),
            });
        }
        while engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE) == ProcessResult::Processed(MAX_BATCH_SIZE) {}
        let bytes = engine.export_store().unwrap();
        let (mut restored, restored_ingress) = LearningEngine::new_with_ingress();
        restored.import_store(&bytes).unwrap();
        assert!(restored.proposal(stable_event_key("impact")).is_some());
        assert!((restored_ingress.confirmed_intensity_cap("legacy", "legacy", "impact").unwrap() - 0.6).abs() < 0.001);
        assert!(bytes.len() <= MAX_STORE_BYTES);
        assert!(restored.import_store(br#"{"schemaVersion":1,"entries":[]}"#).is_err());
    }

    #[test]
    fn typed_observations_use_the_central_bounded_worker_and_keep_game_models_separate() {
        use crate::learning_types::{
            DataSource, EventContext, GameIdentity, LearningModuleId, LearningObservation,
            ObservationData, VehicleAttribution, LEARNING_DATA_SCHEMA_VERSION,
        };
        let (mut engine, ingress, _receiver) = LearningEngine::new_with_worker_wake();
        engine.set_enabled(true);
        let make = |game_id: &str| LearningObservation {
            schema_version: LEARNING_DATA_SCHEMA_VERSION,
            game: GameIdentity {
                game_id: game_id.into(),
                adapter_id: "fivem".into(),
                adapter_version: "1.0.0".into(),
            },
            context: EventContext {
                event_type: "vehicle.telemetry".into(),
                session_id: "session-1".into(),
                timestamp_ms: 1_700_000_000_000,
                sequence: 1,
            },
            module_id: LearningModuleId::Vehicle,
            source: DataSource::NativeTelemetry,
            quality: 0.95,
            confidence: 0.9,
            data: ObservationData::Vehicle {
                speed_mps: Some(20.0),
                engine_rpm: Some(3_000.0),
                acceleration_mps2: None,
                lateral_load: None,
                vehicle_class: None,
                attribution: VehicleAttribution::SelfVehicle,
            },
            feedback: None,
        };
        let first = make("gta5");
        let second = make("racing-game");
        let first_key = LearningModelKey::from_game(&first.game, first.module_id);
        let second_key = LearningModelKey::from_game(&second.game, second.module_id);
        assert_eq!(ingress.submit_typed(first, &first_key), SubmitResult::Queued);
        assert_eq!(ingress.submit_typed(second, &second_key), SubmitResult::Queued);
        assert_eq!(engine.process_pending_with_snapshot(safe_snapshot(), MAX_BATCH_SIZE), ProcessResult::Processed(2));
        assert_eq!(engine.store.typed_entries.len(), 2);
        assert_ne!(engine.store.typed_entries[0].model_key, engine.store.typed_entries[1].model_key);
        let bytes = engine.export_store().unwrap();
        let (mut restored, _, _) = LearningEngine::new_with_worker_wake();
        restored.import_store(&bytes).unwrap();
        assert_eq!(restored.store.typed_entries.len(), 2);
    }

    #[test]
    fn typed_models_keep_action_input_and_context_statistics_separate() {
        use crate::learning_types::{
            CombatActionKind, DataSource, EventContext, GameContextKind, GameIdentity,
            InputControl, LearningModuleId, LearningObservation, ObservationData,
            LEARNING_DATA_SCHEMA_VERSION,
        };
        let (mut engine, _) = LearningEngine::new_with_ingress();
        let make = |module_id, event_type: &str, data| LearningObservation {
            schema_version: LEARNING_DATA_SCHEMA_VERSION,
            game: GameIdentity {
                game_id: "gta-v".into(),
                adapter_id: "fivem".into(),
                adapter_version: "1.0.0".into(),
            },
            context: EventContext {
                event_type: event_type.into(),
                session_id: "typed-stats-test".into(),
                timestamp_ms: 1_700_000_000_000,
                sequence: 1,
            },
            module_id,
            source: DataSource::GameAdapter,
            quality: 0.9,
            confidence: 0.2,
            data,
            feedback: None,
        };

        engine.update_typed_model(make(
            LearningModuleId::Input,
            "controller.input",
            ObservationData::Input {
                control: InputControl::LeftStickX,
                value: 0.6,
                deadzone: Some(0.08),
                latency_ms: Some(7.5),
            },
        ));
        engine.update_typed_model(make(
            LearningModuleId::CombatAction,
            "player.damage",
            ObservationData::CombatAction {
                action: CombatActionKind::Hit,
                category: Some("player_damage".into()),
                magnitude: Some(0.4),
            },
        ));
        engine.update_typed_model(make(
            LearningModuleId::GameContext,
            "vehicle.state",
            ObservationData::GameContext { context: GameContextKind::InVehicle, active: true },
        ));
        engine.update_typed_model(make(
            LearningModuleId::GameContext,
            "vehicle.state",
            ObservationData::GameContext { context: GameContextKind::OnFoot, active: true },
        ));

        let input = engine.store.typed_entries.iter()
            .find(|entry| entry.model_key.module_id == LearningModuleId::Input)
            .expect("input model should exist");
        assert_eq!(input.value_ema, Some(0.6));
        assert_eq!(input.deadzone_ema, Some(0.08));
        assert_eq!(input.latency_ema_ms, Some(7.5));

        let combat = engine.store.typed_entries.iter()
            .find(|entry| entry.model_key.module_id == LearningModuleId::CombatAction)
            .expect("combat model should exist");
        assert_eq!(combat.magnitude_ema, Some(0.4));

        let contexts: Vec<_> = engine.store.typed_entries.iter()
            .filter(|entry| entry.model_key.module_id == LearningModuleId::GameContext)
            .collect();
        assert_eq!(contexts.len(), 2, "on-foot and in-vehicle contexts must not collapse into one model");
        assert!(contexts.iter().all(|entry| entry.active_samples == 1));
    }

    #[test]
    fn legacy_schema_two_store_without_typed_entries_still_imports() {
        let (mut engine, _) = LearningEngine::new_with_ingress();
        engine.import_store(br#"{"schemaVersion":2,"entries":[]}"#).unwrap();
        assert!(engine.store.entries.is_empty());
        assert!(engine.store.typed_entries.is_empty());
    }

    #[test]
    fn cpu_peak_window_includes_all_twenty_one_100ms_buckets() {
        let mut monitor = WorkerCpuMonitor::default();
        // At 2.05 s the trailing 2 s overlaps bucket 0 through bucket 20.
        // The oldest bucket must not disappear as it did with two 1 s buckets.
        monitor.buckets[0] = 11;
        monitor.buckets[20] = 13;
        monitor.buckets[1] = 17;
        let bucket = 20u64;
        assert_eq!(monitor.peak_window_ticks(bucket), 41);

        // Startup must not count bucket zero repeatedly before the window fills.
        monitor.buckets.fill(0);
        monitor.buckets[0] = 7;
        monitor.buckets[5] = 3;
        assert_eq!(monitor.peak_window_ticks(5), 10);
    }

    #[test]
    fn cpu_bucket_ring_expires_old_values_on_wrap_and_long_gaps() {
        let mut monitor = WorkerCpuMonitor::default();
        monitor.buckets[0] = 5;

        // At exactly 60 s the oldest partially overlapping bucket is retained.
        monitor.record_cpu_delta(600, 7);
        assert_eq!(monitor.buckets[0], 5);
        assert_eq!(monitor.buckets[600], 7);

        // At 60.1 s that bucket has expired and its ring slot is reused.
        monitor.record_cpu_delta(601, 11);
        assert_eq!(monitor.buckets[0], 11);
        assert_eq!(monitor.buckets[600], 7);

        // A gap longer than the entire ring must discard every stale bucket.
        monitor.record_cpu_delta(1_203, 13);
        assert_eq!(monitor.buckets.iter().filter(|value| **value != 0).count(), 1);
        assert_eq!(monitor.buckets[1_203 % CPU_AVERAGE_BUCKETS as u64 as usize], 13);
    }

    #[cfg(windows)]
    #[test]
    fn windows_cpu_sampler_reports_the_required_rolling_windows() {
        let mut monitor = WorkerCpuMonitor::default();
        let snapshot = monitor.snapshot(1024).unwrap();
        assert_eq!(snapshot.average_window_ms, CPU_AVERAGE_WINDOW_MS);
        assert_eq!(snapshot.peak_window_ms, CPU_PEAK_WINDOW_MS);
        assert!(snapshot.within_limits());
    }

    #[test]
    fn engine_owned_memory_stays_well_below_the_limit() {
        let (engine, _) = LearningEngine::new_with_ingress();
        assert!(engine.estimated_memory_bytes() < MAX_ENGINE_RAM_BYTES);
    }
}
