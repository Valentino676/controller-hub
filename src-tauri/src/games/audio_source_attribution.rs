//! Conservative attribution of process-loopback audio to the locally driven engine.
//!
//! This is not blind source separation. It only accepts a candidate when a
//! time-aligned engine-RPM signal from the optional FiveM client adapter strongly
//! co-varies with the captured audio spectrum. Missing/weak correlation remains
//! mixed-scene audio and is never used for vehicle-profile training.
use super::audio_features::AudioFeatures;
use std::collections::VecDeque;

const WINDOW_CAPACITY: usize = 16;
const MIN_SAMPLES: usize = 8;
const MIN_WINDOW_MS: u64 = 1_000;
const MAX_WINDOW_MS: u64 = 1_800;
const MAX_SAMPLE_GAP_MS: u64 = 500;
const MAX_SAMPLE_AGE_MS: u64 = 350;
const MAX_PAIR_DELTA_MS: u64 = 150;
const MIN_RPM_RANGE: f32 = 0.12;
const MIN_CENTROID_RANGE_HZ: f32 = 90.0;
const MIN_ENGINE_CONFIDENCE: f32 = 0.35;
const MIN_CORRELATION: f32 = 0.82;

#[derive(Debug, Clone, Copy)]
struct CorrelationSample {
    engine_rev_ratio: f32,
    spectral_centroid_hz: f32,
    engine_confidence: f32,
    features: AudioFeatures,
    observed_at_ms: u64,
    native_observed_at_ms: u64,
}

#[derive(Debug, Default)]
pub struct VehicleAudioAttributor {
    samples: VecDeque<CorrelationSample>,
}

impl VehicleAudioAttributor {
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    /// Add one newly captured audio feature block paired with a fresh native RPM
    /// value. Callers must not reuse the same audio block for multiple pairs.
    pub fn observe(
        &mut self,
        engine_rev_ratio: f32,
        features: AudioFeatures,
        observed_at_ms: u64,
        native_observed_at_ms: u64,
    ) {
        if observed_at_ms.abs_diff(native_observed_at_ms) > MAX_PAIR_DELTA_MS
            || !engine_rev_ratio.is_finite()
            || !(0.0..=1.0).contains(&engine_rev_ratio)
            || !features.spectral_centroid_hz.is_finite()
            || !(0.0..=24_000.0).contains(&features.spectral_centroid_hz)
            || !features.engine_like_confidence.is_finite()
            || !(0.0..=1.0).contains(&features.engine_like_confidence)
        {
            return;
        }
        if self.samples.back().is_some_and(|last| observed_at_ms <= last.observed_at_ms || native_observed_at_ms <= last.native_observed_at_ms) {
            return;
        }
        self.samples.push_back(CorrelationSample {
            engine_rev_ratio,
            spectral_centroid_hz: features.spectral_centroid_hz,
            engine_confidence: features.engine_like_confidence,
            features,
            observed_at_ms,
            native_observed_at_ms,
        });
        while self.samples.len() > WINDOW_CAPACITY {
            self.samples.pop_front();
        }
    }

    /// Return the most recent audio block that was actually paired with a
    /// unique native RPM sample, and only while the full correlation window
    /// remains valid and fresh.
    pub fn confirmed_features(&self, now_ms: u64) -> Option<AudioFeatures> {
        if !self.confirms_player_engine(now_ms) {
            return None;
        }
        self.samples.back()
            .filter(|sample| now_ms.saturating_sub(sample.observed_at_ms) <= MAX_SAMPLE_AGE_MS)
            .map(|sample| sample.features)
    }

