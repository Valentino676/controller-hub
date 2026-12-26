//! Game-independent process-audio feature adapter.
//!
//! Only bounded numeric features cross into Event Core. PCM samples remain inside
//! the capture worker, and these scene observations are never mapped to haptics.
use crate::controller::game_event_runtime::{GameEventHapticMapper, GameEventRuntime};
use crate::games::event_core::{
    AcceptedGameEvent, AdapterDescriptor, AdapterInput, EventContext, EventEntity,
    GameAdapter, SourceTrust, EntityScope, EVENT_SCHEMA_VERSION,
};
use crate::games::process_audio::{CapturedAudioFeatures, ProcessAudioCapture};
use serde_json::json;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const PROCESS_AUDIO_ADAPTER_ID: &str = "windows.process.audio.features";
pub const PROCESS_AUDIO_GAME_ID: &str = "local.audio";
pub const AUDIO_FEATURE_INTERVAL_MS: u64 = 100;

pub struct ProcessAudioFeatureAdapter;

impl GameAdapter for ProcessAudioFeatureAdapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            adapter_id: PROCESS_AUDIO_ADAPTER_ID.into(),
            game_id: PROCESS_AUDIO_GAME_ID.into(),
            protocol_versions: vec![EVENT_SCHEMA_VERSION],
        }
    }
}

/// Audio texture is scene context only. It cannot authorize controller output.
pub struct ProcessAudioNoHaptics;

impl GameEventHapticMapper for ProcessAudioNoHaptics {
    fn map_haptic(
        &self,
        _accepted: &AcceptedGameEvent,
    ) -> Option<crate::controller::game_event_runtime::HapticEventMapping> {
        None
    }
}

pub fn adapter_registration() -> (Arc<dyn GameAdapter>, Arc<dyn GameEventHapticMapper>) {
    (Arc::new(ProcessAudioFeatureAdapter), Arc::new(ProcessAudioNoHaptics))
}

/// One generic per-process audio session. The caller (a game/session adapter)
/// chooses when to start and stop it; this module does not assume any game.
pub struct ProcessAudioFeatureSession {
    process_id: u32,
    session_id: String,
    source_id: String,
    session_started_unix_ms: u64,
    capture: ProcessAudioCapture,
    sequence: u64,
    last_published_observed_at_ms: Option<u64>,
}

impl ProcessAudioFeatureSession {
    pub fn start(process_id: u32, process_started_at_100ns: u64) -> Result<Self, String> {
        let session_started_at = Instant::now();
        let session_started_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64;
        let (session_id, source_id) = process_audio_identity(
            process_id,
            process_started_at_100ns,
            session_started_unix_ms,
        );
        let capture = ProcessAudioCapture::start(process_id, process_started_at_100ns, session_started_at)?;
        Ok(Self {
            process_id,
            session_id,
            source_id,
            session_started_unix_ms,
            capture,
            sequence: 0,
            last_published_observed_at_ms: None,
        })
    }

    /// Drain all queued capture blocks, retain only the newest one and publish
    /// at most 10 Hz. A full capture queue is intentionally lossy, never blocking.
    pub fn publish_latest(
        &mut self,
        runtime: &GameEventRuntime,
        received_at_unix_ms: u64,
    ) -> Result<bool, String> {
        let mut latest: Option<CapturedAudioFeatures> = None;
        loop {
            match self.capture.try_recv() {
                Ok(Ok(captured)) => latest = Some(captured),
                Ok(Err(error)) => return Err(error),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return Err("Audio-Capture-Worker wurde unerwartet beendet.".into()),
            }
        }
        let Some(captured) = latest else { return Ok(false); };
        if self.last_published_observed_at_ms.is_some_and(|last|
            captured.observed_at_ms.saturating_sub(last) < AUDIO_FEATURE_INTERVAL_MS
        ) {
            return Ok(false);
        }

        self.sequence = self.sequence.saturating_add(1);
        let input = self.to_adapter_input(captured);
        runtime.ingest(PROCESS_AUDIO_ADAPTER_ID, input, received_at_unix_ms)
            .map_err(|reason| format!("Audio-Feature-Event wurde abgelehnt: {reason:?}"))?;
        self.last_published_observed_at_ms = Some(captured.observed_at_ms);
        Ok(true)
    }

