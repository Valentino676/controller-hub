use std::sync::{atomic::{AtomicU64, Ordering}, mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use super::service::{HapticOutputCompletion, HapticWorkerCommand};
use crate::haptics::HapticLearningContext;

// Count dropped learning acknowledgements without doing file I/O on the HID worker.
static DROPPED_HAPTIC_COMPLETIONS: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "windows")]
use std::ffi::CString;

fn make_haptic_completion(
    request_id: u64,
    queued_at: Instant,
    deadline: Instant,
    completed_at: Instant,
    result: Result<(), String>,
    learning_context: Option<HapticLearningContext>,
    applied_intensity: f32,
) -> HapticOutputCompletion {
    HapticOutputCompletion {
        request_id,
        delivered: result.is_ok(),
        deadline_missed: completed_at > deadline,
        dispatch_latency_ms: completed_at.duration_since(queued_at).as_secs_f32() * 1_000.0,
        error: result.err(),
        learning_context,
        applied_intensity,
    }
}

fn send_haptic_completion(
    sender: &mpsc::SyncSender<HapticWorkerCommand>,
    completion: HapticOutputCompletion,
) -> bool {
    sender.try_send(HapticWorkerCommand::OutputCompleted(completion)).is_ok()
}

pub(super) enum OutputCommand {
    #[cfg(target_os = "windows")]
    Connect { path: CString, product_id: u16 },
    Disconnect,
    ApplyTriggerPreset {
        name: String,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
    TestRumble(mpsc::SyncSender<Result<(), String>>),
    HapticRumble {
        left: u8,
        right: u8,
        duration_ms: u16,
        request_id: u64,
        queued_at: Instant,
        deadline: Instant,
        completion_sender: mpsc::SyncSender<HapticWorkerCommand>,
        learning_context: Option<HapticLearningContext>,
        applied_intensity: f32,
    },
    Wake, 
    Shutdown,
}

const OUTPUT_COMMAND_QUEUE_CAPACITY: usize = 64;

fn mix_rumble(game: (u8, u8), haptic: (u8, u8)) -> (u8, u8) {
    (game.0.max(haptic.0), game.1.max(haptic.1))
}

fn output_command_channel() -> (mpsc::SyncSender<OutputCommand>, mpsc::Receiver<OutputCommand>) {
    mpsc::sync_channel(OUTPUT_COMMAND_QUEUE_CAPACITY)
}

pub(super) fn dropped_haptic_completions() -> u64 {
    DROPPED_HAPTIC_COMPLETIONS.load(Ordering::Relaxed)
}

pub(super) struct OutputWorkerHandle {
    pub(super) sender: mpsc::SyncSender<OutputCommand>,
    join: Mutex<Option<JoinHandle<()>>>,
    vehicle_trigger_state: Arc<Mutex<Option<(u8, u8)>>>,
    game_rumble_state: Arc<Mutex<Option<(u8, u8)>>>,
    connection_state: Arc<Mutex<Option<OutputCommand>>>
}

impl OutputWorkerHandle {
    pub(super) fn new() -> Result<Self, String> {
        let (sender, receiver) = output_command_channel();
        let vehicle_trigger_state = Arc::new(Mutex::new(None));
        let worker_trigger_state = Arc::clone(&vehicle_trigger_state);
        let game_rumble_state = Arc::new(Mutex::new(None));
        let worker_game_rumble_state = Arc::clone(&game_rumble_state);
        let connection_state = Arc::new(Mutex::new(None));
        let worker_connection_state = Arc::clone(&connection_state);
        let join = thread::Builder::new()
            .name("controller-hub-hid-output".into())
            .spawn(move || {
                let mut runtime = OutputRuntime::new();
                loop {
                    let wait = runtime.next_deadline_wait()
                        .unwrap_or(Duration::from_secs(3_600));
                    let received = receiver.recv_timeout(wait);
                    match received {
                        Ok(OutputCommand::Shutdown) => break,
                        Ok(command) => {
                            let pending_connection = worker_connection_state
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .take();
                            if let Some(connection) = pending_connection {
                                runtime.handle(connection);
                            }
                            runtime.handle(command);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let pending_connection = worker_connection_state
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .take();
                            if let Some(connection) = pending_connection {
                                runtime.handle(connection);
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    runtime.tick();
                    let pending_game_rumble = worker_game_rumble_state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .take();
                    if let Some((left, right)) = pending_game_rumble {
                        runtime.apply_game_rumble(left, right);
                    }
                    let pending_triggers = worker_trigger_state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .take();
                    if let Some((throttle, brake)) = pending_triggers {
                        runtime.apply_vehicle_triggers(throttle, brake);
                    }
                }
                runtime.stop_all();
            })
            .map_err(|error| format!("HID-Ausgabe-Worker konnte nicht gestartet werden: {error}"))?;
        Ok(Self { sender, join: Mutex::new(Some(join)), vehicle_trigger_state, game_rumble_state, connection_state })
    }
}

impl OutputWorkerHandle {
    pub(super) fn connection_state(&self) -> Arc<Mutex<Option<OutputCommand>>> {
        Arc::clone(&self.connection_state)
    }

    /// Replace the pending game rumble state without blocking the helper's
    /// output callback or queueing stale motor values.
    pub(super) fn set_game_rumble(&self, left: u8, right: u8) -> Result<(), String> {
        *self.game_rumble_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((left, right));
        match self.sender.try_send(OutputCommand::Wake) {
            Ok(()) | Err(mpsc::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(_)) => Err("HID-Ausgabe-Worker ist nicht erreichbar.".into()),
        }
    }

    /// Replace the pending trigger state without blocking producers or queuing stale samples.
    pub(super) fn set_vehicle_triggers(&self, throttle: u8, brake: u8) -> Result<(), String> {
        replace_vehicle_trigger_state(&self.vehicle_trigger_state, throttle, brake);
        match self.sender.try_send(OutputCommand::Wake) {
            Ok(()) | Err(mpsc::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                Err("HID-Ausgabe-Worker ist nicht erreichbar.".into())
            }
        }
    }
}

impl Drop for OutputWorkerHandle {
    fn drop(&mut self) {
        let _ = self.sender.send(OutputCommand::Shutdown);
        if let Ok(join) = self.join.get_mut() {
            if let Some(handle) = join.take() {
                let _ = handle.join();
            }
        }
    }
}

struct OutputRuntime {
    #[cfg(target_os = "windows")]
    api: Option<hidapi::HidApi>,
    #[cfg(target_os = "windows")]
    device: Option<hidapi::HidDevice>,
    #[cfg(target_os = "windows")]
    path: Option<CString>,
    #[cfg(target_os = "windows")]
    product_id: Option<u16>,
    #[cfg(target_os = "windows")]
    rumble_stop_at: Option<Instant>,
    #[cfg(target_os = "windows")]
    pending_path: Option<CString>,
    #[cfg(target_os = "windows")]
    pending_product_id: Option<u16>,
    #[cfg(target_os = "windows")]
    next_open_attempt: Option<Instant>,
    #[cfg(target_os = "windows")]
    open_attempts: u32,
    #[cfg(target_os = "windows")]
    vehicle_triggers: Option<(super::output::TriggerEffect, super::output::TriggerEffect)>,
    game_rumble: (u8, u8),
    haptic_rumble: (u8, u8),
}

impl OutputRuntime {
    fn new() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            api: None,
            #[cfg(target_os = "windows")]
            device: None,
            #[cfg(target_os = "windows")]
            path: None,
            #[cfg(target_os = "windows")]
            product_id: None,
            #[cfg(target_os = "windows")]
            rumble_stop_at: None,
            #[cfg(target_os = "windows")]
            pending_path: None,
            #[cfg(target_os = "windows")]
            pending_product_id: None,
            #[cfg(target_os = "windows")]
            next_open_attempt: None,
            #[cfg(target_os = "windows")]
            open_attempts: 0,
            #[cfg(target_os = "windows")]
            vehicle_triggers: None,
            game_rumble: (0, 0),
            haptic_rumble: (0, 0),
        }
    }

    fn handle(&mut self, command: OutputCommand) {
        match command {
            #[cfg(target_os = "windows")]
            OutputCommand::Connect { path, product_id } => {
                if self.pending_path.as_ref() == Some(&path)
                    && self.pending_product_id == Some(product_id)
                    && (self.device.is_some() || self.next_open_attempt.is_some())
                {
                    return;
                }
                self.disconnect();
                self.pending_path = Some(path);
                self.pending_product_id = Some(product_id);
                self.open_attempts = 0;
                self.next_open_attempt = Some(Instant::now());
                self.try_open_pending();
            }
            OutputCommand::Disconnect => self.disconnect(),
            OutputCommand::ApplyTriggerPreset { name, reply } => {
                let result = self.apply_trigger_preset(&name);
                let _ = reply.send(result);
            }
            OutputCommand::TestRumble(reply) => {
                let result = self.start_rumble_test();
                let _ = reply.send(result);
            }
            OutputCommand::HapticRumble {
                left, right, duration_ms, request_id, queued_at, deadline, completion_sender,
                learning_context, applied_intensity,
            } => {
                self.start_haptic_rumble(
                    left, right, duration_ms, request_id, queued_at, deadline,
                    completion_sender, learning_context, applied_intensity,
                );
            }
            OutputCommand::Wake => {}
            OutputCommand::Shutdown => {}
        }
    }

    #[cfg(target_os = "windows")]
    fn next_deadline_wait(&self) -> Option<Duration> {
        let now = Instant::now();
        [self.rumble_stop_at, self.next_open_attempt]
            .into_iter()
            .flatten()
            .map(|deadline| deadline.saturating_duration_since(now))
            .min()
    }

    #[cfg(not(target_os = "windows"))]
    fn next_deadline_wait(&self) -> Option<Duration> {
        None
    }

    fn tick(&mut self) {
        #[cfg(target_os = "windows")]
        {
            self.stop_rumble_when_due();
            if self.device.is_none()
                && self.pending_path.is_some()
                && self.next_open_attempt.is_some_and(|deadline| Instant::now() >= deadline)
            {
                self.try_open_pending();
            }
        }
    }

    fn stop_all(&mut self) {
        // disconnect() sends exactly one zero-rumble report before closing an
        // available device. Avoid a duplicate HID write during normal shutdown.
        self.disconnect();
    }

    fn write_combined_rumble(&mut self) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            let mut feedback = super::output::UsbFeedback::default();
            feedback.update_rumble = true;
            let mixed = mix_rumble(self.game_rumble, self.haptic_rumble);
            feedback.rumble_left = mixed.0;
            feedback.rumble_right = mixed.1;
            self.write_feedback(feedback)
        }
        #[cfg(not(target_os = "windows"))]
        { Ok(()) }
    }

