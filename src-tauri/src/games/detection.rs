use super::profile::GameProfile;

#[cfg(target_os = "windows")]
pub fn detect_running_profile(profiles: &[GameProfile]) -> Result<Option<GameProfile>, String> {
    let mut command = std::process::Command::new("tasklist");
    command.args(["/FO", "CSV", "/NH"]);
    // A GUI application must not flash a console window every time process
    // detection runs. CREATE_NO_WINDOW keeps this helper process invisible.
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    // tasklist is an external Windows process. Never let a stalled process
    // accumulate indefinitely in Tauri's blocking thread pool.
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Windows-Prozessliste konnte nicht gestartet werden: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Zeitüberschreitung beim Lesen der Windows-Prozessliste (2 Sekunden).".into());
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Windows-Prozessliste konnte nicht überwacht werden: {error}"));
            }
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("Windows-Prozessliste konnte nicht gelesen werden: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Windows-Prozessliste meldet Fehler: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let processes: Vec<String> = stdout
        .lines()
        .filter_map(|line| {
            let row = line.trim().trim_matches('"');
            let name = row.split("\",\"").next()?.trim();
            (!name.is_empty()).then(|| name.to_ascii_lowercase())
        })
        .collect();

    Ok(find_profile_for_processes(profiles, &processes))
}


#[cfg(target_os = "windows")]
pub fn detect_running_compatibility_target(
    backend_available: bool,
    profiles: &[GameProfile],
) -> Result<Option<super::compatibility::RunningCompatibilityTarget>, String> {
    use std::{os::windows::process::CommandExt, process::Stdio, time::{Duration, Instant}};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|error| format!("Windows-Prozessliste konnte nicht gestartet werden: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) => { let _ = child.kill(); let _ = child.wait(); return Err("Zeitüberschreitung bei der Kompatibilitäts-Prozesserkennung.".into()); }
            Err(error) => { let _ = child.kill(); let _ = child.wait(); return Err(format!("Kompatibilitäts-Prozessstatus konnte nicht geprüft werden: {error}")); }
        }
    }
    let output = child.wait_with_output()
        .map_err(|error| format!("Windows-Prozessliste konnte nicht gelesen werden: {error}"))?;
    if !output.status.success() {
        return Err(format!("Windows-Prozessliste meldet einen Fehler: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let mut executables: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| parse_tasklist_csv_row(line).map(|(name, _)| name))
        .collect();
    executables.sort_by_key(|name| {
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("fivem_b") && lower.ends_with("_gtaprocess.exe") { 0 }
        else if lower.eq_ignore_ascii_case("gtaiv.exe") || lower.eq_ignore_ascii_case("gtaiv_eflc.exe") { 1 }
        else { 2 }
    });
    let mut matched = executables.iter().cloned().filter_map(|executable| {
        let support = super::compatibility::native_support_for_executable(&executable);
        (support != super::compatibility::NativeSupport::Unknown).then(|| {
            let decision = super::compatibility::decide(support, backend_available);
            (executable, decision)
        })
    }).collect::<Vec<_>>();

    // A user-created game profile is an explicit per-game routing preference.
    // For an executable not present in the verified catalogue, "compatibility"
    // opts into XInput; "native_first" fails closed rather than assuming that
    // the game supports DualSense or exposing a second controller blindly.
    if let Some(profile) = find_profile_for_processes(profiles, &executables) {
        let profile_is_catalogued = profile.executable_names.iter().any(|pattern| {
            matched.iter().any(|(executable, _)| executable_matches(pattern, executable))
        });
        if !profile_is_catalogued {
            let decision = profile_fallback_decision(&profile, backend_available);
            matched.push((profile.display_name, decision));
        }
    }

    Ok(choose_compatibility_target(matched))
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

#[cfg(target_os = "windows")]
pub fn is_fivem_running() -> Result<bool, String> {
    use std::{os::windows::process::CommandExt, process::Stdio, time::{Duration, Instant}};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"]).creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|error| format!("FiveM-Prozess konnte nicht geprüft werden: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) => { let _ = child.kill(); let _ = child.wait(); return Err("Zeitüberschreitung bei der FiveM-Prozesserkennung.".into()); }
            Err(error) => { let _ = child.kill(); let _ = child.wait(); return Err(format!("FiveM-Prozessstatus konnte nicht geprüft werden: {error}")); }
        }
    }
    let output = child.wait_with_output().map_err(|error| format!("FiveM-Prozessliste konnte nicht gelesen werden: {error}"))?;
    if !output.status.success() { return Err(format!("Windows-Prozessliste meldet einen Fehler: {}", String::from_utf8_lossy(&output.stderr).trim())); }
    let processes: Vec<String> = String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| {
        let row = line.trim().trim_matches('"');
        let name = row.split("\",\"").next()?.trim();
        (!name.is_empty()).then(|| name.to_ascii_lowercase())
    }).collect();
    Ok(processes.iter().any(|name| name.starts_with("fivem_b") && name.ends_with("_gtaprocess.exe")))
}

