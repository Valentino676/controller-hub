//! Runtime orchestration for the local FiveM telemetry prototype.
//! Capture and inference are isolated from the controller/HID workers.
use super::{
    audio_features::AudioFeatures,
    process_audio::ProcessAudioCapture,
    telemetry::{VehicleEstimate, VehicleStateEstimator},
    vehicle_attribution::{attribute_vehicle, VehicleAttribution, VehicleAttributionEvidence},
    vehicle_learning::{VehicleLearningStore, VehicleMatch},
    telemetry_fusion::{fuse_vehicle_telemetry, EntityScope, FusedVehicleTelemetry, TelemetrySample, TelemetrySource},
};
use serde::Serialize;
use std::sync::Mutex;
use std::time::Instant;

struct ActiveSession {
    process_id: u32,
    started_at: Instant,
    capture: ProcessAudioCapture,
    estimator: VehicleStateEstimator,
    latest_features: Option<AudioFeatures>,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiveMTelemetrySnapshot {
    pub running: bool,
    pub process_id: Option<u32>,
    pub estimate: VehicleEstimate,
    pub vehicle_match: Option<VehicleMatch>,
    pub attribution: VehicleAttribution,
    pub fused_telemetry: FusedVehicleTelemetry,
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct FiveMTelemetryRuntime {
    session: Mutex<Option<ActiveSession>>,
    learning: Mutex<VehicleLearningStore>,
}

impl FiveMTelemetryRuntime {
    pub fn start(&self, process_id: u32) -> Result<(), String> {
        if process_id == 0 { return Err("Ungültige FiveM-Prozess-ID.".into()); }
        let mut slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        if slot.as_ref().is_some_and(|s| s.process_id == process_id) { return Ok(()); }
        *slot = None;
        let capture = ProcessAudioCapture::start(process_id)?;
        *slot = Some(ActiveSession {
            process_id, started_at: Instant::now(), capture,
            estimator: VehicleStateEstimator::default(), latest_features: None, last_error: None,
        });
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        let mut slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        *slot = None;
        Ok(())
    }

    pub fn snapshot(&self) -> Result<FiveMTelemetrySnapshot, String> {
        let mut slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        let Some(session) = slot.as_mut() else {
            return Ok(FiveMTelemetrySnapshot {
                running: false, process_id: None,
                estimate: VehicleEstimate::stale(0, None), vehicle_match: None,
                attribution: VehicleAttribution::stale(0, 0),
                fused_telemetry: FusedVehicleTelemetry::empty(0, super::telemetry_fusion::FusionStatus::Unattributed),
                last_error: None,
            });
        };
        let now_ms = session.started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let mut capture_ended = false;
        loop {
            match session.capture.try_recv() {
                Ok(Ok(features)) => {
                    session.estimator.ingest(features, now_ms);
                    session.latest_features = Some(features);
                }
                Ok(Err(error)) => {
                    session.last_error = Some(error);
                    capture_ended = true;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    session.last_error.get_or_insert_with(|| "Audio-Capture wurde unerwartet beendet.".into());
                    capture_ended = true;
                    break;
                }
            }
        }
        if capture_ended {
            let mut ended = slot.take().expect("active session was checked above");
            ended.capture.stop();
            return Ok(FiveMTelemetrySnapshot {
                running: false,
                process_id: None,
                estimate: VehicleEstimate::stale(now_ms, None),
                vehicle_match: None,
                attribution: VehicleAttribution::stale(now_ms, now_ms),
                fused_telemetry: FusedVehicleTelemetry::empty(now_ms, super::telemetry_fusion::FusionStatus::Stale),
                last_error: ended.last_error,
            });
        }
        let estimate = session.estimator.latest_or_stale(now_ms);
        // Process-loopback audio is a mixed scene feed. It does not identify
        // which audible vehicle belongs to the local player, so never promote
        // this estimate to self-vehicle telemetry without later corroboration.
        let attribution = if estimate.valid {
            attribute_vehicle(VehicleAttributionEvidence {
                local_vehicle_context_confidence: None,
                hud_self_vehicle_confidence: None,
                audio_self_continuity_confidence: None,
                ambient_pass_by_confidence: None,
                competing_vehicle_sources: 0,
                observed_at_ms: now_ms,
            }, now_ms)
        } else {
            VehicleAttribution::stale(now_ms, now_ms.saturating_sub(estimate.sample_age_ms))
        };
        // Feed process-loopback output into the common fusion contract as
        // scene-level fallback only. It intentionally contains no driving
        // controls and cannot authorize self-vehicle haptics.
        let audio_samples = if estimate.valid {
            vec![TelemetrySample {
                source: TelemetrySource::ProcessAudio,
                scope: EntityScope::Scene,
                observed_at_ms: now_ms.saturating_sub(estimate.sample_age_ms),
                confidence: estimate.confidence,
                speed_kmh: None,
                rpm: None,
                throttle: None,
                brake: None,
                gear: None,
                engine_activity: Some(estimate.engine_activity),
            }]
        } else {
            Vec::new()
        };
        let fused_telemetry = fuse_vehicle_telemetry(&audio_samples, now_ms);
        let vehicle_match = session.latest_features.and_then(|f| {
            self.learning.lock().ok().map(|store| store.classify(f))
        });
        Ok(FiveMTelemetrySnapshot {
            running: true, process_id: Some(session.process_id), estimate,
            vehicle_match, attribution, fused_telemetry, last_error: session.last_error.clone(),
        })
    }

    pub fn label_current_vehicle(&self, _label: &str) -> Result<VehicleLearningStore, String> {
        let slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        let session = slot.as_ref().ok_or("Keine aktive FiveM-Telemetrie.")?;
        let now_ms = session.started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
        if !session.estimator.latest_or_stale(now_ms).valid {
            return Err("Keine frische und gültige Motor-Telemetrie für die Fahrzeugkalibrierung vorhanden.".into());
        }
        // The current FiveM process-loopback stream is a mixed scene. Until a
        // supported local-vehicle context or corroborated HUD/source track is
        // available, audio samples must not enter the player's vehicle profile.
        Err("Fahrzeuglernen pausiert: Das eigene Fahrzeug konnte noch nicht sicher zugeordnet werden. Gemischtes FiveM-Audio wird nicht dem eigenen Profil hinzugefügt.".into())
    }

    pub fn set_learning_store(&self, store: VehicleLearningStore) -> Result<(), String> {
        let mut learning = self.learning.lock().map_err(|_| "Lernprofil-Sperre beschädigt.".to_owned())?;
        *learning = store;
        Ok(())
    }

    pub fn learning_store(&self) -> Result<VehicleLearningStore, String> {
        self.learning.lock().map_err(|_| "Lernprofil-Sperre beschädigt.".to_owned()).map(|s| s.clone())
    }
}
