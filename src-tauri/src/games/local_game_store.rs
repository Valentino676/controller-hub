//! Local, user-owned game installation inventory.
//!
//! This file is deliberately separate from profiles and the signed/verified
//! compatibility catalog. Store discovery supplies only local installation
//! identity and executable-name hints; it never grants controller capabilities.
use crate::games::discovery::DiscoveredInstallation;
use crate::games::identity::{GameIdentity, InstallationIdentity};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const LOCAL_GAME_STORE_SCHEMA_VERSION: u32 = 1;
pub const MAX_LOCAL_INSTALLATIONS: usize = 20_000;
pub const MAX_EXECUTABLE_NAMES_PER_INSTALLATION: usize = 512;
pub const MAX_TOTAL_TRACKED_EXECUTABLE_NAMES: usize = 4_096;
const MAX_INSTALLATIONS_PER_SCAN: usize = 1_024;
const MAX_SCAN_ENTRIES: usize = 20_000;
const MAX_TOTAL_SCAN_ENTRIES: usize = 200_000;
const MAX_SCAN_DEPTH: usize = 8;
const MAX_EXECUTABLE_NAME_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalInstallationRecord {
    pub identity: InstallationIdentity,
    /// Bounded executable basenames found under the installation root. These
    /// are discovery hints only; runtime matching also verifies the full image
    /// path is inside this exact installation root.
    pub executable_names: Vec<String>,
    /// Trusted primary executable from verified metadata. Discovery never guesses this from filenames.
    #[serde(default)]
    pub primary_executable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalGameStore {
    pub schema_version: u32,
    pub games: Vec<GameIdentity>,
    pub installations: Vec<LocalInstallationRecord>,
}

impl Default for LocalGameStore {
    fn default() -> Self {
        Self {
            schema_version: LOCAL_GAME_STORE_SCHEMA_VERSION,
            games: Vec::new(),
            installations: Vec::new(),
        }
    }
}

impl LocalGameStore {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != LOCAL_GAME_STORE_SCHEMA_VERSION {
            return Err("Unsupported local game store schema version.".into());
        }
        if self.games.len() > MAX_LOCAL_INSTALLATIONS
            || self.installations.len() > MAX_LOCAL_INSTALLATIONS
        {
            return Err("Local game store exceeds the installation limit.".into());
        }
        let mut game_ids = HashSet::with_capacity(self.games.len());
        for game in &self.games {
            game.validate().map_err(|error| error.to_string())?;
            if !game_ids.insert(game.id.clone()) {
                return Err("Local game store contains duplicate game identities.".into());
            }
        }
        let mut installation_ids = HashSet::with_capacity(self.installations.len());
        let mut tracked_executables = HashSet::new();
        for record in &self.installations {
            record.identity.validate().map_err(|error| error.to_string())?;
            if !record.identity.install_root.is_absolute() {
                return Err("Local installation root must be an absolute path.".into());
            }
            if !game_ids.contains(&record.identity.game_id) {
                return Err("Local installation references an unknown game identity.".into());
            }
            if !installation_ids.insert(record.identity.id.clone()) {
                return Err("Local game store contains duplicate installation identities.".into());
            }
            if record.executable_names.len() > MAX_EXECUTABLE_NAMES_PER_INSTALLATION {
                return Err("Local installation executable list exceeds its limit.".into());
            }
            let mut names = HashSet::new();
            for name in &record.executable_names {
                if name.is_empty()
                    || name.trim() != name
                    || name.len() > MAX_EXECUTABLE_NAME_BYTES
                    || name.contains('/') || name.contains('\\')
                    || !name.to_ascii_lowercase().ends_with(".exe")
                    || !names.insert(name.to_ascii_lowercase())
                {
                    return Err("Local installation contains an invalid executable name.".into());
                }
                tracked_executables.insert(name.to_ascii_lowercase());
            }
            if let Some(primary) = &record.primary_executable {
                if primary.is_empty()
                    || primary.trim() != primary
                    || primary.len() > MAX_EXECUTABLE_NAME_BYTES
                    || primary.contains('/') || primary.contains('\\')
                    || !primary.to_ascii_lowercase().ends_with(".exe")
                    || !record.executable_names.iter().any(|name| name.eq_ignore_ascii_case(primary))
                {
                    return Err("Local installation primary executable is invalid or not a discovered candidate.".into());
                }
            }
        }
        if tracked_executables.len() > MAX_TOTAL_TRACKED_EXECUTABLE_NAMES {
            return Err("Local game store exceeds the global executable tracking limit.".into());
        }
        Ok(())
    }

    /// Merge a fresh Steam scan without deleting records from other providers
    /// or treating temporarily inaccessible libraries as uninstall evidence.
    pub fn merge_steam_scan(
        &mut self,
        discoveries: Vec<DiscoveredInstallation>,
    ) -> Result<(), String> {
        if self.schema_version != LOCAL_GAME_STORE_SCHEMA_VERSION {
            return Err("Unsupported local game store schema version.".into());
        }
        if discoveries.len() > MAX_INSTALLATIONS_PER_SCAN {
            return Err("Steam scan exceeds the installation discovery limit.".into());
        }
        let mut remaining_scan_budget = MAX_TOTAL_SCAN_ENTRIES;
        for discovered in discoveries {
            if discovered.provider_id != "steam" {
                return Err("Steam scan returned a non-Steam provider identity.".into());
            }
            let (game, identity) = discovered.into_identity_records()
                .map_err(|error| error.to_string())?;
            let executable_names = scan_executable_names(&identity.install_root, &mut remaining_scan_budget)?;
            if let Some(existing) = self.games.iter_mut().find(|item| item.id == game.id) {
                existing.display_name = game.display_name;
            } else {
                self.games.push(game);
            }
            let mut record = LocalInstallationRecord { identity, executable_names, primary_executable: None };
            if let Some(existing) = self.installations.iter_mut()
                .find(|item| item.identity.id == record.identity.id)
            {
                if let Some(primary) = existing.primary_executable.as_ref() {
                    if record.executable_names.iter().any(|name| name.eq_ignore_ascii_case(primary)) {
                        record.primary_executable = Some(primary.clone());
                    }
                }
                *existing = record;
            } else {
                self.installations.push(record);
            }
            if self.installations.len() > MAX_LOCAL_INSTALLATIONS {
                return Err("Local game store exceeds the installation limit.".into());
            }
        }
        self.games.sort_by(|left, right| left.id.cmp(&right.id));
        self.installations.sort_by(|left, right| left.identity.id.cmp(&right.identity.id));
        self.validate()
    }

    /// Set or clear the trusted primary executable after verified metadata resolution.
    /// The selection must match a basename discovered under that installation.
    pub fn set_primary_executable(
        &mut self,
        installation_id: &str,
        executable_name: Option<String>,
    ) -> Result<(), String> {
        let record = self.installations.iter_mut()
            .find(|record| record.identity.id.as_str() == installation_id)
            .ok_or_else(|| "Local game installation was not found.".to_string())?;
        if let Some(name) = executable_name.as_ref() {
            if name.is_empty()
                || name.trim() != name
                || name.len() > MAX_EXECUTABLE_NAME_BYTES
                || name.contains('/') || name.contains('\\')
                || !name.to_ascii_lowercase().ends_with(".exe")
                || !record.executable_names.iter().any(|candidate| candidate.eq_ignore_ascii_case(name))
            {
                return Err("Selected primary executable is not a valid discovered candidate.".into());
            }
        }
        record.primary_executable = executable_name;
        self.validate()
    }

    pub fn tracked_executable_names(&self) -> Vec<String> {
        let names = self.installations.iter()
            .flat_map(|record| record.executable_names.iter().cloned())
            .map(|name| name.to_ascii_lowercase())
            .collect::<BTreeSet<_>>();
        names.into_iter().collect()
    }
}

