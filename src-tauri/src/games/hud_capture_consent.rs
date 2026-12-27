//! Explicit, persisted opt-in for local FiveM HUD window capture.
//! This is an application preference, not a Windows permission bypass.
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
    if !path.exists() { return Ok(HudCaptureConsent::default()); }
    let raw = crate::read_bounded_text(&path, 4 * 1024)
        .map_err(|error| format!("HUD-Freigabe konnte nicht sicher gelesen werden: {error}"))?;
    let consent: HudCaptureConsent = serde_json::from_str(&raw)
        .map_err(|error| format!("Gespeicherte HUD-Freigabe ist beschädigt: {error}"))?;
    if consent.schema_version != SCHEMA_VERSION {
        return Err("Gespeicherte HUD-Freigabe hat eine nicht unterstützte Version.".into());
    }
    Ok(consent)
}

pub fn save(config_dir: &Path, granted: bool) -> Result<HudCaptureConsent, String> {
    let consent = HudCaptureConsent { schema_version: SCHEMA_VERSION, granted };
    let raw = serde_json::to_vec_pretty(&consent).map_err(|error| error.to_string())?;
    let path = config_dir.join(FILE_NAME);
    crate::write_file_atomically(&path, &raw)
        .map_err(|error| format!("HUD-Freigabe konnte nicht sicher gespeichert werden: {error}"))?;
    Ok(consent)
}

/// Atomic in-memory gate. It defaults to deny and is checked before any frame
/// capture starts; changing it requires no I/O on the capture callback path.
#[derive(Debug, Default, Clone)]
pub struct RuntimeConsent {
    granted: std::sync::Arc<std::sync::atomic::AtomicBool>,
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl RuntimeConsent {
    pub fn new(granted: bool) -> Self {
        Self {
            granted: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(granted)),
            generation: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }
    pub fn is_granted(&self) -> bool {
        self.granted.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn generation_if_granted(&self) -> Option<u64> {
        if !self.is_granted() {
            return None;
        }
        let generation = self.generation.load(std::sync::atomic::Ordering::Acquire);
        self.is_granted_for_generation(generation).then_some(generation)
    }
    pub fn is_granted_for_generation(&self, generation: u64) -> bool {
        self.generation.load(std::sync::atomic::Ordering::Acquire) == generation
            && self.is_granted()
    }
    pub fn set_granted(&self, granted: bool) {
        // Close the permission gate first on revocation. Publishing the new
        // generation first would briefly let a concurrent reader observe the
        // old true flag paired with the new generation and start a capture
        // after revocation had already begun.
        if granted {
            // A re-grant gets a fresh generation before it becomes visible.
            self.generation.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.granted.store(true, std::sync::atomic::Ordering::Release);
        } else {
            // Deny first, then invalidate every in-flight generation.
            self.granted.store(false, std::sync::atomic::Ordering::Release);
            self.generation.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_consent_defaults_to_denied() {
        let path = std::env::temp_dir().join(format!("controller-hub-hud-consent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        assert_eq!(load(&path).unwrap(), HudCaptureConsent::default());
    }

    #[test]
    fn consent_is_persisted_and_can_be_revoked() {
        let path = std::env::temp_dir().join(format!("controller-hub-hud-consent-save-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        assert!(save(&path, true).unwrap().granted);
        assert!(load(&path).unwrap().granted);
        assert!(!save(&path, false).unwrap().granted);
        assert!(!load(&path).unwrap().granted);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn runtime_gate_defaults_to_denied() {
        let gate = RuntimeConsent::default();
        assert!(!gate.is_granted());
        gate.set_granted(true);
        assert!(gate.is_granted());
    }

    #[test]
    fn revoke_and_regrant_invalidates_an_in_flight_capture_generation() {
        let gate = RuntimeConsent::new(true);
        let old_generation = gate.generation_if_granted().unwrap();
        gate.set_granted(false);
        assert!(!gate.is_granted_for_generation(old_generation));
        gate.set_granted(true);
        assert!(gate.is_granted());
        assert!(!gate.is_granted_for_generation(old_generation));
        let new_generation = gate.generation_if_granted().unwrap();
        assert_ne!(old_generation, new_generation);
        assert!(gate.is_granted_for_generation(new_generation));
    }
}
