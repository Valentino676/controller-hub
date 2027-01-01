use serde::Serialize;

/// The selected output route for a running game. Routing policy is separate
/// from editable user profiles and resolved from explicit capability evidence.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputStrategy {
    NativeDualSense,
    XInputCompatibility,
    Unsupported,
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
        CapabilityEvidence::ExplicitXInputConsent if compatibility_backend_available => CompatibilityDecision {
            strategy: InputStrategy::XInputCompatibility,
            reason: "The active game profile explicitly permits the virtual XInput compatibility route.".into(),
            may_show_playstation_glyphs: false,
        },
        CapabilityEvidence::VerifiedGenericGamepad if compatibility_backend_available => CompatibilityDecision {
            strategy: InputStrategy::XInputCompatibility,
            reason: "A capability provider verified that the game consumes a generic gamepad API; virtual XInput is selected.".into(),
            may_show_playstation_glyphs: false,
        },
        CapabilityEvidence::ExplicitXInputConsent | CapabilityEvidence::VerifiedGenericGamepad => CompatibilityDecision {
            strategy: InputStrategy::Unsupported,
            reason: "XInput compatibility is permitted or verified, but the backend is unavailable.".into(),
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

/// Resolve a verified executable into an automatic routing decision.
pub fn decision_for_executable(
    executable: &str,
    compatibility_backend_available: bool,
) -> CompatibilityDecision {
    decide_from_evidence(
        capability_evidence_for_executable(executable),
        compatibility_backend_available,
    )
}

/// Executable names alone never prove controller capabilities.
/// Native support needs explicit capability evidence; generic compatibility
/// is configured through validated per-game profiles.
pub fn capability_evidence_for_executable(_executable: &str) -> CapabilityEvidence {
    // Windows process enumeration proves identity and lifetime, not which
    // controller API a separate process actually opens or consumes.
    CapabilityEvidence::Unknown
}

#[cfg(test)]
mod tests {
    use super::{capability_evidence_for_executable, decide_from_evidence, decision_for_executable, CapabilityEvidence, InputStrategy};

    #[test]
    fn explicit_profile_consent_is_the_only_current_generic_xinput_evidence() {
        let decision = decide_from_evidence(CapabilityEvidence::ExplicitXInputConsent, true);
        assert_eq!(decision.strategy, InputStrategy::XInputCompatibility);
        assert!(decision.reason.contains("explicitly permits"));
    }

    #[test]
    fn verified_generic_capability_can_select_xinput() {
        let decision = decide_from_evidence(CapabilityEvidence::VerifiedGenericGamepad, true);
        assert_eq!(decision.strategy, InputStrategy::XInputCompatibility);
        assert!(decision.reason.contains("capability provider verified"));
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
        assert_eq!(capability_evidence_for_executable("any-game.exe"), CapabilityEvidence::Unknown);
        assert_eq!(capability_evidence_for_executable("another-game.exe"), CapabilityEvidence::Unknown);
        assert_eq!(decision_for_executable("unlisted-game.exe", true).strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn missing_backend_blocks_explicit_xinput_consent() {
        let decision = decide_from_evidence(CapabilityEvidence::ExplicitXInputConsent, false);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
        assert!(decision.reason.contains("backend is unavailable"));
    }
}
