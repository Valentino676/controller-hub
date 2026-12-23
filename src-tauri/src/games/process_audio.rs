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
    use super::{AudioFeatureExtractor, AudioFeatures, CapturedAudioFeatures};
    use std::sync::{atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, SyncSender, TrySendError}, Arc};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    pub struct ProcessAudioCapture {
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
        receiver: Receiver<Result<CapturedAudioFeatures, String>>,
    }
    impl ProcessAudioCapture {
        pub fn start(process_id: u32, session_started_at: Instant) -> Result<Self, String> {
            if process_id == 0 { return Err("Ungültige Prozess-ID für Audioaufnahme.".into()); }
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = Arc::clone(&stop);
            let (sender, receiver) = mpsc::sync_channel(4);
            let (startup_sender, startup_receiver) = mpsc::sync_channel(1);
            let worker = thread::Builder::new().name("controller-hub-game-audio".into())
                .spawn(move || {
                    // Keep analysis below normal priority so controller input and the
                    // game retain scheduling precedence. Failure is non-fatal.
                    set_current_thread_below_normal_priority();
                    capture_worker(process_id, session_started_at, worker_stop, sender, startup_sender)
                })
                .map_err(|error| format!("Audio-Worker konnte nicht gestartet werden: {error}"))?;

            // Thread creation alone does not mean WASAPI capture is ready. Wait for
            // the capture worker to finish device/client initialization and start
            // the stream before reporting a successful session start.
            match startup_receiver.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => Ok(Self { stop, worker: Some(worker), receiver }),
                Ok(Err(error)) => {
                    stop.store(true, Ordering::Release);
                    let _ = worker.join();
                    Err(error)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    stop.store(true, Ordering::Release);
                    let _ = worker.join();
                    Err("WASAPI-Audioaufnahme wurde innerhalb von fünf Sekunden nicht bereit.".into())
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    stop.store(true, Ordering::Release);
                    let _ = worker.join();
                    Err("Audio-Worker wurde vor erfolgreicher Initialisierung beendet.".into())
                }
            }
        }
        pub fn try_recv(&self) -> Result<Result<CapturedAudioFeatures, String>, mpsc::TryRecvError> { self.receiver.try_recv() }
        pub fn stop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() { let _ = worker.join(); }
        }
    }
    impl Drop for ProcessAudioCapture { fn drop(&mut self) { self.stop(); } }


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

    fn send_error(sender: &SyncSender<Result<CapturedAudioFeatures, String>>, message: String) {
        let _ = sender.try_send(Err(message));
    }
    fn capture_worker(
        pid: u32,
        session_started_at: Instant,
        stop: Arc<AtomicBool>,
        sender: SyncSender<Result<CapturedAudioFeatures, String>>,
        startup: SyncSender<Result<(), String>>,
    ) {
        if let Err(error) = run_capture(pid, session_started_at, &stop, &sender, &startup) {
            // Before readiness, report the initialization error synchronously to
            // the session owner. After readiness, this send simply finds that the
            // one-shot receiver has already been dropped; the runtime error still
            // travels through the bounded feature channel.
            let _ = startup.try_send(Err(error.clone()));
            send_error(&sender, error);
        }
    }
    fn run_capture(
        pid: u32,
        session_started_at: Instant,
        stop: &AtomicBool,
        sender: &SyncSender<Result<CapturedAudioFeatures, String>>,
        startup: &SyncSender<Result<(), String>>,
    ) -> Result<(), String> {
        use wasapi::{initialize_mta, AudioClient, Direction, SampleType, StreamMode, WaveFormat};
        initialize_mta().ok().map_err(|e| format!("WASAPI COM-Initialisierung fehlgeschlagen: {e}"))?;
        let mut client = AudioClient::new_application_loopback_client(pid, true)
            .map_err(|e| format!("Spielprozess-Audio konnte nicht geöffnet werden: {e}"))?;
        let format = WaveFormat::new(32, 32, &SampleType::Float, 48_000, 2, None);
        let mode = StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 200_000 };
        client.initialize_client(&format, &Direction::Capture, &mode)
            .map_err(|e| format!("WASAPI-Capture konnte nicht initialisiert werden: {e}"))?;
        let capture = client.get_audiocaptureclient().map_err(|e| format!("WASAPI-Capture-Schnittstelle fehlt: {e}"))?;
        let extractor = AudioFeatureExtractor::new(48_000).map_err(|e| format!("Audioanalyse konnte nicht initialisiert werden: {e:?}"))?;
        client.start_stream().map_err(|e| format!("WASAPI-Audioaufnahme konnte nicht gestartet werden: {e}"))?;
        let _ = startup.send(Ok(()));

        let mut bytes = vec![0_u8; 8_192 * 2 * std::mem::size_of::<f32>()];
        let mut mono = Vec::with_capacity(8_192);
        while !stop.load(Ordering::Acquire) {
            let packet_frames = capture.get_next_packet_size()
                .map_err(|e| format!("WASAPI-Paketstatus fehlgeschlagen: {e}"))?.unwrap_or(0);
            if packet_frames == 0 { thread::sleep(Duration::from_millis(8)); continue; }
            if packet_frames > 8_192 { return Err(format!("Ungewöhnlich großes Audio-Paket verworfen: {packet_frames} Frames.")); }
            let required = packet_frames as usize * 2 * std::mem::size_of::<f32>();
            let (frames_read, _) = capture.read_from_device(&mut bytes[..required])
                .map_err(|e| format!("WASAPI-Audio konnte nicht gelesen werden: {e}"))?;
            if frames_read == 0 { continue; }
            mono.clear();
            for frame in 0..frames_read as usize {
                let offset = frame * 8;
                let left = f32::from_ne_bytes(bytes[offset..offset + 4].try_into().map_err(|_| "Ungültiges linkes PCM-Sample")?);
                let right = f32::from_ne_bytes(bytes[offset + 4..offset + 8].try_into().map_err(|_| "Ungültiges rechtes PCM-Sample")?);
                if left.is_finite() && right.is_finite() { mono.push(((left + right) * 0.5).clamp(-1.0, 1.0)); }
            }
            if mono.is_empty() { continue; }
            let observed_at_ms = Instant::now().saturating_duration_since(session_started_at)
                .as_millis().min(u64::MAX as u128) as u64;
            let features = extractor.analyze(&mono).map_err(|e| format!("Audioanalyse fehlgeschlagen: {e:?}"))?;
            match sender.try_send(Ok(CapturedAudioFeatures { features, observed_at_ms })) {
                Ok(()) | Err(TrySendError::Full(_)) => {},
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
        let _ = client.stop_stream();
        Ok(())
    }
    pub use ProcessAudioCapture as Session;
}
#[cfg(not(target_os = "windows"))]
mod platform {
    use super::CapturedAudioFeatures;
    use std::time::Instant;
    pub struct Session;
    impl Session {
        pub fn start(_process_id: u32, _session_started_at: Instant) -> Result<Self, String> {
            Err("Lokale Prozess-Audioaufnahme wird nur unter Windows unterstützt.".into())
        }
        pub fn try_recv(&self) -> Result<Result<CapturedAudioFeatures, String>, std::sync::mpsc::TryRecvError> {
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        }
        pub fn stop(&mut self) {}
    }
}
pub use platform::Session as ProcessAudioCapture;
