use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_GAME_PROFILES: usize = 128;
pub const MAX_EXECUTABLE_NAMES_PER_PROFILE: usize = 32;
pub const MAX_PROFILE_FIELD_BYTES: usize = 128;
pub const MAX_PROFILE_STORE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameProfile {
    pub id: String,
    pub display_name: String,
    pub executable_names: Vec<String>,
    pub preferred_strategy: String,
    pub deadzone_left: f32,
    pub deadzone_right: f32,
    pub invert_x: bool,
    pub invert_y: bool,
    /// Audio analysis is opt-in per game profile and disabled for existing profiles by default.
    #[serde(default)]
    pub audio_capture_enabled: bool,
}

/// Match an executable against a profile pattern. The legacy XXXX token and
/// a single '*' wildcard both match a variable executable segment.
pub fn executable_matches(pattern: &str, process: &str) -> bool {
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

impl GameProfile {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.id.trim().is_empty() || self.id.trim() != self.id
            || self.display_name.trim().is_empty()
            || self.id.len() > MAX_PROFILE_FIELD_BYTES
            || self.display_name.len() > MAX_PROFILE_FIELD_BYTES
        {
            return Err("Profile ID and display name are required and must be at most 128 bytes");
        }
        if self.executable_names.is_empty()
            || self.executable_names.len() > MAX_EXECUTABLE_NAMES_PER_PROFILE
            || self.executable_names.iter().any(|name| {
                name.trim().is_empty()
                    || name.trim() != name
                    || name.len() > MAX_PROFILE_FIELD_BYTES
                    || name.contains('/')
                    || name.contains('\\')
                    || !name.to_ascii_lowercase().ends_with(".exe")
                    || {
                        let lower = name.to_ascii_lowercase();
                        let wildcard_count = lower.matches('*').count() + lower.matches("xxxx").count();
                        if wildcard_count == 0 {
                            false
                        } else {
                            let (prefix, suffix) = if let Some((prefix, suffix)) = lower.split_once("xxxx") {
                                (prefix, suffix)
                            } else if let Some((prefix, suffix)) = lower.split_once('*') {
                                (prefix, suffix)
                            } else {
                                ("", "")
                            };
                            wildcard_count != 1 || prefix.len() < 4 || suffix.len() < 4
                        }
                    }
            })
        {
            return Err("Profiles need valid executable file names ending in .exe");
        }
        if !matches!(self.preferred_strategy.as_str(), "native_first" | "compatibility") {
            return Err("Unsupported input strategy");
        }
        if !(0.0..=0.95).contains(&self.deadzone_left)
            || !(0.0..=0.95).contains(&self.deadzone_right)
        {
            return Err("Deadzone must be between 0.0 and 0.95");
        }
        Ok(())
    }
}


pub fn validate_profiles(profiles: &[GameProfile]) -> Result<(), String> {
    if profiles.len() > MAX_GAME_PROFILES {
        return Err(format!("Profile store exceeds the {MAX_GAME_PROFILES} profile limit."));
    }
    let mut ids = HashSet::with_capacity(profiles.len());
    for profile in profiles {
        profile.validate().map_err(str::to_string)?;
        if !ids.insert(profile.id.to_ascii_lowercase()) {
            return Err(format!("Duplicate game profile ID: {}", profile.id));
        }
    }
    Ok(())
}

