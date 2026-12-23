//! Lightweight, allocation-free feature extraction for game-process PCM audio.
//!
//! Capture is intentionally separate: this module only consumes PCM blocks supplied
//! by the game-independent process-loopback source. It never touches the HID input worker.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioFeatures {
    pub rms: f32,
    pub peak: f32,
    pub zero_crossing_rate: f32,
    pub spectral_centroid_hz: f32,
    pub dominant_frequency_hz: f32,
    pub low_band_energy: f32,
    pub mid_band_energy: f32,
    pub high_band_energy: f32,
    pub engine_like_confidence: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioAnalysisError {
    EmptyBlock,
    InvalidSampleRate,
    NonFiniteSample,
}

pub struct AudioFeatureExtractor {
    sample_rate_hz: u32,
}

impl AudioFeatureExtractor {
    pub fn new(sample_rate_hz: u32) -> Result<Self, AudioAnalysisError> {
        if !(8_000..=192_000).contains(&sample_rate_hz) {
            return Err(AudioAnalysisError::InvalidSampleRate);
        }
        Ok(Self { sample_rate_hz })
    }

    /// Analyze one mono PCM block. The caller owns capture, buffering and scheduling.
    /// No heap allocation, locks, I/O, or controller calls occur here.
    pub fn analyze(&self, samples: &[f32]) -> Result<AudioFeatures, AudioAnalysisError> {
        if samples.is_empty() {
            return Err(AudioAnalysisError::EmptyBlock);
        }
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(AudioAnalysisError::NonFiniteSample);
        }

        let count = samples.len() as f32;
        let mut sum_squares = 0.0_f64;
        let mut peak = 0.0_f32;
        let mut crossings = 0_u32;
        let mut previous = samples[0];
        for &sample in samples {
            let magnitude = sample.abs();
            peak = peak.max(magnitude);
            sum_squares += (sample as f64) * (sample as f64);
            if (sample >= 0.0 && previous < 0.0) || (sample < 0.0 && previous >= 0.0) {
                crossings += 1;
            }
            previous = sample;
        }
        let rms = (sum_squares / samples.len() as f64).sqrt() as f32;
        let zero_crossing_rate = crossings as f32 / count;

        // A compact logarithmic Goertzel bank covers engine fundamentals and harmonics
        // without an FFT dependency or per-block allocation.
        const FREQUENCIES_HZ: [f32; 24] = [
            35.0, 45.0, 60.0, 75.0, 90.0, 110.0, 140.0, 180.0,
            220.0, 280.0, 350.0, 440.0, 550.0, 700.0, 880.0, 1_100.0,
            1_400.0, 1_800.0, 2_200.0, 2_800.0, 3_500.0, 4_400.0, 5_500.0, 7_000.0,
        ];
        let mut total_energy = 0.0_f64;
        let mut weighted_frequency = 0.0_f64;
        let mut strongest_energy = 0.0_f64;
        let mut dominant_frequency_hz = 0.0_f32;
        let mut low = 0.0_f64;
        let mut mid = 0.0_f64;
        let mut high = 0.0_f64;

        for &frequency in FREQUENCIES_HZ.iter().filter(|&&hz| hz < self.sample_rate_hz as f32 * 0.5) {
            let omega = 2.0_f64 * std::f64::consts::PI * frequency as f64
                / self.sample_rate_hz as f64;
            let coefficient = 2.0 * omega.cos();
            let (mut q1, mut q2) = (0.0_f64, 0.0_f64);
            for &sample in samples {
                let q0 = coefficient * q1 - q2 + sample as f64;
                q2 = q1;
                q1 = q0;
            }
            let energy = (q1 * q1 + q2 * q2 - coefficient * q1 * q2).max(0.0);
            total_energy += energy;
            weighted_frequency += frequency as f64 * energy;
            if energy > strongest_energy {
                strongest_energy = energy;
                dominant_frequency_hz = frequency;
            }
            if frequency < 180.0 {
                low += energy;
            } else if frequency < 1_800.0 {
                mid += energy;
            } else {
                high += energy;
            }
        }

        let spectral_centroid_hz = if total_energy > f64::EPSILON {
            (weighted_frequency / total_energy) as f32
        } else {
            0.0
        };
        let band_total = low + mid + high;
        let low_band_energy = if band_total > 0.0 { (low / band_total) as f32 } else { 0.0 };
        let mid_band_energy = if band_total > 0.0 { (mid / band_total) as f32 } else { 0.0 };
        let high_band_energy = if band_total > 0.0 { (high / band_total) as f32 } else { 0.0 };

        // This is only a coarse sound-texture score, not a vehicle/RPM classifier.
        // It intentionally remains conservative until calibrated against real samples.
        let tonal_ratio = if total_energy > 0.0 {
            (strongest_energy / total_energy).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let audible = (rms / 0.08).clamp(0.0, 1.0);
        let engine_like_confidence = (tonal_ratio * 0.55
            + low_band_energy * 0.25
            + (1.0 - zero_crossing_rate.min(0.5) * 2.0) * 0.20)
            * audible;

        Ok(AudioFeatures {
            rms,
            peak,
            zero_crossing_rate,
            spectral_centroid_hz,
            dominant_frequency_hz,
            low_band_energy,
            mid_band_energy,
            high_band_energy,
            engine_like_confidence: engine_like_confidence.clamp(0.0, 1.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioAnalysisError, AudioFeatureExtractor};

    #[test]
    fn rejects_invalid_input() {
        assert_eq!(AudioFeatureExtractor::new(0).err(), Some(AudioAnalysisError::InvalidSampleRate));
        let extractor = AudioFeatureExtractor::new(48_000).unwrap();
        assert_eq!(extractor.analyze(&[]).err(), Some(AudioAnalysisError::EmptyBlock));
        assert_eq!(extractor.analyze(&[0.0, f32::NAN]).err(), Some(AudioAnalysisError::NonFiniteSample));
    }

    #[test]
    fn extracts_tone_frequency_and_level() {
        let sample_rate = 48_000_u32;
        let extractor = AudioFeatureExtractor::new(sample_rate).unwrap();
        let samples: Vec<f32> = (0..4_800)
            .map(|index| (2.0 * std::f32::consts::PI * 440.0 * index as f32 / sample_rate as f32).sin() * 0.5)
            .collect();
        let features = extractor.analyze(&samples).unwrap();
        assert!((features.rms - 0.353).abs() < 0.01);
        assert!((features.dominant_frequency_hz - 440.0).abs() < 15.0);
        assert!(features.engine_like_confidence > 0.0);
    }

    #[test]
    fn silence_does_not_claim_engine_confidence() {
        let extractor = AudioFeatureExtractor::new(48_000).unwrap();
        let features = extractor.analyze(&vec![0.0; 1_024]).unwrap();
        assert_eq!(features.rms, 0.0);
        assert_eq!(features.engine_like_confidence, 0.0);
        assert_eq!(features.dominant_frequency_hz, 0.0);
    }
}
