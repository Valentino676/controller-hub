//! Central module gating and model-scope resolution for the Universal Learning Engine.
//!
//! The manager is deliberately small and lock-free. Adapters validate observations
//! here before handing them to the learning worker. Modules are disabled by default;
//! enabling one module never enables another module.

use crate::learning_types::{LearningModelKey, LearningModuleId, LearningObservation};
use std::sync::atomic::{AtomicU8, Ordering};

const MODULE_HAPTIC: u8 = 1 << 0;
const MODULE_VEHICLE: u8 = 1 << 1;
const MODULE_COMBAT_ACTION: u8 = 1 << 2;
const MODULE_INPUT: u8 = 1 << 3;
const MODULE_GAME_CONTEXT: u8 = 1 << 4;
const ALL_MODULES: u8 = MODULE_HAPTIC
    | MODULE_VEHICLE
    | MODULE_COMBAT_ACTION
    | MODULE_INPUT
    | MODULE_GAME_CONTEXT;

/// Central policy gate for independently enabled learning modules.
pub struct LearningModuleManager {
    enabled_mask: AtomicU8,
}

impl Default for LearningModuleManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LearningModuleManager {
    pub const fn new() -> Self {
        Self { enabled_mask: AtomicU8::new(0) }
    }

    /// Explicitly enable or disable one module. This never changes other modules.
    pub fn set_enabled(&self, module: LearningModuleId, enabled: bool) {
        let bit = module_bit(module);
        if enabled {
            self.enabled_mask.fetch_or(bit, Ordering::AcqRel);
        } else {
            self.enabled_mask.fetch_and(!bit, Ordering::AcqRel);
        }
    }

    pub fn is_enabled(&self, module: LearningModuleId) -> bool {
        self.enabled_mask.load(Ordering::Acquire) & module_bit(module) != 0
    }

    /// Validate the complete observation and enforce its module's opt-in state.
    /// Returns the isolated model key only when the observation is admissible.
    pub fn admit(&self, observation: &LearningObservation) -> Result<LearningModelKey, &'static str> {
        observation.validate()?;
        if !self.is_enabled(observation.module_id) {
            return Err("Learning module is disabled.");
        }
        Ok(LearningModelKey::from_game(&observation.game, observation.module_id))
    }

    pub fn enabled_mask(&self) -> u8 {
        self.enabled_mask.load(Ordering::Acquire) & ALL_MODULES
    }
}

fn module_bit(module: LearningModuleId) -> u8 {
    match module {
        LearningModuleId::Haptic => MODULE_HAPTIC,
        LearningModuleId::Vehicle => MODULE_VEHICLE,
        LearningModuleId::CombatAction => MODULE_COMBAT_ACTION,
        LearningModuleId::Input => MODULE_INPUT,
        LearningModuleId::GameContext => MODULE_GAME_CONTEXT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learning_types::{
        DataSource, EventContext, GameIdentity, ObservationData, VehicleAttribution,
        LEARNING_DATA_SCHEMA_VERSION,
    };

    fn vehicle_observation(game_id: &str) -> LearningObservation {
        LearningObservation {
            schema_version: LEARNING_DATA_SCHEMA_VERSION,
            game: GameIdentity {
                game_id: game_id.into(),
                adapter_id: "fivem".into(),
                adapter_version: "1.0.0".into(),
            },
            context: EventContext {
                event_type: "vehicle.telemetry".into(),
                session_id: "test-session".into(),
                timestamp_ms: 1_700_000_000_000,
                sequence: 1,
            },
            module_id: LearningModuleId::Vehicle,
            source: DataSource::NativeTelemetry,
            quality: 1.0,
            confidence: 0.9,
            data: ObservationData::Vehicle {
                speed_mps: Some(12.0),
                engine_rpm: Some(2_000.0),
                acceleration_mps2: None,
                lateral_load: None,
                vehicle_class: None,
                attribution: VehicleAttribution::SelfVehicle,
            },
            feedback: None,
        }
    }

    #[test]
    fn all_modules_start_disabled() {
        let manager = LearningModuleManager::new();
        assert_eq!(manager.enabled_mask(), 0);
        for module in [
            LearningModuleId::Haptic,
            LearningModuleId::Vehicle,
            LearningModuleId::CombatAction,
            LearningModuleId::Input,
            LearningModuleId::GameContext,
        ] {
            assert!(!manager.is_enabled(module));
        }
    }

    #[test]
    fn module_enablement_is_independent() {
        let manager = LearningModuleManager::new();
        manager.set_enabled(LearningModuleId::Vehicle, true);
        assert!(manager.is_enabled(LearningModuleId::Vehicle));
        assert!(!manager.is_enabled(LearningModuleId::Haptic));
        assert!(!manager.is_enabled(LearningModuleId::CombatAction));
        manager.set_enabled(LearningModuleId::Vehicle, false);
        assert_eq!(manager.enabled_mask(), 0);
    }

    #[test]
    fn admission_requires_enabled_module_and_valid_observation() {
        let manager = LearningModuleManager::new();
        let observation = vehicle_observation("gta5");
        assert_eq!(manager.admit(&observation), Err("Learning module is disabled."));
        manager.set_enabled(LearningModuleId::Vehicle, true);
        assert!(manager.admit(&observation).is_ok());

        let mut invalid = observation;
        invalid.confidence = f32::NAN;
        assert!(manager.admit(&invalid).is_err());
    }

    #[test]
    fn model_scope_does_not_mix_games_or_modules() {
        let manager = LearningModuleManager::new();
        manager.set_enabled(LearningModuleId::Vehicle, true);
        let first = manager.admit(&vehicle_observation("gta5")).unwrap();
        let second = manager.admit(&vehicle_observation("racing-game")).unwrap();
        assert_ne!(first, second);

        let mut haptic = vehicle_observation("gta5");
        haptic.module_id = LearningModuleId::Haptic;
        assert!(manager.admit(&haptic).is_err());
    }
}