    /// A positive result is a conservative association hint, not proof of
    /// physical source separation. The RPM/audio relationship must be strong,
    /// recent, sufficiently varied and continuous across the complete window.
    pub fn confirms_player_engine(&self, now_ms: u64) -> bool {
        let samples: Vec<_> = self.samples.iter().copied()
            .filter(|sample| now_ms.saturating_sub(sample.observed_at_ms) <= MAX_WINDOW_MS)
            .collect();
        if samples.len() < MIN_SAMPLES {
            return false;
        }
        let first = samples.first().unwrap();
        let last = samples.last().unwrap();
        if last.observed_at_ms.saturating_sub(first.observed_at_ms) < MIN_WINDOW_MS
            || now_ms.saturating_sub(last.observed_at_ms) > MAX_SAMPLE_AGE_MS
            || samples.windows(2).any(|pair|
                pair[1].observed_at_ms.saturating_sub(pair[0].observed_at_ms) > MAX_SAMPLE_GAP_MS)
            || samples.iter().map(|sample| sample.engine_confidence).sum::<f32>()
                / (samples.len() as f32) < MIN_ENGINE_CONFIDENCE
        {
            return false;
        }

        let rpm_min = samples.iter().map(|sample| sample.engine_rev_ratio).fold(f32::INFINITY, f32::min);
        let rpm_max = samples.iter().map(|sample| sample.engine_rev_ratio).fold(f32::NEG_INFINITY, f32::max);
        let centroid_min = samples.iter().map(|sample| sample.spectral_centroid_hz).fold(f32::INFINITY, f32::min);
        let centroid_max = samples.iter().map(|sample| sample.spectral_centroid_hz).fold(f32::NEG_INFINITY, f32::max);
        if rpm_max - rpm_min < MIN_RPM_RANGE || centroid_max - centroid_min < MIN_CENTROID_RANGE_HZ {
            return false;
        }

        let count = samples.len() as f32;
        let rpm_mean = samples.iter().map(|sample| sample.engine_rev_ratio).sum::<f32>() / count;
        let centroid_mean = samples.iter().map(|sample| sample.spectral_centroid_hz).sum::<f32>() / count;
        let covariance = samples.iter().map(|sample| {
            (sample.engine_rev_ratio - rpm_mean) * (sample.spectral_centroid_hz - centroid_mean)
        }).sum::<f32>();
        let rpm_variance = samples.iter().map(|sample| (sample.engine_rev_ratio - rpm_mean).powi(2)).sum::<f32>();
        let centroid_variance = samples.iter().map(|sample| (sample.spectral_centroid_hz - centroid_mean).powi(2)).sum::<f32>();
        if rpm_variance <= f32::EPSILON || centroid_variance <= f32::EPSILON {
            return false;
        }
        let correlation = covariance / (rpm_variance * centroid_variance).sqrt();
        correlation.is_finite() && correlation >= MIN_CORRELATION
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features(centroid: f32) -> AudioFeatures {
        AudioFeatures {
            rms: 0.2, peak: 0.3, zero_crossing_rate: 0.08,
            spectral_centroid_hz: centroid, dominant_frequency_hz: 220.0,
            low_band_energy: 0.6, mid_band_energy: 0.3, high_band_energy: 0.1,
            engine_like_confidence: 0.9,
        }
    }

    #[test]
    fn correlated_engine_rpm_and_audio_can_confirm_candidate_source() {
        let mut attributor = VehicleAudioAttributor::default();
        for index in 0..10 {
            let rpm = 0.2 + index as f32 * 0.07;
            attributor.observe(rpm, features(350.0 + index as f32 * 180.0), index * 250, index * 250);
        }
        assert!(attributor.confirms_player_engine(2_250));
        assert_eq!(attributor.confirmed_features(2_250), Some(features(1_970.0)));
        assert_eq!(attributor.confirmed_features(2_601), None);
    }

    #[test]
    fn passing_vehicle_audio_without_rpm_correlation_is_rejected() {
        let mut attributor = VehicleAudioAttributor::default();
        let centroids = [1_800.0, 400.0, 2_300.0, 700.0, 1_500.0, 500.0, 2_100.0, 850.0, 1_700.0, 600.0];
        for (index, centroid) in centroids.into_iter().enumerate() {
            attributor.observe(0.2 + index as f32 * 0.07, features(centroid), index as u64 * 250, index as u64 * 250);
        }
        assert!(!attributor.confirms_player_engine(2_250));
    }

    #[test]
    fn stable_idle_rpm_is_not_enough_to_claim_an_audio_source() {
        let mut attributor = VehicleAudioAttributor::default();
        for index in 0..10 {
            attributor.observe(0.35, features(500.0 + index as f32 * 100.0), index * 250, index * 250);
        }
        assert!(!attributor.confirms_player_engine(1_350));
    }

    #[test]
    fn stale_or_sparse_windows_fail_closed() {
        let mut attributor = VehicleAudioAttributor::default();
        for index in 0..10 {
            attributor.observe(0.2 + index as f32 * 0.07, features(350.0 + index as f32 * 180.0), index * 700, index * 700);
        }
        assert!(!attributor.confirms_player_engine(6_650));
    }

    #[test]
    fn audio_far_from_native_rpm_timestamp_is_rejected() {
        let mut attributor = VehicleAudioAttributor::default();
        attributor.observe(0.5, features(900.0), 500, 100);
        assert!(attributor.samples.is_empty());
    }

    #[test]
    fn one_native_rpm_tick_cannot_be_reused_for_multiple_audio_blocks() {
        let mut attributor = VehicleAudioAttributor::default();
        attributor.observe(0.2, features(350.0), 100, 100);
        attributor.observe(0.3, features(500.0), 200, 100);
        assert_eq!(attributor.samples.len(), 1);
    }

    #[test]
    fn reset_discards_previous_vehicle_correlation() {
        let mut attributor = VehicleAudioAttributor::default();
        for index in 0..10 {
            attributor.observe(0.2 + index as f32 * 0.07, features(350.0 + index as f32 * 180.0), index * 250, index * 250);
        }
        assert!(attributor.confirms_player_engine(2_250));
        attributor.reset();
        assert!(!attributor.confirms_player_engine(2_250));
    }
}