    pub fn process_id(&self) -> u32 { self.process_id }

    pub fn stop(&mut self) {
        self.capture.stop();
    }

    fn to_adapter_input(&self, captured: CapturedAudioFeatures) -> AdapterInput {
        make_adapter_input(
            self.process_id,
            &self.session_id,
            &self.source_id,
            self.session_started_unix_ms,
            self.sequence,
            captured,
        )
    }
}

fn process_audio_identity(
    process_id: u32,
    process_started_at_100ns: u64,
    session_started_unix_ms: u64,
) -> (String, String) {
    (
        format!("audio-{process_id}-{process_started_at_100ns}-{session_started_unix_ms}"),
        format!("process-{process_id}-{process_started_at_100ns}"),
    )
}

fn make_adapter_input(
    process_id: u32,
    session_id: &str,
    source_id: &str,
    session_started_unix_ms: u64,
    sequence: u64,
    captured: CapturedAudioFeatures,
) -> AdapterInput {
    let features = captured.features;
    AdapterInput {
        event_id: Some(format!("audio-{process_id}-{session_id}-{sequence}")),
        source_id: source_id.into(),
        sequence: Some(sequence),
        occurred_at_unix_ms: Some(session_started_unix_ms.saturating_add(captured.observed_at_ms)),
        event_type: "audio.scene.features".into(),
        confidence: 1.0,
        context: EventContext {
            session_id: Some(session_id.into()),
            entity: Some(EventEntity {
                id: "audio-scene".into(),
                kind: "audio_scene".into(),
                scope: EntityScope::Scene,
            }),
        },
        payload: json!({
            "rms": features.rms,
            "peak": features.peak,
            "zeroCrossingRate": features.zero_crossing_rate,
            "spectralCentroidHz": features.spectral_centroid_hz,
            "dominantFrequencyHz": features.dominant_frequency_hz,
            "lowBandEnergy": features.low_band_energy,
            "midBandEnergy": features.mid_band_energy,
            "highBandEnergy": features.high_band_energy,
            "engineLikeConfidence": features.engine_like_confidence
        }),
    }
}

impl Drop for ProcessAudioFeatureSession {
    fn drop(&mut self) {
        self.capture.stop();
    }
}


/// Background publisher for a caller-authorized process audio session.
/// Capture and Event Core publication run away from the UI and HID workers.
pub struct ProcessAudioFeatureMonitor {
    stop: Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    terminal_error: Arc<std::sync::Mutex<Option<String>>>,
}

