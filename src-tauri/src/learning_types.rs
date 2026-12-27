//! Shared, versioned data contracts for the Universal Learning Engine.
//!
//! Game adapters normalize source-specific telemetry into these types. Learning
//! modules consume only validated observations; they do not depend on a game's
//! native telemetry representation. This module intentionally contains no I/O,
//! worker, persistence, or controller-output logic.

use serde::{Deserialize, Serialize};

pub const LEARNING_DATA_SCHEMA_VERSION: u32 = 1;
pub const MAX_GAME_ID_BYTES: usize = 96;
pub const MAX_ADAPTER_ID_BYTES: usize = 96;
pub const MAX_EVENT_TYPE_BYTES: usize = 96;
pub const MAX_SESSION_ID_BYTES: usize = 128;
pub const MAX_LABEL_BYTES: usize = 64;
pub const MAX_PROPOSAL_REASON_BYTES: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameIdentity {
    pub game_id: String,
    pub adapter_id: String,
    pub adapter_version: String,
}

impl GameIdentity {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_identifier(&self.game_id, MAX_GAME_ID_BYTES) {
            return Err("Invalid game identifier.");
        }
        if !valid_identifier(&self.adapter_id, MAX_ADAPTER_ID_BYTES) {
            return Err("Invalid adapter identifier.");
        }
        if self.adapter_version.trim().is_empty() || self.adapter_version.len() > 48 {
            return Err("Invalid adapter version.");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventContext {
    pub event_type: String,
    pub session_id: String,
    pub timestamp_ms: u64,
    pub sequence: u64,
}

impl EventContext {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_identifier(&self.event_type, MAX_EVENT_TYPE_BYTES) {
            return Err("Invalid event type.");
        }
        if self.session_id.trim().is_empty() || self.session_id.len() > MAX_SESSION_ID_BYTES {
            return Err("Invalid session identifier.");
        }
        if self.timestamp_ms == 0 {
            return Err("Event timestamp must be non-zero.");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningModuleId {
    Haptic,
    Vehicle,
    CombatAction,
    Input,
    GameContext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataSource {
    NativeTelemetry,
    GameAdapter,
    HudOcr,
    AudioAnalysis,
    ControllerInput,
    HapticOutput,
    UserCalibration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserFeedback {
    Positive,
    Neutral,
    Negative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleAttribution {
    SelfVehicle,
    AmbientVehicle,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ObservationData {
    Vehicle {
        speed_mps: Option<f32>,
        engine_rpm: Option<f32>,
        acceleration_mps2: Option<f32>,
        lateral_load: Option<f32>,
        vehicle_class: Option<String>,
        attribution: VehicleAttribution,
    },
    Haptic {
        effect_id: String,
        applied_intensity: f32,
        dispatch_latency_ms: f32,
        delivered: bool,
    },
    CombatAction {
        action: CombatActionKind,
        category: Option<String>,
        magnitude: Option<f32>,
    },
    Input {
        control: InputControl,
        value: f32,
        deadzone: Option<f32>,
        latency_ms: Option<f32>,
    },
    GameContext {
        context: GameContextKind,
        active: bool,
    },
}

impl ObservationData {
    fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Vehicle { speed_mps, engine_rpm, acceleration_mps2, lateral_load, vehicle_class, .. } => {
                if !optional_in_range(*speed_mps, 0.0, 500.0)
                    || !optional_in_range(*engine_rpm, 0.0, 100_000.0)
                    || !optional_in_range(*acceleration_mps2, -200.0, 200.0)
                    || !optional_in_range(*lateral_load, -20.0, 20.0)
                {
                    return Err("Vehicle observation contains an invalid numeric value.");
                }
                if vehicle_class.as_ref().is_some_and(|value| !valid_label(value)) {
                    return Err("Vehicle class label is invalid.");
                }
            }
            Self::Haptic { effect_id, applied_intensity, dispatch_latency_ms, .. } => {
                if !valid_identifier(effect_id, MAX_EVENT_TYPE_BYTES)
                    || !in_range(*applied_intensity, 0.0, 1.0)
                    || !in_range(*dispatch_latency_ms, 0.0, 10_000.0)
                {
                    return Err("Haptic observation is invalid.");
                }
            }
            Self::CombatAction { category, magnitude, .. } => {
                if category.as_ref().is_some_and(|value| !valid_label(value))
                    || !optional_in_range(*magnitude, 0.0, 1_000_000.0)
                {
                    return Err("Combat/action observation is invalid.");
                }
            }
            Self::Input { value, deadzone, latency_ms, .. } => {
                if !in_range(*value, -1.0, 1.0)
                    || !optional_in_range(*deadzone, 0.0, 1.0)
                    || !optional_in_range(*latency_ms, 0.0, 10_000.0)
                {
                    return Err("Input observation is invalid.");
                }
            }
            Self::GameContext { .. } => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CombatActionKind {
    Shot,
    Hit,
    Reload,
    WeaponChanged,
    Interaction,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputControl {
    LeftStickX,
    LeftStickY,
    RightStickX,
    RightStickY,
    LeftTrigger,
    RightTrigger,
    Button,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameContextKind {
    OnFoot,
    InVehicle,
    Combat,
    Menu,
    Exploration,
    Unknown,
}

/// A normalized observation. Quality and confidence are independent: quality
/// describes source integrity; confidence describes certainty of interpretation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningObservation {
    pub schema_version: u32,
    pub game: GameIdentity,
    pub context: EventContext,
    pub module_id: LearningModuleId,
    pub source: DataSource,
    pub quality: f32,
    pub confidence: f32,
    pub data: ObservationData,
    pub feedback: Option<UserFeedback>,
}

impl LearningObservation {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != LEARNING_DATA_SCHEMA_VERSION {
            return Err("Unsupported learning observation schema version.");
        }
        self.game.validate()?;
        self.context.validate()?;
        if !in_range(self.quality, 0.0, 1.0) || !in_range(self.confidence, 0.0, 1.0) {
            return Err("Observation quality and confidence must be between zero and one.");
        }
        let matches_module = matches!(
            (&self.module_id, &self.data),
            (LearningModuleId::Vehicle, ObservationData::Vehicle { .. })
                | (LearningModuleId::Haptic, ObservationData::Haptic { .. })
                | (LearningModuleId::CombatAction, ObservationData::CombatAction { .. })
                | (LearningModuleId::Input, ObservationData::Input { .. })
                | (LearningModuleId::GameContext, ObservationData::GameContext { .. })
        );
        if !matches_module {
            return Err("Observation payload does not match its learning module.");
        }
        self.data.validate()
    }
}

/// Models are isolated by game, adapter and module. Adapter version is metadata,
/// not part of the key, so compatible adapter updates do not silently fork a model.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningModelKey {
    pub game_id: String,
    pub adapter_id: String,
    pub module_id: LearningModuleId,
}

impl LearningModelKey {
    pub fn from_game(game: &GameIdentity, module_id: LearningModuleId) -> Self {
        Self {
            game_id: game.game_id.clone(),
            adapter_id: game.adapter_id.clone(),
            module_id,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_identifier(&self.game_id, MAX_GAME_ID_BYTES)
            || !valid_identifier(&self.adapter_id, MAX_ADAPTER_ID_BYTES)
        {
            return Err("Invalid learning model key.");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalTarget {
    TriggerResistance,
    VibrationIntensity,
    HapticTiming,
    InputDeadzone,
    InputSensitivity,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningProposal {
    pub proposal_id: String,
    pub model_key: LearningModelKey,
    pub target: ProposalTarget,
    pub suggested_value: f32,
    pub confidence: f32,
    pub reason_code: String,
}

impl LearningProposal {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_identifier(&self.proposal_id, 96) {
            return Err("Invalid learning proposal identifier.");
        }
        self.model_key.validate()?;
        if !in_range(self.suggested_value, 0.0, 1.0) || !in_range(self.confidence, 0.0, 1.0) {
            return Err("Learning proposal values must be between zero and one.");
        }
        if !valid_identifier(&self.reason_code, MAX_PROPOSAL_REASON_BYTES) {
            return Err("Invalid learning proposal reason code.");
        }
        Ok(())
    }
}

fn valid_identifier(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':')
        })
}

fn valid_label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= MAX_LABEL_BYTES
}

fn in_range(value: f32, min: f32, max: f32) -> bool {
    value.is_finite() && (min..=max).contains(&value)
}

fn optional_in_range(value: Option<f32>, min: f32, max: f32) -> bool {
    value.is_none_or(|number| in_range(number, min, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vehicle_observation() -> LearningObservation {
        LearningObservation {
            schema_version: LEARNING_DATA_SCHEMA_VERSION,
            game: GameIdentity {
                game_id: "gta5".into(),
                adapter_id: "fivem".into(),
                adapter_version: "1.0.0".into(),
            },
            context: EventContext {
                event_type: "vehicle.telemetry".into(),
                session_id: "session-1".into(),
                timestamp_ms: 1_700_000_000_000,
                sequence: 1,
            },
            module_id: LearningModuleId::Vehicle,
            source: DataSource::NativeTelemetry,
            quality: 1.0,
            confidence: 0.95,
            data: ObservationData::Vehicle {
                speed_mps: Some(20.0),
                engine_rpm: Some(3_000.0),
                acceleration_mps2: None,
                lateral_load: None,
                vehicle_class: Some("sports".into()),
                attribution: VehicleAttribution::SelfVehicle,
            },
            feedback: None,
        }
    }

    #[test]
    fn accepts_valid_vehicle_observation_and_keeps_missing_values_unknown() {
        let observation = vehicle_observation();
        assert!(observation.validate().is_ok());
        if let ObservationData::Vehicle { acceleration_mps2, .. } = observation.data {
            assert_eq!(acceleration_mps2, None);
        } else {
            panic!("expected vehicle observation");
        }
    }

    #[test]
    fn rejects_payload_for_wrong_module() {
        let mut observation = vehicle_observation();
        observation.module_id = LearningModuleId::Haptic;
        assert_eq!(
            observation.validate(),
            Err("Observation payload does not match its learning module.")
        );
    }

    #[test]
    fn rejects_non_finite_or_out_of_range_values() {
        let mut observation = vehicle_observation();
        observation.quality = f32::NAN;
        assert!(observation.validate().is_err());

        let mut observation = vehicle_observation();
        if let ObservationData::Vehicle { speed_mps, .. } = &mut observation.data {
            *speed_mps = Some(f32::INFINITY);
        }
        assert!(observation.validate().is_err());
    }

    #[test]
    fn model_keys_keep_games_and_adapters_separate() {
        let first = vehicle_observation();
        let mut second = vehicle_observation();
        second.game.game_id = "another-game".into();
        assert_ne!(
            LearningModelKey::from_game(&first.game, first.module_id),
            LearningModelKey::from_game(&second.game, second.module_id)
        );
    }

    #[test]
    fn proposal_requires_bounded_values_and_valid_model_key() {
        let proposal = LearningProposal {
            proposal_id: "proposal-1".into(),
            model_key: LearningModelKey::from_game(
                &vehicle_observation().game,
                LearningModuleId::Vehicle,
            ),
            target: ProposalTarget::TriggerResistance,
            suggested_value: 0.7,
            confidence: 0.9,
            reason_code: "validated_vehicle_pattern".into(),
        };
        assert!(proposal.validate().is_ok());
        let mut invalid = proposal;
        invalid.suggested_value = 1.1;
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn rejects_unsupported_schema_version() {
        let mut observation = vehicle_observation();
        observation.schema_version = LEARNING_DATA_SCHEMA_VERSION + 1;
        assert_eq!(
            observation.validate(),
            Err("Unsupported learning observation schema version.")
        );
    }
}
