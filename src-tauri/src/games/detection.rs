use super::profile::GameProfile;

/// A game-specific adapter may identify a process and bind it to a shared
/// profile. The universal detector consumes this neutral contract without
/// knowing the adapter's executable naming rules.
#[derive(Debug, Clone)]
pub struct AdapterProcessMatch {
    pub executable: String,
    pub profile_id: String,
    pub native_support: super::compatibility::NativeSupport,
}

#[cfg(target_os = "windows")]
pub fn detect_running_profile(profiles: &[GameProfile]) -> Result<Option<GameProfile>, String> {
    let executable_names = compatibility_detection_patterns(profiles);
    let processes = super::process_lifecycle_adapter::enumerate_running_processes(executable_names)?;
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
    let executable_names = compatibility_detection_patterns(profiles);
    let processes = super::process_lifecycle_adapter::enumerate_running_processes(executable_names)?;
    let mut executables = processes.into_iter()
        .map(|process| process.executable.to_ascii_lowercase())
        .collect::<Vec<_>>();
    executables.sort_by_key(|name| {
        if name.eq_ignore_ascii_case("gtaiv.exe") || name.eq_ignore_ascii_case("gtaiv_eflc.exe") { 1 }
        else { 2 }
    });
    let target = resolve_compatibility_target_for_processes(
        profiles,
        &executables,
        backend_available,
    );
    Ok(reject_ambiguous_active_profiles(profiles, &executables, target))
}


fn compatibility_detection_patterns(profiles: &[GameProfile]) -> Vec<String> {
    let mut patterns = profiles.iter()
        .flat_map(|profile| profile.executable_names.iter().cloned())
        .collect::<Vec<_>>();
    patterns
}

