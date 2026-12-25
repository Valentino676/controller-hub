//! Bounded registry for independently identified vehicle observations.
//!
//! This layer does not perform acoustic source separation. It only tracks
//! observations when an upstream adapter supplies a stable source key. A
//! process-loopback mix must remain one unattributed/mixed observation and
//! must never be split into invented per-vehicle tracks.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MAX_VEHICLE_TRACKS: usize = 16;
pub const TRACK_TTL_MS: u64 = 3_000;
pub const MAX_SOURCE_KEY_BYTES: usize = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleObservationSource {
    NativeGameTelemetry,
    HudOcr,
    SeparatedAudio,
    MixedProcessAudio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleTrackRole {
    SelfVehicle,
    AmbientVehicle,
    Unattributed,
    MixedScene,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleObservation {
    /// Stable identifier assigned by the source adapter, not inferred from
    /// proximity or a transient audio feature.
    pub source_key: String,
    pub source: VehicleObservationSource,
    pub role: VehicleTrackRole,
    pub confidence: f32,
    pub observed_at_ms: u64,
    /// Optional model key from an authoritative source or later classifier.
    pub model_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleTrack {
    pub track_id: u64,
    pub source_key: String,
    pub source: VehicleObservationSource,
    pub role: VehicleTrackRole,
    pub confidence: f32,
    pub first_seen_at_ms: u64,
    pub last_seen_at_ms: u64,
    pub sample_count: u32,
    pub model_key: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleSceneSnapshot {
    pub tracks: Vec<VehicleTrack>,
    pub dropped_observations: u64,
}

#[derive(Debug, Default)]
pub struct VehicleSceneRegistry {
    tracks: HashMap<String, VehicleTrack>,
    next_track_id: u64,
    dropped_observations: u64,
}

impl VehicleSceneRegistry {
    /// Enforce which entity roles each acquisition path is allowed to claim.
    /// In particular, a mixed process loopback can never promote itself into
    /// a self or ambient vehicle, and separated audio cannot claim the player.
    fn source_role_is_valid(source: VehicleObservationSource, role: VehicleTrackRole) -> bool {
        match source {
            VehicleObservationSource::NativeGameTelemetry => matches!(
                role,
                VehicleTrackRole::SelfVehicle | VehicleTrackRole::AmbientVehicle | VehicleTrackRole::Unattributed
            ),
            // HUD/OCR is corroborating evidence, not standalone proof of
            // entity ownership. The attribution layer must combine it with
            // independent continuity or native local-player context first.
            VehicleObservationSource::HudOcr => role == VehicleTrackRole::Unattributed,
            VehicleObservationSource::SeparatedAudio => matches!(
                role,
                VehicleTrackRole::AmbientVehicle | VehicleTrackRole::Unattributed
            ),
            VehicleObservationSource::MixedProcessAudio => role == VehicleTrackRole::MixedScene,
        }
    }

    /// Insert or refresh one source-identified observation. Invalid or stale
    /// observations are rejected; the registry never fabricates source keys.
    pub fn observe(&mut self, observation: VehicleObservation, now_ms: u64) -> bool {
        if !Self::source_role_is_valid(observation.source, observation.role)
            || observation.source_key.is_empty()
            || observation.source_key.len() > MAX_SOURCE_KEY_BYTES
            || observation.source_key.trim() != observation.source_key
            || observation.source_key.chars().any(char::is_control)
            || observation.model_key.as_ref().is_some_and(|key|
                key.is_empty() || key.len() > MAX_SOURCE_KEY_BYTES
                    || key.trim() != key || key.chars().any(char::is_control))
            || !observation.confidence.is_finite()
            || !(0.0..=1.0).contains(&observation.confidence)
            || now_ms.saturating_sub(observation.observed_at_ms) > TRACK_TTL_MS
            || observation.observed_at_ms > now_ms.saturating_add(100)
        {
            self.dropped_observations = self.dropped_observations.saturating_add(1);
            return false;
        }

        self.expire(now_ms);
        if let Some(track) = self.tracks.get_mut(&observation.source_key) {
            // Out-of-order samples cannot roll a track backwards.
            if observation.observed_at_ms < track.last_seen_at_ms {
                self.dropped_observations = self.dropped_observations.saturating_add(1);
                return false;
            }
            track.source = observation.source;
            track.role = observation.role;
            track.confidence = observation.confidence;
            track.last_seen_at_ms = observation.observed_at_ms;
            track.sample_count = track.sample_count.saturating_add(1);
            if observation.model_key.is_some() {
                track.model_key = observation.model_key;
            }
            return true;
        }

        if self.tracks.len() >= MAX_VEHICLE_TRACKS {
            self.dropped_observations = self.dropped_observations.saturating_add(1);
            return false;
        }

        self.next_track_id = self.next_track_id.saturating_add(1).max(1);
        self.tracks.insert(
            observation.source_key.clone(),
            VehicleTrack {
                track_id: self.next_track_id,
                source_key: observation.source_key,
                source: observation.source,
                role: observation.role,
                confidence: observation.confidence,
                first_seen_at_ms: observation.observed_at_ms,
                last_seen_at_ms: observation.observed_at_ms,
                sample_count: 1,
                model_key: observation.model_key,
            },
        );
        true
    }

    pub fn remove_source(&mut self, source_key: &str) -> bool {
        self.tracks.remove(source_key).is_some()
    }

    pub fn expire(&mut self, now_ms: u64) {
        self.tracks.retain(|_, track| {
            now_ms.saturating_sub(track.last_seen_at_ms) <= TRACK_TTL_MS
        });
    }

    pub fn snapshot(&mut self, now_ms: u64) -> VehicleSceneSnapshot {
        self.expire(now_ms);
        let mut tracks: Vec<_> = self.tracks.values().cloned().collect();
        tracks.sort_by_key(|track| track.track_id);
        VehicleSceneSnapshot {
            tracks,
            dropped_observations: self.dropped_observations,
        }
    }

    /// Only a uniquely attributed self track may be used for self-vehicle
    /// control or learning. Multiple self candidates fail closed.
    pub fn confirmed_self_track(&mut self, now_ms: u64) -> Option<VehicleTrack> {
        self.expire(now_ms);
        let mut self_tracks = self
            .tracks
            .values()
            .filter(|track| {
                track.role == VehicleTrackRole::SelfVehicle
                    && track.confidence >= 0.80
                    && track.source != VehicleObservationSource::MixedProcessAudio
            });
        let candidate = self_tracks.next()?.clone();
        if self_tracks.next().is_some() {
            return None;
        }
        Some(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(key: &str, role: VehicleTrackRole, at: u64) -> VehicleObservation {
        VehicleObservation {
            source_key: key.into(),
            source: VehicleObservationSource::SeparatedAudio,
            role,
            confidence: 0.9,
            observed_at_ms: at,
            model_key: None,
        }
    }

    #[test]
    fn removes_self_track_immediately_on_vehicle_exit() {
        let mut scene = VehicleSceneRegistry::default();
        let mut self_observation = observation(
            "fivem-local-player-vehicle",
            VehicleTrackRole::SelfVehicle,
            100,
        );
        self_observation.source = VehicleObservationSource::NativeGameTelemetry;
        assert!(scene.observe(self_observation, 100));
        assert!(scene.remove_source("fivem-local-player-vehicle"));
        assert!(scene.snapshot(100).tracks.is_empty());
    }

    #[test]
    fn keeps_independent_sources_in_separate_tracks() {
        let mut scene = VehicleSceneRegistry::default();
        assert!(scene.observe(observation("source-a", VehicleTrackRole::AmbientVehicle, 100), 100));
        assert!(scene.observe(observation("source-b", VehicleTrackRole::Unattributed, 110), 110));
        let snapshot = scene.snapshot(110);
        assert_eq!(snapshot.tracks.len(), 2);
        assert_ne!(snapshot.tracks[0].track_id, snapshot.tracks[1].track_id);
    }

    #[test]
    fn refreshes_only_the_matching_source_track() {
        let mut scene = VehicleSceneRegistry::default();
        scene.observe(observation("source-a", VehicleTrackRole::AmbientVehicle, 100), 100);
        scene.observe(observation("source-b", VehicleTrackRole::Unattributed, 100), 100);
        scene.observe(observation("source-a", VehicleTrackRole::AmbientVehicle, 200), 200);
        let snapshot = scene.snapshot(200);
        assert_eq!(snapshot.tracks.len(), 2);
        assert_eq!(snapshot.tracks[0].sample_count, 2);
        assert_eq!(snapshot.tracks[1].sample_count, 1);
    }

    #[test]
    fn expires_stale_tracks() {
        let mut scene = VehicleSceneRegistry::default();
        scene.observe(observation("source-a", VehicleTrackRole::AmbientVehicle, 100), 100);
        assert!(scene.snapshot(3_101).tracks.is_empty());
    }

    #[test]
    fn rejects_invalid_and_out_of_order_samples() {
        let mut scene = VehicleSceneRegistry::default();
        scene.observe(observation("source-a", VehicleTrackRole::AmbientVehicle, 200), 200);
        assert!(!scene.observe(observation("source-a", VehicleTrackRole::SelfVehicle, 150), 200));
        let mut invalid = observation("source-b", VehicleTrackRole::SelfVehicle, 200);
        invalid.confidence = f32::NAN;
        assert!(!scene.observe(invalid, 200));
        assert_eq!(scene.snapshot(200).dropped_observations, 2);
    }

    #[test]
    fn rejects_noncanonical_or_oversized_source_and_model_keys() {
        let mut scene = VehicleSceneRegistry::default();
        assert!(!scene.observe(
            observation(" padded-source ", VehicleTrackRole::AmbientVehicle, 100),
            100,
        ));

        let mut oversized_model = observation("source-a", VehicleTrackRole::AmbientVehicle, 100);
        oversized_model.model_key = Some("x".repeat(MAX_SOURCE_KEY_BYTES + 1));
        assert!(!scene.observe(oversized_model, 100));

        let mut padded_model = observation("source-b", VehicleTrackRole::AmbientVehicle, 100);
        padded_model.model_key = Some(" model ".into());
        assert!(!scene.observe(padded_model, 100));
        assert!(scene.snapshot(100).tracks.is_empty());
    }

    #[test]
    fn registry_is_bounded() {
        let mut scene = VehicleSceneRegistry::default();
        for index in 0..MAX_VEHICLE_TRACKS {
            assert!(scene.observe(
                observation(&format!("source-{index}"), VehicleTrackRole::AmbientVehicle, 100),
                100,
            ));
        }
        assert!(!scene.observe(observation("overflow", VehicleTrackRole::AmbientVehicle, 100), 100));
        assert_eq!(scene.snapshot(100).tracks.len(), MAX_VEHICLE_TRACKS);
    }

    #[test]
    fn mixed_process_audio_cannot_claim_any_vehicle_identity() {
        let mut scene = VehicleSceneRegistry::default();
        for role in [VehicleTrackRole::SelfVehicle, VehicleTrackRole::AmbientVehicle, VehicleTrackRole::Unattributed] {
            let mut sample = observation("process-mix", role, 100);
            sample.source = VehicleObservationSource::MixedProcessAudio;
            assert!(!scene.observe(sample, 100));
        }
        assert!(scene.snapshot(100).tracks.is_empty());
    }

    #[test]
    fn separated_audio_cannot_claim_the_players_vehicle() {
        let mut scene = VehicleSceneRegistry::default();
        let mut sample = observation("audio-source", VehicleTrackRole::SelfVehicle, 100);
        sample.source = VehicleObservationSource::SeparatedAudio;
        assert!(!scene.observe(sample, 100));
        assert!(scene.confirmed_self_track(100).is_none());
    }

    #[test]
    fn hud_ocr_cannot_claim_self_or_ambient_identity_without_corroboration() {
        let mut scene = VehicleSceneRegistry::default();
        for role in [VehicleTrackRole::SelfVehicle, VehicleTrackRole::AmbientVehicle] {
            let mut sample = observation("hud-source", role, 100);
            sample.source = VehicleObservationSource::HudOcr;
            assert!(!scene.observe(sample, 100));
        }
        assert!(scene.snapshot(100).tracks.is_empty());
    }

    #[test]
    fn mixed_process_audio_cannot_confirm_self_vehicle() {
        let mut scene = VehicleSceneRegistry::default();
        let mut sample = observation("process-mix", VehicleTrackRole::SelfVehicle, 100);
        sample.source = VehicleObservationSource::MixedProcessAudio;
        scene.observe(sample, 100);
        assert!(scene.confirmed_self_track(100).is_none());
    }

    #[test]
    fn ambiguous_multiple_self_tracks_fail_closed() {
        let mut scene = VehicleSceneRegistry::default();
        let mut first = observation("native-a", VehicleTrackRole::SelfVehicle, 100);
        first.source = VehicleObservationSource::NativeGameTelemetry;
        let mut second = observation("native-b", VehicleTrackRole::SelfVehicle, 100);
        second.source = VehicleObservationSource::NativeGameTelemetry;
        assert!(scene.observe(first, 100));
        assert!(scene.observe(second, 100));
        assert_eq!(scene.snapshot(100).tracks.len(), 2);
        assert!(scene.confirmed_self_track(100).is_none());
    }
}
