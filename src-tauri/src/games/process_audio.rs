//! Game-independent per-process WASAPI loopback capture. Audio remains in memory only and never
//! crosses into the USB/HID input worker.
use super::audio_features::{AudioFeatureExtractor, AudioFeatures};
use std::time::Instant;

#[derive(Debug, Clone, Copy)]
pub struct CapturedAudioFeatures {
    pub features: AudioFeatures,
    pub observed_at_ms: u64,
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{AudioFeatureExtractor, CapturedAudioFeatures};
    use std::collections::HashMap;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc, Mutex, OnceLock, Weak,
    };
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    type FeatureResult = Result<CapturedAudioFeatures, String>;
    type Subscriber = SyncSender<FeatureResult>;

    /// One physical WASAPI stream per verified process identity (PID plus creation time). Multiple consumers (for
    /// example the generic session source and the FiveM adapter) subscribe to
    /// this stream and receive independent bounded feature queues.
    struct SharedCapture {
        stop: Arc<AtomicBool>,
        running: Arc<AtomicBool>,
        subscribers: Arc<Mutex<Vec<Subscriber>>>,
        worker: Mutex<Option<JoinHandle<()>>>,
        started_at: Instant,
    }

    impl Drop for SharedCapture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Ok(worker) = self.worker.get_mut() {
                if let Some(worker) = worker.take() {
                    let _ = worker.join();
                }
            }
        }
    }

    static CAPTURES: OnceLock<Mutex<HashMap<(u32, u64), Weak<SharedCapture>>>> = OnceLock::new();

    fn signed_offset_ms(session_started_at: Instant, capture_started_at: Instant) -> i64 {
        let (duration, positive) = if session_started_at <= capture_started_at {
            (capture_started_at.duration_since(session_started_at), true)
        } else {
            (session_started_at.duration_since(capture_started_at), false)
        };
        let millis = duration.as_millis().min(i64::MAX as u128) as i64;
        if positive { millis } else { -millis }
    }

    fn subscribe_existing(
        captures: &mut HashMap<(u32, u64), Weak<SharedCapture>>,
        process_identity: (u32, u64),
        sender: Subscriber,
    ) -> Option<Arc<SharedCapture>> {
        if let Some(shared) = captures.get(&process_identity).and_then(Weak::upgrade) {
            if shared.running.load(Ordering::Acquire) {
                shared.subscribers.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(sender);
                return Some(shared);
            }
        }
        captures.remove(&process_identity);
        None
    }

    pub struct ProcessAudioCapture {
        shared: Option<Arc<SharedCapture>>,
        receiver: Option<Receiver<FeatureResult>>,
        session_offset_ms: i64,
    }

    impl ProcessAudioCapture {
        pub fn start(process_id: u32, process_started_at_100ns: u64, session_started_at: Instant) -> Result<Self, String> {
            if process_id == 0 {
                return Err("Ungültige Prozess-ID für Audioaufnahme.".into());
            }

            let registry = CAPTURES.get_or_init(|| Mutex::new(HashMap::new()));
            let (sender, receiver) = mpsc::sync_channel(4);

            // Fast path: reuse a live stream while holding the registry lock only
            // for the short lookup/subscription operation.
            {
                let mut captures = registry.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                captures.retain(|_, capture| capture.strong_count() > 0);
                if let Some(shared) = subscribe_existing(&mut captures, (process_id, process_started_at_100ns), sender.clone()) {
                    let session_offset_ms = signed_offset_ms(session_started_at, shared.started_at);
                    return Ok(Self {
                        shared: Some(shared),
                        receiver: Some(receiver),
                        session_offset_ms,
                    });
                }
            }

            // WASAPI/COM initialization can take seconds. Never hold the global
            // registry lock while spawning or waiting for this process worker.
            let stop = Arc::new(AtomicBool::new(false));
            let running = Arc::new(AtomicBool::new(true));
            let subscribers = Arc::new(Mutex::new(vec![sender.clone()]));
            let worker_stop = Arc::clone(&stop);
            let worker_running = Arc::clone(&running);
            let worker_subscribers = Arc::clone(&subscribers);
            let (startup_sender, startup_receiver) = mpsc::sync_channel(1);

            let worker = thread::Builder::new()
                .name("controller-hub-game-audio".into())
                .spawn(move || {
                    set_current_thread_below_normal_priority();
                    capture_worker(
                        process_id,
                        process_started_at_100ns,
                        session_started_at,
                        worker_stop,
                        worker_running,
                        worker_subscribers,
                        startup_sender,
                    )
                })
                .map_err(|error| {
                    running.store(false, Ordering::Release);
                    format!("Audio-Worker konnte nicht gestartet werden: {error}")
                })?;

            match startup_receiver.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => {
                    let new_shared = Arc::new(SharedCapture {
                        stop,
                        running,
                        subscribers,
                        worker: Mutex::new(Some(worker)),
                        started_at: session_started_at,
                    });

                    // Another caller may have completed startup for this process identity while
                    // this worker initialized. Recheck under the registry lock and
                    // reuse the winner; discard the duplicate after releasing lock.
                    let (selected, is_new) = {
                        let mut captures = registry.lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        captures.retain(|_, capture| capture.strong_count() > 0);
                        if let Some(existing) = subscribe_existing(
                            &mut captures,
                            (process_id, process_started_at_100ns),
                            sender,
                        ) {
                            (existing, false)
                        } else {
                            captures.insert((process_id, process_started_at_100ns), Arc::downgrade(&new_shared));
                            (Arc::clone(&new_shared), true)
                        }
                    };

                    if !is_new {
                        drop(new_shared); // signals and joins the duplicate worker outside the registry lock
                    }
                    let session_offset_ms = if is_new {
                        0
                    } else {
                        signed_offset_ms(session_started_at, selected.started_at)
                    };
                    Ok(Self {
                        shared: Some(selected),
                        receiver: Some(receiver),
                        session_offset_ms,
                    })
                }
                Ok(Err(error)) => {
                    stop.store(true, Ordering::Release);
                    let _ = worker.join();
                    Err(error)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    stop.store(true, Ordering::Release);
                    // COM/WASAPI initialization may be blocked in a system call.
                    // Do not join here: the five-second startup bound must remain
                    // a real bound even when the platform worker cannot exit yet.
                    drop(worker);
                    Err("WASAPI-Audioaufnahme wurde innerhalb von fünf Sekunden nicht bereit; der Abbruch wurde angefordert.".into())
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    stop.store(true, Ordering::Release);
                    let _ = worker.join();
                    Err("Audio-Worker wurde vor erfolgreicher Initialisierung beendet.".into())
                }
            }
        }

        pub fn try_recv(&self) -> Result<FeatureResult, mpsc::TryRecvError> {
            let result = self.receiver.as_ref()
                .map_or(Err(mpsc::TryRecvError::Disconnected), Receiver::try_recv)?;
            Ok(result.map(|mut captured| {
                let adjusted = captured.observed_at_ms as i128 + self.session_offset_ms as i128;
                captured.observed_at_ms = adjusted.clamp(0, u64::MAX as i128) as u64;
                captured
            }))
        }

        /// Releases this consumer. The physical WASAPI stream remains active
        /// while another consumer still holds a subscription.
        pub fn stop(&mut self) {
            self.receiver.take();
            self.shared.take();
        }
    }

    impl Drop for ProcessAudioCapture {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn set_current_thread_below_normal_priority() {
        use std::ffi::c_void;
        const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> *mut c_void;
            fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
        }
        // Best effort only: capture remains functional if Windows refuses the hint.
        unsafe {
            let thread = GetCurrentThread();
            let _ = SetThreadPriority(thread, THREAD_PRIORITY_BELOW_NORMAL);
        }
    }

    fn broadcast(
        subscribers: &Mutex<Vec<Subscriber>>,
        value: FeatureResult,
    ) {
        let mut subscribers = subscribers.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let terminal = value.is_err();
        subscribers.retain(|subscriber| match subscriber.try_send(value.clone()) {
            Ok(()) => true,
            // A terminal error must never disappear behind a full feature queue.
            // Dropping this sender lets the consumer drain queued samples and then
            // observe Disconnected, which is handled as a terminal capture failure.
            Err(TrySendError::Full(_)) => !terminal,
            Err(TrySendError::Disconnected(_)) => false,
        });
    }

    fn capture_worker(
        pid: u32,
        process_started_at_100ns: u64,
        session_started_at: Instant,
        stop: Arc<AtomicBool>,
        running: Arc<AtomicBool>,
        subscribers: Arc<Mutex<Vec<Subscriber>>>,
        startup: SyncSender<Result<(), String>>,
    ) {
        let result = run_capture(pid, process_started_at_100ns, session_started_at, &stop, &subscribers, &startup);
        running.store(false, Ordering::Release);
        if let Err(error) = result {
            // Before readiness, report the initialization error synchronously
            // to the start caller. After readiness, it is delivered to every
            // active subscriber through their bounded feature queues.
            let _ = startup.try_send(Err(error.clone()));
            broadcast(&subscribers, Err(error));
        }
    }

    fn run_capture(
        pid: u32,
        process_started_at_100ns: u64,
        session_started_at: Instant,
        stop: &AtomicBool,
        subscribers: &Mutex<Vec<Subscriber>>,
        startup: &SyncSender<Result<(), String>>,
    ) -> Result<(), String> {
        use wasapi::{initialize_mta, AudioClient, Direction, SampleType, StreamMode, WaveFormat};
        if !crate::games::process_lifecycle_adapter::process_identity_is_current(pid, process_started_at_100ns) {
            return Err("Audio-Capture-Zielprozess wurde beendet oder seine PID wurde wiederverwendet.".into());
        }
        initialize_mta().ok()
            .map_err(|e| format!("WASAPI COM-Initialisierung fehlgeschlagen: {e}"))?;
        let mut client = AudioClient::new_application_loopback_client(pid, true)
            .map_err(|e| format!("Spielprozess-Audio konnte nicht geöffnet werden: {e}"))?;
        let format = WaveFormat::new(32, 32, &SampleType::Float, 48_000, 2, None);
        let mode = StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: 200_000,
        };
        client.initialize_client(&format, &Direction::Capture, &mode)
            .map_err(|e| format!("WASAPI-Capture konnte nicht initialisiert werden: {e}"))?;
        let capture = client.get_audiocaptureclient()
            .map_err(|e| format!("WASAPI-Capture-Schnittstelle fehlt: {e}"))?;
        let extractor = AudioFeatureExtractor::new(48_000)
            .map_err(|e| format!("Audioanalyse konnte nicht initialisiert werden: {e:?}"))?;
        client.start_stream()
            .map_err(|e| format!("WASAPI-Audioaufnahme konnte nicht gestartet werden: {e}"))?;
        let _ = startup.send(Ok(()));

        let mut bytes = vec![0_u8; 8_192 * 2 * std::mem::size_of::<f32>()];
        let mut mono = Vec::with_capacity(8_192);
        let mut next_identity_check = Instant::now();
        while !stop.load(Ordering::Acquire) {
            if Instant::now() >= next_identity_check {
                if !crate::games::process_lifecycle_adapter::process_identity_is_current(pid, process_started_at_100ns) {
                    return Err("Audio-Capture-Zielprozess wurde beendet oder seine PID wurde wiederverwendet.".into());
                }
                next_identity_check = Instant::now() + Duration::from_millis(500);
            }
            let packet_frames = capture.get_next_packet_size()
                .map_err(|e| format!("WASAPI-Paketstatus fehlgeschlagen: {e}"))?
                .unwrap_or(0);
            if packet_frames == 0 {
                thread::sleep(Duration::from_millis(8));
                continue;
            }
            if packet_frames > 8_192 {
                return Err(format!("Ungewöhnlich großes Audio-Paket verworfen: {packet_frames} Frames."));
            }
            let required = packet_frames as usize * 2 * std::mem::size_of::<f32>();
            let (frames_read, _) = capture.read_from_device(&mut bytes[..required])
                .map_err(|e| format!("WASAPI-Audio konnte nicht gelesen werden: {e}"))?;
            if frames_read == 0 {
                continue;
            }
            mono.clear();
            for frame in 0..frames_read as usize {
                let offset = frame * 8;
                let left = f32::from_ne_bytes(bytes[offset..offset + 4]
                    .try_into().map_err(|_| "Ungültiges linkes PCM-Sample")?);
                let right = f32::from_ne_bytes(bytes[offset + 4..offset + 8]
                    .try_into().map_err(|_| "Ungültiges rechtes PCM-Sample")?);
                if left.is_finite() && right.is_finite() {
                    mono.push(((left + right) * 0.5).clamp(-1.0, 1.0));
                }
            }
            if mono.is_empty() {
                continue;
            }
            let observed_at_ms = Instant::now()
                .saturating_duration_since(session_started_at)
                .as_millis().min(u64::MAX as u128) as u64;
            let features = extractor.analyze(&mono)
                .map_err(|e| format!("Audioanalyse fehlgeschlagen: {e:?}"))?;
            broadcast(
                subscribers,
                Ok(CapturedAudioFeatures { features, observed_at_ms }),
            );
        }
        let _ = client.stop_stream();
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn terminal_error_closes_a_full_subscriber_queue_instead_of_being_dropped() {
            let (sender, receiver) = mpsc::sync_channel(1);
            sender.try_send(Ok(CapturedAudioFeatures {
                features: crate::games::audio_features::AudioFeatures {
                    rms: 0.1, peak: 0.2, zero_crossing_rate: 0.0,
                    spectral_centroid_hz: 100.0, dominant_frequency_hz: 100.0,
                    low_band_energy: 0.2, mid_band_energy: 0.3,
                    high_band_energy: 0.5, engine_like_confidence: 0.0,
                },
                observed_at_ms: 1,
            })).unwrap();
            let subscribers = Mutex::new(vec![sender]);
            broadcast(&subscribers, Err("capture failed".into()));
            assert!(subscribers.lock().unwrap().is_empty());
            assert!(receiver.try_recv().is_ok());
            assert!(matches!(receiver.try_recv(), Err(mpsc::TryRecvError::Disconnected)));
        }

        #[test]
        fn subscriber_timestamps_are_relative_to_each_session_start() {
            let capture_started_at = Instant::now();
            let earlier_session = capture_started_at - Duration::from_millis(40);
            let later_session = capture_started_at + Duration::from_millis(25);
            assert_eq!(signed_offset_ms(earlier_session, capture_started_at), 40);
            assert_eq!(signed_offset_ms(later_session, capture_started_at), -25);
        }

        #[test]
        fn active_process_capture_is_reused_by_additional_consumers() {
            let process_id = u32::MAX - 17;
            let subscribers = Arc::new(Mutex::new(Vec::<Subscriber>::new()));
            let shared = Arc::new(SharedCapture {
                stop: Arc::new(AtomicBool::new(false)),
                running: Arc::new(AtomicBool::new(true)),
                subscribers: Arc::clone(&subscribers),
                worker: Mutex::new(None),
                started_at: Instant::now(),
            });
            let mut captures = HashMap::new();
            captures.insert((process_id, 1234), Arc::downgrade(&shared));
            let (sender, _receiver) = mpsc::sync_channel(4);

            let reused = subscribe_existing(&mut captures, (process_id, 1234), sender)
                .expect("an active process capture should be reused");

            assert!(Arc::ptr_eq(&shared, &reused));
            assert_eq!(subscribers.lock().unwrap().len(), 1);
        }

        #[test]
        fn reused_pid_with_different_creation_time_does_not_reuse_capture() {
            let process_id = u32::MAX - 19;
            let shared = Arc::new(SharedCapture {
                stop: Arc::new(AtomicBool::new(false)),
                running: Arc::new(AtomicBool::new(true)),
                subscribers: Arc::new(Mutex::new(Vec::new())),
                worker: Mutex::new(None),
                started_at: Instant::now(),
            });
            let mut captures = HashMap::new();
            captures.insert((process_id, 1234), Arc::downgrade(&shared));
            let (sender, _receiver) = mpsc::sync_channel(4);

            assert!(subscribe_existing(&mut captures, (process_id, 5678), sender).is_none());
            assert!(captures.contains_key(&(process_id, 1234)));
            assert!(!captures.contains_key(&(process_id, 5678)));
        }

        #[test]
        fn stopped_process_capture_is_not_reused() {
            let process_id = u32::MAX - 18;
            let shared = Arc::new(SharedCapture {
                stop: Arc::new(AtomicBool::new(false)),
                running: Arc::new(AtomicBool::new(false)),
                subscribers: Arc::new(Mutex::new(Vec::new())),
                worker: Mutex::new(None),
                started_at: Instant::now(),
            });
            let mut captures = HashMap::new();
            captures.insert((process_id, 1234), Arc::downgrade(&shared));
            let (sender, _receiver) = mpsc::sync_channel(4);

            assert!(subscribe_existing(&mut captures, (process_id, 1234), sender).is_none());
            assert!(!captures.contains_key(&(process_id, 1234)));
        }
    }

    pub use ProcessAudioCapture as Session;
}
#[cfg(not(target_os = "windows"))]
mod platform {
    use super::CapturedAudioFeatures;
    use std::time::Instant;
    pub struct Session;
    impl Session {
        pub fn start(_process_id: u32, _process_started_at_100ns: u64, _session_started_at: Instant) -> Result<Self, String> {
            Err("Lokale Prozess-Audioaufnahme wird nur unter Windows unterstützt.".into())
        }
        pub fn try_recv(&self) -> Result<Result<CapturedAudioFeatures, String>, std::sync::mpsc::TryRecvError> {
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        }
        pub fn stop(&mut self) {}
    }
}
pub use platform::Session as ProcessAudioCapture;
