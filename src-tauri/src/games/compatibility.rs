use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputStrategy {
    NativeDualSense,
    NativeGenericGamepad,
    CompatibilityBackend,
    Unsupported,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompatibilityDecision {
    pub strategy: InputStrategy,
    pub reason: String,
    pub may_show_playstation_glyphs: bool,
}

/// Conservative decision policy. Do not infer native support merely because
/// a process is running. Capability records must come from verified per-game
/// data and explicit user-approved compatibility rules.
pub fn decide(
    native_dualsense_verified: bool,
    generic_gamepad_only_verified: bool,
    compatibility_backend_available: bool,
) -> CompatibilityDecision {
    if native_dualsense_verified {
        return CompatibilityDecision {
            strategy: InputStrategy::NativeDualSense,
            reason: "Verified native DualSense support; do not create a virtual device.".into(),
            may_show_playstation_glyphs: true,
        };
    }

    if generic_gamepad_only_verified && compatibility_backend_available {
        return CompatibilityDecision {
            strategy: InputStrategy::CompatibilityBackend,
            reason: "Verified compatibility path available; PlayStation glyphs are not guaranteed.".into(),
            may_show_playstation_glyphs: false,
        };
    }

    CompatibilityDecision {
        strategy: InputStrategy::Unsupported,
        reason: "No verified safe compatibility path is available.".into(),
        may_show_playstation_glyphs: false,
    }
}


#[cfg(test)]
mod tests {
    use super::{decide, InputStrategy};

    #[test]
    fn native_dualsense_always_wins() {
        let decision = decide(true, true, true);
        assert!(matches!(decision.strategy, InputStrategy::NativeDualSense));
        assert!(decision.may_show_playstation_glyphs);
    }

    #[test]
    fn no_unverified_fallback_is_selected() {
        let decision = decide(false, false, true);
        assert!(matches!(decision.strategy, InputStrategy::Unsupported));
        assert!(!decision.may_show_playstation_glyphs);
    }
}
