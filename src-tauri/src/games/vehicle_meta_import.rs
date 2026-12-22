//! Importer for the XML META files shipped with GTA V.
//!
//! Parsing is deliberately offline and bounded. Imported values are reference
//! metadata only; they are not promoted to live FiveM telemetry.

use super::vehicle_reference::{
    GameEdition, HandlingReference, SourceFile, VehicleReference,
    VehicleReferenceDatabase, REFERENCE_SCHEMA_VERSION,
};
use serde::Deserialize;
use std::collections::HashMap;

const MAX_XML_BYTES: usize = 32 * 1024 * 1024;
const MAX_VEHICLES: usize = 20_000;

#[derive(Debug, Deserialize, Default)]
struct VehiclesRoot {
    #[serde(rename = "InitDatas", default)]
    init_datas: VehicleItems,
}

#[derive(Debug, Deserialize, Default)]
struct VehicleItems {
    #[serde(rename = "Item", default)]
    items: Vec<VehicleXml>,
}

#[derive(Debug, Deserialize, Default)]
struct VehicleXml {
    #[serde(rename = "modelName")]
    model_name: Option<String>,
    #[serde(rename = "gameName")]
    game_name: Option<String>,
    #[serde(rename = "vehicleClass")]
    vehicle_class: Option<String>,
    #[serde(rename = "handlingId")]
    handling_id: Option<String>,
    #[serde(rename = "audioNameHash")]
    audio_name_hash: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct HandlingRoot {
    #[serde(rename = "HandlingData", default)]
    handling_data: HandlingItems,
}

#[derive(Debug, Deserialize, Default)]
struct HandlingItems {
    #[serde(rename = "Item", default)]
    items: Vec<HandlingXml>,
}

#[derive(Debug, Deserialize, Default)]
struct HandlingXml {
    #[serde(rename = "handlingName")]
    handling_name: Option<String>,
    #[serde(rename = "fMass")]
    mass: Option<f32>,
    #[serde(rename = "fInitialDragCoeff")]
    initial_drag_coefficient: Option<f32>,
    #[serde(rename = "fDriveBiasFront")]
    drive_bias_front: Option<f32>,
    #[serde(rename = "nInitialDriveGears")]
    gears: Option<u8>,
    #[serde(rename = "fDriveForce")]
    drive_force: Option<f32>,
    #[serde(rename = "fInitialDriveMaxFlatVel")]
    max_flat_velocity: Option<f32>,
    #[serde(rename = "fBrakeForce")]
    brake_force: Option<f32>,
    #[serde(rename = "fBrakeBiasFront")]
    brake_bias_front: Option<f32>,
    #[serde(rename = "fTractionCurveMax")]
    traction_curve_max: Option<f32>,
    #[serde(rename = "fTractionCurveMin")]
    traction_curve_min: Option<f32>,
    #[serde(rename = "fTractionLossMult")]
    traction_loss_mult: Option<f32>,
    #[serde(rename = "fSuspensionForce")]
    suspension_force: Option<f32>,
    #[serde(rename = "fSuspensionCompDamp")]
    suspension_comp_damp: Option<f32>,
    #[serde(rename = "fSuspensionReboundDamp")]
    suspension_rebound_damp: Option<f32>,
}

impl From<HandlingXml> for HandlingReference {
    fn from(value: HandlingXml) -> Self {
        Self {
            mass: value.mass,
            initial_drag_coefficient: value.initial_drag_coefficient,
            drive_bias_front: value.drive_bias_front,
            gears: value.gears,
            drive_force: value.drive_force,
            max_flat_velocity: value.max_flat_velocity,
            brake_force: value.brake_force,
            brake_bias_front: value.brake_bias_front,
            traction_curve_max: value.traction_curve_max,
            traction_curve_min: value.traction_curve_min,
            traction_loss_mult: value.traction_loss_mult,
            suspension_force: value.suspension_force,
            suspension_comp_damp: value.suspension_comp_damp,
            suspension_rebound_damp: value.suspension_rebound_damp,
        }
    }
}

/// Parse the two original Legacy META documents and resolve each vehicle's
/// handlingId against handlingName. The caller supplies file names so the
/// resulting database retains source provenance.
pub fn import_vehicle_meta(
    vehicles_xml: &str,
    handling_xml: &str,
    vehicles_file_name: impl Into<String>,
    handling_file_name: impl Into<String>,
) -> Result<VehicleReferenceDatabase, String> {
    if vehicles_xml.len() > MAX_XML_BYTES || handling_xml.len() > MAX_XML_BYTES {
        return Err("GTA META import exceeds the 32 MiB per-file safety limit.".into());
    }
    if vehicles_xml.trim().is_empty() || handling_xml.trim().is_empty() {
        return Err("Both vehicles.meta and handling.meta must contain XML.".into());
    }

    let vehicles: VehiclesRoot = quick_xml::de::from_str(vehicles_xml)
        .map_err(|error| format!("Could not parse vehicles.meta: {error}"))?;
    let handling: HandlingRoot = quick_xml::de::from_str(handling_xml)
        .map_err(|error| format!("Could not parse handling.meta: {error}"))?;

    if vehicles.init_datas.items.len() > MAX_VEHICLES {
        return Err("vehicles.meta contains more than 20,000 vehicle entries.".into());
    }

    let mut handling_by_name = HashMap::with_capacity(handling.handling_data.items.len());
    for entry in handling.handling_data.items {
        let Some(name) = entry
            .handling_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };
        let key = name.to_ascii_lowercase();
        if handling_by_name
            .insert(key, HandlingReference::from(entry))
            .is_some()
        {
            return Err(format!("Duplicate handlingName in handling.meta: {name}"));
        }
    }

