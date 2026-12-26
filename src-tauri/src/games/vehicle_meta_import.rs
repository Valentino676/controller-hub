//! Importer for the XML META files shipped with GTA V.
//!
//! Parsing is deliberately offline and bounded. Imported values are reference
//! metadata only; they are not promoted to live FiveM telemetry.

use super::vehicle_reference::{
    GameEdition, HandlingReference, SourceFile, VehicleReference,
    VehicleReferenceDatabase, REFERENCE_SCHEMA_VERSION,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const MAX_XML_BYTES: usize = 32 * 1024 * 1024;
const MAX_VEHICLES: usize = 20_000;
const MAX_HANDLING_ENTRIES: usize = 20_000;
const MAX_XML_DEPTH: usize = 64;
const MAX_XML_EVENTS: usize = 1_000_000;

fn preflight_xml_limits(xml: &str, label: &str, max_items: usize) -> Result<(), String> {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_str(xml);
    let mut depth = 0usize;
    let mut events = 0usize;
    let mut items = 0usize;

    loop {
        let event = reader
            .read_event()
            .map_err(|error| format!("Could not parse {label}: {error}"))?;
        if matches!(&event, Event::Eof) {
            break;
        }
        events = events.saturating_add(1);
        if events > MAX_XML_EVENTS {
            return Err(format!("{label} exceeds the {MAX_XML_EVENTS} XML event safety limit."));
        }

        match event {
            Event::Start(element) => {
                depth = depth.saturating_add(1);
                if depth > MAX_XML_DEPTH {
                    return Err(format!("{label} exceeds the maximum XML nesting depth of {MAX_XML_DEPTH}."));
                }
                if element.local_name().as_ref() == "Item" {
                    items = items.saturating_add(1);
                }
            }
            Event::Empty(element) => {
                if element.local_name().as_ref() == "Item" {
                    items = items.saturating_add(1);
                }
            }
            Event::End(_) => {
                depth = depth.checked_sub(1)
                    .ok_or_else(|| format!("{label} contains an unmatched closing element."))?;
            }
            _ => {}
        }

        if items > max_items {
            return Err(format!("{label} contains more than {max_items} Item entries."));
        }
    }

    if depth != 0 {
        return Err(format!("{label} contains unclosed XML elements."));
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Debug, Deserialize, Default)]
struct MetaNumber {
    #[serde(rename = "@value")]
    value: Option<String>,
}

fn parse_f32(value: Option<MetaNumber>, field: &str, handling_name: &str) -> Result<Option<f32>, String> {
    value.map(|number| {
        let raw = number.value.ok_or_else(|| format!("Missing numeric value for {field} in handling {handling_name}"))?;
        let parsed: f32 = raw.parse().map_err(|_| format!("Invalid numeric value '{raw}' for {field} in handling {handling_name}"))?;
        if !parsed.is_finite() {
            return Err(format!("Non-finite value for {field} in handling {handling_name}"));
        }
        Ok(parsed)
    }).transpose()
}

fn parse_u8(value: Option<MetaNumber>, field: &str, handling_name: &str) -> Result<Option<u8>, String> {
    value.map(|number| {
        let raw = number.value.ok_or_else(|| format!("Missing numeric value for {field} in handling {handling_name}"))?;
        raw.parse::<u8>().map_err(|_| format!("Invalid integer value '{raw}' for {field} in handling {handling_name}"))
    }).transpose()
}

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
    mass: Option<MetaNumber>,
    #[serde(rename = "fInitialDragCoeff")]
    initial_drag_coefficient: Option<MetaNumber>,
    #[serde(rename = "fDriveBiasFront")]
    drive_bias_front: Option<MetaNumber>,
    #[serde(rename = "nInitialDriveGears")]
    gears: Option<MetaNumber>,
    #[serde(rename = "fInitialDriveForce")]
    drive_force: Option<MetaNumber>,
    #[serde(rename = "fInitialDriveMaxFlatVel")]
    max_flat_velocity: Option<MetaNumber>,
    #[serde(rename = "fBrakeForce")]
    brake_force: Option<MetaNumber>,
    #[serde(rename = "fBrakeBiasFront")]
    brake_bias_front: Option<MetaNumber>,
    #[serde(rename = "fTractionCurveMax")]
    traction_curve_max: Option<MetaNumber>,
    #[serde(rename = "fTractionCurveMin")]
    traction_curve_min: Option<MetaNumber>,
    #[serde(rename = "fTractionLossMult")]
    traction_loss_mult: Option<MetaNumber>,
    #[serde(rename = "fSuspensionForce")]
    suspension_force: Option<MetaNumber>,
    #[serde(rename = "fSuspensionCompDamp")]
    suspension_comp_damp: Option<MetaNumber>,
    #[serde(rename = "fSuspensionReboundDamp")]
    suspension_rebound_damp: Option<MetaNumber>,
}