    fn apply_game_rumble(&mut self, left: u8, right: u8) {
        self.game_rumble = (left, right);
        if let Err(error) = self.write_combined_rumble() {
            crate::diagnostics::record_async("hid_output", &format!("game_rumble_forward_failed: {error}"));
        }
    }

    fn apply_vehicle_triggers(&mut self, throttle: u8, brake: u8) {
        #[cfg(target_os = "windows")]
        {
            use super::output::TriggerEffect;
            let effect = |value: u8| {
                if value < 12 { return TriggerEffect::Off; }
                let level = u16::from(value);
                let strength = (2 + (level * 6 / 255)) as u8;
                let position = (9 - (level * 6 / 255)) as u8;
                TriggerEffect::Feedback { position, strength }
            };
            let right = effect(throttle);
            let left = effect(brake);
            let next = (right, left);
            if self.vehicle_triggers == Some(next) { return; }
            // While disconnected, remember the latest requested state without
            // repeatedly attempting writes. A successful reopen clears this cache.
            if self.device.is_none() {
                self.vehicle_triggers = Some(next);
                return;
            }
            let mut feedback = super::output::UsbFeedback::default();
            if self.vehicle_triggers.map(|old| old.0) != Some(right) {
                feedback.right_trigger = right;
                feedback.update_right_trigger = true;
            }
            if self.vehicle_triggers.map(|old| old.1) != Some(left) {
                feedback.left_trigger = left;
                feedback.update_left_trigger = true;
            }
            if (feedback.update_right_trigger || feedback.update_left_trigger)
                && self.write_feedback(feedback).is_ok()
            {
                self.vehicle_triggers = Some(next);
            }
        }
        #[cfg(not(target_os = "windows"))]
        { let _ = (throttle, brake); }
    }

