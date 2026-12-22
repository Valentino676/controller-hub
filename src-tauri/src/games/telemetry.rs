//! Best-effort FiveM vehicle-state estimation from local process audio.
//! This is an inference layer, not a native telemetry API. Every output carries
//! confidence and freshness so downstream haptics can fail closed.
use super::audio_features::AudioFeatures;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleState { NoEngineEvidence, PossibleEngine, IdleOrLowLoad, IncreasingLoad, DecreasingLoad, SteadyEngine, Uncertain }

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
        Self { state: VehicleState::Uncertain, confidence: 0.0, engine_activity: 0.0,
            load_trend: 0.0, sample_age_ms: last_sample_ms.map(|t| now_ms.saturating_sub(t)).unwrap_or(u64::MAX), valid: false }
    }
}

pub struct VehicleStateEstimator {
    smoothed_rms: f32,
    smoothed_centroid: f32,
    previous_activity: f32,
    last_sample_ms: Option<u64>,
    last_estimate: Option<VehicleEstimate>,
}
impl Default for VehicleStateEstimator {
    fn default() -> Self {
        Self { smoothed_rms: 0.0, smoothed_centroid: 0.0, previous_activity: 0.0,
            last_sample_ms: None, last_estimate: None }
    }
}
impl VehicleStateEstimator {
    pub fn reset(&mut self) { *self = Self::default(); }

    pub fn ingest(&mut self, f: AudioFeatures, now_ms: u64) -> VehicleEstimate {
        let values = [f.rms, f.peak, f.zero_crossing_rate, f.spectral_centroid_hz,
            f.dominant_frequency_hz, f.low_band_energy, f.mid_band_energy,
            f.high_band_energy, f.engine_like_confidence];
        if values.iter().any(|v| !v.is_finite()) || f.rms < 0.0 || f.peak < 0.0
            || !(0.0..=1.0).contains(&f.engine_like_confidence) {
            return VehicleEstimate::stale(now_ms, self.last_sample_ms);
        }
        let alpha = if self.last_sample_ms.is_some() { 0.22 } else { 1.0 };
        self.smoothed_rms += alpha * (f.rms - self.smoothed_rms);
        self.smoothed_centroid += alpha * (f.spectral_centroid_hz - self.smoothed_centroid);
        let activity = (f.engine_like_confidence * 0.65
            + (self.smoothed_rms / 0.18).clamp(0.0, 1.0) * 0.20
            + (self.smoothed_centroid / 3_500.0).clamp(0.0, 1.0) * 0.15).clamp(0.0, 1.0);
        let trend = if self.last_sample_ms.is_some() { activity - self.previous_activity } else { 0.0 };
        self.previous_activity = activity;
        self.last_sample_ms = Some(now_ms);
        let (state, confidence) = if activity < 0.12 {
            (VehicleState::NoEngineEvidence, (0.75 - activity).clamp(0.0, 0.75))
        } else if f.engine_like_confidence < 0.28 {
            (VehicleState::PossibleEngine, 0.25 + f.engine_like_confidence * 0.35)
        } else if trend > 0.035 {
            (VehicleState::IncreasingLoad, (f.engine_like_confidence * 0.78).clamp(0.0, 0.78))
        } else if trend < -0.035 {
            (VehicleState::DecreasingLoad, (f.engine_like_confidence * 0.78).clamp(0.0, 0.78))
        } else if activity < 0.38 {
            (VehicleState::IdleOrLowLoad, (f.engine_like_confidence * 0.72).clamp(0.0, 0.72))
        } else {
            (VehicleState::SteadyEngine, (f.engine_like_confidence * 0.70).clamp(0.0, 0.70))
        };
        let estimate = VehicleEstimate { state, confidence, engine_activity: activity,
            load_trend: trend.clamp(-1.0, 1.0), sample_age_ms: 0,
            valid: !matches!(state, VehicleState::NoEngineEvidence | VehicleState::Uncertain) && confidence >= 0.20 };
        self.last_estimate = Some(estimate);
        estimate
    }

    pub fn latest_or_stale(&self, now_ms: u64) -> VehicleEstimate {
        let Some(last_at) = self.last_sample_ms else { return VehicleEstimate::stale(now_ms, None); };
        let age = now_ms.saturating_sub(last_at);
        if age > 750 { return VehicleEstimate::stale(now_ms, Some(last_at)); }
        let Some(mut estimate) = self.last_estimate else { return VehicleEstimate::stale(now_ms, Some(last_at)); };
        estimate.sample_age_ms = age;
        estimate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(confidence: f32, rms: f32, centroid: f32) -> AudioFeatures {
        AudioFeatures { rms, peak: rms, zero_crossing_rate: 0.08, spectral_centroid_hz: centroid,
            dominant_frequency_hz: 110.0, low_band_energy: 0.6, mid_band_energy: 0.3,
            high_band_energy: 0.1, engine_like_confidence: confidence }
    }
    #[test] fn silence_is_not_misreported_as_engine() {
        let mut e = VehicleStateEstimator::default();
        let out = e.ingest(sample(0.0, 0.0, 0.0), 10);
        assert_eq!(out.state, VehicleState::NoEngineEvidence); assert!(!out.valid);
    }
    #[test] fn rising_activity_is_detected_as_trend_not_rpm() {
        let mut e = VehicleStateEstimator::default();
        e.ingest(sample(0.35, 0.04, 400.0), 10);
        let out = e.ingest(sample(0.95, 0.25, 2_500.0), 30);
        assert_eq!(out.state, VehicleState::IncreasingLoad); assert!(out.load_trend > 0.0);
    }
    #[test] fn stale_samples_fail_closed_and_fresh_samples_keep_state() {
        let mut e = VehicleStateEstimator::default();
        let fresh = e.ingest(sample(0.8, 0.2, 1_000.0), 10);
        assert_eq!(e.latest_or_stale(100).state, fresh.state);
        let stale = e.latest_or_stale(800);
        assert!(!stale.valid); assert_eq!(stale.confidence, 0.0); assert_eq!(stale.sample_age_ms, 790);
    }
    #[test] fn non_finite_audio_is_rejected_without_poisoning_estimator() {
        let mut e = VehicleStateEstimator::default();
        let first = e.ingest(sample(0.8, 0.2, 1_000.0), 10);
        assert!(first.valid);

        let mut invalid = sample(1.0, 0.3, 1_500.0);
        invalid.rms = f32::NAN;
        let rejected = e.ingest(invalid, 20);
        assert!(!rejected.valid);
        assert_eq!(rejected.state, VehicleState::Uncertain);

        let recovered = e.ingest(sample(0.82, 0.21, 1_050.0), 30);
        assert!(recovered.valid);
        assert_eq!(recovered.sample_age_ms, 0);
    }
}
