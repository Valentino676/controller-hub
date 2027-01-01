//! Non-invasive advisory scan for controller middleware processes.
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputSoftwareObservation {
    pub name: String,
    pub executable: String,
    pub interpretation: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputEnvironmentReport {
    pub scan_complete: bool,
    pub observations: Vec<InputSoftwareObservation>,
    pub device_scan_complete: bool,
    pub device_observations: Vec<crate::controller::input_environment::VirtualDeviceObservation>,
    pub notice: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualDeviceObservation {
    pub name: String,
    pub evidence: String,
    pub confidence: String,
}

const KNOWN_PROCESSES: &[(&str, &str, &str)] = &[
    ("Steam", "steam.exe", "Steam läuft; Steam Input ist damit nicht automatisch aktiv."),
    ("DS4Windows", "ds4windows.exe", "DS4Windows läuft; ein virtueller Controller ist damit nicht bestätigt."),
    ("reWASD", "rewasd.exe", "reWASD läuft; eine aktive virtuelle Ausgabe ist damit nicht bestätigt."),
    ("InputMapper", "inputmapper.exe", "InputMapper läuft; eine aktive virtuelle Ausgabe ist damit nicht bestätigt."),
    ("BetterJoy", "betterjoyforcemu.exe", "BetterJoy läuft; eine aktive virtuelle Ausgabe ist damit nicht bestätigt."),
    ("x360ce", "x360ce.exe", "x360ce läuft; eine aktive virtuelle Ausgabe ist damit nicht bestätigt."),
    ("JoyToKey", "joytokey.exe", "JoyToKey läuft; eine aktive virtuelle Ausgabe ist damit nicht bestätigt."),
];

pub fn scan_process_advisories() -> Result<InputEnvironmentReport, String> {
    #[cfg(windows)]
    {
        let names = KNOWN_PROCESSES.iter().map(|(_, executable, _)| (*executable).to_string());
        let processes = crate::games::process_lifecycle_adapter::enumerate_running_processes(names)?;
        let mut observations = Vec::new();
        for process in processes {
            if let Some((name, _, interpretation)) = KNOWN_PROCESSES.iter()
                .find(|(_, executable, _)| executable.eq_ignore_ascii_case(&process.executable))
            {
                observations.push(InputSoftwareObservation {
                    name: (*name).to_string(),
                    executable: process.executable,
                    interpretation: (*interpretation).to_string(),
                });
            }
        }
        observations.sort_by(|a, b| a.executable.to_ascii_lowercase().cmp(&b.executable.to_ascii_lowercase()));
        observations.dedup_by(|a, b| a.executable.eq_ignore_ascii_case(&b.executable));
        let (device_observations, device_scan_complete, device_notice) =
            match super::windows_device_inventory::scan_virtual_controller_devices() {
                Ok(devices) => (devices, true, String::new()),
                Err(error) => (Vec::new(), false, format!("Geräteprüfung unvollständig: {error}")),
            };
        let notice = [
            "Prozess-Erkennung ist nur ein Hinweis; ein Prozessname beweist keine aktive Ausgabe.".to_string(),
            "Gerätefunde belegen die Präsenz eines virtuellen Geräts oder Busses, aber nicht dessen Zuordnung zu einem bestimmten Spiel.".to_string(),
            device_notice,
        ].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
        return Ok(InputEnvironmentReport {
            scan_complete: true,
            observations,
            device_scan_complete,
            device_observations,
            notice,
        });
    }
    #[cfg(not(windows))]
    {
        Ok(InputEnvironmentReport {
            scan_complete: false,
            observations: Vec::new(),
            device_scan_complete: false,
            device_observations: Vec::new(),
            notice: "Die Controller-Softwareprüfung ist nur unter Windows verfügbar.".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_process_catalogue_is_unique_and_has_explicit_non_proof_language() {
        let mut names = std::collections::HashSet::new();
        for (name, executable, interpretation) in KNOWN_PROCESSES {
            assert!(!name.trim().is_empty());
            assert!(names.insert(executable.to_ascii_lowercase()));
            assert!(interpretation.contains("nicht") || interpretation.contains("nicht automatisch"));
        }
    }

    #[test]
    fn report_serializes_with_frontend_field_names() {
        let report = InputEnvironmentReport {
            scan_complete: true,
            device_scan_complete: true,
            device_observations: Vec::new(),
            observations: vec![InputSoftwareObservation {
                name: "Steam".into(),
                executable: "steam.exe".into(),
                interpretation: "Steam läuft; Steam Input ist damit nicht automatisch aktiv.".into(),
            }],
            notice: "Nur Hinweis.".into(),
        };
        let value = serde_json::to_value(report).unwrap();
        assert_eq!(value["scanComplete"], true);
        assert_eq!(value["observations"][0]["executable"], "steam.exe");
    }
}