    let mut output = Vec::with_capacity(vehicles.init_datas.items.len());
    for vehicle in vehicles.init_datas.items {
        let Some(model_name) = vehicle.model_name.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) else {
            // Non-vehicle Item nodes can occur in META containers. Ignore them
            // rather than fabricating a model key.
            continue;
        };
        let handling_id = vehicle.handling_id.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let resolved = handling_id.as_ref()
            .and_then(|id| handling_by_name.get(&id.to_ascii_lowercase()))
            .cloned();

        output.push(VehicleReference {
            model_name,
            display_name: vehicle.game_name.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()),
            vehicle_class: vehicle.vehicle_class.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()),
            handling_id,
            audio_name_hash: vehicle.audio_name_hash.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()),
            handling: resolved,
        });
    }

    let database = VehicleReferenceDatabase {
        schema_version: REFERENCE_SCHEMA_VERSION,
        edition: GameEdition::Legacy,
        source_build: None,
        source_files: vec![
            SourceFile { file_name: vehicles_file_name.into(), sha256: None },
            SourceFile { file_name: handling_file_name.into(), sha256: None },
        ],
        vehicles: output,
    };
    database.validate()?;
    Ok(database)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VEHICLES: &str = r#"
      <CVehicleModelInfo__InitDataList>
        <InitDatas>
          <Item>
            <modelName>adder</modelName>
            <gameName>ADDER</gameName>
            <vehicleClass>VC_SUPER</vehicleClass>
            <handlingId>ADDER</handlingId>
            <audioNameHash>ADDER</audioNameHash>
          </Item>
          <Item><modelName>zentorno</modelName><handlingId>ZENTORNO</handlingId></Item>
        </InitDatas>
      </CVehicleModelInfo__InitDataList>"#;

    const HANDLING: &str = r#"
      <CHandlingDataMgr>
        <HandlingData>
          <Item type="CHandlingData">
            <handlingName>ADDER</handlingName>
            <fMass value="1800.0">1800.0</fMass>
            <fInitialDragCoeff value="8.0">8.0</fInitialDragCoeff>
            <fDriveBiasFront value="0.0">0.0</fDriveBiasFront>
            <nInitialDriveGears value="6">6</nInitialDriveGears>
            <fDriveForce value="0.32">0.32</fDriveForce>
            <fInitialDriveMaxFlatVel value="160.0">160.0</fInitialDriveMaxFlatVel>
            <fBrakeForce value="1.0">1.0</fBrakeForce>
          </Item>
          <Item type="CHandlingData"><handlingName>ZENTORNO</handlingName><fMass value="1500.0">1500.0</fMass></Item>
        </HandlingData>
      </CHandlingDataMgr>"#;

    #[test]
    fn imports_vehicle_rows_and_resolves_handling_ids() {
        let db = import_vehicle_meta(VEHICLES, HANDLING, "vehicles.meta", "handling.meta").unwrap();
        assert_eq!(db.vehicles.len(), 2);
        let adder = db.vehicles.iter().find(|v| v.model_name == "adder").unwrap();
        assert_eq!(adder.vehicle_class.as_deref(), Some("VC_SUPER"));
        assert_eq!(adder.handling.as_ref().and_then(|h| h.mass), Some(1800.0));
        assert_eq!(adder.handling.as_ref().and_then(|h| h.gears), Some(6));
        assert_eq!(db.vehicles[1].handling.as_ref().and_then(|h| h.mass), Some(1500.0));
    }

    #[test]
    fn rejects_oversized_xml_before_parsing() {
        let huge = "x".repeat(MAX_XML_BYTES + 1);
        let error = import_vehicle_meta(&huge, HANDLING, "vehicles.meta", "handling.meta").unwrap_err();
        assert!(error.contains("32 MiB"));
    }

    #[test]
    fn rejects_duplicate_handling_names() {
        let duplicate = HANDLING.replace("</HandlingData>", r#"<Item><handlingName>ADDER</handlingName></Item></HandlingData>"#);
        let error = import_vehicle_meta(VEHICLES, &duplicate, "vehicles.meta", "handling.meta").unwrap_err();
        assert!(error.contains("Duplicate handlingName"));
    }

    #[test]
    fn preserves_unmatched_handling_as_missing_not_guessed() {
        let db = import_vehicle_meta(VEHICLES, "<CHandlingDataMgr><HandlingData/></CHandlingDataMgr>", "vehicles.meta", "handling.meta").unwrap();
        assert!(db.vehicles.iter().all(|v| v.handling.is_none()));
    }
}
