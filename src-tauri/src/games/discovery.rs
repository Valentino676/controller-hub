//! Provider-neutral local game installation discovery.
//!
//! This layer models storefront/library providers only (Steam today). Game
//! adapters such as FiveM are intentionally not `GamePlatformProvider`s:
//! they identify runtime-specific processes and publish neutral adapter
//! matches through the detection contract, without participating in store
//! installation discovery.
use crate::games::identity::{GameId, GameIdentity, InstallationId, InstallationIdentity, ProviderGameKey};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub mod steam;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredInstallation {
    pub provider_id: String,
    pub external_game_id: String,
    pub display_name: String,
    pub install_root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryError {
    Io(String),
    InvalidData(&'static str),
    LimitExceeded(&'static str),
}

impl std::fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(message) => write!(f, "Discovery I/O error: {message}"),
            Self::InvalidData(message) => write!(f, "Invalid discovery data: {message}"),
            Self::LimitExceeded(message) => write!(f, "Discovery limit exceeded: {message}"),
        }
    }
}
impl std::error::Error for DiscoveryError {}

/// Provider implementations only discover local installation evidence.
/// They do not execute games, trust executable paths, or activate controller
/// compatibility modes.
/// A local storefront/library inventory provider, never a runtime game adapter.
pub trait GamePlatformProvider {
    fn provider_id(&self) -> &'static str;
    fn discover_installations(&self, provider_root: &Path) -> Result<Vec<DiscoveredInstallation>, DiscoveryError>;
}

/// Convert provider evidence into stable identity records. Steam AppIDs are
/// provider-scoped game identities; installation IDs additionally include the
/// canonical local path so two copies of one title remain distinct. A future
/// signed catalog may link verified cross-store aliases, but names alone never do.
impl DiscoveredInstallation {
    pub fn into_identity_records(self) -> Result<(GameIdentity, InstallationIdentity), DiscoveryError> {
        let game_id = GameId::new(format!("{}-{}", self.provider_id, self.external_game_id))
            .map_err(|_| DiscoveryError::InvalidData("provider game identity"))?;
        let path_key = if cfg!(windows) {
            self.install_root.to_string_lossy().to_ascii_lowercase()
        } else {
            self.install_root.to_string_lossy().into_owned()
        };
        let digest = Sha256::digest(path_key.as_bytes());
        let suffix = digest.iter().take(16).map(|byte| format!("{byte:02x}")).collect::<String>();
        let installation_id = InstallationId::new(format!(
            "{}-{}-{suffix}", self.provider_id, self.external_game_id
        )).map_err(|_| DiscoveryError::InvalidData("installation identity"))?;
        let provider_key = ProviderGameKey::new(self.provider_id, self.external_game_id)
            .map_err(|_| DiscoveryError::InvalidData("provider key"))?;
        let game = GameIdentity { id: game_id.clone(), display_name: self.display_name };
        let installation = InstallationIdentity {
            id: installation_id,
            game_id,
            provider_key,
            install_root: self.install_root,
        };
        game.validate().map_err(|_| DiscoveryError::InvalidData("game identity fields"))?;
        installation.validate().map_err(|_| DiscoveryError::InvalidData("installation identity fields"))?;
        Ok((game, installation))
    }
}

#[cfg(test)]
mod identity_conversion_tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn provider_discovery_creates_stable_provider_scoped_game_and_installation_ids() {
        let discovered = DiscoveredInstallation {
            provider_id: "steam".into(),
            external_game_id: "12345".into(),
            display_name: "Example".into(),
            install_root: PathBuf::from("C:/Steam/steamapps/common/Example"),
        };
        let (game_a, install_a) = discovered.clone().into_identity_records().unwrap();
        let (game_b, install_b) = discovered.into_identity_records().unwrap();
        assert_eq!(game_a.id, game_b.id);
        assert_eq!(install_a.id, install_b.id);
        assert_eq!(install_a.provider_key.provider_id, "steam");
        assert_eq!(install_a.provider_key.external_game_id, "12345");
    }

    #[test]
    fn different_install_paths_get_distinct_installation_ids() {
        let base = DiscoveredInstallation {
            provider_id: "steam".into(),
            external_game_id: "12345".into(),
            display_name: "Example".into(),
            install_root: PathBuf::from("C:/Steam/steamapps/common/Example"),
        };
        let mut second = base.clone();
        second.install_root = PathBuf::from("D:/SteamLibrary/steamapps/common/Example");
        let (game_a, install_a) = base.into_identity_records().unwrap();
        let (game_b, install_b) = second.into_identity_records().unwrap();
        assert_eq!(game_a.id, game_b.id);
        assert_ne!(install_a.id, install_b.id);
    }
}
