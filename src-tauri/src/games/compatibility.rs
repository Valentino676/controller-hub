use serde::Serialize;

/// The selected output route for a running game. This is independent of the
/// user's editable game profiles: the compatibility catalogue is shipped by
/// Controller Hub and is matched against executable names automatically.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputStrategy {
    NativeDualSense,
    XInputCompatibility,
    Unsupported,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NativeSupport {
    Verified,
    NotKnown,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompatibilityDecision {
    pub strategy: InputStrategy,
    pub reason: String,
    pub may_show_playstation_glyphs: bool,
}

/// Resolve the output route using verified native-support evidence and the
/// availability of the universal XInput backend. A native route always wins.
/// Unknown executables use the compatibility route when available; the
/// executable catalogue is maintained by the application, not by user profiles.
///
/// Important: process detection alone is not proof of native DualSense support.
/// Only add an executable to the native catalogue after its support is verified.
pub fn decide(
    native_support: NativeSupport,
    compatibility_backend_available: bool,
) -> CompatibilityDecision {
    if native_support == NativeSupport::Verified {
        return CompatibilityDecision {
            strategy: InputStrategy::NativeDualSense,
            reason: "Native DualSense support is verified; virtual XInput output is suppressed.".into(),
            may_show_playstation_glyphs: true,
        };
    }

    if compatibility_backend_available {
        return CompatibilityDecision {
            strategy: InputStrategy::XInputCompatibility,
            reason: "No verified native DualSense route is registered; use the universal XInput compatibility backend.".into(),
            may_show_playstation_glyphs: false,
        };
    }

    CompatibilityDecision {
        strategy: InputStrategy::Unsupported,
        reason: "The universal XInput compatibility backend is unavailable.".into(),
        may_show_playstation_glyphs: false,
    }
}

/// Executable names with verified native DualSense support. Keep this list
/// deliberately evidence-based; unknown games are handled by XInput fallback.
pub fn native_dualsense_supported(executable: &str) -> bool {
    const VERIFIED_NATIVE_EXECUTABLES: &[&str] = &[
        // Add an executable only after native DualSense support is verified.
    ];
    let executable = executable.rsplit(['/', char::from(92)]).next().unwrap_or(executable);
    VERIFIED_NATIVE_EXECUTABLES
        .iter()
        .any(|known| executable.eq_ignore_ascii_case(known))
}

#[cfg(test)]
mod tests {
    use super::{decide, native_dualsense_supported, InputStrategy, NativeSupport};

    #[test]
    fn verified_native_dualsense_suppresses_virtual_output() {
        let decision = decide(NativeSupport::Verified, true);
        assert_eq!(decision.strategy, InputStrategy::NativeDualSense);
        assert!(decision.may_show_playstation_glyphs);
    }

    #[test]
    fn unknown_game_uses_universal_xinput_when_available() {
        let decision = decide(NativeSupport::NotKnown, true);
        assert_eq!(decision.strategy, InputStrategy::XInputCompatibility);
        assert!(!decision.may_show_playstation_glyphs);
    }

    #[test]
    fn missing_compatibility_backend_is_reported() {
        let decision = decide(NativeSupport::NotKnown, false);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn native_catalogue_does_not_guess_from_process_names() {
        assert!(!native_dualsense_supported("GTAIV.exe"));
        assert!(!native_dualsense_supported("FiveM_b3095_GTAProcess.exe"));
    }
}