impl ProcessAudioFeatureMonitor {
    pub fn start(
        process_id: u32,
        process_started_at_100ns: u64,
        runtime: Arc<GameEventRuntime>,
    ) -> Result<Self, String> {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::thread;
        use std::time::Duration;

        let mut session = ProcessAudioFeatureSession::start(process_id, process_started_at_100ns)?;
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let terminal_error = Arc::new(std::sync::Mutex::new(None::<String>));
        let worker_error = Arc::clone(&terminal_error);
        let worker = thread::Builder::new()
            .name("process-audio-events".into())
            .spawn(move || {
                while !worker_stop.load(Ordering::Acquire) {
                    let now = SystemTime::now().duration_since(UNIX_EPOCH)
                        .unwrap_or_default().as_millis().min(u64::MAX as u128) as u64;
                    if let Err(error) = session.publish_latest(&runtime, now) {
                        if let Ok(mut terminal) = worker_error.lock() {
                            *terminal = Some(error.clone());
                        }
                        crate::diagnostics::record_async(
                            "process_audio",
                            &format!("publisher_stopped:{error}"),
                        );
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                session.stop();
            })
            .map_err(|error| format!("Audio-Feature-Publisher konnte nicht gestartet werden: {error}"))?;
        Ok(Self { stop, worker: Some(worker), terminal_error })
    }

    /// Returns whether the publisher thread is still active.
    pub fn is_running(&self) -> bool {
        self.worker.as_ref().is_some_and(|worker| !worker.is_finished())
    }

    /// Returns the terminal capture/publication error, if the session stopped unexpectedly.
    pub fn last_error(&self) -> Option<String> {
        self.terminal_error.lock().ok().and_then(|error| error.clone())
    }

    pub fn stop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for ProcessAudioFeatureMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn register_with_runtime(runtime: &GameEventRuntime) -> Result<(), &'static str> {
    let (adapter, mapper) = adapter_registration();
    runtime.register_adapter(adapter, SourceTrust::Unverified, mapper)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::audio_features::AudioFeatures;

    fn captured(observed_at_ms: u64) -> CapturedAudioFeatures {
        CapturedAudioFeatures {
            observed_at_ms,
            features: AudioFeatures {
                rms: 0.2,
                peak: 0.4,
                zero_crossing_rate: 0.1,
                spectral_centroid_hz: 600.0,
                dominant_frequency_hz: 440.0,
                low_band_energy: 0.6,
                mid_band_energy: 0.3,
                high_band_energy: 0.1,
                engine_like_confidence: 0.7,
            },
        }
    }

    #[test]
    fn reused_pid_gets_distinct_event_and_source_identity() {
        let first = process_audio_identity(42, 1234, 50_000);
        let second = process_audio_identity(42, 5678, 50_500);
        assert_ne!(first.0, second.0);
        assert_ne!(first.1, second.1);
    }

    #[test]
    fn audio_features_are_normalized_as_scene_observations_only() {
        let input = make_adapter_input(42, "audio-42-50000", "process-42", 50_000, 1, captured(250));
        assert_eq!(input.event_type, "audio.scene.features");
        assert_eq!(input.occurred_at_unix_ms, Some(50_250));
        assert_eq!(input.context.entity.as_ref().unwrap().scope, EntityScope::Scene);
        let rms = input.payload["rms"].as_f64().expect("rms should be numeric");
        assert!((rms - 0.2).abs() < 1e-6, "rms should preserve the captured feature value");
        assert!(input.payload.get("rawPcm").is_none());
    }

    #[test]
    fn audio_feature_observation_passes_event_core_without_haptic_submission() {
        let service = crate::controller::ControllerService::new()
            .expect("controller service should initialize");
        let runtime = GameEventRuntime::new(service);
        register_with_runtime(&runtime).expect("audio adapter should register");
        let input = make_adapter_input(
            42,
            "audio-42-50000",
            "process-42",
            50_000,
            1,
            captured(250),
        );
        let result = runtime.ingest(PROCESS_AUDIO_ADAPTER_ID, input, 50_300)
            .expect("audio scene event should pass Event Core");

        assert_eq!(result.accepted.event.event_type, "audio.scene.features");
        assert_eq!(result.accepted.event.quality.trust, SourceTrust::Unverified);
        assert_eq!(result.accepted.effective_confidence, SourceTrust::Unverified.baseline_confidence());
        assert!(!result.haptic_submitted);
        assert!(result.haptic_error.is_none());
    }

    #[test]
    fn audio_adapter_is_registered_as_unverified_and_never_maps_haptics() {
        let service = crate::controller::ControllerService::new()
            .expect("controller service should initialize");
        let runtime = GameEventRuntime::new(service);
        register_with_runtime(&runtime).expect("audio adapter should register");
        let mapper = ProcessAudioNoHaptics;
        let accepted = AcceptedGameEvent {
            event: crate::games::event_core::NormalizedGameEvent {
                schema_version: EVENT_SCHEMA_VERSION,
                event_id: None,
                game_id: PROCESS_AUDIO_GAME_ID.into(),
                adapter_id: PROCESS_AUDIO_ADAPTER_ID.into(),
                source_id: "process-42".into(),
                sequence: None,
                occurred_at_unix_ms: None,
                event_type: "audio.scene.features".into(),
                quality: crate::games::event_core::EventQuality {
                    confidence: 1.0,
                    trust: SourceTrust::Unverified,
                },
                context: EventContext::default(),
                payload: json!({}),
            },
            received_at_unix_ms: 50_000,
            effective_confidence: SourceTrust::Unverified.baseline_confidence(),
        };
        assert!(mapper.map_haptic(&accepted).is_none());
    }
}
