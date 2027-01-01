use serde::Serialize;

/// The selected output route for a running game. Routing policy is separate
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


/// Provenance of a controller-capability decision. Process names are never a
/// capability source. A future runtime probe may report native support only
/// after it has evidence that the game actually consumes the physical device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityEvidence {
    /// The user explicitly selected the virtual XInput compatibility route
    /// for this validated game profile.
    ExplicitXInputConsent,
    /// A future runtime provider positively verified native DualSense input.
    VerifiedNativeDualSense,
    /// A runtime provider verified that the game consumes a generic gamepad API.
    VerifiedGenericGamepad,
    /// No reliable capability evidence is available.
    Unknown,
}

pub fn decide_from_evidence(
    evidence: CapabilityEvidence,
    compatibility_backend_available: bool,
) -> CompatibilityDecision {
    match evidence {
        CapabilityEvidence::VerifiedNativeDualSense => CompatibilityDecision {
            strategy: InputStrategy::NativeDualSense,
            reason: "Native DualSense input was positively verified; virtual XInput output is suppressed.".into(),
            may_show_playstation_glyphs: true,
        },
        CapabilityEvidence::ExplicitXInputConsent | CapabilityEvidence::VerifiedGenericGamepad if compatibility_backend_available => CompatibilityDecision {
            strategy: InputStrategy::XInputCompatibility,
            reason: "The active game profile explicitly permits the virtual XInput compatibility route.".into(),
            may_show_playstation_glyphs: false,
        },
        CapabilityEvidence::ExplicitXInputConsent | CapabilityEvidence::VerifiedGenericGamepad => CompatibilityDecision {
            strategy: InputStrategy::Unsupported,
            reason: "The profile permits XInput compatibility, but the backend is unavailable.".into(),
            may_show_playstation_glyphs: false,
        },
        CapabilityEvidence::Unknown => CompatibilityDecision {
            strategy: InputStrategy::Unsupported,
            reason: "Controller capability is not verified. No virtual device is started because process identity alone cannot prove which input API the game consumes.".into(),
            may_show_playstation_glyphs: false,
        },
    }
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

/// Choose only from trusted capability evidence. A native DualSense route
/// always suppresses the virtual controller. XInput is selected only when a
/// generic gamepad capability is verified or the user explicitly consents in
/// the matching profile. Unknown games are not guessed: process names cannot reveal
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
    decide_from_evidence(
        match native_support_for_executable(executable) {
            NativeSupport::VerifiedDualSense => CapabilityEvidence::VerifiedNativeDualSense,
            NativeSupport::VerifiedGenericOnly => CapabilityEvidence::VerifiedGenericGamepad,
            NativeSupport::Unknown => CapabilityEvidence::Unknown,
        },
        compatibility_backend_available,
    )
}

/// Executable names alone never prove controller capabilities.
/// Native support needs explicit capability evidence; generic compatibility
/// is configured through validated per-game profiles.
pub fn native_support_for_executable(_executable: &str) -> NativeSupport {
    NativeSupport::Unknown
}

#[cfg(test)]
mod tests {
    use super::{decide, decide_from_evidence, native_support_for_executable, CapabilityEvidence, InputStrategy, NativeSupport};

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
    fn explicit_profile_consent_is_the_only_current_generic_xinput_evidence() {
        let decision = decide_from_evidence(CapabilityEvidence::ExplicitXInputConsent, true);
        assert_eq!(decision.strategy, InputStrategy::XInputCompatibility);
        assert!(decision.reason.contains("explicitly permits"));
    }

    #[test]
    fn unknown_evidence_fails_closed_even_when_backend_is_available() {
        let decision = decide_from_evidence(CapabilityEvidence::Unknown, true);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
        assert!(decision.reason.contains("cannot prove"));
    }

    #[test]
    fn native_route_requires_positive_capability_evidence() {
        let decision = decide_from_evidence(CapabilityEvidence::VerifiedNativeDualSense, true);
        assert_eq!(decision.strategy, InputStrategy::NativeDualSense);
        assert!(decision.may_show_playstation_glyphs);
    }

    #[test]
    fn executable_names_alone_never_authorize_a_controller_route() {
        assert_eq!(native_support_for_executable("any-game.exe"), NativeSupport::Unknown);
        assert_eq!(native_support_for_executable("another-game.exe"), NativeSupport::Unknown);
    }

    #[test]
    fn executable_decision_keeps_unsupported_games_inactive() {
        let decision = super::decision_for_executable("unlisted-game.exe", true);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn unknown_executable_is_not_assumed_native_or_xinput() {
        assert_eq!(native_support_for_executable("unlisted-game.exe"), NativeSupport::Unknown);
    }
}
