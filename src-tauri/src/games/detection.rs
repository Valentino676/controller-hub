use super::profile::GameProfile;

#[cfg(target_os = "windows")]
pub fn detect_running_profile(profiles: &[GameProfile]) -> Result<Option<GameProfile>, String> {
    let processes = super::process_lifecycle_adapter::enumerate_running_processes()?;
    let names = processes.into_iter()
        .map(|process| process.executable.to_ascii_lowercase())
        .collect::<Vec<_>>();
    Ok(find_profile_for_processes(profiles, &names))
}


#[cfg(target_os = "windows")]
pub fn detect_running_compatibility_target(
    backend_available: bool,
    profiles: &[GameProfile],
) -> Result<Option<super::compatibility::RunningCompatibilityTarget>, String> {
    let processes = super::process_lifecycle_adapter::enumerate_running_processes()?;
    let mut executables = processes.into_iter()
        .map(|process| process.executable.to_ascii_lowercase())
        .collect::<Vec<_>>();
    executables.sort_by_key(|name| {
        #[cfg(feature = "fivem-telemetry")]
        if is_fivem_game_process(name) { return 0; }
        if name.eq_ignore_ascii_case("gtaiv.exe") || name.eq_ignore_ascii_case("gtaiv_eflc.exe") { 1 }
        else { 2 }
    });
    Ok(resolve_compatibility_target_for_processes(
        profiles,
        &executables,
        backend_available,
    ))
}


fn resolve_compatibility_target_for_processes(
    profiles: &[GameProfile],
    executables: &[String],
    backend_available: bool,
) -> Option<super::compatibility::RunningCompatibilityTarget> {
    let mut matched = Vec::new();
    for executable in executables {
        let support = super::compatibility::native_support_for_executable(executable);
        if support != super::compatibility::NativeSupport::Unknown {
            matched.push((
                executable.clone(),
                super::compatibility::decide(support, backend_available),
            ));
            continue;
        }

        // The optional FiveM adapter owns launcher/process exclusions.
        #[cfg(feature = "fivem-telemetry")]
        if executable.eq_ignore_ascii_case("fivem.exe") {
            continue;
        }

        // Resolve every unknown running executable independently. Looking up
        // just the first matching profile can miss conflicting routes when
        // several games are open at once.
        let matching_profiles = profiles.iter().filter(|profile| {
            profile.executable_names.iter().any(|pattern| {
                !pattern.eq_ignore_ascii_case("steam.exe") &&
                    executable_matches(pattern, executable)
            })
        }).collect::<Vec<_>>();

        match matching_profiles.as_slice() {
            [] => {}
            [profile] => matched.push((
                format!("{} ({})", profile.display_name, executable),
                profile_fallback_decision(profile, backend_available),
            )),
            _ => matched.push((
                executable.clone(),
                super::compatibility::CompatibilityDecision {
                    strategy: super::compatibility::InputStrategy::Unsupported,
                    reason: "Mehrere Spielprofile passen auf denselben Prozess. XInput bleibt zur Vermeidung doppelter Eingaben deaktiviert.".into(),
                    may_show_playstation_glyphs: false,
                },
            )),
        }
    }
    choose_compatibility_target(matched)
}

fn profile_fallback_decision(
    profile: &GameProfile,
    backend_available: bool,
) -> super::compatibility::CompatibilityDecision {
    if profile.preferred_strategy == "compatibility" {
        super::compatibility::decide(
            super::compatibility::NativeSupport::VerifiedGenericOnly,
            backend_available,
        )
    } else {
        super::compatibility::CompatibilityDecision {
            strategy: super::compatibility::InputStrategy::Unsupported,
            reason: "Für dieses Spiel gibt es noch keinen verifizierten nativen DualSense-Katalogeintrag. Das Profil bevorzugt native Eingabe; XInput bleibt zur Vermeidung doppelter Controller-Eingaben deaktiviert. Stelle das Profil bei Bedarf ausdrücklich auf Kompatibilitätsmodus.".into(),
            may_show_playstation_glyphs: false,
        }
    }
}

