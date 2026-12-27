//! Game-scoped vehicle learning profiles owned by the Universal Learning Engine.
//!
//! This module contains no FiveM or audio-capture dependencies. Game adapters
//! normalize feature vectors and submit explicitly attributed samples here.
//! Profiles are bounded, isolated by game/adapter and role, and never infer
//! labels from unlabelled observations.

use serde::{Deserialize, Serialize};

pub const MAX_VEHICLE_PROFILES: usize = 64;
const FEATURE_COUNT: usize = 7;
const MIN_TRAINING_CONFIDENCE: f32 = 0.25;
const MATCH_DISTANCE_LIMIT: f32 = 0.42;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleProfileRole {
    SelfVehicle,
    AmbientVehicle,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleProfileScope {
    pub game_id: String,
    pub adapter_id: String,
    pub role: VehicleProfileRole,
}

impl VehicleProfileScope {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.game_id.is_empty() || self.game_id.len() > 64
            || self.adapter_id.is_empty() || self.adapter_id.len() > 64
            || !self.game_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
            || !self.adapter_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        {
            return Err("Vehicle profile scope is invalid.");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleProfile {
    pub scope: VehicleProfileScope,
    pub label: String,
    pub samples_seen: u32,
    centroid: [f32; FEATURE_COUNT],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleProfileStore {
    pub schema_version: u32,
    pub profiles: Vec<VehicleProfile>,
}

impl Default for VehicleProfileStore {
    fn default() -> Self {
        Self { schema_version: 1, profiles: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VehicleProfileMatch {
    pub label: Option<String>,
    pub confidence: f32,
    pub distance: f32,
    pub samples_seen: u32,
}

impl VehicleProfileStore {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != 1 || self.profiles.len() > MAX_VEHICLE_PROFILES {
            return Err("Vehicle profile store schema or profile count is unsupported.");
        }
        for (index, profile) in self.profiles.iter().enumerate() {
            profile.scope.validate()?;
            if profile.label.trim().is_empty() || profile.label.len() > 64 || profile.samples_seen == 0
                || profile.centroid.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
                || self.profiles[..index].iter().any(|other|
                    other.scope == profile.scope && other.label.eq_ignore_ascii_case(&profile.label))
            {
                return Err("Vehicle profile store contains invalid or duplicate profile data.");
            }
        }
        Ok(())
    }

    /// Import a validated, already-trained centroid while preserving its sample count.
    /// Used by the one-time migration from the legacy FiveM profile store.
    pub fn import_profile(
        &mut self,
        scope: VehicleProfileScope,
        label: String,
        samples_seen: u32,
        centroid: [f32; FEATURE_COUNT],
    ) -> Result<(), &'static str> {
        scope.validate()?;
        if label.trim().is_empty() || label.len() > 64 || samples_seen == 0
            || centroid.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            || self.profiles.len() >= MAX_VEHICLE_PROFILES
            || self.profiles.iter().any(|profile|
                profile.scope == scope && profile.label.eq_ignore_ascii_case(label.trim()))
        {
            return Err("Legacy vehicle profile cannot be imported safely.");
        }
        self.profiles.push(VehicleProfile {
            scope,
            label: label.trim().to_owned(),
            samples_seen,
            centroid,
        });
        Ok(())
    }

    /// Train only a user-labelled sample with a known attribution scope.
    pub fn label_sample(
        &mut self,
        scope: VehicleProfileScope,
        label: &str,
        features: [f32; FEATURE_COUNT],
        confidence: f32,
    ) -> Result<(), &'static str> {
        scope.validate()?;
        let label = label.trim();
        if label.is_empty() || label.len() > 64 {
            return Err("Vehicle profile label must contain 1 to 64 characters.");
        }
        if !confidence.is_finite() || confidence < MIN_TRAINING_CONFIDENCE || confidence > 1.0
            || features.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err("Vehicle profile sample is invalid or has insufficient confidence.");
        }

        if let Some(profile) = self.profiles.iter_mut().find(|profile|
            profile.scope == scope && profile.label.eq_ignore_ascii_case(label))
        {
            let alpha = 1.0 / (profile.samples_seen.min(31) as f32 + 1.0);
            for (slot, value) in profile.centroid.iter_mut().zip(features) {
                *slot += alpha * (value - *slot);
            }
            profile.samples_seen = profile.samples_seen.saturating_add(1);
            return Ok(());
        }
        if self.profiles.len() >= MAX_VEHICLE_PROFILES {
            return Err("Vehicle profile store reached its profile limit.");
        }
        self.profiles.push(VehicleProfile {
            scope,
            label: label.to_owned(),
            samples_seen: 1,
            centroid: features,
        });
        Ok(())
    }

    pub fn classify(
        &self,
        scope: &VehicleProfileScope,
        features: [f32; FEATURE_COUNT],
    ) -> VehicleProfileMatch {
        if scope.validate().is_err() || features.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) {
            return VehicleProfileMatch { label: None, confidence: 0.0, distance: 1.0, samples_seen: 0 };
        }
        let best = self.profiles.iter().filter(|profile| &profile.scope == scope).map(|profile| {
            let distance = profile.centroid.iter().zip(features)
                .map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt();
            (profile, distance)
        }).min_by(|a, b| a.1.total_cmp(&b.1));

        match best {
            Some((profile, distance)) if distance <= MATCH_DISTANCE_LIMIT => VehicleProfileMatch {
                label: Some(profile.label.clone()),
                confidence: (1.0 - distance / MATCH_DISTANCE_LIMIT).clamp(0.0, 1.0),
                distance,
                samples_seen: profile.samples_seen,
            },
            Some((_, distance)) => VehicleProfileMatch { label: None, confidence: 0.0, distance, samples_seen: 0 },
            None => VehicleProfileMatch { label: None, confidence: 0.0, distance: 1.0, samples_seen: 0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(game: &str, role: VehicleProfileRole) -> VehicleProfileScope {
        VehicleProfileScope { game_id: game.into(), adapter_id: "fivem.telemetry".into(), role }
    }

    #[test]
    fn labelled_profiles_classify_only_within_their_game_and_role() {
        let mut store = VehicleProfileStore::default();
        let vector = [0.2, 0.1, 0.3, 0.4, 0.7, 0.2, 0.1];
        store.label_sample(scope("gta-v", VehicleProfileRole::SelfVehicle), "Coupe", vector, 0.9).unwrap();
        assert_eq!(store.classify(&scope("gta-v", VehicleProfileRole::SelfVehicle), vector).label.as_deref(), Some("Coupe"));
        assert!(store.classify(&scope("racing-game", VehicleProfileRole::SelfVehicle), vector).label.is_none());
        assert!(store.classify(&scope("gta-v", VehicleProfileRole::AmbientVehicle), vector).label.is_none());
    }

    #[test]
    fn low_confidence_and_unlabelled_data_cannot_create_profiles() {
        let mut store = VehicleProfileStore::default();
        let scope = scope("gta-v", VehicleProfileRole::SelfVehicle);
        let vector = [0.2; FEATURE_COUNT];
        assert!(store.label_sample(scope.clone(), "Coupe", vector, 0.1).is_err());
        assert!(store.profiles.is_empty());
        assert!(store.classify(&scope, vector).label.is_none());
    }

    #[test]
    fn profile_updates_use_a_bounded_online_mean_and_round_trip() {
        let mut store = VehicleProfileStore::default();
        let scope = scope("gta-v", VehicleProfileRole::SelfVehicle);
        store.label_sample(scope.clone(), "Coupe", [0.2; FEATURE_COUNT], 0.9).unwrap();
        store.label_sample(scope, " coupe ", [0.4; FEATURE_COUNT], 0.9).unwrap();
        assert_eq!(store.profiles.len(), 1);
        assert_eq!(store.profiles[0].samples_seen, 2);
        store.validate().unwrap();
        let bytes = serde_json::to_vec(&store).unwrap();
        let restored: VehicleProfileStore = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored, store);
    }

    #[cfg(feature = "fivem-telemetry")]
    #[test]
    fn legacy_fivem_profiles_migrate_without_changing_features_roles_or_sample_counts() {
        use crate::games::audio_features::AudioFeatures;
        use crate::games::vehicle_learning::{LearningRole, VehicleLearningStores};

        let mut legacy = VehicleLearningStores::default();
        let sample = AudioFeatures {
            rms: 0.4, peak: 0.5, zero_crossing_rate: 0.1,
            spectral_centroid_hz: 500.0, dominant_frequency_hz: 110.0,
            low_band_energy: 0.7, mid_band_energy: 0.2, high_band_energy: 0.1,
            engine_like_confidence: 0.8,
        };
        legacy.label(LearningRole::SelfVehicle, "Self Coupe", sample).unwrap();
        legacy.label(LearningRole::SelfVehicle, "Self Coupe", sample).unwrap();
        legacy.label(LearningRole::AmbientVehicle, "Passing SUV", sample).unwrap();

        let mut central = VehicleProfileStore::default();
        for (role, label, samples_seen, centroid) in legacy.export_profile_records() {
            let role = match role {
                LearningRole::SelfVehicle => VehicleProfileRole::SelfVehicle,
                LearningRole::AmbientVehicle => VehicleProfileRole::AmbientVehicle,
            };
            central.import_profile(
                VehicleProfileScope { game_id: "gta-v".into(), adapter_id: "fivem.telemetry".into(), role },
                label, samples_seen, centroid,
            ).unwrap();
        }
        central.validate().unwrap();
        assert_eq!(central.profiles.len(), 2);
        let self_scope = scope("gta-v", VehicleProfileRole::SelfVehicle);
        let ambient_scope = scope("gta-v", VehicleProfileRole::AmbientVehicle);
        assert_eq!(central.profiles.iter().find(|p| p.scope == self_scope).unwrap().samples_seen, 2);
        assert_eq!(central.profiles.iter().find(|p| p.scope == ambient_scope).unwrap().samples_seen, 1);
        assert_eq!(
            central.classify(&self_scope, legacy.self_store.classify(sample).label.map(|_| {
                // Use the exact feature normalization used by the legacy store.
                [0.4, 0.1, 500.0 / 8000.0, 110.0 / 8000.0, 0.7, 0.2, 0.1]
            }).unwrap()).label.as_deref(),
            Some("Self Coupe")
        );
    }

    #[test]
    fn corrupt_vectors_and_oversized_stores_are_rejected() {
        let scope_key = scope("gta-v", VehicleProfileRole::SelfVehicle);
        let mut store = VehicleProfileStore::default();
        assert!(store.label_sample(scope_key, "Bad", [f32::NAN; FEATURE_COUNT], 0.9).is_err());
        store.profiles = (0..=MAX_VEHICLE_PROFILES).map(|i| VehicleProfile {
            scope: scope("gta-v", VehicleProfileRole::SelfVehicle),
            label: format!("profile-{i}"),
            samples_seen: 1,
            centroid: [0.2; FEATURE_COUNT],
        }).collect();
        assert!(store.validate().is_err());
    }
}
