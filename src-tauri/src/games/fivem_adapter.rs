//! Optional FiveM process adapter.
//!
//! FiveM-specific executable identification and launcher handling live here;
//! generic game detection, profiles and session coordination do not depend on it.
use super::process_lifecycle_adapter::ProcessIdentity;
use super::compatibility::NativeSupport;
use super::detection::AdapterProcessMatch;
#[cfg(target_os = "windows")]
use super::process_lifecycle_adapter::enumerate_running_processes;

#[cfg(target_os = "windows")]
pub fn find_fivem_process_identity() -> Result<Option<ProcessIdentity>, String> {
    let mut matches = enumerate_running_processes(["FiveM_b*_GTAProcess.exe".to_string()])?
        .into_iter()
        .filter(|process| is_fivem_game_process(&process.executable));
    let Some(process) = matches.next() else { return Ok(None); };
    if matches.next().is_some() {
        return Err("Mehrere FiveM-GTA-Prozesse sind gleichzeitig aktiv; die Adapter-Session ist nicht eindeutig.".into());
    }
    Ok(Some(process))
}

#[cfg(not(target_os = "windows"))]
pub fn find_fivem_process_identity() -> Result<Option<ProcessIdentity>, String> {
    Ok(None)
}

/// Publish a neutral match to the universal game detector. The adapter owns
/// FiveM's process signature; the shared detector owns profile resolution and
/// the universal XInput route.
pub fn find_fivem_compatibility_match() -> Result<Option<AdapterProcessMatch>, String> {
    Ok(find_fivem_process_identity()?.and_then(|process| compatibility_match(&process)))
}

fn compatibility_match(process: &ProcessIdentity) -> Option<AdapterProcessMatch> {
    is_fivem_game_process(&process.executable).then(|| AdapterProcessMatch {
        executable: process.executable.clone(),
        process_id: process.pid,
        process_started_at_100ns: process.started_at_100ns,
        profile_id: "gta-v".into(),
        native_support: NativeSupport::VerifiedGenericOnly,
    })
}

pub fn find_fivem_process_id() -> Result<Option<u32>, String> {
    Ok(find_fivem_process_identity()?.map(|process| process.pid))
}

pub fn is_fivem_running() -> Result<bool, String> {
    Ok(find_fivem_process_identity()?.is_some())
}

fn is_fivem_game_process(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("fivem_b") && name.ends_with("_gtaprocess.exe")
}

#[cfg(test)]
mod tests {
    use super::{compatibility_match, is_fivem_game_process};
    use crate::games::compatibility::{native_support_for_executable, NativeSupport};
    use crate::games::process_lifecycle_adapter::ProcessIdentity;

    #[test]
    fn adapter_process_names_are_not_part_of_the_universal_catalogue() {
        assert_eq!(native_support_for_executable("FiveM_b3095_GTAProcess.exe"), NativeSupport::Unknown);
        assert_eq!(native_support_for_executable("FiveM.exe"), NativeSupport::Unknown);
    }

    #[test]
    fn adapter_recognizes_game_process_but_not_launcher_or_other_games() {
        assert!(is_fivem_game_process("FiveM_b3095_GTAProcess.exe"));
        assert!(!is_fivem_game_process("FiveM.exe"));
        assert!(!is_fivem_game_process("GTA5.exe"));
    }

    #[test]
    fn adapter_publishes_neutral_match_for_shared_gta_profile() {
        let process = ProcessIdentity {
            pid: 123,
            executable: "FiveM_b3095_GTAProcess.exe".into(),
            started_at_100ns: 456,
        };
        let matched = compatibility_match(&process).expect("FiveM game process should map");
        assert_eq!(matched.executable, process.executable);
        assert_eq!(matched.process_id, 123);
        assert_eq!(matched.process_started_at_100ns, 456);
        assert_eq!(matched.profile_id, "gta-v");
        assert_eq!(matched.native_support, NativeSupport::VerifiedGenericOnly);
    }

    #[test]
    fn adapter_does_not_publish_launcher_as_game_match() {
        let process = ProcessIdentity {
            pid: 123,
            executable: "FiveM.exe".into(),
            started_at_100ns: 456,
        };
        assert!(compatibility_match(&process).is_none());
    }
}
