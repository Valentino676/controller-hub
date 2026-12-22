//! Best-effort FiveM vehicle-state estimation from local process audio.
//!
//! This is deliberately an inference layer, not a native telemetry API. Every output
//! carries confidence and freshness so downstream haptics can fail closed.
use super::audio_features::AudioFeatures;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleState {
    NoEngineEvidence,
    PossibleEngine,
    IdleOrLowLoad,
    IncreasingLoad,
    DecreasingLoad,
    SteadyEngine,
    Uncertain,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleEstimate {
    pub state: VehicleState,
    pub confidence: f32,
    pub engine_activity: f32,
    pub load_trend: f32,
    pub sample_age_ms: u64,
    pub valid: bool,
}

impl VehicleEstimate {
    pub fn stale(now_ms: u64, last_sample_ms: Option<u64>) -> Self {
        let age = last_sample_ms.map(|t| now_ms.saturating_sub(t)).unwrap_or(u64::MAX);
        Self {
            state: VehicleState::Uncertain,
            confidence: 0.0,
            engine_activity: 0.0,
            load_trend: 0.0,
            sample_age_ms: age,
            valid: false,
        }
    }
}

/// Small temporal estimator. It uses only bounded scalar state and never allocates.
pub struct VehicleStateEstimator {
    smoothed_rms: f32,
    smoothed_centroid: f32,
    previous_activity: f32,
    last_sample_ms: Option<u64>,
    initialized: bool,
}

impl Default for VehicleStateEstimator {
    fn default() -> Self {
        Self {
            smoothed_rms: 0.0,
            smoothed_centroid: 0.0,
            previous_activity: 0.0,
            last_sample_ms: None,
            initialized: false,
        }
    }
}

impl VehicleStateEstimator {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn ingest(&mut self, features: AudioFeatures, now_ms: u64) -> VehicleEstimate {
        // Reject malformed or implausible feature packets before they can influence state.
        let values = [
            features.rms, features.peak, features.zero_crossing_rate,
            features.spectral_centroid_hz, features.dominant_frequency_hz,
            features.low_band_energy, features.mid_band_energy,
            features.high_band_energy, features.engine_like_confidence,
        ];
        if values.iter().any(|v| !v.is_finite())
            || features.rms < 0.0 || features.peak < 0.0
            || features.engine_like_confidence < 0.0
            || features.engine_like_confidence > 1.0
        {
            return VehicleEstimate::stale(now_ms, self.last_sample_ms);
        }

        let alpha = if self.initialized { 0.22 } else { 1.0 };
        self.smoothed_rms += alpha * (features.rms - self.smoothed_rms);
        self.smoothed_centroid += alpha * (features.spectral_centroid_hz - self.smoothed_centroid);

        // A normalized activity proxy; it is not RPM and must never be displayed as RPM.
        let activity = (features.engine_like_confidence * 0.65
            + (self.smoothed_rms / 0.18).clamp(0.0, 1.0) * 0.20
            + (self.smoothed_centroid / 3_500.0).clamp(0.0, 1.0) * 0.15)
            .clamp(0.0, 1.0);
        let trend = if self.initialized { activity - self.previous_activity } else { 0.0 };
        self.previous_activity = activity;
        self.last_sample_ms = Some(now_ms);
        self.initialized = true;

        let (state, confidence) = if activity < 0.12 {
            (VehicleState::NoEngineEvidence, (0.75 - activity).clamp(0.0, 0.75))
        } else if features.engine_like_confidence < 0.28 {
            (VehicleState::PossibleEngine, 0.25 + features.engine_like_confidence * 0.35)
        } else if trend > 0.035 {
            (VehicleState::IncreasingLoad, (features.engine_like_confidence * 0.78).clamp(0.0, 0.78))
        } else if trend < -0.035 {
            (VehicleState::DecreasingLoad, (features.engine_like_confidence * 0.78).clamp(0.0, 0.78))
        } else if activity < 0.38 {
            (VehicleState::IdleOrLowLoad, (features.engine_like_confidence * 0.72).clamp(0.0, 0.72))
        } else {
            (VehicleState::SteadyEngine, (features.engine_like_confidence * 0.70).clamp(0.0, 0.70))
        };

        VehicleEstimate {
            state,
            confidence,
            engine_activity: activity,
            load_trend: trend.clamp(-1.0, 1.0),
            sample_age_ms: 0,
            valid: confidence >= 0.20,
        }
    }

    pub fn latest_or_stale(&self, now_ms: u64) -> VehicleEstimate {
        let Some(last) = self.last_sample_ms else {
            return VehicleEstimate::stale(now_ms, None);
        };
        let age = now_ms.saturating_sub(last);
        if age > 750 {
            return VehicleEstimate::stale(now_ms, Some(last));
        }
        VehicleEstimate {
            state: VehicleState::Uncertain,
            confidence: 0.0,
            engine_activity: self.previous_activity,
            load_trend: 0.0,
            sample_age_ms: age,
            valid: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(confidence: f32, rms: f32, centroid: f32) -> AudioFeatures {
        AudioFeatures {
            rms, peak: rms, zero_crossing_rate: 0.08,
            spectral_centroid_hz: centroid, dominant_frequency_hz: 110.0,
            low_band_energy: 0.6, mid_band_energy: 0.3, high_band_energy: 0.1,
            engine_like_confidence: confidence,
        }
    }

    #[test]
    fn silence_is_not_misreported_as_an_engine() {
        let mut e = VehicleStateEstimator::default();
        let out = e.ingest(sample(0.0, 0.0, 0.0), 10);
        assert_eq!(out.state, VehicleState::NoEngineEvidence);
        assert!(!out.valid);
    }

    #[test]
    fn increasing_activity_is_detected_as_a_trend_not_an_rpm_value() {
        let mut e = VehicleStateEstimator::default();
        e.ingest(sample(0.35, 0.04, 400.0), 10);
        let out = e.ingest(sample(0.95, 0.25, 2_500.0), 30);
        assert_eq!(out.state, VehicleState::IncreasingLoad);
        assert!(out.load_trend > 0.0);
    }

    #[test]
    fn stale_samples_fail_closed() {
        let mut e = VehicleStateEstimator::default();
        e.ingest(sample(0.8, 0.2, 1_000.0), 10);
        let out = e.latest_or_stale(800);
        assert!(!out.valid);
        assert_eq!(out.confidence, 0.0);
        assert_eq!(out.sample_age_ms, 790);
    }
}