fn choose_compatibility_target(
    mut matched: Vec<(String, super::compatibility::CompatibilityDecision)>,
) -> Option<super::compatibility::RunningCompatibilityTarget> {
    if matched.is_empty() {
        return None;
    }

    // Multiple running games can request different input routes. Choosing the
    // first tasklist row would make routing dependent on process-list order.
    // Fail closed instead: the frontend stops virtual XInput for ambiguity.
    let first_strategy = matched[0].1.strategy.clone();
    if matched.iter().any(|(_, decision)| decision.strategy != first_strategy) {
        let names = matched.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
        return Some(super::compatibility::RunningCompatibilityTarget {
            executable: names,
            strategy: super::compatibility::InputStrategy::Unsupported,
            reason: "Mehrere erkannte Spiele verlangen unterschiedliche Eingabestrategien. XInput wird zur Vermeidung doppelter Eingaben nicht automatisch gestartet.".into(),
        });
    }

    matched.sort_by(|left, right| left.0.to_ascii_lowercase().cmp(&right.0.to_ascii_lowercase()));
    let (executable, decision) = matched.remove(0);
    Some(super::compatibility::RunningCompatibilityTarget {
        executable,
        strategy: decision.strategy,
        reason: decision.reason,
    })
}

#[cfg(not(target_os = "windows"))]
pub fn detect_running_compatibility_target(
    _backend_available: bool,
    _profiles: &[GameProfile],
) -> Result<Option<super::compatibility::RunningCompatibilityTarget>, String> {
    Ok(None)
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
pub fn is_fivem_running() -> Result<bool, String> {
    Ok(super::process_lifecycle_adapter::enumerate_running_processes()?
        .iter()
        .any(|process| is_fivem_game_process(&process.executable)))
}

#[cfg(all(not(target_os = "windows"), feature = "fivem-telemetry"))]
pub fn is_fivem_running() -> Result<bool, String> { Ok(false) }

#[cfg(not(target_os = "windows"))]
pub fn detect_running_profile(_profiles: &[GameProfile]) -> Result<Option<GameProfile>, String> {
    Ok(None)
}

fn find_profile_for_processes(profiles: &[GameProfile], processes: &[String]) -> Option<GameProfile> {
    // Resolve every running executable, not just the first matching pattern.
    // If more than one profile claims any active process set, the UI must not
    // silently display an arbitrary profile based on saved-profile order.
    let mut matching_profiles = profiles.iter().filter(|profile| {
        profile.executable_names.iter().any(|pattern| {
            !pattern.eq_ignore_ascii_case("steam.exe")
                && {
                    #[cfg(feature = "fivem-telemetry")]
                    if pattern.eq_ignore_ascii_case("fivem.exe") { return false; }
                    processes.iter().any(|process| executable_matches(pattern, process))
                }
        })
    });

    let selected = matching_profiles.next()?;
    if matching_profiles.next().is_some() {
        return None;
    }
    Some(selected.clone())
}

fn executable_matches(pattern: &str, process: &str) -> bool {
    super::profile::executable_matches(pattern, process)
}

#[cfg(test)]
mod tests {
    use super::{executable_matches, find_profile_for_processes};
    use crate::games::profile::default_profiles;

    #[test]
    fn matches_exact_executable_names_case_insensitively() {
        assert!(executable_matches("FiveM.exe", "fivem.EXE"));
        assert!(!executable_matches("GTA5.exe", "FiveM.exe"));
    }

    #[cfg(feature = "fivem-telemetry")]
    #[test]
    fn supports_fivem_build_wildcard_and_ignores_steam_launcher() {
        let profiles = default_profiles();
        let detected = find_profile_for_processes(
            &profiles,
            &["steam.exe".into(), "FiveM_b3095_GTAProcess.exe".into()],
        );
        assert_eq!(detected.map(|profile| profile.id), Some("gta-v".into()));
    }

    #[cfg(feature = "fivem-telemetry")]
    #[test]
    fn recognizes_fivem_game_process_names() {
        assert!(super::is_fivem_game_process("FiveM_b3095_GTAProcess.exe"));
        assert!(!super::is_fivem_game_process("FiveM.exe"));
        assert!(!super::is_fivem_game_process("GTA5.exe"));
    }

    #[cfg(feature = "fivem-telemetry")]
    #[test]
    fn ignores_fivem_launcher_when_selecting_active_game_profile() {
        let profiles = default_profiles();
        assert!(find_profile_for_processes(&profiles, &["FiveM.exe".into()]).is_none());
        let detected = find_profile_for_processes(
            &profiles,
            &["FiveM.exe".into(), "FiveM_b3095_GTAProcess.exe".into()],
        );
        assert_eq!(detected.map(|profile| profile.id), Some("gta-v".into()));
    }

    #[test]
    fn overlapping_profiles_for_one_process_do_not_select_an_arbitrary_profile() {
        let mut first = default_profiles().remove(0);
        first.id = "first-profile".into();
        first.executable_names = vec!["custom-game.exe".into()];
        let mut second = first.clone();
        second.id = "second-profile".into();

        assert!(find_profile_for_processes(
            &[first, second],
            &["custom-game.exe".into()],
        ).is_none());
    }

    #[test]
    fn multiple_running_game_profiles_do_not_select_the_first_profile() {
        let mut first = default_profiles().remove(0);
        first.id = "first-profile".into();
        first.executable_names = vec!["first-game.exe".into()];
        let mut second = first.clone();
        second.id = "second-profile".into();
        second.executable_names = vec!["second-game.exe".into()];

        assert!(find_profile_for_processes(
            &[first, second],
            &["first-game.exe".into(), "second-game.exe".into()],
        ).is_none());
    }

    #[test]
    fn returns_no_profile_for_unmatched_processes() {
        let profiles = default_profiles();
        assert!(find_profile_for_processes(&profiles, &["notepad.exe".into()]).is_none());
    }
}


/// Returns the verified process identity of the actual FiveM GTA process.
#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
pub fn find_fivem_process_identity() -> Result<Option<super::process_lifecycle_adapter::ProcessIdentity>, String> {
    Ok(super::process_lifecycle_adapter::enumerate_running_processes()?
        .into_iter()
        .find(|process| is_fivem_game_process(&process.executable)))
}

#[cfg(all(not(target_os = "windows"), feature = "fivem-telemetry"))]
pub fn find_fivem_process_identity() -> Result<Option<super::process_lifecycle_adapter::ProcessIdentity>, String> { Ok(None) }

/// Returns the PID of the actual FiveM GTA process (not the launcher).
#[cfg(feature = "fivem-telemetry")]
pub fn find_fivem_process_id() -> Result<Option<u32>, String> {
    Ok(find_fivem_process_identity()?.map(|process| process.pid))
}

#[cfg(feature = "fivem-telemetry")]
fn is_fivem_game_process(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("fivem_b") && name.ends_with("_gtaprocess.exe")
}

#[cfg(test)]
mod compatibility_route_tests {
    use super::choose_compatibility_target;
    use crate::games::compatibility::{CompatibilityDecision, InputStrategy};

    fn decision(strategy: InputStrategy) -> CompatibilityDecision {
        CompatibilityDecision {
            strategy,
            reason: "test".into(),
            may_show_playstation_glyphs: false,
        }
    }

    #[test]
    fn conflicting_running_game_routes_fail_closed() {
        let selected = choose_compatibility_target(vec![
            ("native.exe".into(), decision(InputStrategy::NativeDualSense)),
            ("legacy.exe".into(), decision(InputStrategy::XInputCompatibility)),
        ]).expect("matched targets");
        assert_eq!(selected.strategy, InputStrategy::Unsupported);
        assert!(selected.reason.contains("unterschiedliche Eingabestrategien"));
    }

    #[test]
    fn multiple_games_with_same_route_keep_that_route() {
        let selected = choose_compatibility_target(vec![
            ("legacy-b.exe".into(), decision(InputStrategy::XInputCompatibility)),
            ("legacy-a.exe".into(), decision(InputStrategy::XInputCompatibility)),
        ]).expect("matched targets");
        assert_eq!(selected.strategy, InputStrategy::XInputCompatibility);
        assert_eq!(selected.executable, "legacy-a.exe");
    }

    #[test]
    fn no_verified_game_returns_no_route() {
        assert!(choose_compatibility_target(Vec::new()).is_none());
    }
}


#[cfg(test)]
mod profile_route_tests {
    use super::{profile_fallback_decision, resolve_compatibility_target_for_processes};
    use crate::games::{compatibility::InputStrategy, profile::GameProfile};

    fn profile(preferred_strategy: &str) -> GameProfile {
        GameProfile {
            id: "custom-game".into(),
            display_name: "Custom Game".into(),
            executable_names: vec!["custom-game.exe".into()],
            preferred_strategy: preferred_strategy.into(),
            deadzone_left: 0.08,
            deadzone_right: 0.08,
            invert_x: false,
            invert_y: false,
            audio_capture_enabled: false,
        }
    }

    #[cfg(feature = "fivem-telemetry")]
    #[test]
    fn fivem_launcher_does_not_conflict_with_the_actual_fivem_game_route() {
        let profiles = crate::games::profile::default_profiles();
        let target = resolve_compatibility_target_for_processes(
            &profiles,
            &["fivem.exe".into(), "fivem_b3095_gtaprocess.exe".into()],
            true,
        ).unwrap();
        assert_eq!(target.strategy, InputStrategy::XInputCompatibility);
    }

    #[test]
    fn multiple_unknown_running_games_resolve_each_profile_before_route_selection() {
        let profiles = vec![
            profile("native_first"),
            GameProfile {
                id: "other-game".into(),
                display_name: "Other Game".into(),
                executable_names: vec!["other-game.exe".into()],
                preferred_strategy: "compatibility".into(),
                deadzone_left: 0.08,
                deadzone_right: 0.08,
                invert_x: false,
                invert_y: false,
                audio_capture_enabled: false,
            },
        ];
        let target = resolve_compatibility_target_for_processes(
            &profiles,
            &["custom-game.exe".into(), "other-game.exe".into()],
            true,
        ).unwrap();
        assert_eq!(target.strategy, InputStrategy::Unsupported);
        assert!(target.reason.contains("unterschiedliche Eingabestrategien"));
    }

    #[test]
    fn overlapping_profiles_for_one_process_fail_closed() {
        let profiles = vec![profile("native_first"), profile("compatibility")];
        let target = resolve_compatibility_target_for_processes(
            &profiles,
            &["custom-game.exe".into()],
            true,
        ).unwrap();
        assert_eq!(target.strategy, InputStrategy::Unsupported);
        assert!(target.reason.contains("Mehrere Spielprofile"));
    }

    #[test]
    fn native_first_profile_blocks_unverified_xinput() {
        let decision = profile_fallback_decision(&profile("native_first"), true);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn explicit_compatibility_profile_selects_xinput() {
        let decision = profile_fallback_decision(&profile("compatibility"), true);
        assert_eq!(decision.strategy, InputStrategy::XInputCompatibility);
    }

    #[test]
    fn compatibility_profile_reports_missing_backend() {
        let decision = profile_fallback_decision(&profile("compatibility"), false);
        assert_eq!(decision.strategy, InputStrategy::Unsupported);
    }
}
