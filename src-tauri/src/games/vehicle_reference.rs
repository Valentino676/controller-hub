//! Static GTA vehicle reference data.
//!
//! Reference values are offline priors only. They are never treated as live
//! speed, RPM, throttle, brake, or gear telemetry.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

pub const REFERENCE_SCHEMA_VERSION: u32 = 1;
pub const MAX_REFERENCE_DATABASE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameEdition {
    Legacy,
    Enhanced,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VehicleReferenceDatabase {
    pub schema_version: u32,
    pub edition: GameEdition,
    pub source_build: Option<String>,
    pub source_files: Vec<SourceFile>,
    pub vehicles: Vec<VehicleReference>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceFile {
    pub file_name: String,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VehicleReference {
    /// GTA modelName; canonical key within an edition/build.
    pub model_name: String,
    pub display_name: Option<String>,
    pub vehicle_class: Option<String>,
    pub handling_id: Option<String>,
    pub audio_name_hash: Option<String>,
    pub handling: Option<HandlingReference>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct HandlingReference {
    pub mass: Option<f32>,
    pub initial_drag_coefficient: Option<f32>,
    pub drive_bias_front: Option<f32>,
    pub gears: Option<u8>,
    pub drive_force: Option<f32>,
    pub max_flat_velocity: Option<f32>,
    pub brake_force: Option<f32>,
    pub brake_bias_front: Option<f32>,
    pub traction_curve_max: Option<f32>,
    pub traction_curve_min: Option<f32>,
    pub traction_loss_mult: Option<f32>,
    pub suspension_force: Option<f32>,
    pub suspension_comp_damp: Option<f32>,
    pub suspension_rebound_damp: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub vehicles: usize,
    pub with_handling: usize,
    pub without_handling: usize,
    pub edition: GameEdition,
}

pub fn read_reference_database(
    path: &Path,
    expected_edition: GameEdition,
) -> Result<VehicleReferenceDatabase, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Vehicle reference database could not be opened: {error}"))?;
    let metadata = file.metadata()
        .map_err(|error| format!("Vehicle reference database metadata could not be read: {error}"))?;
    if metadata.len() > MAX_REFERENCE_DATABASE_BYTES {
        return Err(format!(
            "Vehicle reference database exceeds the {} MiB safety limit.",
            MAX_REFERENCE_DATABASE_BYTES / (1024 * 1024)
        ));
    }

    // Bound the actual read as well as the metadata check to avoid a growth
    // race replacing a small file with an unbounded one between the two.
    let mut bytes = Vec::with_capacity(metadata.len().min(MAX_REFERENCE_DATABASE_BYTES) as usize);
    file.take(MAX_REFERENCE_DATABASE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Vehicle reference database could not be read: {error}"))?;
    if bytes.len() as u64 > MAX_REFERENCE_DATABASE_BYTES {
        return Err(format!(
            "Vehicle reference database exceeds the {} MiB safety limit.",
            MAX_REFERENCE_DATABASE_BYTES / (1024 * 1024)
        ));
    }
    let raw = String::from_utf8(bytes)
        .map_err(|error| format!("Vehicle reference database is not valid UTF-8: {error}"))?;
    let database: VehicleReferenceDatabase = serde_json::from_str(&raw)
        .map_err(|error| format!("Vehicle reference database is invalid JSON: {error}"))?;
    if database.edition != expected_edition {
        return Err("Stored reference edition mismatch.".into());
    }
    database.validate()?;
    Ok(database)
}

impl VehicleReferenceDatabase {
    pub fn validate(&self) -> Result<ImportReport, String> {
        if self.schema_version != REFERENCE_SCHEMA_VERSION {
            return Err(format!("Unsupported vehicle reference schema version: {}", self.schema_version));
        }
        if self.vehicles.len() > 20_000 {
            return Err("Vehicle reference import exceeds the 20,000 vehicle safety limit.".into());
        }

        if self.source_files.len() > 8 {
            return Err("Vehicle reference database contains too many source files.".into());
        }
        if self.source_build.as_ref().is_some_and(|value| value.len() > 128) {
            return Err("Vehicle reference source build label is too long.".into());
        }

        let mut keys = HashSet::with_capacity(self.vehicles.len());
        let mut with_handling = 0;

        for source in &self.source_files {
            if source.file_name.trim().is_empty() || source.file_name.len() > 255
                || source.file_name.contains('/') || source.file_name.contains(char::from(92)) {
                return Err("Invalid vehicle reference source file name.".into());
            }
            if source.sha256.as_ref().is_some_and(|hash| hash.len() != 64
                || !hash.chars().all(|c| c.is_ascii_hexdigit())) {
                return Err(format!("Invalid SHA-256 source digest for {}.", source.file_name));
            }
        }
        for vehicle in &self.vehicles {
            let model = vehicle.model_name.trim();
            if model.is_empty() || vehicle.model_name.len() > 96
                || vehicle.model_name != model {
                return Err("Vehicle modelName is empty, padded, or too long.".into());
            }
            if !keys.insert(model.to_ascii_lowercase()) {
                return Err(format!("Duplicate vehicle modelName: {model}"));
            }
            if vehicle.handling_id.as_ref().is_some_and(|v| v.trim().is_empty() || v.len() > 96)
                || vehicle.display_name.as_ref().is_some_and(|v| v.trim().is_empty() || v.len() > 128)
                || vehicle.vehicle_class.as_ref().is_some_and(|v| v.trim().is_empty() || v.len() > 64)
                || vehicle.audio_name_hash.as_ref().is_some_and(|v| v.trim().is_empty() || v.len() > 96) {
                return Err(format!("Invalid or oversized metadata field for {model}"));
            }
            if let Some(handling) = &vehicle.handling {
                validate_handling(model, handling)?;
                with_handling += 1;
            }
        }

        Ok(ImportReport {
            vehicles: self.vehicles.len(),
            with_handling,
            without_handling: self.vehicles.len().saturating_sub(with_handling),
            edition: self.edition,
        })
    }
}


/// Resolve one model against a database edition without ever falling back to
/// another edition. Legacy and Enhanced datasets are stored independently.
pub fn joaat_hash(value: &str) -> u32 {
    let mut hash = 0u32;
    for byte in value.bytes() {
        hash = hash.wrapping_add(u32::from(byte.to_ascii_lowercase()));
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash = hash.wrapping_add(hash << 15);
    hash
}

pub fn lookup_reference_by_hash(model_hash: i32, edition: GameEdition) -> Option<VehicleReference> {
    let registry = REFERENCE_REGISTRY.get()?.read().ok()?;
    let database = registry.iter().find(|db| db.edition == edition)?;
    let mut matches = database.vehicles.iter()
        .filter(|vehicle| joaat_hash(&vehicle.model_name) as i32 == model_hash);
    let matched = matches.next()?.clone();
    if matches.next().is_some() { return None; }
    Some(matched)
}

pub fn lookup_reference(model_name: &str, edition: GameEdition) -> Option<VehicleReference> {
    let normalized = model_name.trim();
    if normalized.is_empty() || normalized.len() > 96 { return None; }
    REFERENCE_REGISTRY.get()?.read().ok()?.iter()
        .find(|db| db.edition == edition)
        .and_then(|db| db.vehicles.iter().find(|vehicle|
            vehicle.model_name.eq_ignore_ascii_case(normalized)))
        .cloned()
}

static REFERENCE_REGISTRY: OnceLock<RwLock<Vec<VehicleReferenceDatabase>>> = OnceLock::new();

/// Atomically replace the in-memory local reference registry only after every
/// supplied edition dataset passes validation.
pub fn set_reference_databases(databases: Vec<VehicleReferenceDatabase>) -> Result<(), String> {
    if databases.len() > 2 {
        return Err("At most one dataset per GTA edition may be loaded.".into());
    }
    for (index, db) in databases.iter().enumerate() {
        db.validate()?;
        if databases[..index].iter().any(|other| other.edition == db.edition) {
            return Err("Duplicate GTA edition dataset.".into());
        }
    }
    let registry = REFERENCE_REGISTRY.get_or_init(|| RwLock::new(Vec::new()));
    *registry.write().map_err(|_| "GTA-Fahrzeugreferenz-Sperre beschädigt.".to_owned())? = databases;
    Ok(())
}

fn validate_handling(model: &str, h: &HandlingReference) -> Result<(), String> {
    let checks: [(&str, Option<f32>, f32, f32); 14] = [
        ("mass", h.mass, 1.0, 100_000.0),
        ("initialDragCoeff", h.initial_drag_coefficient, 0.0, 500.0),
        ("driveBiasFront", h.drive_bias_front, 0.0, 1.0),
        ("fDriveForce", h.drive_force, 0.0, 20.0),
        ("fInitialDriveMaxFlatVel", h.max_flat_velocity, 0.0, 500.0),
        ("fBrakeForce", h.brake_force, 0.0, 20.0),
        ("fBrakeBiasFront", h.brake_bias_front, 0.0, 1.0),
        ("fTractionCurveMax", h.traction_curve_max, 0.0, 20.0),
        ("fTractionCurveMin", h.traction_curve_min, 0.0, 20.0),
        ("fTractionLossMult", h.traction_loss_mult, 0.0, 20.0),
        ("fSuspensionForce", h.suspension_force, 0.0, 100.0),
        ("fSuspensionCompDamp", h.suspension_comp_damp, 0.0, 100.0),
        ("fSuspensionReboundDamp", h.suspension_rebound_damp, 0.0, 100.0),
        ("nInitialDriveGears", h.gears.map(f32::from), 1.0, 16.0),
    ];
    for (name, value, min, max) in checks {
        if let Some(value) = value {
            if !value.is_finite() || value < min || value > max {
                return Err(format!("Out-of-range {name} value for {model}: {value}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    static REGISTRY_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn sample() -> VehicleReferenceDatabase {
        VehicleReferenceDatabase {
            schema_version: REFERENCE_SCHEMA_VERSION,
            edition: GameEdition::Legacy,
            source_build: Some("local-install".into()),
            source_files: vec![SourceFile { file_name: "handling.meta".into(), sha256: None }],
            vehicles: vec![VehicleReference {
                model_name: "adder".into(),
                display_name: None,
                vehicle_class: Some("super".into()),
                handling_id: Some("ADDER".into()),
                audio_name_hash: None,
                handling: Some(HandlingReference { mass: Some(1800.0), gears: Some(6), ..Default::default() }),
            }],
        }
    }


    #[test]
    fn joaat_matches_known_gta_vehicle_model_hash() {
        assert_eq!(joaat_hash("adder"), 0xB779A091);
        assert_eq!(joaat_hash("ADDER"), 0xB779A091);
    }

    #[test]
    fn hash_lookup_is_edition_scoped() {
        let _guard = REGISTRY_TEST_LOCK.lock().unwrap();
        let mut legacy = sample();
        legacy.edition = GameEdition::Legacy;
        let mut enhanced = sample();
        enhanced.edition = GameEdition::Enhanced;
        enhanced.vehicles[0].model_name = "enhanced_only".into();
        set_reference_databases(vec![legacy, enhanced]).unwrap();
        assert_eq!(lookup_reference_by_hash(0xB779A091u32 as i32, GameEdition::Legacy).unwrap().model_name, "adder");
        assert!(lookup_reference_by_hash(0xB779A091u32 as i32, GameEdition::Enhanced).is_none());
    }

    #[test]
    fn edition_registry_does_not_fall_back_between_legacy_and_enhanced() {
        let _guard = REGISTRY_TEST_LOCK.lock().unwrap();
        let mut legacy = sample();
        legacy.edition = GameEdition::Legacy;
        let mut enhanced = sample();
        enhanced.edition = GameEdition::Enhanced;
        enhanced.vehicles[0].model_name = "enhanced_only".into();
        set_reference_databases(vec![legacy, enhanced]).unwrap();
        assert!(lookup_reference("adder", GameEdition::Legacy).is_some());
        assert!(lookup_reference("enhanced_only", GameEdition::Legacy).is_none());
        assert!(lookup_reference("enhanced_only", GameEdition::Enhanced).is_some());
    }

    #[test]
    fn invalid_registry_replacement_keeps_previous_database() {
        let _guard = REGISTRY_TEST_LOCK.lock().unwrap();
        let mut legacy = sample();
        legacy.edition = GameEdition::Legacy;
        set_reference_databases(vec![legacy]).unwrap();
        let mut bad = sample();
        bad.vehicles[0].handling.as_mut().unwrap().mass = Some(f32::NAN);
        assert!(set_reference_databases(vec![bad]).is_err());
        assert!(lookup_reference("adder", GameEdition::Legacy).is_some());
    }

    #[test]
    fn accepts_valid_legacy_reference_data() {
        let report = sample().validate().unwrap();
        assert_eq!(report.vehicles, 1);
        assert_eq!(report.with_handling, 1);
        assert_eq!(report.edition, GameEdition::Legacy);
    }

    #[test]
    fn rejects_reference_database_over_the_bounded_file_size() {
        let path = std::env::temp_dir().join(format!(
            "controller-hub-reference-oversize-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_REFERENCE_DATABASE_BYTES + 1).unwrap();
        drop(file);
        let error = read_reference_database(&path, GameEdition::Legacy).unwrap_err();
        assert!(error.contains("safety limit"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_oversized_raw_and_optional_vehicle_metadata_fields() {
        let mut db = sample();
        db.vehicles[0].model_name = format!("adder{}", " ".repeat(128));
        assert!(db.validate().unwrap_err().contains("modelName"));

        let mut db = sample();
        db.vehicles[0].display_name = Some(" ".repeat(129));
        assert!(db.validate().unwrap_err().contains("metadata field"));

        let mut db = sample();
        db.source_files = (0..9).map(|index| SourceFile {
            file_name: format!("source-{index}.meta"),
            sha256: None,
        }).collect();
        assert!(db.validate().unwrap_err().contains("too many source files"));
    }

    #[test]
    fn rejects_padded_model_names_that_would_not_hash_or_lookup_canonically() {
        let mut db = sample();
        db.vehicles[0].model_name = " adder ".into();
        assert!(db.validate().unwrap_err().contains("padded"));
    }

    #[test]
    fn rejects_duplicate_model_names_case_insensitively() {
        let mut db = sample();
        let mut duplicate = db.vehicles[0].clone();
        duplicate.model_name = "ADDER".into();
        db.vehicles.push(duplicate);
        assert!(db.validate().unwrap_err().contains("Duplicate"));
    }

    #[test]
    fn rejects_non_finite_or_implausible_handling_values() {
        let mut db = sample();
        db.vehicles[0].handling.as_mut().unwrap().drive_force = Some(f32::NAN);
        assert!(db.validate().unwrap_err().contains("Out-of-range"));
    }

    #[test]
    fn accepts_large_drag_coefficient_used_by_heavy_legacy_vehicles() {
        let mut db = sample();
        db.vehicles[0].handling.as_mut().unwrap().initial_drag_coefficient = Some(300.0);
        assert!(db.validate().is_ok());
    }

    #[test]
    fn keeps_legacy_and_enhanced_as_separate_database_editions() {
        let mut enhanced = sample();
        enhanced.edition = GameEdition::Enhanced;
        assert_ne!(sample().edition, enhanced.edition);
    }
}
