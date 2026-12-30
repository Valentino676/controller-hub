//! Runtime orchestration for the local FiveM telemetry pipeline.
//! Capture and inference are isolated from controller/HID workers. Audio is
//! intentionally scene-only until another supported source verifies self attribution.
use super::{
    audio_features::AudioFeatures,
    audio_source_attribution::VehicleAudioAttributor,
    process_audio::ProcessAudioCapture,
    telemetry::{VehicleEstimate, VehicleStateEstimator},
    vehicle_attribution::{attribute_vehicle, VehicleAttribution, VehicleAttributionEvidence, VehicleEntityRole},
    adaptive_haptics::{calculate_adaptive_triggers, AdaptiveTriggerOutput},
    vehicle_learning::{LearningRole, VehicleLearningStores, VehicleMatch},
    vehicle_scene::{VehicleObservation, VehicleObservationSource, VehicleSceneRegistry, VehicleSceneSnapshot, VehicleTrackRole},
    telemetry_fusion::{fuse_vehicle_telemetry, EntityScope, FusedVehicleTelemetry, TelemetrySample, TelemetrySource},
};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::Instant;

struct ActiveSession {
    process_id: u32,
    process_started_at_100ns: u64,
    started_at: Instant,
    capture: Option<ProcessAudioCapture>,
    audio_capture_allowed: bool,
    estimator: VehicleStateEstimator,
    scene: VehicleSceneRegistry,
    latest_features: Option<AudioFeatures>,
    native_samples: std::collections::VecDeque<TelemetrySample>,
    hud_sample: Option<TelemetrySample>,
    hud_last_capture_at_ms: Option<u64>,
    hud_capture_in_flight: bool,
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

#[derive(Clone)]
pub struct FiveMTelemetryRuntime {
    session: Arc<Mutex<Option<ActiveSession>>>,
    learning: Arc<Mutex<VehicleLearningStores>>,
    reference_edition: Arc<Mutex<crate::games::vehicle_reference::GameEdition>>,
}

impl Default for FiveMTelemetryRuntime {
    fn default() -> Self {
        Self {
            session: Arc::new(Mutex::new(None)),
            learning: Arc::new(Mutex::new(VehicleLearningStores::default())),
            reference_edition: Arc::new(Mutex::new(crate::games::vehicle_reference::GameEdition::Legacy)),
        }
    }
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
    pub fn start(&self, process_id: u32, process_started_at_100ns: u64, audio_capture_allowed: bool) -> Result<(), String> {
        if process_id == 0 { return Err("Ungültige FiveM-Prozess-ID.".into()); }
        let previous_session = {
            let mut slot = self.session.lock()
                .map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
            if slot.as_ref().is_some_and(|session| session.process_id == process_id && session.process_started_at_100ns == process_started_at_100ns) {
                drop(slot);
                return self.set_audio_capture_consent(audio_capture_allowed);
            }
            slot.replace(ActiveSession {
                process_id,
                process_started_at_100ns,
                started_at: Instant::now(),
                capture: None,
                audio_capture_allowed: false,
                estimator: VehicleStateEstimator::default(),
                scene: VehicleSceneRegistry::default(),
                latest_features: None,
                native_samples: std::collections::VecDeque::with_capacity(16),
                hud_sample: None,
                hud_last_capture_at_ms: None,
                hud_capture_in_flight: false,
                latest_vehicle_model_hash: None,
                latest_engine_rev_ratio: None,
                engine_rev_samples: std::collections::VecDeque::with_capacity(16),
                audio_attributor: VehicleAudioAttributor::default(),
                audio_capture_ended: true,
                last_error: None,
            })
        };
        // Replacing a session can release its final shared WASAPI subscription.
        // Join that worker only after the telemetry lock has been released.
        drop(previous_session);

        if audio_capture_allowed {
            self.set_audio_capture_consent(true)?;
        }
        Ok(())
    }