/// Remove a user-created profile while preserving the built-in routing profiles.
pub fn remove_profile(profiles: &mut Vec<GameProfile>, profile_id: &str) -> Result<GameProfile, String> {
    if profile_id.is_empty() || profile_id.trim() != profile_id {
        return Err("Profile ID ist ungültig.".into());
    }
    if matches!(profile_id, "gta-v" | "steam") {
        return Err("Integrierte Standardprofile können nicht gelöscht werden.".into());
    }
    let index = profiles.iter().position(|profile| profile.id == profile_id)
        .ok_or_else(|| format!("Spielprofil '{profile_id}' wurde nicht gefunden."))?;
    let removed = profiles.remove(index);
    validate_profiles(profiles)?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::{
        default_profiles, validate_profiles, GameProfile,
        MAX_GAME_PROFILES, MAX_PROFILE_FIELD_BYTES,
    };

    fn sample() -> GameProfile {
        GameProfile {
            id: "gta-v".into(),
            display_name: "Grand Theft Auto V".into(),
            executable_names: vec!["GTA5.exe".into(), "GTA5_Enhanced.exe".into()],
            preferred_strategy: "native_first".into(),
            deadzone_left: 0.08,
            deadzone_right: 0.08,
            invert_x: false,
            invert_y: false,
            audio_capture_enabled: false,
        }
    }

    #[test]
    fn removes_custom_profile_without_changing_other_profiles() {
        let mut profiles = default_profiles();
        let mut custom = sample();
        custom.id = "custom-test".into();
        profiles.push(custom);
        let removed = super::remove_profile(&mut profiles, "custom-test").unwrap();
        assert_eq!(removed.id, "custom-test");
        assert!(profiles.iter().all(|profile| profile.id != "custom-test"));
        assert!(validate_profiles(&profiles).is_ok());
    }

    #[test]
    fn refuses_to_remove_builtin_profiles_or_unknown_ids() {
        let mut profiles = default_profiles();
        let original_len = profiles.len();
        assert!(super::remove_profile(&mut profiles, "gta-v").is_err());
        assert!(super::remove_profile(&mut profiles, "steam").is_err());
        assert!(super::remove_profile(&mut profiles, "missing").is_err());
        assert_eq!(profiles.len(), original_len);
    }

    #[test]
    fn accepts_reasonable_profile() {
        assert!(sample().validate().is_ok());
    }

    #[test]
    fn validates_profile_collection_size_and_unique_ids() {
        let profiles = default_profiles();
        assert!(validate_profiles(&profiles).is_ok());

        let mut duplicate = profiles.clone();
        duplicate.push(profiles[0].clone());
        assert!(validate_profiles(&duplicate).unwrap_err().contains("Duplicate"));

        let oversized = vec![profiles[0].clone(); MAX_GAME_PROFILES + 1];
        assert!(validate_profiles(&oversized).unwrap_err().contains("limit"));
    }

    #[test]
    fn rejects_oversized_executable_patterns() {
        let mut profile = default_profiles().remove(0);
        profile.executable_names = vec![format!("{}.exe", "x".repeat(MAX_PROFILE_FIELD_BYTES))];
        assert!(profile.validate().is_err());
    }

    #[test]
    fn rejects_empty_identity() {
        let mut profile = sample();
        profile.display_name.clear();
        assert!(profile.validate().is_err());
    }

    #[test]
    fn rejects_padded_profile_ids_and_executable_patterns() {
        let mut profile = sample();
        profile.id = " gta-v".into();
        assert!(profile.validate().is_err());

        profile = sample();
        profile.executable_names = vec![" GTA5.exe".into()];
        assert!(profile.validate().is_err());
        profile.executable_names = vec!["GTA5.exe ".into()];
        assert!(profile.validate().is_err());
    }

    #[test]
    fn rejects_out_of_range_deadzone() {
        let mut profile = sample();
        profile.deadzone_left = 1.0;
        assert!(profile.validate().is_err());
    }

    #[test]
    fn rejects_invalid_executable_names() {
        let mut profile = sample();
        profile.executable_names = vec!["C:/Games/game.exe".into()];
        assert!(profile.validate().is_err());
    }

    #[test]
    fn matches_generic_build_wildcards_case_insensitively() {
        assert!(super::executable_matches(
            "Game_bXXXX_Process.exe",
            "game_b3095_process.exe",
        ));
        assert!(!super::executable_matches(
            "Game_bXXXX_Process.exe",
            "game_b3095_launcher.exe",
        ));
    }

    #[test]
    fn default_gta_profile_includes_fivem_legacy_game_process() {
        let profile = default_profiles().into_iter().find(|profile| profile.id == "gta-v").expect("built-in GTA profile");
        assert!(profile.executable_names.iter().any(|pattern| super::executable_matches(pattern, "FiveM_b3095_GTAProcess.exe")));
        assert!(profile.validate().is_ok());
    }

    #[test]
    fn rejects_global_or_ambiguous_executable_wildcards() {
        let mut profile = sample();
        profile.executable_names = vec!["*.exe".into()];
        assert!(profile.validate().is_err());
        profile.executable_names = vec!["xxxx.exe".into()];
        assert!(profile.validate().is_err());
        profile.executable_names = vec!["game**.exe".into()];
        assert!(profile.validate().is_err());
    }

    #[test]
    fn rejects_unknown_input_strategy() {
        let mut profile = sample();
        profile.preferred_strategy = "unknown".into();
        assert!(profile.validate().is_err());
    }
}


pub fn default_profiles() -> Vec<GameProfile> {
    // FiveM launches a build-specific GTA process rather than GTA5.exe.
    // Match only the game process, never FiveM.exe or its launcher.
    let gta_executables = vec!["GTA5.exe".into(), "GTA5_Enhanced.exe".into(), "FiveM_b*_GTAProcess.exe".into()];
    let gta_display_name = "Grand Theft Auto V";
    vec![
        GameProfile {
            id: "gta-v".into(),
            display_name: gta_display_name.into(),
            executable_names: gta_executables,
            preferred_strategy: "native_first".into(),
            deadzone_left: 0.08, deadzone_right: 0.08,
            invert_x: false, invert_y: false,
            audio_capture_enabled: false,
        },
        GameProfile {
            id: "steam".into(),
            display_name: "Steam-Spiele (Standard)".into(),
            executable_names: vec!["steam.exe".into()],
            preferred_strategy: "native_first".into(),
            deadzone_left: 0.06, deadzone_right: 0.06,
            invert_x: false, invert_y: false,
            audio_capture_enabled: false,
        },
    ]
}
