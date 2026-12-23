//! Runtime orchestration for the local FiveM telemetry pipeline.
//! Capture and inference are isolated from controller/HID workers. Audio is
//! intentionally scene-only until another supported source verifies self attribution.
use super::{
    audio_features::AudioFeatures,
    audio_source_attribution::VehicleAudioAttributor,
    process_audio::{CapturedAudioFeatures, ProcessAudioCapture},
    telemetry::{VehicleEstimate, VehicleStateEstimator},
    vehicle_attribution::{attribute_vehicle, VehicleAttribution, VehicleAttributionEvidence, VehicleEntityRole},
    adaptive_haptics::{calculate_adaptive_triggers, AdaptiveTriggerOutput},
    vehicle_learning::{LearningRole, VehicleLearningStores, VehicleMatch},
    vehicle_scene::{VehicleObservation, VehicleObservationSource, VehicleSceneRegistry, VehicleSceneSnapshot, VehicleTrackRole},
    telemetry_fusion::{fuse_vehicle_telemetry, EntityScope, FusedVehicleTelemetry, TelemetrySample, TelemetrySource},
};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static NEXT_FIVEM_SESSION_ID: AtomicU64 = AtomicU64::new(1);

struct ActiveSession {
    session_id: u64,
    process_id: u32,
    started_at: Instant,
    capture: ProcessAudioCapture,
    estimator: VehicleStateEstimator,
    scene: VehicleSceneRegistry,
    latest_features: Option<AudioFeatures>,
    native_samples: std::collections::VecDeque<TelemetrySample>,
    // One fresh OCR observation per snapshot; never accumulate duplicate HUD frames.
    hud_sample: Option<TelemetrySample>,
    // Throttle OCR ingress and allow only one frame to be processed at a time.
    last_hud_ocr_at_ms: Option<u64>,
    hud_ocr_in_flight: bool,
    latest_vehicle_model_hash: Option<i32>,
    latest_engine_rev_ratio: Option<f32>,
    engine_rev_samples: std::collections::VecDeque<(u64, f32)>,
    audio_attributor: VehicleAudioAttributor,
    audio_capture_ended: bool,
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
    pub scene: VehicleSceneSnapshot,
    pub vehicle_model: Option<String>,
    pub vehicle_model_hash: Option<i32>,
    pub vehicle_reference_found: bool,
    pub adaptive_triggers: Option<AdaptiveTriggerOutput>,
    pub self_learning_authorized: bool,
    pub self_audio_source_correlated: bool,
    pub last_error: Option<String>,
}

#[derive(Clone, Default)]
pub struct FiveMTelemetryRuntime {
    session: Arc<Mutex<Option<ActiveSession>>>,
    learning: Arc<Mutex<VehicleLearningStores>>,
}

fn make_hud_sample(
    observed_at_ms: u64,
    confidence: f32,
    speed_kmh: Option<f32>,
    rpm: Option<f32>,
    gear: Option<i8>,
) -> Option<TelemetrySample> {
    if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence)
        || (speed_kmh.is_none() && rpm.is_none() && gear.is_none())
        || speed_kmh.is_some_and(|v| !v.is_finite() || !(0.0..=600.0).contains(&v))
        || rpm.is_some_and(|v| !v.is_finite() || !(0.0..=30_000.0).contains(&v))
        || gear.is_some_and(|v| !(-1..=16).contains(&v))
    { return None; }
    Some(TelemetrySample {
        source: TelemetrySource::HudOcr, scope: EntityScope::SelfVehicle,
        observed_at_ms, confidence, speed_kmh, rpm, throttle: None, brake: None,
        gear, engine_activity: None,
    })
}

