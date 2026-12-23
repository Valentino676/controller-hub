//! Persisted, user-controlled opt-in for local FiveM HUD window capture.
//!
//! This is an application-level consent record, not a Windows security bypass.
//! The capture backend must still target only the confirmed FiveM window and
//! keep the Windows capture indicator visible. Revoking this setting prevents
//! future capture sessions from starting.
use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE_NAME: &str = "fivem_hud_capture_consent.json";
const SCHEMA_VERSION: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HudCaptureConsent {
    pub schema_version: u8,
    pub granted: bool,
}

impl Default for HudCaptureConsent {
    fn default() -> Self {
        Self { schema_version: SCHEMA_VERSION, granted: false }
    }
}

pub fn load(config_dir: &Path) -> Result<HudCaptureConsent, String> {
    let path = config_dir.join(FILE_NAME);
    if !path.exists() {
        return Ok(HudCaptureConsent::default());
    }

    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("HUD-Freigabe konnte nicht gelesen werden: {error}"))?;
    let consent: HudCaptureConsent = serde_json::from_str(&raw)
        .map_err(|error| format!("Gespeicherte HUD-Freigabe ist beschädigt: {error}"))?;
    if consent.schema_version != SCHEMA_VERSION {
        return Err("Gespeicherte HUD-Freigabe hat eine nicht unterstützte Version.".into());
    }
    Ok(consent)
}

pub fn save(config_dir: &Path, granted: bool) -> Result<HudCaptureConsent, String> {
    std::fs::create_dir_all(config_dir)
        .map_err(|error| format!("Controller-Hub-Konfigurationsordner konnte nicht erstellt werden: {error}"))?;

    let consent = HudCaptureConsent { schema_version: SCHEMA_VERSION, granted };
    let raw = serde_json::to_string_pretty(&consent)
        .map_err(|error| format!("HUD-Freigabe konnte nicht serialisiert werden: {error}"))?;
    let path = config_dir.join(FILE_NAME);
    std::fs::write(&path, raw)
        .map_err(|error| format!("HUD-Freigabe konnte nicht gespeichert werden: {error}"))?;
    Ok(consent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir() -> std::path::PathBuf {
        let current_thread = std::thread::current();
        let thread_name = current_thread.name().unwrap_or("test");
        let safe_name: String = thread_name
            .chars()
            .map(|character| if character.is_ascii_alphanumeric() { character } else { '-' })
            .collect();
        let unique = format!("controller-hub-hud-consent-{}-{}", std::process::id(), safe_name);
        std::env::temp_dir().join(unique)
    }

    #[test]
    fn missing_consent_defaults_to_denied() {
        let dir = test_dir();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir).unwrap(), HudCaptureConsent::default());
    }

    #[test]
    fn explicit_consent_persists_and_can_be_revoked() {
        let dir = test_dir();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(save(&dir, true).unwrap().granted, true);
        assert_eq!(load(&dir).unwrap().granted, true);

        assert_eq!(save(&dir, false).unwrap().granted, false);
        assert_eq!(load(&dir).unwrap().granted, false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_consent_is_not_silently_overwritten() {
        let dir = test_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE_NAME), "{broken").unwrap();
        assert!(load(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}


/// In-memory gate shared by HUD frame ingestion and the consent command.
/// It avoids filesystem access on the frame path and defaults to deny.
#[derive(Debug, Default)]
pub struct RuntimeConsent(std::sync::atomic::AtomicBool);

impl RuntimeConsent {
    pub fn new(granted: bool) -> Self {
        Self(std::sync::atomic::AtomicBool::new(granted))
    }

    pub fn is_granted(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn set_granted(&self, granted: bool) {
        self.0.store(granted, std::sync::atomic::Ordering::Release);
    }
}


#[cfg(test)]
mod runtime_tests {
    use super::*;

    #[test]
    fn runtime_gate_defaults_to_denied_and_tracks_revocation() {
        let gate = RuntimeConsent::default();
        assert!(!gate.is_granted());
        gate.set_granted(true);
        assert!(gate.is_granted());
        gate.set_granted(false);
        assert!(!gate.is_granted());
    }
}
