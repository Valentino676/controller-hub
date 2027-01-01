use super::profile::GameProfile;
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApplicationClassification {
    UnknownApplication,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedApplication {
    pub process_id: u32,
    pub executable: String,
    pub classification: ApplicationClassification,
    pub controller_capability: super::compatibility::CapabilityEvidence,
}

/// Profile executable names are used only for optional settings and consent.
pub fn tracked_executable_names(profiles: &[GameProfile]) -> Vec<String> {
    let mut names = profiles.iter().flat_map(|profile| profile.executable_names.iter().cloned()).collect::<Vec<_>>();
    names.sort_by_key(|name| name.to_ascii_lowercase());
    names.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    names
}

#[cfg(target_os = "windows")]
pub fn detect_running_applications() -> Result<Vec<DetectedApplication>, String> {
    super::process_lifecycle_adapter::enumerate_running_applications().map(|processes| {
        processes.into_iter().map(|process| DetectedApplication {
            process_id: process.process_id,
            executable: process.executable,
            classification: ApplicationClassification::UnknownApplication,
            controller_capability: super::compatibility::CapabilityEvidence::Unknown,
        }).collect()
    })
}
#[cfg(not(target_os = "windows"))]
pub fn detect_running_applications() -> Result<Vec<DetectedApplication>, String> { Ok(Vec::new()) }

#[cfg(target_os = "windows")]
pub fn detect_running_profile(profiles: &[GameProfile]) -> Result<Option<GameProfile>, String> {
    let processes = super::process_lifecycle_adapter::enumerate_running_processes(tracked_executable_names(profiles))?;
    let names = processes.into_iter().map(|process| process.executable.to_ascii_lowercase()).collect::<Vec<_>>();
    Ok(find_profile_for_processes(profiles, &names))
}
#[cfg(not(target_os = "windows"))]
pub fn detect_running_profile(_profiles: &[GameProfile]) -> Result<Option<GameProfile>, String> { Ok(None) }

#[cfg(target_os = "windows")]
pub fn detect_running_compatibility_target(backend_available: bool) -> Result<Option<super::compatibility::RunningCompatibilityTarget>, String> {
    let applications = detect_running_applications()?;
    let executables = applications.into_iter().map(|application| application.executable.to_ascii_lowercase()).collect::<Vec<_>>();
    Ok(resolve_compatibility_target_for_processes(&executables, backend_available))
}
#[cfg(not(target_os = "windows"))]
pub fn detect_running_compatibility_target(_backend_available: bool) -> Result<Option<super::compatibility::RunningCompatibilityTarget>, String> { Ok(None) }

fn resolve_compatibility_target_for_processes(
    executables: &[String],
    backend_available: bool,
) -> Option<super::compatibility::RunningCompatibilityTarget> {
    let mut matched = executables.iter().map(|executable| {
        let evidence = super::compatibility::capability_evidence_for_executable(executable);
        (executable.clone(), super::compatibility::decide_from_evidence(evidence, backend_available))
    }).collect::<Vec<_>>();
    choose_compatibility_target(std::mem::take(&mut matched))
}

fn choose_compatibility_target(
    mut matched: Vec<(String, super::compatibility::CompatibilityDecision)>,
) -> Option<super::compatibility::RunningCompatibilityTarget> {
    if matched.is_empty() { return None; }
    matched.sort_by(|left, right| left.0.to_ascii_lowercase().cmp(&right.0.to_ascii_lowercase()));
    let names = matched.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>();
    let unsupported = matched.iter().any(|(_, decision)| decision.strategy == super::compatibility::InputStrategy::Unsupported);
    let first_strategy = &matched[0].1.strategy;
    let distinct = matched.iter().any(|(_, decision)| &decision.strategy != first_strategy);
    if unsupported || distinct || matched.len() > 1 {
        return Some(super::compatibility::RunningCompatibilityTarget {
            executable: names.join(", "),
            strategy: super::compatibility::InputStrategy::Unsupported,
            reason: if matched.len() > 1 {
                "Mehrere Anwendungen sind gleichzeitig aktiv. Ohne eindeutige, anwendungsspezifische Controller-Fähigkeit bleibt die automatische XInput-Ausgabe deaktiviert.".into()
            } else { matched[0].1.reason.clone() },
        });
    }
    let (executable, decision) = matched.remove(0);
    Some(super::compatibility::RunningCompatibilityTarget { executable, strategy: decision.strategy, reason: decision.reason })
}

fn find_profile_for_processes(profiles: &[GameProfile], processes: &[String]) -> Option<GameProfile> {
    let mut matching_profiles = profiles.iter().filter(|profile| profile.executable_names.iter().any(|pattern| {
        !pattern.eq_ignore_ascii_case("steam.exe") && processes.iter().any(|process| executable_matches(pattern, process))
    }));
    let selected = matching_profiles.next()?;
    if matching_profiles.next().is_some() { return None; }
    Some(selected.clone())
}
fn executable_matches(pattern: &str, process: &str) -> bool { super::profile::executable_matches(pattern, process) }

#[cfg(test)]
mod tests {
    use super::{choose_compatibility_target, find_profile_for_processes, resolve_compatibility_target_for_processes};
    use crate::games::{compatibility::InputStrategy, profile::default_profiles};

    #[test] fn matches_executable_names_case_insensitively() {
        assert!(super::executable_matches("SAMPLE.exe", "sample.EXE"));
        assert!(!super::executable_matches("other-title.exe", "sample.EXE"));
    }
    #[test] fn overlapping_profiles_do_not_select_an_arbitrary_profile() {
        let mut first = default_profiles().remove(0);
        first.id = "first-profile".into(); first.executable_names = vec!["custom-game.exe".into()];
        let mut second = first.clone(); second.id = "second-profile".into();
        assert!(find_profile_for_processes(&[first, second], &["custom-game.exe".into()]).is_none());
    }
    #[test] fn profile_free_detection_does_not_depend_on_saved_profiles() {
        let target = resolve_compatibility_target_for_processes(&["sample-game.exe".into()], true).unwrap();
        assert_eq!(target.strategy, InputStrategy::Unsupported);
    }
    #[test] fn unknown_application_never_gets_automatic_xinput_without_technical_evidence() {
        let target = resolve_compatibility_target_for_processes(&["unknown-game.exe".into()], true).unwrap();
        assert_eq!(target.strategy, InputStrategy::Unsupported);
        assert!(target.reason.contains("not verified"));
    }
    #[test] fn multiple_running_applications_fail_closed() {
        let target = resolve_compatibility_target_for_processes(&["first-game.exe".into(), "second-game.exe".into()], true).unwrap();
        assert_eq!(target.strategy, InputStrategy::Unsupported);
        assert!(target.reason.contains("Mehrere Anwendungen"));
    }
    #[test] fn no_running_application_returns_no_target() { assert!(choose_compatibility_target(Vec::new()).is_none()); }
}