#[cfg(not(target_os = "windows"))]
pub fn is_fivem_running() -> Result<bool, String> { Ok(false) }

#[cfg(not(target_os = "windows"))]
pub fn detect_running_profile(_profiles: &[GameProfile]) -> Result<Option<GameProfile>, String> {
    Ok(None)
}

fn find_profile_for_processes(profiles: &[GameProfile], processes: &[String]) -> Option<GameProfile> {
    let mut candidates: Vec<(&GameProfile, &str)> = profiles
        .iter()
        .flat_map(|profile| {
            profile.executable_names.iter().map(move |name| (profile, name.as_str()))
        })
        // Launcher processes are intentionally ignored: Steam remains open
        // while unrelated games run and must not steal their active profile.
        .filter(|(_, pattern)| !pattern.eq_ignore_ascii_case("steam.exe"))
        .collect();

    candidates.sort_by_key(|(_, pattern)| std::cmp::Reverse(pattern.len()));

    for (profile, pattern) in &candidates {
        if processes.iter().any(|process| executable_matches(pattern, process)) {
            return Some((**profile).clone());
        }
    }
    None
}

fn executable_matches(pattern: &str, process: &str) -> bool {
    let pattern = pattern.to_ascii_lowercase();
    let process = process.to_ascii_lowercase();
    if let Some((prefix, suffix)) = pattern.split_once("xxxx") {
        return process.starts_with(prefix) && process.ends_with(suffix);
    }
    if let Some((prefix, suffix)) = pattern.split_once('*') {
        return process.starts_with(prefix) && process.ends_with(suffix);
    }
    pattern == process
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

    #[test]
    fn supports_fivem_build_wildcard_and_ignores_steam_launcher() {
        let profiles = default_profiles();
        let detected = find_profile_for_processes(
            &profiles,
            &["steam.exe".into(), "FiveM_b3095_GTAProcess.exe".into()],
        );
        assert_eq!(detected.map(|profile| profile.id), Some("gta-v".into()));
    }

    #[test]
    fn recognizes_fivem_game_process_names() {
        let matches = |name: &str| { let name = name.to_ascii_lowercase(); name.starts_with("fivem_b") && name.ends_with("_gtaprocess.exe") };
        assert!(matches("FiveM_b3095_GTAProcess.exe"));
        assert!(!matches("FiveM.exe"));
        assert!(!matches("GTA5.exe"));
    }

    #[test]
    fn returns_no_profile_for_unmatched_processes() {
        let profiles = default_profiles();
        assert!(find_profile_for_processes(&profiles, &["notepad.exe".into()]).is_none());
    }
}


/// Returns the PID of the actual FiveM GTA process (not the launcher).
#[cfg(target_os = "windows")]
pub fn find_fivem_process_id() -> Result<Option<u32>, String> {
    use std::{os::windows::process::CommandExt, process::Stdio, time::{Duration, Instant}};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"]).creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("FiveM-Prozessliste konnte nicht gestartet werden: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => { let _ = child.kill(); let _ = child.wait(); return Err("Zeitüberschreitung bei der FiveM-Prozesserkennung.".into()); }
            Err(e) => { let _ = child.kill(); let _ = child.wait(); return Err(format!("FiveM-Prozessstatus konnte nicht geprüft werden: {e}")); }
        }
    }
    let output = child.wait_with_output().map_err(|e| format!("FiveM-Prozessliste konnte nicht gelesen werden: {e}"))?;
    if !output.status.success() {
        return Err(format!("Windows-Prozessliste meldet einen Fehler: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(stdout.lines().filter_map(parse_tasklist_csv_row)
        .find(|(name, _)| {
            let name = name.to_ascii_lowercase();
            name.starts_with("fivem_b") && name.ends_with("_gtaprocess.exe")
        }).map(|(_, pid)| pid))
}

#[cfg(not(target_os = "windows"))]
pub fn find_fivem_process_id() -> Result<Option<u32>, String> { Ok(None) }

fn parse_tasklist_csv_row(line: &str) -> Option<(String, u32)> {
    let mut fields = line.split("\",\"");
    let name = fields.next()?.trim_start_matches('"').trim().to_owned();
    let pid = fields.next()?.trim().trim_matches('"').parse::<u32>().ok()?;
    (!name.is_empty() && pid > 0).then_some((name, pid))
}

#[cfg(test)]
mod process_id_tests {
    use super::parse_tasklist_csv_row;
    #[test]
    fn parses_fivem_process_and_pid() {
        assert_eq!(
            parse_tasklist_csv_row("\"FiveM_b3095_GTAProcess.exe\",\"1234\",\"Console\",\"1\",\"1,234 K\""),
            Some(("FiveM_b3095_GTAProcess.exe".into(), 1234))
        );
    }
    #[test]
    fn rejects_invalid_or_zero_pid() {
        assert_eq!(parse_tasklist_csv_row("\"FiveM.exe\",\"abc\""), None);
        assert_eq!(parse_tasklist_csv_row("\"FiveM.exe\",\"0\""), None);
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
    use super::profile_fallback_decision;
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