fn now_ms(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn empty_snapshot(status: super::telemetry_fusion::FusionStatus) -> FiveMTelemetrySnapshot {
    FiveMTelemetrySnapshot {
        running: false,
        process_id: None,
        estimate: VehicleEstimate::stale(0, None),
        vehicle_match: None,
        attribution: VehicleAttribution::stale(0, 0),
        fused_telemetry: FusedVehicleTelemetry::empty(0, status),
        scene: VehicleSceneSnapshot::default(),
        vehicle_model: None,
        vehicle_model_hash: None,
        vehicle_reference_found: false,
        adaptive_triggers: None,
        self_learning_authorized: false,
        self_audio_source_correlated: false,
        last_error: None,
    }
}

impl FiveMTelemetryRuntime {
    pub fn start(&self, process_id: u32) -> Result<(), String> {
        if process_id == 0 { return Err("Ungültige FiveM-Prozess-ID.".into()); }
        let mut slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        if slot.as_ref().is_some_and(|session| session.process_id == process_id) { return Ok(()); }
        *slot = None;
        let started_at = Instant::now();
        let capture = ProcessAudioCapture::start(process_id, started_at)?;
        *slot = Some(ActiveSession {
            session_id: NEXT_FIVEM_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            process_id,
            started_at,
            capture,
            estimator: VehicleStateEstimator::default(),
            scene: VehicleSceneRegistry::default(),
            latest_features: None,
            native_samples: std::collections::VecDeque::with_capacity(16),
            hud_sample: None,
            last_hud_ocr_at_ms: None,
            hud_ocr_in_flight: false,
            latest_vehicle_model_hash: None,
            latest_engine_rev_ratio: None,
            engine_rev_samples: std::collections::VecDeque::with_capacity(16),
            audio_attributor: VehicleAudioAttributor::default(),
            audio_capture_ended: false,
            last_error: None,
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
            return Ok(empty_snapshot(super::telemetry_fusion::FusionStatus::Unattributed));
        };
        let timestamp = now_ms(session.started_at);
        // Process audio is supplemental. If WASAPI cannot initialize or later
        // stops, keep the FiveM adapter session alive so authoritative vehicle
        // telemetry and safe adaptive triggers continue to work independently.
        if !session.audio_capture_ended {
            loop {
                match session.capture.try_recv() {
                    Ok(Ok(captured)) => {
                        let features = captured.features;
                        session.estimator.ingest(features, captured.observed_at_ms);
                        session.latest_features = Some(features);
                        // Pair each unique audio block with the nearest native RPM
                        // sample in a narrow time window. Never reuse one RPM tick.
                        if let Some((native_at, ratio)) = session.engine_rev_samples.iter()
                            .min_by_key(|(native_at, _)| native_at.abs_diff(captured.observed_at_ms))
                            .copied()
                            .filter(|(native_at, _)| native_at.abs_diff(captured.observed_at_ms) <= 150)
                        {
                            session.audio_attributor.observe(
                                ratio, features, captured.observed_at_ms, native_at,
                            );
                        }
                    }
                    Ok(Err(error)) => {
                        session.last_error = Some(format!("Optionale FiveM-Audioanalyse deaktiviert: {error}"));
                        session.audio_capture_ended = true;
                        session.audio_attributor.reset();
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        session.last_error.get_or_insert_with(|| "Optionale FiveM-Audioanalyse wurde beendet; Fahrzeugtelemetrie bleibt aktiv.".into());
                        session.audio_capture_ended = true;
                        session.audio_attributor.reset();
                        break;
                    }
                }
            }
        }

        let self_audio_source_correlated = session.audio_attributor.confirms_player_engine(timestamp);
        let estimate = session.estimator.latest_or_stale(timestamp);
        // A process-loopback stream is one mixed scene; never manufacture
        // per-vehicle identities from one combined audio signal.
        if estimate.valid {
            session.scene.observe(VehicleObservation {
                source_key: "fivem-process-audio-mix".into(),
                source: VehicleObservationSource::MixedProcessAudio,
                role: VehicleTrackRole::MixedScene,
                confidence: estimate.confidence.min(0.65),
                observed_at_ms: timestamp.saturating_sub(estimate.sample_age_ms),
                model_key: None,
            }, timestamp);
        }

        let audio_attribution = if estimate.valid {
            attribute_vehicle(VehicleAttributionEvidence {
                local_vehicle_context_confidence: None,
                hud_self_vehicle_confidence: None,
                audio_self_continuity_confidence: Some(estimate.confidence.min(0.65)),
                ambient_pass_by_confidence: None,
                competing_vehicle_sources: 0,
                observed_at_ms: timestamp.saturating_sub(estimate.sample_age_ms),
            }, timestamp)
        } else {
            VehicleAttribution::stale(timestamp, timestamp.saturating_sub(estimate.sample_age_ms))
        };

        let fresh_hud = session.hud_sample.filter(|sample|
            timestamp.saturating_sub(sample.observed_at_ms) <= 750);
        let attribution = if let Some(native) = session.native_samples.back().filter(|sample|
            timestamp.saturating_sub(sample.observed_at_ms) <= 750) {
            attribute_vehicle(VehicleAttributionEvidence {
                local_vehicle_context_confidence: Some(native.confidence),
                hud_self_vehicle_confidence: fresh_hud.map(|sample| sample.confidence),
                audio_self_continuity_confidence: None,
                ambient_pass_by_confidence: None,
                competing_vehicle_sources: 0,
                observed_at_ms: native.observed_at_ms,
            }, timestamp)
        } else if let Some(hud) = fresh_hud {
            attribute_vehicle(VehicleAttributionEvidence {
                local_vehicle_context_confidence: None,
                hud_self_vehicle_confidence: Some(hud.confidence),
                audio_self_continuity_confidence: if self_audio_source_correlated {
                    Some(estimate.confidence.min(0.65))
                } else { None },
                ambient_pass_by_confidence: None,
                competing_vehicle_sources: 0,
                observed_at_ms: hud.observed_at_ms,
            }, timestamp)
        } else { audio_attribution };

        // Fusion evaluates one latest sample per independent source. Historical
        // self samples stay in the bounded queue for diagnostics, never as duplicate
        // simultaneous source observations (which correctly fail closed).
        let mut samples: Vec<TelemetrySample> = session.native_samples.back()
            .filter(|sample| timestamp.saturating_sub(sample.observed_at_ms) <= 750)
            .copied().into_iter().collect();
        if estimate.valid {
            samples.push(TelemetrySample {
                source: TelemetrySource::ProcessAudio,
                scope: EntityScope::Scene,
                observed_at_ms: timestamp.saturating_sub(estimate.sample_age_ms),
                confidence: estimate.confidence.min(0.65),
                speed_kmh: None,
                rpm: None,
                throttle: None,
                brake: None,
                gear: None,
                engine_activity: Some(estimate.engine_activity),
            });
        }
        if let Some(hud) = fresh_hud { samples.push(hud); }
        let fused_telemetry = fuse_vehicle_telemetry(&samples, timestamp);

        // Matching is informational only until an explicit, fresh self source
        // agrees with the fusion gate. It cannot grant an attribution by itself.
        let candidate_match = if estimate.valid && self_audio_source_correlated {
            session.audio_attributor.confirmed_features(timestamp).and_then(|features| {
                self.learning.lock().ok().map(|stores| stores.classify(LearningRole::SelfVehicle, features))
            })
        } else { None };
        // A validated adapter event carries explicit local-player vehicle context.
        // Bridge samples are accepted only from source=fivem and are refreshed by
        // the adapter heartbeat. Revoke their authority when the last event goes stale.
        let native_fresh = session.native_samples.back().is_some_and(|sample|
            timestamp.saturating_sub(sample.observed_at_ms) <= 750);
        if !native_fresh {
            // Do not leave a stale self-vehicle marker visible after the adapter
            // heartbeat has expired; haptics were already gated by freshness.
            session.scene.remove_source("fivem-local-player-vehicle");
        }
        let self_learning_authorized = native_fresh
            && attribution.role == VehicleEntityRole::SelfVehicle
            && attribution.confidence >= 0.80
            && attribution.may_update_self_profile
            && fused_telemetry.may_drive_self_haptics;
        let vehicle_match = if self_learning_authorized { candidate_match } else { None };
        let scene = session.scene.snapshot(timestamp);
        // Model identity is live telemetry, not a persistent assertion. Hide it
        // as soon as the driver heartbeat becomes stale.
        let vehicle_model_hash = if native_fresh { session.latest_vehicle_model_hash } else { None };
        let vehicle_reference = vehicle_model_hash.and_then(|hash| {
            super::vehicle_reference::lookup_reference_by_hash(hash, super::vehicle_reference::GameEdition::Legacy)
        });
        let vehicle_model = vehicle_reference.as_ref().map(|reference| reference.model_name.clone());
        let vehicle_reference_found = vehicle_reference.is_some();
        let adaptive_triggers = if self_learning_authorized {
            session.native_samples.back().filter(|sample|
                timestamp.saturating_sub(sample.observed_at_ms) <= 750
            ).and_then(|sample| calculate_adaptive_triggers(
                sample.throttle.unwrap_or(0.0),
                sample.brake.unwrap_or(0.0),
                sample.speed_kmh,
                session.latest_engine_rev_ratio,
                sample.gear,
                vehicle_reference.as_ref().and_then(|reference| reference.handling.as_ref()),
            ))
        } else { None };

        Ok(FiveMTelemetrySnapshot {
            running: true,
            process_id: Some(session.process_id),
            estimate,
            vehicle_match,
            attribution,
            fused_telemetry,
            scene,
            vehicle_model,
            vehicle_model_hash,
            vehicle_reference_found,
            adaptive_triggers,
            self_learning_authorized,
            self_audio_source_correlated,
            last_error: session.last_error.clone(),
        })
    }


    /// Accept one already schema-validated event from the loopback bridge.
    /// The bridge never writes to the HID input path; samples are consumed by
    /// snapshot fusion on the telemetry/UI worker.
    pub fn ingest_bridge_vehicle_state(
        &self,
        source: String,
        throttle: f32,
        brake: f32,
        speed_kmh: Option<f32>,
        rpm: Option<f32>,
        gear: Option<i8>,
        vehicle_model_hash: Option<i32>,
        engine_rev_ratio: Option<f32>,
        is_driver: bool,
        seated_vehicle: bool,
    ) {
        let Ok(mut slot) = self.session.lock() else { return; };
        let Some(session) = slot.as_mut() else { return; };
        if source != "fivem" || !throttle.is_finite() || !brake.is_finite()
            || !(0.0..=1.0).contains(&throttle) || !(0.0..=1.0).contains(&brake)
            || speed_kmh.is_some_and(|v| !v.is_finite() || !(0.0..=600.0).contains(&v))
            || rpm.is_some_and(|v| !v.is_finite() || !(0.0..=30_000.0).contains(&v))
            || gear.is_some_and(|v| !(-1..=16).contains(&v))
            || engine_rev_ratio.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
            {
            return;
        }
        let observed_at_ms = now_ms(session.started_at);
        if !is_driver {
            // Revoke the previous driver's self authority immediately on any
            // seat change or exit; no stale sample may keep trigger output alive.
            session.native_samples.clear();
            session.hud_sample = None;
            session.latest_vehicle_model_hash = None;
            session.latest_engine_rev_ratio = None;
            session.engine_rev_samples.clear();
            session.audio_attributor.reset();
            session.scene.remove_source("fivem-local-player-vehicle");
            session.scene.remove_source("fivem-local-occupied-vehicle");
            // A passenger seat confirms only occupied-scene presence. Do not
            // attach player pedals or a self-model identity to this observation.
            if seated_vehicle {
                session.scene.observe(VehicleObservation {
                    source_key: "fivem-local-occupied-vehicle".into(),
                    source: VehicleObservationSource::NativeGameTelemetry,
                    role: VehicleTrackRole::AmbientVehicle,
                    confidence: 0.99,
                    observed_at_ms,
                    model_key: None,
                }, observed_at_ms);
            }
            return;
        }
        session.scene.remove_source("fivem-local-occupied-vehicle");
        let sample = TelemetrySample {
            source: TelemetrySource::NativeGame,
            scope: EntityScope::SelfVehicle,
            observed_at_ms,
            confidence: 0.99,
            speed_kmh,
            rpm,
            throttle: Some(throttle),
            brake: Some(brake),
            gear,
            engine_activity: None,
        };
        if session.native_samples.len() == 16 { session.native_samples.pop_front(); }
        session.native_samples.push_back(sample);
        session.latest_vehicle_model_hash = vehicle_model_hash;
        session.latest_engine_rev_ratio = engine_rev_ratio;
        if let Some(ratio) = engine_rev_ratio {
            if session.engine_rev_samples.len() == 16 { session.engine_rev_samples.pop_front(); }
            session.engine_rev_samples.push_back((observed_at_ms, ratio));
        } else {
            // Missing RPM invalidates the acoustic pairing immediately; never
            // keep using a previous engine-speed sample as if it were current.
            session.engine_rev_samples.clear();
            session.audio_attributor.reset();
        }
        session.scene.observe(VehicleObservation {
            source_key: "fivem-local-player-vehicle".into(),
            source: VehicleObservationSource::NativeGameTelemetry,
            role: VehicleTrackRole::SelfVehicle,
            confidence: 0.99,
            observed_at_ms,
            model_key: vehicle_model_hash.map(|hash| format!("{:08X}", hash as u32)),
        }, observed_at_ms);
    }

    /// Reserve a bounded OCR frame slot before doing image work.
    /// This limits the pipeline to 5 FPS and refuses frames without an active FiveM session.
    pub fn begin_hud_ocr_frame(&self) -> Option<u64> {
        let Ok(mut slot) = self.session.lock() else { return None; };
        let Some(session) = slot.as_mut() else { return None; };
        let timestamp = now_ms(session.started_at);
        if session.hud_ocr_in_flight
            || session.last_hud_ocr_at_ms.is_some_and(|last| timestamp.saturating_sub(last) < 200)
        {
            return None;
        }
        session.last_hud_ocr_at_ms = Some(timestamp);
        session.hud_ocr_in_flight = true;
        Some(session.session_id)
    }

    /// Release the single OCR worker slot only for the session that reserved it.
    pub fn finish_hud_ocr_frame(&self, session_id: u64) {
        if let Ok(mut slot) = self.session.lock() {
            if let Some(session) = slot.as_mut().filter(|session| session.session_id == session_id) {
                session.hud_ocr_in_flight = false;
            }
        }
    }

    /// Accept one OCR observation from a locally verified FiveM HUD crop.
    /// OCR never supplies pedals, model identity, or haptic authorization.
    /// The single latest sample is bounded and expires after 750 ms in fusion.
    pub fn ingest_hud_vehicle_state(
        &self, session_id: u64, confidence: f32, speed_kmh: Option<f32>, rpm: Option<f32>, gear: Option<i8>,
    ) -> bool {
        let Ok(mut slot) = self.session.lock() else { return false; };
        let Some(session) = slot.as_mut().filter(|session| session.session_id == session_id) else { return false; };
        let observed_at_ms = now_ms(session.started_at);
        let Some(sample) = make_hud_sample(observed_at_ms, confidence, speed_kmh, rpm, gear) else {
            return false;
        };
        session.hud_sample = Some(sample);
        true
    }

    pub fn label_current_vehicle(&self, label: &str) -> Result<VehicleLearningStores, String> {
        let features = {
            let slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
            let session = slot.as_ref().ok_or("Keine aktive FiveM-Telemetrie.")?;
            let timestamp = now_ms(session.started_at);
            let self_vehicle_fresh = session.native_samples.back().is_some_and(|sample|
                timestamp.saturating_sub(sample.observed_at_ms) <= 750);
            if !self_vehicle_fresh {
                return Err("Fahrzeuglernen pausiert: Es liegt keine frische, bestätigte lokale Fahrzeugquelle vor.".into());
            }
            session.audio_attributor.confirmed_features(timestamp).ok_or(
                "Fahrzeuglernen pausiert: Der Motorsound korreliert noch nicht zuverlässig genug mit der lokalen Motor-Drehzahl. Bitte erst bei wechselnder Drehzahl eine längere Messung abwarten. Kein Trainingssample wurde gespeichert."
            )?
        };

        let mut stores = self.learning.lock().map_err(|_| "Lernprofil-Sperre beschädigt.".to_owned())?;
        stores.label(LearningRole::SelfVehicle, label, features)
            .map_err(str::to_owned)?;
        Ok(stores.clone())
    }


    pub fn label_ambient_vehicle(&self, label: &str) -> Result<VehicleLearningStores, String> {
        let slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        let session = slot.as_ref().ok_or("Keine aktive FiveM-Telemetrie.")?;
        let timestamp = now_ms(session.started_at);
        let features = session.latest_features.ok_or("Für das Fahrzeuglernen liegt noch kein gültiges Audio-Feature-Sample vor.")?;
        // The current single process-loopback stream is a mixed scene. Without
        // source separation, ambient labels would falsely claim one passing car.
        let _ = (label, timestamp);
        Err("Ambient-Lernen pausiert: Der aktuelle FiveM-Audio-Mix trennt vorbeifahrende Fahrzeuge nicht zuverlässig. Kein Sample wurde einem Ambient-Profil zugeordnet.".into())
    }

    pub fn set_learning_store(&self, store: VehicleLearningStores) -> Result<(), String> {
        let mut learning = self.learning.lock().map_err(|_| "Lernprofil-Sperre beschädigt.".to_owned())?;
        *learning = store;
        Ok(())
    }

    pub fn learning_store(&self) -> Result<VehicleLearningStores, String> {
        self.learning.lock().map_err(|_| "Lernprofil-Sperre beschädigt.".to_owned()).map(|store| store.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_observations_are_read_only_vehicle_context_without_pedals() {
        let sample = make_hud_sample(100, 0.91, Some(72.0), Some(2_800.0), Some(3)).unwrap();
        assert_eq!(sample.source, TelemetrySource::HudOcr);
        assert_eq!(sample.scope, EntityScope::SelfVehicle);
        assert_eq!(sample.speed_kmh, Some(72.0));
        assert_eq!(sample.rpm, Some(2_800.0));
        assert_eq!(sample.gear, Some(3));
        assert_eq!(sample.throttle, None);
        assert_eq!(sample.brake, None);
    }

    #[test]
    fn hud_ocr_frame_rate_limit_requires_active_session() {
        let runtime = FiveMTelemetryRuntime::default();
        assert_eq!(runtime.begin_hud_ocr_frame(), None);
    }

    #[test]
    fn invalid_or_empty_hud_observations_are_rejected() {
        assert!(make_hud_sample(100, f32::NAN, Some(72.0), None, None).is_none());
        assert!(make_hud_sample(100, 0.9, Some(900.0), None, None).is_none());
        assert!(make_hud_sample(100, 0.9, None, None, None).is_none());
        assert!(make_hud_sample(100, 0.9, None, None, Some(99)).is_none());
    }

    #[test]
    fn empty_state_never_authorizes_self_learning_or_haptics() {
        let snapshot = empty_snapshot(super::super::telemetry_fusion::FusionStatus::Unattributed);
        assert!(!snapshot.self_learning_authorized);
        assert!(!snapshot.fused_telemetry.may_drive_self_haptics);
        assert_eq!(snapshot.attribution.role, VehicleEntityRole::Unattributed);
        assert!(snapshot.scene.tracks.is_empty());
    }
}
