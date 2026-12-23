//! Source-aware telemetry fusion for the universal game intelligence layer.
//!
//! Native game telemetry is authoritative, HUD/OCR is corroborating, and
//! process-loopback audio is scene-level fallback only. Audio can describe
//! engine-like activity but can never manufacture speed, throttle, brake,
//! gear, or self-vehicle identity.

use serde::{Deserialize, Serialize};

const MAX_SAMPLE_AGE_MS: u64 = 750;
const MAX_FUTURE_SKEW_MS: u64 = 100;
const MIN_CONTROL_CONFIDENCE: f32 = 0.80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetrySource {
    NativeGame,
    HudOcr,
    ProcessAudio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityScope {
    SelfVehicle,
    AmbientVehicle,
    Scene,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySample {
    pub source: TelemetrySource,
    pub scope: EntityScope,
    pub observed_at_ms: u64,
    pub confidence: f32,
    pub speed_kmh: Option<f32>,
    pub rpm: Option<f32>,
    pub throttle: Option<f32>,
    pub brake: Option<f32>,
    pub gear: Option<i8>,
    /// Normalized engine activity/load proxy, not physical engine torque.
    pub engine_activity: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FusionStatus {
    Authoritative,
    Corroborated,
    AudioFallbackOnly,
    Unattributed,
    Stale,
    Conflicting,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FusedVehicleTelemetry {
    pub status: FusionStatus,
    pub observed_at_ms: u64,
    pub sample_age_ms: u64,
    pub confidence: f32,
    pub scope: EntityScope,
    pub speed_kmh: Option<f32>,
    pub rpm: Option<f32>,
    pub throttle: Option<f32>,
    pub brake: Option<f32>,
    pub gear: Option<i8>,
    pub engine_activity: Option<f32>,
    pub may_drive_self_haptics: bool,
}

impl FusedVehicleTelemetry {
    pub fn empty(now_ms: u64, status: FusionStatus) -> Self {
        Self {
            status,
            observed_at_ms: now_ms,
            sample_age_ms: u64::MAX,
            confidence: 0.0,
            scope: EntityScope::Unknown,
            speed_kmh: None,
            rpm: None,
            throttle: None,
            brake: None,
            gear: None,
            engine_activity: None,
            may_drive_self_haptics: false,
        }
    }
}

fn valid_optional(value: Option<f32>, min: f32, max: f32) -> Option<f32> {
    value.filter(|v| v.is_finite() && *v >= min && *v <= max)
}

fn validate_sample(sample: TelemetrySample, now_ms: u64) -> bool {
    if !sample.confidence.is_finite()
        || !(0.0..=1.0).contains(&sample.confidence)
        || sample.observed_at_ms > now_ms.saturating_add(MAX_FUTURE_SKEW_MS)
        || now_ms.saturating_sub(sample.observed_at_ms) > MAX_SAMPLE_AGE_MS
    {
        return false;
    }
    let valid_fields = sample.speed_kmh.map_or(true, |v| v.is_finite() && (0.0..=600.0).contains(&v))
        && sample.rpm.map_or(true, |v| v.is_finite() && (0.0..=30_000.0).contains(&v))
        && sample.throttle.map_or(true, |v| v.is_finite() && (0.0..=1.0).contains(&v))
        && sample.brake.map_or(true, |v| v.is_finite() && (0.0..=1.0).contains(&v))
        && sample.gear.map_or(true, |v| (-1..=16).contains(&v))
        && sample.engine_activity.map_or(true, |v| v.is_finite() && (0.0..=1.0).contains(&v));
    if !valid_fields { return false; }

    match sample.source {
        TelemetrySource::ProcessAudio => {
            sample.scope == EntityScope::Scene
                && sample.speed_kmh.is_none()
                && sample.rpm.is_none()
                && sample.throttle.is_none()
                && sample.brake.is_none()
                && sample.gear.is_none()
        }
        TelemetrySource::NativeGame => sample.scope == EntityScope::SelfVehicle,
        // OCR can read dashboard context, never physical pedal state. Keep this
        // invariant here as well as at the runtime ingress boundary.
        TelemetrySource::HudOcr => matches!(sample.scope, EntityScope::SelfVehicle | EntityScope::Unknown)
            && sample.throttle.is_none() && sample.brake.is_none(),
    }
}

/// Fuse one bounded batch. Highest-authority fresh samples win; audio only
/// contributes the scene-level engine activity fallback. Contradictory
/// high-confidence native/HUD values suppress self haptics.
pub fn fuse_vehicle_telemetry(samples: &[TelemetrySample], now_ms: u64) -> FusedVehicleTelemetry {
    let mut valid: Vec<TelemetrySample> = samples.iter().copied()
        .filter(|s| validate_sample(*s, now_ms))
        .collect();
    if valid.is_empty() {
        let had_stale = samples.iter().any(|s| s.observed_at_ms <= now_ms
            && now_ms.saturating_sub(s.observed_at_ms) > MAX_SAMPLE_AGE_MS);
        return FusedVehicleTelemetry::empty(now_ms,
            if had_stale { FusionStatus::Stale } else { FusionStatus::Unattributed });
    }

    if samples.len() > 64 {
        return FusedVehicleTelemetry::empty(now_ms, FusionStatus::Conflicting);
    }

    valid.sort_by_key(|s| match s.source {
        TelemetrySource::NativeGame => 0,
        TelemetrySource::HudOcr => 1,
        TelemetrySource::ProcessAudio => 2,
    });
    let native_candidates: Vec<TelemetrySample> = valid.iter().filter(|s| s.source == TelemetrySource::NativeGame
        && s.scope == EntityScope::SelfVehicle).copied().collect();
    let hud_candidates: Vec<TelemetrySample> = valid.iter().filter(|s| s.source == TelemetrySource::HudOcr
        && s.scope == EntityScope::SelfVehicle).copied().collect();
    let native_candidate = native_candidates.first().copied();
    let hud_candidate = hud_candidates.first().copied();
    let has_self_candidate = !native_candidates.is_empty() || !hud_candidates.is_empty();
    let native = native_candidate.filter(|s| s.confidence >= MIN_CONTROL_CONFIDENCE);
    let hud = hud_candidate.filter(|s| s.confidence >= MIN_CONTROL_CONFIDENCE);
    let audio = valid.iter().find(|s| s.source == TelemetrySource::ProcessAudio).copied();

    if native_candidates.len() > 1 || hud_candidates.len() > 1
        || valid.iter().filter(|s| s.source == TelemetrySource::ProcessAudio).count() > 1
    {
        return FusedVehicleTelemetry::empty(now_ms, FusionStatus::Conflicting);
    }

    if let (Some(n), Some(h)) = (native, hud) {
        // Pedal disagreement is a direct control conflict even when
        // speed/RPM/gear happen to match. Keep the tolerance small enough
        // to catch divergent inputs without treating tiny OCR noise as conflict.
        let disagree = n.speed_kmh.zip(h.speed_kmh).is_some_and(|(a,b)| (a-b).abs() > 35.0)
            || n.rpm.zip(h.rpm).is_some_and(|(a,b)| (a-b).abs() > 2_500.0)
            || n.gear.zip(h.gear).is_some_and(|(a,b)| a != b)
            || n.throttle.zip(h.throttle).is_some_and(|(a,b)| (a-b).abs() > 0.05)
            || n.brake.zip(h.brake).is_some_and(|(a,b)| (a-b).abs() > 0.05);
        if disagree {
            return FusedVehicleTelemetry::empty(now_ms, FusionStatus::Conflicting);
        }
    }

    if let Some(primary) = native.or(hud) {
        // A self-scoped control sample may only authorize effects when the
        // source itself is sufficiently confident and contains actual pedal
        // telemetry. Never let a speed/RPM-only observation unlock triggers.
        let has_control_signal = primary.throttle.is_some() && primary.brake.is_some();
        let corroborated = native.is_some() && hud.is_some();
        let confidence = if corroborated {
            (primary.confidence * 0.8 + hud.unwrap().confidence * 0.2).min(1.0)
        } else { primary.confidence };
        return FusedVehicleTelemetry {
            status: if corroborated { FusionStatus::Corroborated } else { FusionStatus::Authoritative },
            observed_at_ms: primary.observed_at_ms,
            sample_age_ms: now_ms.saturating_sub(primary.observed_at_ms),
            confidence,
            scope: EntityScope::SelfVehicle,
            speed_kmh: primary.speed_kmh,
            rpm: primary.rpm,
            throttle: primary.throttle,
            brake: primary.brake,
            gear: primary.gear,
            engine_activity: primary.engine_activity.or(audio.and_then(|a| a.engine_activity)),
            may_drive_self_haptics: confidence >= MIN_CONTROL_CONFIDENCE && has_control_signal,
        };
    }

    // Do not downgrade a present-but-low-confidence self source into the
    // generic audio fallback: weak self data remains unattributed.
    if has_self_candidate {
        if let Some(sample) = native_candidate.or(hud_candidate) {
            return FusedVehicleTelemetry {
            status: FusionStatus::Unattributed,
            observed_at_ms: sample.observed_at_ms,
            sample_age_ms: now_ms.saturating_sub(sample.observed_at_ms),
            confidence: sample.confidence,
            scope: EntityScope::Unknown,
            speed_kmh: sample.speed_kmh,
            rpm: sample.rpm,
            // Weak self-attribution may remain visible as context, but pedal
            // values are withheld so downstream consumers cannot mistake
            // uncertain controls for actionable driver input.
            throttle: None,
            brake: None,
            gear: sample.gear,
            engine_activity: sample.engine_activity,
            may_drive_self_haptics: false,
            };
        }
        return FusedVehicleTelemetry::empty(now_ms, FusionStatus::Unattributed);
    }

    if let Some(sample) = audio {
        return FusedVehicleTelemetry {
            status: FusionStatus::AudioFallbackOnly,
            observed_at_ms: sample.observed_at_ms,
            sample_age_ms: now_ms.saturating_sub(sample.observed_at_ms),
            confidence: sample.confidence.min(0.65),
            scope: EntityScope::Scene,
            speed_kmh: None, rpm: None, throttle: None, brake: None, gear: None,
            engine_activity: sample.engine_activity,
            may_drive_self_haptics: false,
        };
    }

    FusedVehicleTelemetry::empty(now_ms, FusionStatus::Unattributed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native() -> TelemetrySample {
        TelemetrySample {
            source: TelemetrySource::NativeGame, scope: EntityScope::SelfVehicle,
            observed_at_ms: 1_000, confidence: 0.95, speed_kmh: Some(84.0),
            rpm: Some(3_200.0), throttle: Some(0.72), brake: Some(0.0),
            gear: Some(4), engine_activity: Some(0.7),
        }
    }

    #[test]
    fn native_telemetry_is_authoritative_for_self_vehicle() {
        let result = fuse_vehicle_telemetry(&[native()], 1_100);
        assert_eq!(result.status, FusionStatus::Authoritative);
        assert!(result.may_drive_self_haptics);
        assert_eq!(result.speed_kmh, Some(84.0));
    }

    #[test]
    fn self_vehicle_without_pedal_data_cannot_unlock_adaptive_triggers() {
        let mut sample = native();
        sample.throttle = None;
        sample.brake = None;
        let result = fuse_vehicle_telemetry(&[sample], 1_100);
        assert_eq!(result.status, FusionStatus::Authoritative);
        assert!(result.speed_kmh.is_some());
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn low_confidence_native_sample_cannot_unlock_adaptive_triggers() {
        let mut sample = native();
        sample.confidence = 0.79;
        let result = fuse_vehicle_telemetry(&[sample], 1_100);
        assert_eq!(result.status, FusionStatus::Unattributed);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn one_missing_pedal_value_keeps_triggers_disabled() {
        let mut sample = native();
        sample.brake = None;
        let result = fuse_vehicle_telemetry(&[sample], 1_100);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn oversized_fusion_batches_fail_closed() {
        let sample = native();
        let samples = vec![sample; 65];
        let result = fuse_vehicle_telemetry(&samples, 1_100);
        assert_eq!(result.status, FusionStatus::Conflicting);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn duplicate_audio_samples_fail_closed() {
        let mut audio = native();
        audio.source = TelemetrySource::ProcessAudio;
        audio.scope = EntityScope::Scene;
        audio.speed_kmh = None;
        audio.rpm = None;
        audio.throttle = None;
        audio.brake = None;
        audio.gear = None;
        let result = fuse_vehicle_telemetry(&[audio, audio], 1_100);
        assert_eq!(result.status, FusionStatus::Conflicting);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn duplicate_self_source_samples_fail_closed() {
        let first = native();
        let mut second = native();
        second.throttle = Some(0.9);
        let result = fuse_vehicle_telemetry(&[first, second], 1_100);
        assert_eq!(result.status, FusionStatus::Conflicting);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn high_confidence_conflict_still_fails_closed() {
        let mut hud = native();
        hud.source = TelemetrySource::HudOcr;
        hud.confidence = 0.99;
        hud.speed_kmh = Some(150.0);
        hud.throttle = None;
        hud.brake = None;
        let result = fuse_vehicle_telemetry(&[native(), hud], 1_100);
        assert_eq!(result.status, FusionStatus::Conflicting);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn audio_never_creates_vehicle_controls_or_self_haptics() {
        let audio = TelemetrySample {
            source: TelemetrySource::ProcessAudio, scope: EntityScope::Scene,
            observed_at_ms: 1_000, confidence: 0.99, speed_kmh: None,
            rpm: None, throttle: None, brake: None, gear: None,
            engine_activity: Some(0.8),
        };
        let result = fuse_vehicle_telemetry(&[audio], 1_100);
        assert_eq!(result.status, FusionStatus::AudioFallbackOnly);
        assert_eq!(result.engine_activity, Some(0.8));
        assert!(result.speed_kmh.is_none());
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn stale_samples_are_rejected() {
        let result = fuse_vehicle_telemetry(&[native()], 2_000);
        assert_eq!(result.status, FusionStatus::Stale);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn contradictory_native_and_hud_samples_fail_closed() {
        let mut hud = native();
        hud.source = TelemetrySource::HudOcr;
        hud.speed_kmh = Some(150.0);
        hud.rpm = Some(6_500.0);
        hud.gear = Some(2);
        hud.throttle = None;
        hud.brake = None;
        let result = fuse_vehicle_telemetry(&[native(), hud], 1_100);
        assert_eq!(result.status, FusionStatus::Conflicting);
        assert!(!result.may_drive_self_haptics);
    }


    #[test]
    fn audio_does_not_override_present_but_weak_self_sample() {
        let mut weak = native();
        weak.confidence = 0.79;
        let mut audio = native();
        audio.source = TelemetrySource::ProcessAudio;
        audio.scope = EntityScope::Scene;
        audio.speed_kmh = None;
        audio.rpm = None;
        audio.throttle = None;
        audio.brake = None;
        audio.gear = None;
        audio.confidence = 0.99;
        let result = fuse_vehicle_telemetry(&[weak, audio], 1_100);
        assert_eq!(result.status, FusionStatus::Unattributed);
        assert!(!result.may_drive_self_haptics);
        assert_eq!(result.throttle, None);
        assert_eq!(result.brake, None);
    }


    #[test]
    fn competing_self_candidates_suppress_self_haptics() {
        let mut native_sample = native();
        let mut hud_sample = native();
        hud_sample.source = TelemetrySource::HudOcr;
        hud_sample.confidence = 0.99;
        hud_sample.speed_kmh = Some(150.0);
        hud_sample.throttle = None;
        hud_sample.brake = None;
        let result = fuse_vehicle_telemetry(&[native_sample, hud_sample], 1_100);
        assert_eq!(result.status, FusionStatus::Conflicting);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn hud_ocr_cannot_supply_pedals_or_authorize_self_haptics() {
        let mut hud = native();
        hud.source = TelemetrySource::HudOcr;
        let result = fuse_vehicle_telemetry(&[hud], 1_100);
        assert_eq!(result.status, FusionStatus::Unattributed);
        assert!(!result.may_drive_self_haptics);
        assert_eq!(result.throttle, None);
        assert_eq!(result.brake, None);
    }

    #[test]
    fn hud_ocr_with_pedal_fields_is_rejected_as_malformed() {
        let mut hud = native();
        hud.source = TelemetrySource::HudOcr;
        assert!(!validate_sample(hud, 1_100));
    }

    #[test]
    fn malformed_audio_cannot_claim_self_vehicle_scope() {
        let mut audio = native();
        audio.source = TelemetrySource::ProcessAudio;
        let result = fuse_vehicle_telemetry(&[audio], 1_100);
        assert_eq!(result.status, FusionStatus::Unattributed);
        assert!(!result.may_drive_self_haptics);
    }
}
