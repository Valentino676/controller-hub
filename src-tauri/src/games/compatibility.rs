use serde::Serialize;

/// The selected output route for a running game. This catalogue is separate
/// from editable user profiles and is matched automatically by executable.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputStrategy {
    NativeDualSense,
    XInputCompatibility,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeSupport {
    VerifiedDualSense,
    VerifiedGenericOnly,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompatibilityDecision {
    pub strategy: InputStrategy,
    pub reason: String,
    pub may_show_playstation_glyphs: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunningCompatibilityTarget {
    pub executable: String,
    pub strategy: InputStrategy,
    pub reason: String,
}

/// Choose only from verified capability evidence. A native DualSense route
/// always suppresses the virtual controller. XInput is selected when a game
/// is verified to accept a generic gamepad or explicitly listed as legacy
/// XInput-only. Unknown games are not guessed: process names cannot reveal
/// whether a game opens the physical HID device, and blindly adding XInput
/// could create duplicate input in a native game.
pub fn decide(
    native_support: NativeSupport,
    compatibility_backend_available: bool,
) -> CompatibilityDecision {
    match native_support {
        NativeSupport::VerifiedDualSense => CompatibilityDecision {
            strategy: InputStrategy::NativeDualSense,
            reason: "Native DualSense support is verified; virtual XInput output is suppressed.".into(),
            may_show_playstation_glyphs: true,
        },
        NativeSupport::VerifiedGenericOnly if compatibility_backend_available => CompatibilityDecision {
            strategy: InputStrategy::XInputCompatibility,
            reason: "The game is verified to use a generic gamepad; universal XInput compatibility is selected.".into(),
            may_show_playstation_glyphs: false,
        },
        NativeSupport::VerifiedGenericOnly => CompatibilityDecision {
            strategy: InputStrategy::Unsupported,
            reason: "The game needs XInput compatibility, but the backend is unavailable.".into(),
            may_show_playstation_glyphs: false,
        },
        NativeSupport::Unknown => CompatibilityDecision {
            strategy: InputStrategy::Unsupported,
            reason: "Controller capability is not verified; no virtual device is started to avoid duplicate input.".into(),
            may_show_playstation_glyphs: false,
        },
    }
}

/// Resolve a verified executable into an automatic routing decision.
pub fn decision_for_executable(
    executable: &str,
    compatibility_backend_available: bool,
) -> CompatibilityDecision {
    decide(
        native_support_for_executable(executable),
        compatibility_backend_available,
    )
}

/// Built-in compatibility catalogue. It is intentionally independent from
/// user-created profiles. Add entries only after checking the game's input
/// API; unknown executables remain unknown rather than being guessed.
pub fn native_support_for_executable(executable: &str) -> NativeSupport {
    let executable = executable.rsplit(['/', char::from(92)]).next().unwrap_or(executable);
    // Rockstar explicitly documents DualSense support with adaptive triggers
    // for the Enhanced PC edition. Keep it native so the virtual XInput device
    // is suppressed; the Legacy executable remains on the generic XInput route.
    if executable.eq_ignore_ascii_case("GTA5_Enhanced.exe") {
        return NativeSupport::VerifiedDualSense;
    }

    // FiveM Legacy uses a build-specific game-process executable.
    let lower = executable.to_ascii_lowercase();
    if lower.starts_with("fivem_b") && lower.ends_with("_gtaprocess.exe") {
        return NativeSupport::VerifiedGenericOnly;
    }

    if executable.eq_ignore_ascii_case("GTAIV.exe")
        || executable.eq_ignore_ascii_case("GTAIV_EFLC.exe")
        || executable.eq_ignore_ascii_case("GTA5.exe")
    {
        return NativeSupport::VerifiedGenericOnly;
    }

    NativeSupport::Unknown
}

#[cfg(test)]
mod tests {
    use super::{decide, native_support_for_executable, InputStrategy, NativeSupport};

    #[test]
    fn verified_native_dualsense_suppresses_virtual_output() {
        let decision = decide(NativeSupport::VerifiedDualSense, true);
        assert_eq!(decision.strategy, InputStrategy::NativeDualSense);
        assert!(decision.may_show_playstation_glyphs);
    }

    #[test]
    fn verified_generic_game_uses_xinput_without_user_profile() {
        let decision = decide(NativeSupport::VerifiedGenericOnly, true);
        assert_eq!(decision.strategy, InputStrategy::XInputCompatibility);
    }

    #[test]
    fn unknown_game_is_not_guessed() {
        let decision = decide(NativeSupport::Unknown, true);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn missing_backend_is_reported() {
        let decision = decide(NativeSupport::VerifiedGenericOnly, false);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn catalogue_recognizes_legacy_gta_without_profiles() {
        assert_eq!(native_support_for_executable("GTAIV.exe"), NativeSupport::VerifiedGenericOnly);
        assert_eq!(native_support_for_executable("GTA5.exe"), NativeSupport::VerifiedGenericOnly);
        assert_eq!(native_support_for_executable("GTA5_Enhanced.exe"), NativeSupport::VerifiedDualSense);
    }

    #[test]
    fn fivem_legacy_build_process_uses_generic_xinput_route() {
        for executable in ["FiveM_b3095_GTAProcess.exe", "fivem_b3258_gtaprocess.exe"] {
            assert_eq!(native_support_for_executable(executable), NativeSupport::VerifiedGenericOnly);
        }
        assert_eq!(native_support_for_executable("FiveM.exe"), NativeSupport::Unknown);
        assert_eq!(native_support_for_executable("FiveM_b3095_Launcher.exe"), NativeSupport::Unknown);
    }

    #[test]
    fn executable_decision_keeps_unsupported_games_inactive() {
        let decision = super::decision_for_executable("unlisted-game.exe", true);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn enhanced_gta_uses_native_dualsense_and_suppresses_virtual_xinput() {
        let decision = super::decision_for_executable("GTA5_Enhanced.exe", true);
        assert_eq!(decision.strategy, InputStrategy::NativeDualSense);
        assert!(decision.may_show_playstation_glyphs);
    }

    #[test]
    fn legacy_gta_uses_generic_compatibility_without_user_profile() {
        let decision = super::decision_for_executable("GTAIV.exe", true);
        assert_eq!(decision.strategy, InputStrategy::XInputCompatibility);
    }

    #[test]
    fn unknown_executable_is_not_assumed_native_or_xinput() {
        assert_eq!(native_support_for_executable("unlisted-game.exe"), NativeSupport::Unknown);
    }
}