    /// Apply the explicit per-profile audio consent to an active FiveM session.
    /// Capture startup and shutdown happen outside the telemetry-session lock,
    /// so native bridge events never wait for WASAPI initialization or teardown.
    pub fn set_audio_capture_consent(&self, enabled: bool) -> Result<(), String> {
        if !enabled {
            let capture_to_drop = {
                let mut slot = self.session.lock()
                    .map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
                let Some(session) = slot.as_mut() else { return Ok(()); };
                session.audio_capture_allowed = false;
                session.audio_capture_ended = true;
                session.estimator.reset();
                session.latest_features = None;
                session.engine_rev_samples.clear();
                session.latest_engine_rev_ratio = None;
                session.audio_attributor.reset();
                session.scene.remove_source("fivem-process-audio-mix");
                session.capture.take()
            };
            drop(capture_to_drop);
            return Ok(());
        }

        let (process_id, process_started_at_100ns, started_at, stale_capture) = {
            let mut slot = self.session.lock()
                .map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
            let Some(session) = slot.as_mut() else { return Ok(()); };
            session.audio_capture_allowed = true;
            if session.capture.is_some() && !session.audio_capture_ended {
                return Ok(());
            }
            session.audio_capture_ended = true;
            (
                session.process_id,
                session.process_started_at_100ns,
                session.started_at,
                session.capture.take(),
            )
        };
        // A previous stream may have failed while its consumer handle remained.
        // Release that stale subscription before attempting a fresh capture.
        drop(stale_capture);

        match ProcessAudioCapture::start(process_id, process_started_at_100ns, started_at) {
            Ok(capture) => {
                let mut slot = self.session.lock()
                    .map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
                if let Some(session) = slot.as_mut().filter(|session|
                    session.process_id == process_id
                        && session.process_started_at_100ns == process_started_at_100ns
                        && session.started_at == started_at
                        && session.audio_capture_allowed
                        && session.capture.is_none()
                ) {
                    session.capture = Some(capture);
                    session.audio_capture_ended = false;
                    session.last_error = None;
                }
                // If consent was revoked or the session changed while WASAPI
                // initialized, dropping this handle releases the unused subscription.
            }
            Err(error) => {
                let mut slot = self.session.lock()
                    .map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
                if let Some(session) = slot.as_mut().filter(|session|
                    session.process_id == process_id
                        && session.started_at == started_at
                        && session.audio_capture_allowed
                ) {
                    session.audio_capture_ended = true;
                    session.last_error = Some(format!("Optionale FiveM-Audioanalyse konnte nicht gestartet werden: {error}"));
                }
                crate::diagnostics::record(
                    "fivem_telemetry",
                    &format!("audio_capture_start_failed:{}", error),
                );
            }
        }
        Ok(())
    }

    /// Verify that a bridge peer belongs to the exact active FiveM process
    /// instance. PID equality alone is insufficient because Windows can reuse PIDs.
    pub fn matches_process_identity(&self, process_id: u32, process_started_at_100ns: u64) -> bool {
        let Ok(slot) = self.session.lock() else { return false; };
        slot.as_ref().is_some_and(|session| {
            session.process_id == process_id
                && session.process_started_at_100ns == process_started_at_100ns
        })
    }

    pub fn stop(&self) -> Result<(), String> {
        // Take ownership while holding the state lock, then release the lock
        // before dropping ActiveSession. Its audio capture subscription may
        // join the shared WASAPI worker, which must never stall bridge readers.
        let session_to_drop = {
            let mut slot = self.session.lock()
                .map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
            slot.take()
        };
        drop(session_to_drop);
        Ok(())
    }

    pub fn set_reference_edition(&self, edition: crate::games::vehicle_reference::GameEdition) -> Result<(), String> {
        *self.reference_edition.lock()
            .map_err(|_| "GTA-Editionsauswahl-Sperre beschädigt.".to_owned())? = edition;
        Ok(())
    }

    pub fn reference_edition(&self) -> Result<crate::games::vehicle_reference::GameEdition, String> {
        self.reference_edition.lock()
            .map(|edition| *edition)
            .map_err(|_| "GTA-Editionsauswahl-Sperre beschädigt.".to_owned())
    }

