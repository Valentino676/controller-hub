//! Local, bounded vehicle-sound profile learning.
//!
//! Profiles are learned only from explicitly labelled calibration samples. The model
//! never invents a vehicle identity from an unlabelled sound and is intentionally
//! separate from the controller/HID input path.
use super::audio_features::AudioFeatures;
use serde::{Deserialize, Serialize};

pub const MAX_VEHICLE_PROFILES: usize = 64;
const FEATURE_COUNT: usize = 7;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleSoundProfile {
    pub label: String,
    pub samples_seen: u32,
    centroid: [f32; FEATURE_COUNT],
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VehicleLearningStore {
    pub schema_version: u32,
    pub profiles: Vec<VehicleSoundProfile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleMatch {
    pub label: Option<String>,
    pub confidence: f32,
    pub distance: f32,
    pub samples_seen: u32,
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningRole {
    SelfVehicle,
    AmbientVehicle,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleLearningStores {
    pub self_store: VehicleLearningStore,
    pub ambient_store: VehicleLearningStore,
}

impl<'de> Deserialize<'de> for VehicleLearningStores {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where D: serde::Deserializer<'de> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase")]
        struct Stored {
            #[serde(default)]
            self_store: Option<VehicleLearningStore>,
            #[serde(default)]
            ambient_store: Option<VehicleLearningStore>,
            // Pre-role schema stored one flat { schemaVersion, profiles } object.
            #[serde(default)]
            schema_version: Option<u32>,
            #[serde(default)]
            profiles: Option<Vec<VehicleSoundProfile>>,
        }
        let stored = Stored::deserialize(deserializer)?;
        if stored.self_store.is_some() || stored.ambient_store.is_some() {
            Ok(Self {
                self_store: stored.self_store.unwrap_or_default(),
                ambient_store: stored.ambient_store.unwrap_or_default(),
            })
        } else if let Some(profiles) = stored.profiles {
            Ok(Self {
                self_store: VehicleLearningStore {
                    schema_version: stored.schema_version.unwrap_or(1),
                    profiles,
                },
                ambient_store: VehicleLearningStore::default(),
            })
        } else {
            Ok(Self::default())
        }
    }
}

impl Default for VehicleLearningStores {
    fn default() -> Self {
        Self { self_store: VehicleLearningStore::default(), ambient_store: VehicleLearningStore::default() }
    }
}
impl VehicleLearningStores {
    pub fn validate(&self) -> Result<(), String> {
        self.self_store.validate()?;
        self.ambient_store.validate()?;
        Ok(())
    }

    /// Train only a role-specific store. Unattributed/mixed samples have no
    /// accepted role and therefore cannot be submitted to this API.
    pub fn label(&mut self, role: LearningRole, label: &str, features: AudioFeatures) -> Result<(), &'static str> {
        match role {
            LearningRole::SelfVehicle => self.self_store.label_sample(label, features),
            LearningRole::AmbientVehicle => self.ambient_store.label_sample(label, features),
        }
    }

    pub fn classify(&self, role: LearningRole, features: AudioFeatures) -> VehicleMatch {
        match role {
            LearningRole::SelfVehicle => self.self_store.classify(features),
            LearningRole::AmbientVehicle => self.ambient_store.classify(features),
        }
    }

    /// Export already-normalized legacy centroids without changing feature values
    /// or sample counts. The central engine uses this only for one-time migration.
    pub fn export_profile_records(&self) -> Vec<(LearningRole, String, u32, [f32; 7])> {
        let mut records = Vec::with_capacity(self.self_store.profiles.len() + self.ambient_store.profiles.len());
        records.extend(self.self_store.profiles.iter().map(|profile| (
            LearningRole::SelfVehicle, profile.label.clone(), profile.samples_seen, profile.centroid,
        )));
        records.extend(self.ambient_store.profiles.iter().map(|profile| (
            LearningRole::AmbientVehicle, profile.label.clone(), profile.samples_seen, profile.centroid,
        )));
        records
    }
}

impl VehicleLearningStore {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version > 1 {
            return Err("Unsupported vehicle-learning store schema version.".into());
        }
        if self.profiles.len() > MAX_VEHICLE_PROFILES {
            return Err(format!("Vehicle-learning store exceeds the {MAX_VEHICLE_PROFILES} profile limit."));
        }
        let mut labels = std::collections::HashSet::with_capacity(self.profiles.len());
        for profile in &self.profiles {
            let label = profile.label.trim();
            // Validate the stored bytes as well as the trimmed display value;
            // otherwise a malicious profile can bypass the limit with padding.
            if label.is_empty() || profile.label.len() > 64 || profile.samples_seen == 0 {
                return Err("Vehicle-learning profile has an invalid label or sample count.".into());
            }
            if !labels.insert(label.to_ascii_lowercase()) {
                return Err(format!("Duplicate vehicle-learning profile label: {label}"));
            }
            if profile.centroid.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value)) {
                return Err(format!("Vehicle-learning profile has invalid feature values: {label}"));
            }
        }
        Ok(())
    }

    pub fn label_sample(&mut self, label: &str, features: AudioFeatures) -> Result<(), &'static str> {
        let label = label.trim();
        if label.is_empty() || label.len() > 64 {
            return Err("Fahrzeugbezeichnung muss 1 bis 64 Zeichen lang sein.");
        }
        let vector = feature_vector(features)?;
        if let Some(profile) = self.profiles.iter_mut().find(|p| p.label.trim().eq_ignore_ascii_case(label)) {
            // Canonicalize legacy padded labels when they are next trained so
            // validation and subsequent lookups use the same normalized key.
            profile.label = label.to_owned();
            let n = profile.samples_seen.min(10_000) as f32;
            // Bounded online mean; adapts slowly after the first calibration samples.
            let alpha = 1.0 / (n + 1.0).min(32.0);
            for (slot, value) in profile.centroid.iter_mut().zip(vector) {
                *slot += alpha * (value - *slot);
            }
            profile.samples_seen = profile.samples_seen.saturating_add(1);
            return Ok(());
        }
        if self.profiles.len() >= MAX_VEHICLE_PROFILES {
            return Err("Maximale Anzahl gespeicherter Fahrzeugprofile erreicht.");
        }
        self.profiles.push(VehicleSoundProfile {
            label: label.to_owned(),
            samples_seen: 1,
            centroid: vector,
        });
        self.schema_version = 1;
        Ok(())
    }

    pub fn classify(&self, features: AudioFeatures) -> VehicleMatch {
        let Ok(vector) = feature_vector(features) else {
            return VehicleMatch { label: None, confidence: 0.0, distance: 1.0, samples_seen: 0 };
        };
        let best = self.profiles.iter().map(|p| {
            let distance = p.centroid.iter().zip(vector).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt();
            (p, distance)
        }).min_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((profile, distance)) if distance <= 0.42 => VehicleMatch {
                label: Some(profile.label.clone()),
                confidence: (1.0 - distance / 0.42).clamp(0.0, 1.0),
                distance,
                samples_seen: profile.samples_seen,
            },
            Some((_, distance)) => VehicleMatch { label: None, confidence: 0.0, distance, samples_seen: 0 },
            None => VehicleMatch { label: None, confidence: 0.0, distance: 1.0, samples_seen: 0 },
        }
    }
}