impl TryFrom<HandlingXml> for HandlingReference {
    type Error = String;

    fn try_from(value: HandlingXml) -> Result<Self, Self::Error> {
        let name = value.handling_name.as_deref().unwrap_or("<unnamed>");
        Ok(Self {
            mass: parse_f32(value.mass, "fMass", name)?,
            initial_drag_coefficient: parse_f32(value.initial_drag_coefficient, "fInitialDragCoeff", name)?,
            drive_bias_front: parse_f32(value.drive_bias_front, "fDriveBiasFront", name)?,
            gears: parse_u8(value.gears, "nInitialDriveGears", name)?,
            drive_force: parse_f32(value.drive_force, "fInitialDriveForce", name)?,
            max_flat_velocity: parse_f32(value.max_flat_velocity, "fInitialDriveMaxFlatVel", name)?,
            brake_force: parse_f32(value.brake_force, "fBrakeForce", name)?,
            brake_bias_front: parse_f32(value.brake_bias_front, "fBrakeBiasFront", name)?,
            traction_curve_max: parse_f32(value.traction_curve_max, "fTractionCurveMax", name)?,
            traction_curve_min: parse_f32(value.traction_curve_min, "fTractionCurveMin", name)?,
            traction_loss_mult: parse_f32(value.traction_loss_mult, "fTractionLossMult", name)?,
            suspension_force: parse_f32(value.suspension_force, "fSuspensionForce", name)?,
            suspension_comp_damp: parse_f32(value.suspension_comp_damp, "fSuspensionCompDamp", name)?,
            suspension_rebound_damp: parse_f32(value.suspension_rebound_damp, "fSuspensionReboundDamp", name)?,
        })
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

    // Preflight the XML stream before Serde materializes its Vec-backed
    // collections. Post-deserialization length checks alone are too late to
    // prevent an input with millions of tiny Item nodes from allocating heavily.
    preflight_xml_limits(vehicles_xml, "vehicles.meta", MAX_VEHICLES)?;
    preflight_xml_limits(handling_xml, "handling.meta", MAX_HANDLING_ENTRIES)?;

    let vehicles: VehiclesRoot = quick_xml::de::from_str(vehicles_xml)
        .map_err(|error| format!("Could not parse vehicles.meta: {error}"))?;
    let handling: HandlingRoot = quick_xml::de::from_str(handling_xml)
        .map_err(|error| format!("Could not parse handling.meta: {error}"))?;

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
            .insert(key, HandlingReference::try_from(entry)?)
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

    let vehicles_file_name = vehicles_file_name.into();
    let handling_file_name = handling_file_name.into();
    let database = VehicleReferenceDatabase {
        schema_version: REFERENCE_SCHEMA_VERSION,
        edition: GameEdition::Legacy,
        source_build: None,
        source_files: vec![
            SourceFile { file_name: vehicles_file_name, sha256: Some(sha256_hex(vehicles_xml.as_bytes())) },
            SourceFile { file_name: handling_file_name, sha256: Some(sha256_hex(handling_xml.as_bytes())) },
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
            <fMass value="1800.0"/>
            <fInitialDragCoeff value="8.0"/>
            <fDriveBiasFront value="0.0"/>
            <nInitialDriveGears value="6"/>
            <fInitialDriveForce value="0.32"/>
            <fInitialDriveMaxFlatVel value="160.0"/>
            <fBrakeForce value="1.0"/>
          </Item>
          <Item type="CHandlingData"><handlingName>ZENTORNO</handlingName><fMass value="1500.0"/></Item>
        </HandlingData>
      </CHandlingDataMgr>"#;

    #[test]
    fn imports_vehicle_rows_and_resolves_handling_ids() {
        let db = import_vehicle_meta(VEHICLES, HANDLING, "vehicles.meta", "handling.meta").unwrap();
        assert_eq!(db.vehicles.len(), 2);
        assert_eq!(db.source_files.len(), 2);
        assert!(db.source_files.iter().all(|source| source.sha256.as_ref().is_some_and(|hash| hash.len() == 64)));
        let adder = db.vehicles.iter().find(|v| v.model_name == "adder").unwrap();
        assert_eq!(adder.vehicle_class.as_deref(), Some("VC_SUPER"));
        assert_eq!(adder.handling.as_ref().and_then(|h| h.mass), Some(1800.0));
        assert_eq!(adder.handling.as_ref().and_then(|h| h.gears), Some(6));
        assert_eq!(db.vehicles[1].handling.as_ref().and_then(|h| h.mass), Some(1500.0));
    }

    #[test]
    fn rejects_invalid_handling_numeric_values_instead_of_silently_dropping_them() {
        let invalid = HANDLING.replace("<fBrakeForce value=\"1.0\"/>", "<fBrakeForce value=\"not-a-number\"/>");
        let error = import_vehicle_meta(VEHICLES, &invalid, "vehicles.meta", "handling.meta").unwrap_err();
        assert!(error.contains("fBrakeForce"));
        assert!(error.contains("ADDER"));
    }

    #[test]
    fn rejects_oversized_xml_before_parsing() {
        let huge = "x".repeat(MAX_XML_BYTES + 1);
        let error = import_vehicle_meta(&huge, HANDLING, "vehicles.meta", "handling.meta").unwrap_err();
        assert!(error.contains("32 MiB"));
    }

    #[test]
    fn rejects_oversized_vehicle_item_collections_before_deserialization() {
        let entries = (0..=MAX_VEHICLES)
            .map(|index| format!("<Item><modelName>VEHICLE_{index}</modelName></Item>"))
            .collect::<String>();
        let oversized = format!("<CVehicleModelInfo__InitDataList><InitDatas>{entries}</InitDatas></CVehicleModelInfo__InitDataList>");
        let error = import_vehicle_meta(&oversized, HANDLING, "vehicles.meta", "handling.meta").unwrap_err();
        assert!(error.contains("more than 20000 Item entries"));
    }

    #[test]
    fn rejects_excessive_xml_nesting_before_deserialization() {
        let nested = format!(
            "{}<Item>{}</Item>{}",
            "<Root>".repeat(MAX_XML_DEPTH + 1),
            "x",
            "</Root>".repeat(MAX_XML_DEPTH + 1)
        );
        let error = import_vehicle_meta(&nested, HANDLING, "vehicles.meta", "handling.meta").unwrap_err();
        assert!(error.contains("nesting depth"));
    }

    #[test]
    fn rejects_oversized_handling_entry_collections() {
        let entries = (0..=MAX_HANDLING_ENTRIES)
            .map(|index| format!("<Item><handlingName>HANDLING_{index}</handlingName></Item>"))
            .collect::<String>();
        let oversized = format!("<CHandlingDataMgr><HandlingData>{entries}</HandlingData></CHandlingDataMgr>");
        let error = import_vehicle_meta(VEHICLES, &oversized, "vehicles.meta", "handling.meta").unwrap_err();
        assert!(error.contains("more than 20000 Item entries"));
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
        assert_eq!(db.validate().unwrap().without_handling, 2);
    }
}