/// Walk an installation without following symlinks/reparse points. The scan is
/// bounded and runs only during an explicit discovery operation, never on HID.
fn scan_executable_names(root: &Path, remaining_budget: &mut usize) -> Result<Vec<String>, String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Local installation root is not a directory.".into());
    }
    let mut pending = vec![(root, 0usize)];
    let mut visited = 0usize;
    let mut names = BTreeSet::new();
    while let Some((directory, depth)) = pending.pop() {
        if depth > MAX_SCAN_DEPTH { continue; }
        let entries = fs::read_dir(&directory).map_err(|error| error.to_string())?;
        for entry in entries {
            visited += 1;
            if visited > MAX_SCAN_ENTRIES || *remaining_budget == 0 {
                return Err("Installation executable scan exceeded its entry budget.".into());
            }
            *remaining_budget -= 1;
            let Ok(entry) = entry else { continue; };
            let Ok(kind) = entry.file_type() else { continue; };
            if kind.is_symlink() { continue; }
            if kind.is_dir() {
                pending.push((entry.path(), depth + 1));
                continue;
            }
            if !kind.is_file() { continue; }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue; };
            if name.len() <= MAX_EXECUTABLE_NAME_BYTES
                && name.to_ascii_lowercase().ends_with(".exe")
            {
                names.insert(name);
                if names.len() > MAX_EXECUTABLE_NAMES_PER_INSTALLATION {
                    return Err("Installation contains too many executable candidates.".into());
                }
            }
        }
    }
    Ok(names.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::identity::{GameId, GameIdentity, InstallationId, ProviderGameKey};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "controller-hub-local-games-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn sample_record(root: &Path) -> LocalInstallationRecord {
        LocalInstallationRecord {
            identity: InstallationIdentity {
                id: InstallationId::new("steam-100-unique").unwrap(),
                game_id: GameId::new("steam-100").unwrap(),
                provider_key: ProviderGameKey::new("steam", "100").unwrap(),
                install_root: root.to_path_buf(),
            },
            executable_names: vec!["game.exe".into()],
            primary_executable: Some("game.exe".into()),
        }
    }

    #[test]
    fn validates_separate_local_game_and_installation_records() {
        let root = temp_dir();
        let store = LocalGameStore {
            schema_version: LOCAL_GAME_STORE_SCHEMA_VERSION,
            games: vec![GameIdentity {
                id: GameId::new("steam-100").unwrap(),
                display_name: "Example".into(),
            }],
            installations: vec![sample_record(&root)],
        };
        assert!(store.validate().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unknown_game_references_and_invalid_executable_names() {
        let root = temp_dir();
        let mut store = LocalGameStore::default();
        store.installations.push(sample_record(&root));
        assert!(store.validate().is_err());
        store.games.push(GameIdentity {
            id: GameId::new("steam-100").unwrap(),
            display_name: "Example".into(),
        });
        store.installations[0].executable_names = vec!["..\\escape.exe".into()];
        assert!(store.validate().is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn executable_scan_is_bounded_and_collects_only_exe_basenames() {
        let root = temp_dir();
        fs::write(root.join("game.exe"), b"not executed").unwrap();
        fs::write(root.join("readme.txt"), b"ignored").unwrap();
        let nested = root.join("bin");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("helper.EXE"), b"not executed").unwrap();
        let mut budget = MAX_TOTAL_SCAN_ENTRIES;
        let names = scan_executable_names(&root, &mut budget).unwrap();
        assert_eq!(names, vec!["game.exe".to_string(), "helper.EXE".to_string()]);
        fs::remove_dir_all(root).unwrap();
    }
}
