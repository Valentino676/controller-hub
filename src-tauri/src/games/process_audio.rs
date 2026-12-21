//! Per-process WASAPI loopback capture.
//!
//! The COM/WASAPI objects live exclusively on a dedicated worker thread. Only
//! bounded, allocation-light feature summaries cross back to the caller. No audio
//! is written to disk and this module never touches the controller/HID worker.

use super::audio_features::{AudioFeatureExtractor, AudioFeatures};

#[cfg(target_os = "windows")]
mod platform {
    use super::{AudioFeatureExtractor, AudioFeatures};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc,
    };
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    /// A running process-tree audio capture session.
    pub struct ProcessAudioCapture {
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
        receiver: Receiver<Result<AudioFeatures, String>>,
    }

    impl ProcessAudioCapture {
        /// Start capturing audio rendered by a process and its child processes.
        ///
        /// The returned receiver has a capacity of four feature frames. If the
        /// consumer falls behind, the newest frame is dropped rather than allowing
        /// an unbounded queue to grow.
        pub fn start(process_id: u32) -> Result<Self, String> {
            if process_id == 0 {
                return Err("Ungültige Prozess-ID für Audioaufnahme.".into());
            }

            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = Arc::clone(&stop);
            let (sender, receiver) = mpsc::sync_channel(4);

            let worker = thread::Builder::new()
                .name("controller-hub-game-audio".into())
                .spawn(move || capture_worker(process_id, worker_stop, sender))
                .map_err(|error| format!("Audio-Worker konnte nicht gestartet werden: {error}"))?;

            Ok(Self { stop, worker: Some(worker), receiver })
        }

        /// Read the newest available feature result without blocking.
        pub fn try_recv(&self) -> Result<Result<AudioFeatures, String>, mpsc::TryRecvError> {
            self.receiver.try_recv()
        }

        /// Request shutdown and wait for the capture thread to release its COM objects.
        pub fn stop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    impl Drop for ProcessAudioCapture {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn send_error(sender: &SyncSender<Result<AudioFeatures, String>>, message: String) {
        let _ = sender.try_send(Err(message));
    }

    fn capture_worker(
        process_id: u32,
        stop: Arc<AtomicBool>,
        sender: SyncSender<Result<AudioFeatures, String>>,
    ) {
        if let Err(error) = run_capture(process_id, &stop, &sender) {
            send_error(&sender, error);
        }
    }

    fn run_capture(
        process_id: u32,
        stop: &AtomicBool,
        sender: &SyncSender<Result<AudioFeatures, String>>,
    ) -> Result<(), String> {
        use wasapi::{
            initialize_mta, AudioClient, Direction, SampleType, StreamMode, WaveFormat,
        };

        initialize_mta().map_err(|error| format!("WASAPI COM-Initialisierung fehlgeschlagen: {error}"))?;

        // Process loopback is supported on Windows 10 build 20348 and newer.
        // Capture the process tree so FiveM child render processes are included.
        let mut client = AudioClient::new_application_loopback_client(process_id, true)
            .map_err(|error| format!("FiveM-Prozess-Audio konnte nicht geöffnet werden: {error}"))?;

        // A fixed float format avoids format-dependent parsing in the hot loop.
        // Shared mode lets the Windows audio engine convert the source format.
        let format = WaveFormat::new(32, 32, SampleType::Float, 48_000, 2, None);
        let mode = StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: 200_000,
        };
        client.initialize_client(&format, Direction::Capture, mode, None)
            .map_err(|error| format!("WASAPI-Capture konnte nicht initialisiert werden: {error}"))?;

        let capture = client.get_audiocaptureclient()
            .map_err(|error| format!("WASAPI-Capture-Schnittstelle fehlt: {error}"))?;
        let extractor = AudioFeatureExtractor::new(48_000)
            .map_err(|error| format!("Audioanalyse konnte nicht initialisiert werden: {error:?}"))?;

        client.start_stream()
            .map_err(|error| format!("WASAPI-Audioaufnahme konnte nicht gestartet werden: {error}"))?;

        let mut bytes = vec![0_u8; 8_192 * 2 * std::mem::size_of::<f32>()];
        let mut mono = Vec::with_capacity(8_192);

        while !stop.load(Ordering::Acquire) {
            let packet_frames = capture.get_next_packet_size()
                .map_err(|error| format!("WASAPI-Paketstatus fehlgeschlagen: {error}"))?
                .unwrap_or(0);

            if packet_frames == 0 {
                thread::sleep(Duration::from_millis(8));
                continue;
            }

            // Hard cap: discard an unexpectedly large packet instead of allocating
            // without bounds. Typical 20ms packets are around 960 frames.
            if packet_frames > 8_192 {
                return Err(format!("Ungewöhnlich großes Audio-Paket verworfen: {packet_frames} Frames."));
            }

            let required_bytes = packet_frames as usize * 2 * std::mem::size_of::<f32>();
            let (frames_read, _info) = capture.read_from_device(&mut bytes[..required_bytes])
                .map_err(|error| format!("WASAPI-Audio konnte nicht gelesen werden: {error}"))?;

            if frames_read == 0 {
                continue;
            }

            mono.clear();
            for frame in 0..frames_read as usize {
                let left_offset = frame * 8;
                let right_offset = left_offset + 4;
                let left = f32::from_ne_bytes(bytes[left_offset..left_offset + 4].try_into().unwrap());
                let right = f32::from_ne_bytes(bytes[right_offset..right_offset + 4].try_into().unwrap());
                if !left.is_finite() || !right.is_finite() {
                    continue;
                }
                mono.push(((left + right) * 0.5).clamp(-1.0, 1.0));
            }

            if mono.is_empty() {
                continue;
            }

            let features = extractor.analyze(&mono)
                .map_err(|error| format!("Audioanalyse fehlgeschlagen: {error:?}"))?;

            match sender.try_send(Ok(features)) {
                Ok(()) | Err(TrySendError::Full(_)) => {}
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
    /// Non-Windows stub; process loopback is currently Windows-only.
    pub struct Session;
}

#[cfg(target_os = "windows")]
pub use platform::Session as ProcessAudioCapture;