    fn apply_trigger_preset(&mut self, name: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            let result = self.write_feedback(super::output::preset(name)?);
            if result.is_ok() { self.vehicle_triggers = None; }
            result
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = name;
            Err("DualSense-Ausgabe ist nur unter Windows verfügbar.".into())
        }
    }

    fn start_haptic_rumble(
        &mut self, left: u8, right: u8, duration_ms: u16, request_id: u64,
        queued_at: Instant, deadline: Instant, completion_sender: mpsc::SyncSender<HapticWorkerCommand>,
        learning_context: Option<HapticLearningContext>, applied_intensity: f32,
    ) {
        let result = if duration_ms == 0 {
            Err("Leerer Haptikbefehl.".to_string())
        } else if Instant::now() > deadline {
            Err("Haptikbefehl hat die Dispatch-Deadline vor der HID-Ausgabe überschritten.".to_string())
        } else {
            #[cfg(target_os = "windows")]
            {
                self.haptic_rumble = (left, right);
                self.write_combined_rumble()
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = (left, right);
                Err("DualSense-Ausgabe ist nur unter Windows verfügbar.".to_string())
            }
        };
        let completed_at = Instant::now();
        let delivered = result.is_ok();
        let completion = make_haptic_completion(
            request_id, queued_at, deadline, completed_at, result,
            learning_context, applied_intensity,
        );
        if delivered {
            #[cfg(target_os = "windows")]
            { self.rumble_stop_at = Some(completed_at + Duration::from_millis(u64::from(duration_ms.min(500)))); }
        } else {
            self.haptic_rumble = (0, 0);
        }
        if !send_haptic_completion(&completion_sender, completion) {
            DROPPED_HAPTIC_COMPLETIONS.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn start_rumble_test(&mut self) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            self.haptic_rumble = (150, 210);
            if let Err(error) = self.write_combined_rumble() {
                self.haptic_rumble = (0, 0);
                return Err(error);
            }
            self.rumble_stop_at = Some(Instant::now() + Duration::from_millis(350));
            Ok(())
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err("DualSense-Ausgabe ist nur unter Windows verfügbar.".into())
        }
    }

    #[cfg(target_os = "windows")]
    fn initialize_default_leds(&mut self) -> Result<(), String> {
        self.write_feedback(super::output::lightbar_setup_reset())?;
        self.write_feedback(super::output::startup_leds())?;
        // A reconnect may follow an interrupted disconnect where the previous
        // trigger-reset report could not be delivered. Start from a neutral state.
        self.write_feedback(super::output::trigger_reset())?;
        // The trigger cache describes the physical controller, not the last
        // requested game value. Reconnection has just forced both triggers Off,
        // so invalidate the cache and require the next live sample to re-apply it.
        self.vehicle_triggers = None;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    fn try_open_pending(&mut self) {
        let (Some(path), Some(product_id)) =
            (self.pending_path.clone(), self.pending_product_id)
        else {
            self.next_open_attempt = None;
            return;
        };

        self.open_attempts = self.open_attempts.saturating_add(1);
        self.next_open_attempt = None;

        if self.api.is_none() {
            match hidapi::HidApi::new() {
                Ok(api) => self.api = Some(api),
                Err(error) => {
                    if self.open_attempts == 1 || self.open_attempts % 10 == 0 {
                        crate::diagnostics::record_async(
                            "hid_output",
                            &format!("hidapi_init_retry_{}: {error}", self.open_attempts),
                        );
                    }
                    self.schedule_open_retry();
                    return;
                }
            }
        }

        let opened = self.api.as_ref().expect("HIDAPI initialized").open_path(&path);
        match opened {
            Ok(device) => {
                self.device = Some(device);
                self.path = Some(path);
                self.product_id = Some(product_id);
                self.open_attempts = 0;
                self.next_open_attempt = None;
                self.vehicle_triggers = None;
                crate::diagnostics::record_async("hid_output", "separate_output_handle_opened");
                if let Err(error) = self.initialize_default_leds() {
                    crate::diagnostics::record_async("hid_output", &format!("output_init_failed: {error}"));
                    self.close_handle();
                    self.schedule_open_retry();
                } else if let Err(error) = self.write_combined_rumble() {
                    // Replay the latest game rumble state after a transient HID
                    // output-handle recovery; the game may not send another update.
                    crate::diagnostics::record_async("hid_output", &format!("rumble_restore_after_reconnect_failed: {error}"));
                }
            }
            Err(error) => {
                if self.open_attempts == 1 || self.open_attempts % 10 == 0 {
                    crate::diagnostics::record_async(
                        "hid_output",
                        &format!("separate_output_handle_retry_{}: {error}", self.open_attempts),
                    );
                }
                self.schedule_open_retry();
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn schedule_open_retry(&mut self) {
        if self.pending_path.is_some() {
            // Back off retries (0.5s, 1s, 2s, 4s, then 5s) to avoid
            // repeatedly waking the output worker or flooding diagnostics.
            self.next_open_attempt = Some(Instant::now() + retry_delay(self.open_attempts));
        }
    }

    #[cfg(target_os = "windows")]
    fn write_feedback(&mut self, feedback: super::output::UsbFeedback) -> Result<(), String> {
        let product_id = self.product_id
            .ok_or_else(|| "Kein unterstützter DualSense per USB verbunden.".to_string())?;
        let report = super::output::build_usb_output_report_for_product(feedback, product_id)?;
        let result = match self.device.as_ref() {
            Some(device) => device.write(&report)
                .map_err(|error| error.to_string())
                .and_then(|written| {
                    if written == report.len() { Ok(()) }
                    else { Err(format!("Unvollständiger HID-Ausgabereport: {written}/{} Bytes", report.len())) }
                }),
            None => Err("Der separate DualSense-Ausgabehandle ist nicht geöffnet.".into()),
        };
        if let Err(error) = &result {
            crate::diagnostics::record_async("hid_output", &format!("output_write_failed: {error}"));
            self.close_handle();
            self.schedule_open_retry();
        }
        result
    }

    #[cfg(target_os = "windows")]
    fn stop_rumble_when_due(&mut self) {
        let Some(deadline) = self.rumble_stop_at else { return; };
        if Instant::now() < deadline { return; }
        self.rumble_stop_at = None;
        self.haptic_rumble = (0, 0);
        if let Err(error) = self.write_combined_rumble() {
            crate::diagnostics::record_async("hid_output", &format!("rumble_stop_failed: {error}"));
        }
    }

    #[cfg(target_os = "windows")]
    fn close_handle(&mut self) {
        self.device = None;
        self.path = None;
        self.product_id = None;
        self.rumble_stop_at = None;
        self.vehicle_triggers = None;
        // Keep the latest game rumble request across transient write failures.
        // Explicit disconnect/shutdown clears it before calling close_handle().
        self.haptic_rumble = (0, 0);
    }

    #[cfg(target_os = "windows")]
    fn disconnect(&mut self) {
        self.game_rumble = (0, 0);
        self.haptic_rumble = (0, 0);
        if self.device.is_some() {
            // Clear adaptive triggers as well as rumble before releasing a still
            // reachable controller (e.g. service shutdown or device handoff).
            // A closed HID handle alone does not guarantee that the DualSense
            // discards its last trigger effect.
            let mut stop = super::output::UsbFeedback::default();
            stop.update_rumble = true;
            let trigger_reset = super::output::trigger_reset();
            stop.right_trigger = trigger_reset.right_trigger;
            stop.left_trigger = trigger_reset.left_trigger;
            stop.update_right_trigger = trigger_reset.update_right_trigger;
            stop.update_left_trigger = trigger_reset.update_left_trigger;
            if let Err(error) = self.write_feedback(stop) {
                crate::diagnostics::record_async("hid_output", &format!("disconnect_output_reset_failed: {error}"));
            }
        }
        self.close_handle();
        self.pending_path = None;
        self.pending_product_id = None;
        self.next_open_attempt = None;
        self.open_attempts = 0;
    }

    #[cfg(not(target_os = "windows"))]
    fn disconnect(&mut self) {}
}


pub(super) fn replace_pending_output_command(
    state: &Mutex<Option<OutputCommand>>,
    command: OutputCommand,
) {
    *state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(command);
}

fn replace_vehicle_trigger_state(
    state: &Mutex<Option<(u8, u8)>>,
    throttle: u8,
    brake: u8,
) {
    *state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((throttle, brake));
}

/// Bounded exponential retry delay shared by the Windows output-handle recovery
/// path and cross-platform unit tests. Attempt numbering starts at one.
fn retry_delay(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(4);
    let delay_ms = (500u64.saturating_mul(1u64 << exponent)).min(5_000);
    Duration::from_millis(delay_ms)
}

#[cfg(test)]
mod retry_tests {
    use super::{mix_rumble, retry_delay};

    #[test]
    fn game_and_haptic_rumble_are_mixed_without_suppressing_either_source() {
        assert_eq!(mix_rumble((100, 220), (180, 40)), (180, 220));
        assert_eq!(mix_rumble((0, 0), (0, 0)), (0, 0));
        assert_eq!(mix_rumble((100, 200), (0, 0)), (100, 200));
    }
    use std::time::Duration;

    #[test]
    fn output_handle_retry_uses_bounded_exponential_backoff() {
        let delays = (1..=7).map(retry_delay).collect::<Vec<_>>();
        assert_eq!(
            delays,
            vec![
                Duration::from_millis(500),
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(5),
                Duration::from_secs(5),
                Duration::from_secs(5),
            ]
        );
    }

    #[test]
    fn zero_attempt_is_safe_and_uses_initial_delay() {
        assert_eq!(retry_delay(0), Duration::from_millis(500));
    }
}

#[cfg(test)]
mod haptic_completion_tests {
    use super::make_haptic_completion;
    use std::time::{Duration, Instant};

    #[test]
    fn output_command_queue_is_bounded() {
        let (sender, receiver) = super::output_command_channel();
        for _ in 0..super::OUTPUT_COMMAND_QUEUE_CAPACITY {
            sender.try_send(super::OutputCommand::Wake)
                .expect("queue should accept commands up to its configured capacity");
        }
        assert!(matches!(
            sender.try_send(super::OutputCommand::Wake),
            Err(std::sync::mpsc::TrySendError::Full(_))
        ));
        drop(receiver);
    }

    #[test]
    fn trigger_state_mailbox_keeps_only_the_latest_sample() {
        let state = std::sync::Mutex::new(None);
        super::replace_vehicle_trigger_state(&state, 10, 20);
        super::replace_vehicle_trigger_state(&state, 30, 40);
        assert_eq!(state.lock().unwrap().take(), Some((30, 40)));
        assert_eq!(state.lock().unwrap().take(), None);
    }

    #[test]
    fn pending_connection_command_is_replaced_by_latest_state() {
        let state = std::sync::Mutex::new(None);
        super::replace_pending_output_command(&state, super::OutputCommand::Wake);
        super::replace_pending_output_command(&state, super::OutputCommand::Disconnect);
        assert!(matches!(state.lock().unwrap().take(), Some(super::OutputCommand::Disconnect)));
    }

    #[test]
    fn completion_marks_dispatch_deadline_misses() {
        let queued_at = Instant::now();
        let deadline = queued_at + Duration::from_millis(500);
        let completed_at = deadline + Duration::from_millis(1);
        let completion = make_haptic_completion(7, queued_at, deadline, completed_at, Ok(()), None, 0.0);
        assert!(completion.delivered);
        assert!(completion.deadline_missed);
        assert!(completion.dispatch_latency_ms >= 501.0);
        assert_eq!(completion.error, None);
    }

    #[test]
    fn failed_hid_write_is_never_reported_as_delivered() {
        let queued_at = Instant::now();
        let deadline = queued_at + Duration::from_millis(500);
        let completion = make_haptic_completion(
            8, queued_at, deadline, queued_at + Duration::from_millis(4),
            Err("simulated HID write failure".into()),
            None,
            0.0,
        );
        assert!(!completion.delivered);
        assert!(!completion.deadline_missed);
        assert_eq!(completion.error.as_deref(), Some("simulated HID write failure"));
    }
 
    #[test]
    fn completion_preserves_exact_request_and_learning_context() {
        use crate::haptics::HapticLearningContext;
        let queued_at = Instant::now();
        let deadline = queued_at + Duration::from_millis(500);
        let context = HapticLearningContext {
            game_id: "gta-v".into(),
            adapter_id: "fivem.telemetry".into(),
            event_type: "player.damage".into(),
            effective_confidence: 0.91,
            learned_intensity_cap: None,
        };
        let completion = make_haptic_completion(
            42,
            queued_at,
            deadline,
            queued_at + Duration::from_millis(3),
            Ok(()),
            Some(context.clone()),
            0.73,
        );
        assert_eq!(completion.request_id, 42);
        assert_eq!(completion.learning_context, Some(context));
        assert!((completion.applied_intensity - 0.73).abs() < f32::EPSILON);
        assert!(completion.delivered);
    }

    #[test]
    fn completion_channel_full_or_disconnected_drops_without_waiting() {
        use super::{send_haptic_completion, HapticOutputCompletion, HapticWorkerCommand};
        use std::sync::mpsc;

        let (sender, receiver) = mpsc::sync_channel(1);
        assert!(sender.try_send(HapticWorkerCommand::Shutdown).is_ok());
        let completion = HapticOutputCompletion {
            request_id: 9,
            delivered: true,
            deadline_missed: false,
            dispatch_latency_ms: 2.0,
            error: None,
            learning_context: None,
            applied_intensity: 0.0,
        };
        assert!(!send_haptic_completion(&sender, completion));
        drop(receiver);
        let disconnected = HapticOutputCompletion {
            request_id: 10,
            delivered: false,
            deadline_missed: false,
            dispatch_latency_ms: 3.0,
            error: Some("disconnected".into()),
            learning_context: None,
            applied_intensity: 0.0,
        };
        assert!(!send_haptic_completion(&sender, disconnected));
    }
}
