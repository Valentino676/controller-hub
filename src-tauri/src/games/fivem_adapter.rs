//! Optional FiveM process adapter.
//!
//! FiveM-specific executable identification and launcher handling live here;
//! generic game detection, profiles and session coordination do not depend on it.
use super::process_lifecycle_adapter::ProcessIdentity;
use super::detection::AdapterProcessMatch;
use super::compatibility::NativeSupport;
#[cfg(target_os = "windows")]
use super::process_lifecycle_adapter::enumerate_running_processes;

#[cfg(target_os = "windows")]
pub fn find_fivem_process_identity() -> Result<Option<ProcessIdentity>, String> {
    Ok(enumerate_running_processes(["FiveM_b*_GTAProcess.exe".to_string()])?
        .into_iter()
        .find(|process| is_fivem_game_process(&process.executable)))
}

#[cfg(not(target_os = "windows"))]
pub fn find_fivem_process_identity() -> Result<Option<ProcessIdentity>, String> {
    Ok(None)
}

/// Publish a neutral match to the universal game detector. The adapter owns
/// FiveM's process signature; the shared detector owns profile resolution and
/// the universal XInput route.
pub fn find_fivem_compatibility_match() -> Result<Option<AdapterProcessMatch>, String> {
    Ok(find_fivem_process_identity()?.map(|process| AdapterProcessMatch {
        executable: process.executable,
        profile_id: "gta-v".into(),
        native_support: NativeSupport::VerifiedGenericOnly,
    }))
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
    use super::is_fivem_game_process;

    #[test]
    fn adapter_recognizes_game_process_but_not_launcher_or_other_games() {
        assert!(is_fivem_game_process("FiveM_b3095_GTAProcess.exe"));
        assert!(!is_fivem_game_process("FiveM.exe"));
        assert!(!is_fivem_game_process("GTA5.exe"));
    }
}