fn feature_vector(f: AudioFeatures) -> Result<[f32; FEATURE_COUNT], &'static str> {
    // Reject non-finite source values before clamp: f32::clamp maps infinities
    // to the nearest bound, which would otherwise turn corrupt samples into
    // apparently valid training data.
    let raw = [
        f.rms,
        f.zero_crossing_rate,
        f.spectral_centroid_hz,
        f.dominant_frequency_hz,
        f.low_band_energy,
        f.mid_band_energy,
        f.high_band_energy,
    ];
    if raw.iter().any(|value| !value.is_finite())
        || !f.engine_like_confidence.is_finite()
        || f.engine_like_confidence < 0.25
    {
        return Err("Audio-Sample ist nicht zuverlässig genug für Fahrzeuglernen.");
    }

    Ok([
        f.rms.clamp(0.0, 1.0),
        f.zero_crossing_rate.clamp(0.0, 1.0),
        (f.spectral_centroid_hz / 8_000.0).clamp(0.0, 1.0),
        (f.dominant_frequency_hz / 8_000.0).clamp(0.0, 1.0),
        f.low_band_energy.clamp(0.0, 1.0),
        f.mid_band_energy.clamp(0.0, 1.0),
        f.high_band_energy.clamp(0.0, 1.0),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(rms: f32, low: f32, mid: f32, high: f32) -> AudioFeatures {
        AudioFeatures { rms, peak: rms, zero_crossing_rate: 0.1, spectral_centroid_hz: 500.0,
            dominant_frequency_hz: 110.0, low_band_energy: low, mid_band_energy: mid,
            high_band_energy: high, engine_like_confidence: 0.8 }
    }



    #[test]
    fn rejects_oversized_or_invalid_persisted_learning_profiles() {
        let mut oversized = VehicleLearningStore::default();
        oversized.profiles = (0..=MAX_VEHICLE_PROFILES).map(|index| VehicleSoundProfile {
            label: format!("profile-{index}"),
            samples_seen: 1,
            centroid: [0.2; FEATURE_COUNT],
        }).collect();
        assert!(oversized.validate().unwrap_err().contains("limit"));

        let padded_label = VehicleLearningStore {
            schema_version: 1,
            profiles: vec![VehicleSoundProfile {
                label: format!("Vehicle{}", " ".repeat(128)),
                samples_seen: 1,
                centroid: [0.2; FEATURE_COUNT],
            }],
        };
        assert!(padded_label.validate().unwrap_err().contains("invalid label"));

        let invalid = VehicleLearningStore {
            schema_version: 1,
            profiles: vec![VehicleSoundProfile {
                label: "invalid".into(),
                samples_seen: 1,
                centroid: [f32::NAN; FEATURE_COUNT],
            }],
        };
        assert!(invalid.validate().unwrap_err().contains("feature values"));
    }

    #[test]
    fn training_reuses_legacy_label_with_surrounding_whitespace() {
        let mut store = VehicleLearningStore {
            schema_version: 1,
            profiles: vec![VehicleSoundProfile {
                label: "  Coupe  ".into(),
                samples_seen: 1,
                centroid: [0.2; FEATURE_COUNT],
            }],
        };
        store.label_sample("Coupe", f(0.4, 0.7, 0.2, 0.1)).unwrap();
        assert_eq!(store.profiles.len(), 1);
        assert_eq!(store.profiles[0].label, "Coupe");
        assert_eq!(store.profiles[0].samples_seen, 2);
        assert!(store.validate().is_ok());
    }

    #[test]
    fn rejects_duplicate_persisted_vehicle_labels() {
        let mut store = VehicleLearningStore::default();
        store.label_sample("Coupe", f(0.4, 0.7, 0.2, 0.1)).unwrap();
        let mut duplicate = store.profiles[0].clone();
        duplicate.label = "coupe".into();
        store.profiles.push(duplicate);
        assert!(store.validate().unwrap_err().contains("Duplicate"));
    }

    #[test]
    fn migrates_legacy_flat_learning_store_into_self_store() {
        let legacy = VehicleLearningStore::default();
        let mut legacy = legacy;
        legacy.label_sample("Legacy Sport", f(0.4, 0.7, 0.2, 0.1)).unwrap();
        let encoded = serde_json::to_string(&legacy).unwrap();
        let migrated: VehicleLearningStores = serde_json::from_str(&encoded).unwrap();
        assert_eq!(migrated.self_store.profiles.len(), 1);
        assert!(migrated.ambient_store.profiles.is_empty());
    }

    #[test]
    fn self_and_ambient_learning_stores_never_contaminate_each_other() {
        let mut stores = VehicleLearningStores::default();
        let sample = f(0.4, 0.7, 0.2, 0.1);
        stores.label(LearningRole::SelfVehicle, "Self Coupe", sample).unwrap();
        let self_match = stores.classify(LearningRole::SelfVehicle, sample);
        let ambient_match = stores.classify(LearningRole::AmbientVehicle, sample);
        assert_eq!(self_match.label.as_deref(), Some("Self Coupe"));
        assert!(ambient_match.label.is_none());
        stores.label(LearningRole::AmbientVehicle, "Passing SUV", sample).unwrap();
        assert_eq!(stores.self_store.profiles.len(), 1);
        assert_eq!(stores.ambient_store.profiles.len(), 1);
    }

    #[test]
    fn rejects_infinite_audio_features_before_clamping() {
        let mut sample = f(0.4, 0.7, 0.2, 0.1);
        sample.rms = f32::INFINITY;
        assert!(feature_vector(sample).is_err());

        sample.rms = 0.4;
        sample.spectral_centroid_hz = f32::NEG_INFINITY;
        assert!(feature_vector(sample).is_err());

        sample.spectral_centroid_hz = 500.0;
        sample.high_band_energy = f32::INFINITY;
        assert!(feature_vector(sample).is_err());
    }

    #[test]
    fn only_explicitly_labelled_samples_create_profiles() {
        let mut store = VehicleLearningStore::default();
        assert!(store.profiles.is_empty());
        store.label_sample("Sportwagen", f(0.4, 0.7, 0.2, 0.1)).unwrap();
        assert_eq!(store.profiles.len(), 1);
    }

    #[test]
    fn similar_samples_match_and_dissimilar_samples_remain_unknown() {
        let mut store = VehicleLearningStore::default();
        store.label_sample("Sportwagen", f(0.4, 0.7, 0.2, 0.1)).unwrap();
        let matched = store.classify(f(0.41, 0.69, 0.21, 0.1));
        assert_eq!(matched.label.as_deref(), Some("Sportwagen"));
        let unknown = store.classify(f(0.95, 0.0, 0.0, 1.0));
        assert!(unknown.label.is_none());
    }

    #[test]
    fn rejects_low_confidence_training_samples() {
        let mut store = VehicleLearningStore::default();
        let mut bad = f(0.4, 0.7, 0.2, 0.1);
        bad.engine_like_confidence = 0.1;
        assert!(store.label_sample("SUV", bad).is_err());
        assert!(store.profiles.is_empty());
    }
}