fn reject_ambiguous_active_profiles(
    profiles: &[GameProfile],
    executables: &[String],
    mut target: Option<super::compatibility::RunningCompatibilityTarget>,
) -> Option<super::compatibility::RunningCompatibilityTarget> {
    let Some(current) = target.as_mut() else { return target; };
    let active_profile_count = profiles.iter().filter(|profile| {
        profile.executable_names.iter().any(|pattern| {
            !pattern.eq_ignore_ascii_case("steam.exe")
                && executables.iter().any(|executable| executable_matches(pattern, executable))
        })
    }).count();
    // A shared XInput route is not enough to choose between distinct
    // active profiles: their deadzones/inversion settings may differ.
    if active_profile_count > 1
        && current.strategy == super::compatibility::InputStrategy::XInputCompatibility
    {
        current.strategy = super::compatibility::InputStrategy::Unsupported;
        current.reason = "Mehrere unterstützte Spielprofile sind gleichzeitig aktiv. Die Profilparameter sind nicht eindeutig; XInput bleibt deaktiviert, bis nur ein Profil aktiv ist.".into();
    }
    target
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


/// Merge adapter discoveries into the universal routing decision. Adapters
/// provide only process identity, profile identity and verified input
/// capability; the universal XInput backend remains the sole output path.
pub fn resolve_adapter_process_matches(
    profiles: &[GameProfile],
    existing_target: Option<super::compatibility::RunningCompatibilityTarget>,
    adapter_matches: &[AdapterProcessMatch],
    backend_available: bool,
) -> Option<super::compatibility::RunningCompatibilityTarget> {
    if adapter_matches.is_empty() {
        return existing_target;
    }

    if adapter_matches.len() != 1 {
        let names = adapter_matches.iter()
            .map(|item| item.executable.as_str())
            .collect::<Vec<_>>();
        return Some(super::compatibility::RunningCompatibilityTarget {
            executable: names.join(", "),
            strategy: super::compatibility::InputStrategy::Unsupported,
            reason: "Mehrere Adapter melden gleichzeitig aktive Spielprozesse. Die Profilzuordnung ist nicht eindeutig; XInput bleibt deaktiviert.".into(),
        });
    }

    let adapter_match = &adapter_matches[0];
    // Older persisted profiles may still contain a process matcher owned by
    // an adapter. If generic detection reports that exact process, treat it
    // as the same adapter-owned session rather than a second game.
    let expected_suffix = format!("({})", adapter_match.executable.to_ascii_lowercase());
    let existing_target_is_same_process = existing_target.as_ref().is_some_and(|existing| {
        existing.executable.to_ascii_lowercase().ends_with(&expected_suffix)
    });
    if existing_target.is_some() && !existing_target_is_same_process {
        return Some(super::compatibility::RunningCompatibilityTarget {
            executable: format!("{}, {}", existing_target.unwrap().executable, adapter_match.executable),
            strategy: super::compatibility::InputStrategy::Unsupported,
            reason: "Mehrere aktive Spielkontexte wurden von Universal-Erkennung und Adaptern gemeldet. Die Profilzuordnung ist nicht eindeutig; XInput bleibt deaktiviert.".into(),
        });
    }
    let mut matching_profiles = profiles.iter()
        .filter(|profile| profile.id == adapter_match.profile_id);
    let Some(profile) = matching_profiles.next() else {
        return Some(super::compatibility::RunningCompatibilityTarget {
            executable: adapter_match.executable.clone(),
            strategy: super::compatibility::InputStrategy::Unsupported,
            reason: format!("Der Spieladapter verweist auf das nicht vorhandene Profil '{}'. XInput bleibt deaktiviert.", adapter_match.profile_id),
        });
    };
    if matching_profiles.next().is_some() {
        return Some(super::compatibility::RunningCompatibilityTarget {
            executable: adapter_match.executable.clone(),
            strategy: super::compatibility::InputStrategy::Unsupported,
            reason: format!("Die Profil-ID '{}' ist mehrfach vorhanden. XInput bleibt deaktiviert.", adapter_match.profile_id),
        });
    }

    let decision = super::compatibility::decide(
        adapter_match.native_support,
        backend_available,
    );
    Some(super::compatibility::RunningCompatibilityTarget {
        executable: format!("{} ({})", profile.display_name, adapter_match.executable),
        strategy: decision.strategy,
        reason: format!("Adapter '{}': {}", adapter_match.profile_id, decision.reason),
    })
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
                && processes.iter().any(|process| executable_matches(pattern, process))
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
        assert!(executable_matches("SAMPLE.exe", "sample.EXE"));
        assert!(!executable_matches("GTA5.exe", "sample.EXE"));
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
    use super::{profile_fallback_decision, reject_ambiguous_active_profiles, resolve_compatibility_target_for_processes};
    use crate::games::{compatibility::InputStrategy, profile::{default_profiles, GameProfile}};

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

    #[test]
    fn adapter_process_is_routed_through_the_shared_gta_profile() {
        let profiles = default_profiles();
        let adapter_match = super::AdapterProcessMatch {
            executable: "adapter-game.exe".into(),
            profile_id: "gta-v".into(),
            native_support: crate::games::compatibility::NativeSupport::VerifiedGenericOnly,
        };
        let target = super::resolve_adapter_process_matches(&profiles, None, &[adapter_match], true)
            .expect("adapter match should resolve");
        assert_eq!(target.strategy, InputStrategy::XInputCompatibility);
        assert!(target.executable.contains("Grand Theft Auto V"));
        assert!(target.executable.contains("adapter-game.exe"));
    }

    #[test]
    fn adapter_cannot_route_without_its_shared_profile() {
        let target = super::resolve_adapter_process_matches(
            &default_profiles(),
            None,
            &[super::AdapterProcessMatch {
                executable: "adapter-game.exe".into(),
                profile_id: "missing-profile".into(),
                native_support: crate::games::compatibility::NativeSupport::VerifiedGenericOnly,
            }],
            true,
        ).expect("missing profile must fail closed");
        assert_eq!(target.strategy, InputStrategy::Unsupported);
    }

    #[test]
    fn legacy_saved_profile_match_is_deduplicated_with_adapter_match() {
        let profiles = default_profiles();
        let executable = "adapter-game.exe";
        let target = super::resolve_adapter_process_matches(
            &profiles,
            Some(crate::games::compatibility::RunningCompatibilityTarget {
                executable: format!("Grand Theft Auto V ({executable})"),
                strategy: InputStrategy::Unsupported,
                reason: "legacy profile fallback".into(),
            }),
            &[super::AdapterProcessMatch {
                executable: executable.into(),
                profile_id: "gta-v".into(),
                native_support: crate::games::compatibility::NativeSupport::VerifiedGenericOnly,
            }],
            true,
        ).expect("legacy profile should be deduplicated");
        assert_eq!(target.strategy, InputStrategy::XInputCompatibility);
    }

    #[test]
    fn adapter_and_universal_process_conflicts_fail_closed() {
        let target = super::resolve_adapter_process_matches(
            &default_profiles(),
            Some(crate::games::compatibility::RunningCompatibilityTarget {
                executable: "other-game.exe".into(),
                strategy: InputStrategy::XInputCompatibility,
                reason: "generic game".into(),
            }),
            &[super::AdapterProcessMatch {
                executable: "adapter-game.exe".into(),
                profile_id: "gta-v".into(),
                native_support: crate::games::compatibility::NativeSupport::VerifiedGenericOnly,
            }],
            true,
        ).expect("conflicting process contexts must fail closed");
        assert_eq!(target.strategy, InputStrategy::Unsupported);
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
    fn multiple_active_compatibility_profiles_do_not_apply_an_arbitrary_profile() {
        let first = GameProfile {
            id: "first-game".into(),
            display_name: "First Game".into(),
            executable_names: vec!["first-game.exe".into()],
            preferred_strategy: "compatibility".into(),
            deadzone_left: 0.05,
            deadzone_right: 0.05,
            invert_x: false,
            invert_y: false,
            audio_capture_enabled: false,
        };
        let second = GameProfile {
            id: "second-game".into(),
            display_name: "Second Game".into(),
            executable_names: vec!["second-game.exe".into()],
            preferred_strategy: "compatibility".into(),
            deadzone_left: 0.25,
            deadzone_right: 0.30,
            invert_x: true,
            invert_y: false,
            audio_capture_enabled: false,
        };
        let profiles = vec![first, second];
        let target = resolve_compatibility_target_for_processes(
            &profiles,
            &["first-game.exe".into(), "second-game.exe".into()],
            true,
        );
        let target = reject_ambiguous_active_profiles(
            &profiles,
            &["first-game.exe".into(), "second-game.exe".into()],
            target,
        ).expect("active profiles should be detected");
        assert_eq!(target.strategy, InputStrategy::Unsupported);
        assert!(target.reason.contains("Mehrere unterstützte Spielprofile"));
    }

    #[test]
    fn multiple_processes_for_one_profile_keep_the_unique_profile_route() {
        let profile = GameProfile {
            id: "one-game".into(),
            display_name: "One Game".into(),
            executable_names: vec!["game.exe".into(), "game-helper.exe".into()],
            preferred_strategy: "compatibility".into(),
            deadzone_left: 0.08,
            deadzone_right: 0.08,
            invert_x: false,
            invert_y: false,
            audio_capture_enabled: false,
        };
        let profiles = vec![profile];
        let executables = vec!["game.exe".into(), "game-helper.exe".into()];
        let target = resolve_compatibility_target_for_processes(&profiles, &executables, true);
        let target = reject_ambiguous_active_profiles(&profiles, &executables, target)
            .expect("one active profile should resolve");
        assert_eq!(target.strategy, InputStrategy::XInputCompatibility);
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
