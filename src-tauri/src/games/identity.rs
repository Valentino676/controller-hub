//! Stable game, installation and process identities.
//!
//! These identities are deliberately independent from compatibility metadata:
//! a game can be identified without being present in the verified catalog, and
//! identity resolution never enables or disables the universal controller path.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

const MAX_ID_BYTES: usize = 128;
const MAX_PROVIDER_BYTES: usize = 64;
const MAX_EXTERNAL_ID_BYTES: usize = 128;
const MAX_DISPLAY_NAME_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GameId(String);

impl GameId {
    pub fn new(value: impl Into<String>) -> Result<Self, IdentityError> {
        let value = value.into();
        validate_token(&value, MAX_ID_BYTES, "game id")?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InstallationId(String);

impl InstallationId {
    pub fn new(value: impl Into<String>) -> Result<Self, IdentityError> {
        let value = value.into();
        validate_token(&value, MAX_ID_BYTES, "installation id")?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderGameKey {
    pub provider_id: String,
    pub external_game_id: String,
}

impl ProviderGameKey {
    pub fn new(provider_id: impl Into<String>, external_game_id: impl Into<String>) -> Result<Self, IdentityError> {
        let provider_id = provider_id.into();
        let external_game_id = external_game_id.into();
        validate_token(&provider_id, MAX_PROVIDER_BYTES, "provider id")?;
        validate_token(&external_game_id, MAX_EXTERNAL_ID_BYTES, "external game id")?;
        Ok(Self { provider_id, external_game_id })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameIdentity {
    pub id: GameId,
    pub display_name: String,
}

impl GameIdentity {
    pub fn validate(&self) -> Result<(), IdentityError> {
        validate_token(self.id.as_str(), MAX_ID_BYTES, "game id")?;
        if self.display_name.trim().is_empty()
            || self.display_name.trim() != self.display_name
            || self.display_name.len() > MAX_DISPLAY_NAME_BYTES
        {
            return Err(IdentityError::InvalidField("display name"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallationIdentity {
    pub id: InstallationId,
    pub game_id: GameId,
    pub provider_key: ProviderGameKey,
    pub install_root: PathBuf,
}

impl InstallationIdentity {
    pub fn validate(&self) -> Result<(), IdentityError> {
        validate_token(self.id.as_str(), MAX_ID_BYTES, "installation id")?;
        validate_token(self.game_id.as_str(), MAX_ID_BYTES, "game id")?;
        validate_token(&self.provider_key.provider_id, MAX_PROVIDER_BYTES, "provider id")?;
        validate_token(&self.provider_key.external_game_id, MAX_EXTERNAL_ID_BYTES, "external game id")?;
        if self.install_root.as_os_str().is_empty() {
            return Err(IdentityError::InvalidField("installation root"));
        }
        Ok(())
    }
}

/// A process identity is a PID plus the Windows creation timestamp. PID alone
/// is never a durable identity because Windows can reuse it after process exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessIdentityKey {
    pub process_id: u32,
    pub started_at_100ns: u64,
}

impl ProcessIdentityKey {
    pub fn validate(&self) -> Result<(), IdentityError> {
        if self.process_id == 0 || self.started_at_100ns == 0 {
            return Err(IdentityError::InvalidProcessIdentity);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    InvalidField(&'static str),
    DuplicateGameId,
    DuplicateInstallationId,
    UnknownGame,
    UnknownInstallation,
    InvalidProcessIdentity,
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidField(field) => write!(formatter, "Invalid {field}."),
            Self::DuplicateGameId => write!(formatter, "Game identity already exists."),
            Self::DuplicateInstallationId => write!(formatter, "Installation identity already exists."),
            Self::UnknownGame => write!(formatter, "Installation references an unknown game."),
            Self::UnknownInstallation => write!(formatter, "Unknown game installation."),
            Self::InvalidProcessIdentity => write!(formatter, "Invalid process identity."),
        }
    }
}

impl std::error::Error for IdentityError {}

fn validate_token(value: &str, max_bytes: usize, field: &'static str) -> Result<(), IdentityError> {
    if value.is_empty()
        || value.trim() != value
        || value.len() > max_bytes
        || !value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(IdentityError::InvalidField(field));
    }
    Ok(())
}

/// In-memory identity index. Persistence and platform discovery are separate
/// layers; this resolver performs no filesystem scans and executes no metadata.
#[derive(Debug, Default)]
pub struct GameIdentityResolver {
    games: BTreeMap<GameId, GameIdentity>,
    installations: BTreeMap<InstallationId, InstallationIdentity>,
    provider_index: BTreeMap<ProviderGameKey, Vec<InstallationId>>,
    active_processes: BTreeMap<u32, (u64, InstallationId)>,
}

impl GameIdentityResolver {
    pub fn register_game(&mut self, game: GameIdentity) -> Result<(), IdentityError> {
        game.validate()?;
        if self.games.contains_key(&game.id) {
            return Err(IdentityError::DuplicateGameId);
        }
        self.games.insert(game.id.clone(), game);
        Ok(())
    }

    pub fn register_installation(&mut self, installation: InstallationIdentity) -> Result<(), IdentityError> {
        installation.validate()?;
        if !self.games.contains_key(&installation.game_id) {
            return Err(IdentityError::UnknownGame);
        }
        if self.installations.contains_key(&installation.id) {
            return Err(IdentityError::DuplicateInstallationId);
        }
        self.provider_index.entry(installation.provider_key.clone())
            .or_default().push(installation.id.clone());
        self.installations.insert(installation.id.clone(), installation);
        Ok(())
    }

    /// Returns every local installation for a provider identity. Multiple
    /// installs of the same store title are valid and are never collapsed.
    pub fn installations_for_provider(&self, key: &ProviderGameKey) -> Vec<&InstallationIdentity> {
        self.provider_index.get(key).into_iter().flatten()
            .filter_map(|id| self.installations.get(id))
            .collect()
    }

    pub fn bind_process(
        &mut self,
        process: ProcessIdentityKey,
        installation_id: &InstallationId,
    ) -> Result<(), IdentityError> {
        process.validate()?;
        if !self.installations.contains_key(installation_id) {
            return Err(IdentityError::UnknownInstallation);
        }
        // Replacing a PID binding is safe: the creation timestamp remains part
        // of the key and stale callers cannot resolve the replacement process.
        self.active_processes.insert(process.process_id, (process.started_at_100ns, installation_id.clone()));
        Ok(())
    }

    pub fn resolve_process(&self, process: ProcessIdentityKey) -> Option<(&GameIdentity, &InstallationIdentity)> {
        if process.validate().is_err() { return None; }
        let (started_at, installation_id) = self.active_processes.get(&process.process_id)?;
        if *started_at != process.started_at_100ns { return None; }
        let installation = self.installations.get(installation_id)?;
        let game = self.games.get(&installation.game_id)?;
        Some((game, installation))
    }

    pub fn unbind_process(&mut self, process: ProcessIdentityKey) -> bool {
        if self.active_processes.get(&process.process_id)
            .is_some_and(|(started_at, _)| *started_at == process.started_at_100ns)
        {
            self.active_processes.remove(&process.process_id);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> GameIdentity {
        GameIdentity {
            id: GameId::new("local-game-001").unwrap(),
            display_name: "Unknown Local Game".into(),
        }
    }

    fn installation(id: &str, root: &str) -> InstallationIdentity {
        InstallationIdentity {
            id: InstallationId::new(id).unwrap(),
            game_id: GameId::new("local-game-001").unwrap(),
            provider_key: ProviderGameKey::new("provider-a", "123456").unwrap(),
            install_root: PathBuf::from(root),
        }
    }

    #[test]
    fn keeps_game_identity_independent_from_catalog_or_compatibility() {
        let mut resolver = GameIdentityResolver::default();
        resolver.register_game(game()).unwrap();
        resolver.register_installation(installation("install-a", "C:/Games/Unknown")).unwrap();
        let process = ProcessIdentityKey { process_id: 42, started_at_100ns: 9001 };
        resolver.bind_process(process, &InstallationId::new("install-a").unwrap()).unwrap();
        let (resolved_game, resolved_installation) = resolver.resolve_process(process).unwrap();
        assert_eq!(resolved_game.id.as_str(), "local-game-001");
        assert_eq!(resolved_installation.id.as_str(), "install-a");
    }

    #[test]
    fn preserves_multiple_installations_for_one_provider_game() {
        let mut resolver = GameIdentityResolver::default();
        resolver.register_game(game()).unwrap();
        resolver.register_installation(installation("install-a", "C:/Games/A")).unwrap();
        resolver.register_installation(installation("install-b", "D:/Games/A")).unwrap();
        let key = ProviderGameKey::new("provider-a", "123456").unwrap();
        assert_eq!(resolver.installations_for_provider(&key).len(), 2);
    }

    #[test]
    fn rejects_stale_process_identity_after_pid_reuse() {
        let mut resolver = GameIdentityResolver::default();
        resolver.register_game(game()).unwrap();
        resolver.register_installation(installation("install-a", "C:/Games/A")).unwrap();
        let id = InstallationId::new("install-a").unwrap();
        resolver.bind_process(ProcessIdentityKey { process_id: 42, started_at_100ns: 100 }, &id).unwrap();
        resolver.bind_process(ProcessIdentityKey { process_id: 42, started_at_100ns: 200 }, &id).unwrap();
        assert!(resolver.resolve_process(ProcessIdentityKey { process_id: 42, started_at_100ns: 100 }).is_none());
        assert!(resolver.resolve_process(ProcessIdentityKey { process_id: 42, started_at_100ns: 200 }).is_some());
        assert!(!resolver.unbind_process(ProcessIdentityKey { process_id: 42, started_at_100ns: 100 }));
    }

    #[test]
    fn rejects_invalid_and_unregistered_identity_data() {
        assert!(GameId::new("../escape").is_err());
        assert!(InstallationId::new("").is_err());
        let mut resolver = GameIdentityResolver::default();
        assert_eq!(
            resolver.register_installation(installation("install-a", "C:/Games/A")).unwrap_err(),
            IdentityError::UnknownGame
        );
    }
}