    pub fn snapshot(&self) -> Result<FiveMTelemetrySnapshot, String> {
        let reference_edition = self.reference_edition()?;
        let mut slot = self.session.lock().map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        let Some(session) = slot.as_mut() else {
            return Ok(empty_snapshot(super::telemetry_fusion::FusionStatus::Unattributed));
        };
        let timestamp = now_ms(session.started_at);
        // Process audio is supplemental. If WASAPI cannot initialize or later
        // stops, keep the FiveM adapter session alive so authoritative vehicle
        // telemetry and safe adaptive triggers continue to work independently.
        if !session.audio_capture_ended {
            if let Some(capture) = session.capture.as_ref() {
                loop {
                match capture.try_recv() {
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
            } else {
                session.audio_capture_ended = true;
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

        let attribution = if let Some(native) = session.native_samples.back().filter(|sample|
            timestamp.saturating_sub(sample.observed_at_ms) <= 750) {
            attribute_vehicle(VehicleAttributionEvidence {
                local_vehicle_context_confidence: Some(native.confidence),
                hud_self_vehicle_confidence: None,
                audio_self_continuity_confidence: None,
                ambient_pass_by_confidence: None,
                competing_vehicle_sources: 0,
                observed_at_ms: native.observed_at_ms,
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
        if let Some(hud) = session.hud_sample.filter(|sample|
            timestamp.saturating_sub(sample.observed_at_ms) <= 750
        ) {
            // HUD values are context-only (confidence stays below the fusion
            // control threshold and pedal fields are always absent).
            samples.push(hud);
        }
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
            super::vehicle_reference::lookup_reference_by_hash(hash, reference_edition)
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
        process_id: u32,
        process_started_at_100ns: u64,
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
    ) -> bool {
        let Ok(mut slot) = self.session.lock() else { return false; };
        let Some(session) = slot.as_mut().filter(|session|
            session.process_id == process_id
                && session.process_started_at_100ns == process_started_at_100ns
        ) else { return false; };
        if source != "fivem" || !throttle.is_finite() || !brake.is_finite()
            || !(0.0..=1.0).contains(&throttle) || !(0.0..=1.0).contains(&brake)
            || speed_kmh.is_some_and(|v| !v.is_finite() || !(0.0..=600.0).contains(&v))
            || rpm.is_some_and(|v| !v.is_finite() || !(0.0..=30_000.0).contains(&v))
            || gear.is_some_and(|v| !(-1..=16).contains(&v))
            || engine_rev_ratio.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
            {
            return false;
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
            return true;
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
        true
    }

    /// Reserve one bounded HUD capture for the active, identity-verified FiveM session.
    /// The 200 ms interval caps capture to 5 requests/second and prevents overlap.
    pub fn begin_hud_ocr_frame(&self) -> Option<(u32, u64)> {
        let mut slot = self.session.lock().ok()?;
        let session = slot.as_mut()?;
        let timestamp = now_ms(session.started_at);
        if session.hud_capture_in_flight
            || session.hud_last_capture_at_ms.is_some_and(|last| timestamp.saturating_sub(last) < 200)
        {
            return None;
        }
        session.hud_capture_in_flight = true;
        session.hud_last_capture_at_ms = Some(timestamp);
        Some((session.process_id, session.process_started_at_100ns))
    }

    /// Release a reserved HUD capture only if it still belongs to the same process
    /// identity; a delayed result from an old FiveM process cannot affect a restart.
    pub fn finish_hud_ocr_frame(&self, process_id: u32, process_started_at_100ns: u64) {
        if let Ok(mut slot) = self.session.lock() {
            if let Some(session) = slot.as_mut().filter(|session|
                session.process_id == process_id
                    && session.process_started_at_100ns == process_started_at_100ns
            ) {
                session.hud_capture_in_flight = false;
            }
        }
    }

    /// Clear cached OCR context immediately when the user revokes capture consent.
    pub fn clear_hud_telemetry(&self) {
        if let Ok(mut slot) = self.session.lock() {
            if let Some(session) = slot.as_mut() {
                session.hud_sample = None;
                // Keep the reservation until the worker exits. Otherwise a
                // revoke/re-grant could start a second worker, and the older
                // worker's finish callback could clear the newer reservation.
            }
        }
    }

    /// Accept read-only dashboard context from OCR. OCR never supplies pedals,
    /// never authorizes driver identity, and is intentionally below the
    /// confidence threshold used for self-haptics and persistent learning.
    pub fn ingest_hud_vehicle_state(
        &self,
        consent: &super::hud_capture_consent::RuntimeConsent,
        consent_generation: u64,
        process_id: u32,
        process_started_at_100ns: u64,
        speed_kmh: Option<f32>,
        rpm: Option<f32>,
        gear: Option<i8>,
    ) -> Result<(), String> {
        if speed_kmh.is_some_and(|value| !value.is_finite() || !(0.0..=600.0).contains(&value))
            || rpm.is_some_and(|value| !value.is_finite() || !(0.0..=30_000.0).contains(&value))
            || gear.is_some_and(|value| !(-1..=16).contains(&value))
            || (speed_kmh.is_none() && rpm.is_none() && gear.is_none())
        {
            return Err("HUD-OCR lieferte ungültige oder leere Fahrzeugwerte.".into());
        }
        let mut slot = self.session.lock()
            .map_err(|_| "FiveM-Telemetrie-Sperre beschädigt.".to_owned())?;
        // Check the consent generation while holding the same runtime lock
        // used by revocation to clear cached HUD telemetry. If revocation races
        // after this check, its clear operation waits for this lock and removes
        // the just-written sample; if it happened first, this check rejects it.
        if !consent.is_granted_for_generation(consent_generation) {
            return Err("HUD-Aufnahme wurde vor der Übernahme widerrufen oder neu freigegeben.".into());
        }
        let session = slot.as_mut().filter(|session|
            session.process_id == process_id
                && session.process_started_at_100ns == process_started_at_100ns
        ).ok_or("HUD-OCR-Ergebnis gehört nicht mehr zur aktiven FiveM-Sitzung.")?;
        let observed_at_ms = now_ms(session.started_at);
        session.hud_sample = Some(TelemetrySample {
            source: TelemetrySource::HudOcr,
            scope: EntityScope::SelfVehicle,
            observed_at_ms,
            confidence: 0.65,
            speed_kmh,
            rpm,
            throttle: None,
            brake: None,
            gear,
            engine_activity: None,
        });
        Ok(())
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
        session.latest_features.ok_or("Für das Fahrzeuglernen liegt noch kein gültiges Audio-Feature-Sample vor.")?;
        // The current single process-loopback stream is a mixed scene. Without
        // source separation, ambient labels would falsely claim one passing car.
        let _ = (label, timestamp);
        Err("Ambient-Lernen pausiert: Der aktuelle FiveM-Audio-Mix trennt vorbeifahrende Fahrzeuge nicht zuverlässig. Kein Sample wurde einem Ambient-Profil zugeordnet.".into())
    }

    pub fn set_learning_store(&self, store: VehicleLearningStores) -> Result<(), String> {
        store.validate()?;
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
    fn fivem_telemetry_starts_without_wasapi_when_profile_consent_is_disabled() {
        let runtime = FiveMTelemetryRuntime::default();
        runtime.start(42, 1234, false).expect("telemetry should start without audio consent");
        let snapshot = runtime.snapshot().expect("telemetry snapshot should remain available");
        assert!(snapshot.running);
        assert!(!snapshot.estimate.valid);
        assert!(!snapshot.self_learning_authorized);
        runtime.stop().expect("telemetry should stop cleanly");
    }

    #[test]
    fn same_pid_with_new_process_creation_time_replaces_the_telemetry_session() {
        let runtime = FiveMTelemetryRuntime::default();
        runtime.start(42, 1234, false).expect("first process session should start");
        let first_started_at = runtime.session.lock().unwrap()
            .as_ref().unwrap().started_at;

        runtime.start(42, 5678, false).expect("reused PID should start a new process session");
        let slot = runtime.session.lock().unwrap();
        let session = slot.as_ref().unwrap();
        assert_eq!(session.process_started_at_100ns, 5678);
        assert!(session.started_at >= first_started_at);
        drop(slot);
        runtime.stop().expect("telemetry should stop cleanly");
    }

    #[test]
    fn revoking_audio_consent_keeps_the_telemetry_session_alive() {
        let runtime = FiveMTelemetryRuntime::default();
        runtime.start(42, 1234, false).expect("telemetry should start without audio consent");
        runtime.set_audio_capture_consent(false).expect("revocation should be accepted");
        let snapshot = runtime.snapshot().expect("telemetry should remain available after revocation");
        assert!(snapshot.running);
        assert!(!snapshot.self_audio_source_correlated);
        runtime.stop().expect("telemetry should stop cleanly");
    }

    #[test]
    fn selected_reference_edition_is_shared_by_runtime_clones() {
        let runtime = FiveMTelemetryRuntime::default();
        let clone = runtime.clone();
        runtime.set_reference_edition(crate::games::vehicle_reference::GameEdition::Enhanced)
            .expect("edition selection should update");
        assert_eq!(clone.reference_edition().unwrap(), crate::games::vehicle_reference::GameEdition::Enhanced);
    }

    #[test]
    fn empty_state_never_authorizes_self_learning_or_haptics() {
        let snapshot = empty_snapshot(super::super::telemetry_fusion::FusionStatus::Unattributed);
        assert!(!snapshot.self_learning_authorized);
        assert!(!snapshot.fused_telemetry.may_drive_self_haptics);
        assert_eq!(snapshot.attribution.role, VehicleEntityRole::Unattributed);
        assert!(snapshot.scene.tracks.is_empty());
    }
    #[test]
    fn bridge_ingress_rejects_events_from_a_different_process_instance() {
        let runtime = FiveMTelemetryRuntime::default();
        runtime.start(42, 1234, false).unwrap();
        assert!(!runtime.ingest_bridge_vehicle_state(
            43, 1234, "fivem".into(), 0.8, 0.0, Some(80.0), Some(3_000.0), Some(4), None, Some(0.5), true, true,
        ));
        assert!(runtime.snapshot().unwrap().fused_telemetry.speed_kmh.is_none());
        assert!(runtime.ingest_bridge_vehicle_state(
            42, 1234, "fivem".into(), 0.8, 0.0, Some(80.0), Some(3_000.0), Some(4), None, Some(0.5), true, true,
        ));
        assert_eq!(runtime.snapshot().unwrap().fused_telemetry.speed_kmh, Some(80.0));
        runtime.stop().unwrap();
    }

    #[test]
    fn bridge_peer_must_match_the_active_process_identity() {
        let runtime = FiveMTelemetryRuntime::default();
        assert!(!runtime.matches_process_identity(42, 1234));
        runtime.start(42, 1234, false).unwrap();
        assert!(runtime.matches_process_identity(42, 1234));
        assert!(!runtime.matches_process_identity(42, 1235));
        assert!(!runtime.matches_process_identity(43, 1234));
        runtime.stop().unwrap();
        assert!(!runtime.matches_process_identity(42, 1234));
    }

    #[test]
    fn hud_ocr_is_context_only_and_never_authorizes_self_haptics_or_learning() {
        let runtime = FiveMTelemetryRuntime::default();
        runtime.start(42, 1234, false).unwrap();
        let identity = runtime.begin_hud_ocr_frame().expect("active session should reserve capture");
        assert_eq!(identity, (42, 1234));
        assert!(runtime.begin_hud_ocr_frame().is_none(), "parallel capture must be blocked");
        let consent = super::super::hud_capture_consent::RuntimeConsent::new(true);
        let generation = consent.generation_if_granted().unwrap();
        runtime.ingest_hud_vehicle_state(&consent, generation, 42, 1234, Some(88.0), Some(3_200.0), Some(4)).unwrap();
        let snapshot = runtime.snapshot().unwrap();
        assert_eq!(snapshot.fused_telemetry.speed_kmh, Some(88.0));
        assert_eq!(snapshot.fused_telemetry.rpm, Some(3_200.0));
        assert_eq!(snapshot.fused_telemetry.gear, Some(4));
        assert!(!snapshot.fused_telemetry.may_drive_self_haptics);
        assert!(!snapshot.self_learning_authorized);
        runtime.clear_hud_telemetry();
        let cleared = runtime.snapshot().unwrap();
        assert!(!cleared.fused_telemetry.may_drive_self_haptics);
        runtime.stop().unwrap();
    }

    #[test]
    fn hud_ocr_rejects_a_revoked_or_replaced_consent_generation_at_ingress() {
        let runtime = FiveMTelemetryRuntime::default();
        runtime.start(42, 1234, false).unwrap();
        let consent = super::super::hud_capture_consent::RuntimeConsent::new(true);
        let old_generation = consent.generation_if_granted().unwrap();
        consent.set_granted(false);
        consent.set_granted(true);
        assert!(runtime.ingest_hud_vehicle_state(
            &consent, old_generation, 42, 1234, Some(88.0), Some(3_200.0), Some(4)
        ).is_err());
        assert!(runtime.snapshot().unwrap().fused_telemetry.speed_kmh.is_none());
        runtime.stop().unwrap();
    }

    #[test]
    fn hud_ocr_rejects_invalid_values_and_old_process_identity() {
        let runtime = FiveMTelemetryRuntime::default();
        runtime.start(42, 1234, false).unwrap();
        let consent = super::super::hud_capture_consent::RuntimeConsent::new(true);
        let generation = consent.generation_if_granted().unwrap();
        assert!(runtime.ingest_hud_vehicle_state(&consent, generation, 42, 1234, Some(f32::NAN), None, None).is_err());
        assert!(runtime.ingest_hud_vehicle_state(&consent, generation, 42, 9999, Some(60.0), None, None).is_err());
        assert!(runtime.ingest_hud_vehicle_state(&consent, generation, 42, 1234, None, None, None).is_err());
        runtime.stop().unwrap();
    }

}
