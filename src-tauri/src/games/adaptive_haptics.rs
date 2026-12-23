//! Low-cost adaptive DualSense trigger resistance derived from trusted self telemetry.
//! This module is pure: it never accesses HID, process memory, or controller input.
use serde::Serialize;
use super::vehicle_reference::HandlingReference;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveTriggerOutput {
    pub throttle_resistance: f32,
    pub brake_resistance: f32,
    pub speed_ratio: f32,
    pub engine_rev_ratio: f32,
}

pub fn calculate_adaptive_triggers(
    throttle: f32,
    brake: f32,
    speed_kmh: Option<f32>,
    engine_rev_ratio: Option<f32>,
    gear: Option<i8>,
    handling: Option<&HandlingReference>,
) -> Option<AdaptiveTriggerOutput> {
    if !throttle.is_finite() || !brake.is_finite()
        || !(0.0..=1.0).contains(&throttle)
        || !(0.0..=1.0).contains(&brake)
        || speed_kmh.is_some_and(|value| !value.is_finite() || !(0.0..=600.0).contains(&value))
        || engine_rev_ratio.is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
        || gear.is_some_and(|value| !(-1..=16).contains(&value))
    {
        return None;
    }

    // handling.meta values are priors, never live telemetry. Missing or unusual
    // values fall back to neutral defaults rather than increasing resistance.
    let max_speed = handling
        .and_then(|value| value.max_flat_velocity)
        .filter(|value| value.is_finite() && (40.0..=500.0).contains(value))
        .unwrap_or(260.0);
    let drive_force = handling
        .and_then(|value| value.drive_force)
        .filter(|value| value.is_finite() && (0.0..=2.0).contains(value))
        .unwrap_or(0.32);
    let brake_force = handling
        .and_then(|value| value.brake_force)
        .filter(|value| value.is_finite() && (0.0..=2.0).contains(value))
        .unwrap_or(1.0);
    let mass = handling
        .and_then(|value| value.mass)
        .filter(|value| value.is_finite() && (500.0..=10_000.0).contains(value))
        .unwrap_or(1_500.0);

    let speed_ratio = (speed_kmh.unwrap_or(0.0) / max_speed).clamp(0.0, 1.0);
    let engine_rev_ratio = engine_rev_ratio.unwrap_or(0.5);
    let gear_factor = match gear {
        Some(-1) => 0.92,
        Some(0) => 0.96,
        Some(value @ 1..=16) => 1.02 - (value as f32 / 16.0) * 0.02,
        _ => 1.0,
    };
    let mass_factor = (mass / 1_500.0).clamp(0.5, 2.0).sqrt().clamp(0.75, 1.25);
    let drive_factor = (0.85 + drive_force * 0.35).clamp(0.75, 1.30);
    let brake_factor = brake_force.clamp(0.70, 1.35);

    // RPM and gear tune the accelerator response; speed, mass and brake force
    // tune braking resistance. Both remain proportional to the player's pedals.
    let throttle_factor = (0.78 + engine_rev_ratio * 0.22) * drive_factor * gear_factor;
    let brake_factor = (0.65 + speed_ratio * 0.35) * brake_factor * mass_factor;

    Some(AdaptiveTriggerOutput {
        throttle_resistance: (throttle * throttle_factor).clamp(0.0, 1.0),
        brake_resistance: (brake * brake_factor).clamp(0.0, 1.0),
        speed_ratio,
        engine_rev_ratio,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn higher_speed_increases_braking_resistance() {
        let low = calculate_adaptive_triggers(0.0, 0.7, Some(0.0), Some(0.25), Some(2), None).unwrap();
        let high = calculate_adaptive_triggers(0.0, 0.7, Some(220.0), Some(0.25), Some(2), None).unwrap();
        assert!(high.brake_resistance > low.brake_resistance);
    }

    #[test]
    fn higher_engine_rev_ratio_increases_accelerator_resistance() {
        let low = calculate_adaptive_triggers(0.8, 0.0, Some(80.0), Some(0.125), Some(3), None).unwrap();
        let high = calculate_adaptive_triggers(0.8, 0.0, Some(80.0), Some(0.9375), Some(3), None).unwrap();
        assert!(high.throttle_resistance > low.throttle_resistance);
    }

    #[test]
    fn handling_reference_changes_the_response_without_replacing_live_values() {
        let mut handling = HandlingReference::default();
        handling.drive_force = Some(0.9);
        handling.brake_force = Some(1.2);
        handling.mass = Some(2_500.0);
        handling.max_flat_velocity = Some(180.0);
        let neutral = calculate_adaptive_triggers(0.7, 0.6, Some(150.0), Some(0.625), Some(4), None).unwrap();
        let referenced = calculate_adaptive_triggers(0.7, 0.6, Some(150.0), Some(0.625), Some(4), Some(&handling)).unwrap();
        assert_ne!(neutral.throttle_resistance, referenced.throttle_resistance);
        assert_ne!(neutral.brake_resistance, referenced.brake_resistance);
        assert_eq!(referenced.speed_ratio, 150.0 / 180.0);
    }

    #[test]
    fn missing_reference_uses_neutral_defaults_and_clamps_outputs() {
        let result = calculate_adaptive_triggers(1.0, 1.0, None, None, None, None).unwrap();
        assert!((0.0..=1.0).contains(&result.throttle_resistance));
        assert!((0.0..=1.0).contains(&result.brake_resistance));
        assert!(calculate_adaptive_triggers(f32::NAN, 0.0, None, None, None, None).is_none());
    }
}
