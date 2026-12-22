//! Conservative multi-vehicle scene attribution.
//!
//! Audio is a scene-level fallback and is never sufficient by itself to label a
//! sound as the local player's vehicle. Only corroborated local context can
//! authorize self-vehicle telemetry downstream.

use serde::{Deserialize, Serialize};

const MAX_EVIDENCE_AGE_MS: u64 = 1_000;
const MIN_DIRECT_CONTEXT_CONFIDENCE: f32 = 0.80;
const MIN_HUD_CONFIDENCE: f32 = 0.78;
const MIN_AUDIO_CONTINUITY_CONFIDENCE: f32 = 0.65;
const MIN_AMBIENT_CONFIDENCE: f32 = 0.70;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleEntityRole {
    SelfVehicle,
    AmbientVehicle,
    Unattributed,
    MixedScene,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionReason {
    SupportedLocalVehicleContext,
    CorroboratedHudAndAudio,
    LikelyAmbientPassBy,
    CompetingVehicleSources,
    AudioAloneInsufficient,
    MissingOrStaleEvidence,
    ConflictingEvidence,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleAttributionEvidence {
    /// Confidence from a supported interface that explicitly identifies the
    /// vehicle currently controlled by the local player.
    pub local_vehicle_context_confidence: Option<f32>,
    /// Confidence that HUD/OCR cues identify the locally controlled vehicle.
    pub hud_self_vehicle_confidence: Option<f32>,
    /// Confidence that this audio source follows the already-established
    /// acoustic continuity of the local vehicle.
    pub audio_self_continuity_confidence: Option<f32>,
    /// Confidence that the observed sound is a passing/approaching ambient car.
    pub ambient_pass_by_confidence: Option<f32>,
    /// Number of simultaneously plausible vehicle audio sources.
    pub competing_vehicle_sources: u8,
    /// Monotonic milliseconds for this evidence sample.
    pub observed_at_ms: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleAttribution {
    pub role: VehicleEntityRole,
    pub confidence: f32,
    pub reason: AttributionReason,
    pub observed_at_ms: u64,
    /// True only when this observation is safe to feed to self-vehicle haptics.
    pub may_drive_self_haptics: bool,
    /// True only when this observation may update the self-vehicle profile.
    pub may_update_self_profile: bool,
}

impl VehicleAttribution {
    fn new(
        role: VehicleEntityRole,
        confidence: f32,
        reason: AttributionReason,
        observed_at_ms: u64,
    ) -> Self {
        let is_self = role == VehicleEntityRole::SelfVehicle;
        Self {
            role,
            confidence: confidence.clamp(0.0, 1.0),
            reason,
            observed_at_ms,
            may_drive_self_haptics: is_self,
            may_update_self_profile: is_self,
        }
    }

    pub fn stale(now_ms: u64, observed_at_ms: u64) -> Self {
        Self::new(
            VehicleEntityRole::Unattributed,
            0.0,
            AttributionReason::MissingOrStaleEvidence,
            observed_at_ms.min(now_ms),
        )
    }
}

fn valid_confidence(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

/// Classify one candidate vehicle observation. This function intentionally
/// favors false negatives over false self-attribution.
pub fn attribute_vehicle(
    evidence: VehicleAttributionEvidence,
    now_ms: u64,
) -> VehicleAttribution {
    if now_ms.saturating_sub(evidence.observed_at_ms) > MAX_EVIDENCE_AGE_MS {
        return VehicleAttribution::stale(now_ms, evidence.observed_at_ms);
    }

    let local = valid_confidence(evidence.local_vehicle_context_confidence);
    let hud = valid_confidence(evidence.hud_self_vehicle_confidence);
    let audio = valid_confidence(evidence.audio_self_continuity_confidence);
    let ambient = valid_confidence(evidence.ambient_pass_by_confidence);

    // Explicit, supported local-player context is the strongest evidence.
    if let Some(confidence) = local.filter(|v| *v >= MIN_DIRECT_CONTEXT_CONFIDENCE) {
        if ambient.is_some_and(|v| v >= MIN_AMBIENT_CONFIDENCE)
            && evidence.competing_vehicle_sources > 0
        {
            return VehicleAttribution::new(
                VehicleEntityRole::MixedScene,
                confidence.min(ambient.unwrap_or(0.0)),
                AttributionReason::ConflictingEvidence,
                evidence.observed_at_ms,
            );
        }
        return VehicleAttribution::new(
            VehicleEntityRole::SelfVehicle,
            confidence,
            AttributionReason::SupportedLocalVehicleContext,
            evidence.observed_at_ms,
        );
    }

    // Without a native/local context source, require both HUD confirmation
    // and audio continuity. Audio alone must never establish the self vehicle.
    if let (Some(hud_confidence), Some(audio_confidence)) = (hud, audio) {
        if hud_confidence >= MIN_HUD_CONFIDENCE
            && audio_confidence >= MIN_AUDIO_CONTINUITY_CONFIDENCE
            && evidence.competing_vehicle_sources == 0
            && ambient.unwrap_or(0.0) < MIN_AMBIENT_CONFIDENCE
        {
            return VehicleAttribution::new(
                VehicleEntityRole::SelfVehicle,
                hud_confidence.min(audio_confidence),
                AttributionReason::CorroboratedHudAndAudio,
                evidence.observed_at_ms,
            );
        }
    }

    if ambient.is_some_and(|v| v >= MIN_AMBIENT_CONFIDENCE) {
        return VehicleAttribution::new(
            VehicleEntityRole::AmbientVehicle,
            ambient.unwrap_or(0.0),
            AttributionReason::LikelyAmbientPassBy,
            evidence.observed_at_ms,
        );
    }

    if evidence.competing_vehicle_sources > 0 {
        return VehicleAttribution::new(
            VehicleEntityRole::MixedScene,
            0.0,
            AttributionReason::CompetingVehicleSources,
            evidence.observed_at_ms,
        );
    }

    VehicleAttribution::new(
        VehicleEntityRole::Unattributed,
        audio.unwrap_or(0.0),
        if audio.is_some() {
            AttributionReason::AudioAloneInsufficient
        } else {
            AttributionReason::MissingOrStaleEvidence
        },
        evidence.observed_at_ms,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence() -> VehicleAttributionEvidence {
        VehicleAttributionEvidence {
            local_vehicle_context_confidence: None,
            hud_self_vehicle_confidence: None,
            audio_self_continuity_confidence: Some(0.9),
            ambient_pass_by_confidence: None,
            competing_vehicle_sources: 0,
            observed_at_ms: 500,
        }
    }

    #[test]
    fn audio_alone_never_claims_the_players_vehicle() {
        let result = attribute_vehicle(evidence(), 500);
        assert_eq!(result.role, VehicleEntityRole::Unattributed);
        assert!(!result.may_drive_self_haptics);
        assert!(!result.may_update_self_profile);
        assert_eq!(result.reason, AttributionReason::AudioAloneInsufficient);
    }

    #[test]
    fn a_passing_vehicle_is_ambient_not_self() {
        let mut sample = evidence();
        sample.ambient_pass_by_confidence = Some(0.92);
        let result = attribute_vehicle(sample, 500);
        assert_eq!(result.role, VehicleEntityRole::AmbientVehicle);
        assert!(!result.may_drive_self_haptics);
        assert!(!result.may_update_self_profile);
    }

    #[test]
    fn supported_local_context_can_authorize_self_vehicle() {
        let mut sample = evidence();
        sample.local_vehicle_context_confidence = Some(0.98);
        sample.ambient_pass_by_confidence = Some(0.1);
        let result = attribute_vehicle(sample, 500);
        assert_eq!(result.role, VehicleEntityRole::SelfVehicle);
        assert!(result.may_drive_self_haptics);
        assert!(result.may_update_self_profile);
    }

    #[test]
    fn hud_and_audio_must_agree_without_competing_sources() {
        let mut sample = evidence();
        sample.hud_self_vehicle_confidence = Some(0.9);
        let result = attribute_vehicle(sample, 500);
        assert_eq!(result.role, VehicleEntityRole::SelfVehicle);
        assert!(result.may_drive_self_haptics);

        sample.competing_vehicle_sources = 1;
        let mixed = attribute_vehicle(sample, 500);
        assert_eq!(mixed.role, VehicleEntityRole::MixedScene);
        assert!(!mixed.may_drive_self_haptics);
    }

    #[test]
    fn competing_sources_fail_closed() {
        let mut sample = evidence();
        sample.competing_vehicle_sources = 2;
        let result = attribute_vehicle(sample, 500);
        assert_eq!(result.role, VehicleEntityRole::MixedScene);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn stale_evidence_fails_closed() {
        let result = attribute_vehicle(evidence(), 2_000);
        assert_eq!(result.role, VehicleEntityRole::Unattributed);
        assert_eq!(result.reason, AttributionReason::MissingOrStaleEvidence);
        assert!(!result.may_drive_self_haptics);
    }

    #[test]
    fn invalid_confidence_is_not_used() {
        let mut sample = evidence();
        sample.local_vehicle_context_confidence = Some(f32::NAN);
        let result = attribute_vehicle(sample, 500);
        assert_eq!(result.role, VehicleEntityRole::Unattributed);
        assert!(!result.may_drive_self_haptics);
    }
}
