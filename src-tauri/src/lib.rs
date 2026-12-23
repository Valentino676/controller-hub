// Keep updater shutdown and helper lifecycle changes in the signed development release path.
// Installer hook updates are included in the development release workflow path filter.
mod controller;
mod diagnostics;
mod games;
mod haptics;
mod fivem_bridge;


use serde::Serialize;
use tauri::{Manager, State};
#[cfg(feature = "fivem-xinput")]
use tauri::Emitter;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeStatus {
    app_version: &'static str,
    platform: &'static str,
    controller_backend: String,
    controller_connected: bool,
    implementation_stage: &'static str,
}

#[tauri::command]
async fn process_fivem_hud_frame(
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
    consent: State<'_, games::hud_capture_consent::RuntimeConsent>,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
) -> Result<Option<games::hud_ocr::HudReading>, String> {
    // Fail closed before accepting any HUD pixels. The atomic in-memory gate avoids
    // filesystem access on the frame path and is updated only after a consent write succeeds.
    if !consent.is_granted() {
        return Err("HUD-Auswertung ist nicht freigegeben. Bitte erteile die Freigabe in den FiveM-Einstellungen.".into());
    }
    // Validate the byte count before reserving an OCR slot or moving data to a worker.
    let expected_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixel_count| pixel_count.checked_mul(4))
        .ok_or("HUD-Bildgröße überschreitet den erlaubten Bereich.")?;
    if width == 0 || height == 0 || expected_len != pixels.len() || expected_len > 8 * 1024 * 1024 {
        return Err("HUD-Bilddaten sind ungültig oder überschreiten 8 MiB.".into());
    }
    let runtime = runtime.inner().clone();
    let Some(session_id) = runtime.begin_hud_ocr_frame() else {
        return Ok(None);
    };
    let worker_runtime = runtime.clone();
    let worker_result = tauri::async_runtime::spawn_blocking(move || -> Result<Option<games::hud_ocr::HudReading>, String> {
        let result = (|| {
            let recognized_text = games::hud_ocr::recognize_bgra(width, height, &pixels)?;
            let Some(reading) = games::hud_ocr::parse_hud_text(&recognized_text) else {
                return Ok(None);
            };
            if !worker_runtime.ingest_hud_vehicle_state(
                session_id, reading.confidence, reading.speed_kmh, reading.rpm, reading.gear,
            ) {
                return Err("HUD-Ergebnis konnte keiner aktiven FiveM-Sitzung zugeordnet werden.".into());
            }
            Ok(Some(reading))
        })();
        worker_runtime.finish_hud_ocr_frame(session_id);
        result
    }).await;
    if worker_result.is_err() {
        runtime.finish_hud_ocr_frame(session_id);
    }
    worker_result
        .map_err(|error| format!("HUD-OCR-Arbeiter konnte nicht ausgeführt werden: {error}"))?
}

#[tauri::command]
async fn get_fivem_hud_capture_consent(
    app: tauri::AppHandle,
) -> Result<games::hud_capture_consent::HudCaptureConsent, String> {
    let dir = app.path().app_config_dir().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || games::hud_capture_consent::load(&dir))
        .await
        .map_err(|error| format!("HUD-Freigabestatus konnte nicht geladen werden: {error}"))?
}

#[tauri::command]
async fn set_fivem_hud_capture_consent(
    app: tauri::AppHandle,
    runtime_consent: State<'_, games::hud_capture_consent::RuntimeConsent>,
    granted: bool,
) -> Result<games::hud_capture_consent::HudCaptureConsent, String> {
    let dir = app.path().app_config_dir().map_err(|error| error.to_string())?;
    let saved = tauri::async_runtime::spawn_blocking(move || games::hud_capture_consent::save(&dir, granted))
        .await
        .map_err(|error| format!("HUD-Freigabe konnte nicht gespeichert werden: {error}"))??;
    runtime_consent.set_granted(saved.granted);
    Ok(saved)
}

#[tauri::command]
fn write_startup_diagnostic(component: String, message: String) {
    diagnostics::record(&component, &message);
}

#[tauri::command]
async fn get_runtime_status() -> RuntimeStatus {
    RuntimeStatus {
        app_version: env!("CARGO_PKG_VERSION"),
        platform: if cfg!(target_os = "windows") {
            "Windows 11"
        } else {
            "Unsupported platform"
        },
        controller_backend: if cfg!(target_os = "windows") {
            "windows_hidapi_usb_worker".into()
        } else {
            "unsupported_platform".into()
        },
        controller_connected: false,
        implementation_stage: if cfg!(target_os = "windows") {
            "Single-worker USB HID input/output service"
        } else {
            "Windows required for controller access"
        },
    }
}

#[tauri::command]
async fn get_controller_state(
    service: State<'_, controller::ControllerService>,
) -> Result<controller::ControllerState, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.state())
        .await
        .map_err(|error| format!("Controller-Status konnte nicht abgerufen werden: {error}"))?
}

#[tauri::command]
fn get_hid_latency_metrics(
    service: State<'_, controller::ControllerService>,
) -> controller::HidLatencyMetrics {
    service.latency_metrics()
}

#[tauri::command]
fn reset_hid_latency_metrics(service: State<'_, controller::ControllerService>) {
    service.reset_latency_metrics();
}

#[tauri::command]
async fn get_controller_snapshot(
    service: State<'_, controller::ControllerService>,
) -> Result<controller::ControllerSnapshot, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.snapshot())
        .await
        .map_err(|error| format!("Controller-Abfrage fehlgeschlagen: {error}"))?
}

#[tauri::command]
async fn get_detected_controllers(
    service: State<'_, controller::ControllerService>,
) -> Result<Vec<controller::DetectedController>, String> {
    let state = get_state_from_service(service.inner().clone()).await?;
    Ok(state.devices)
}

#[tauri::command]
async fn get_controller_input(
    service: State<'_, controller::ControllerService>,
) -> Result<Option<controller::ControllerInput>, String> {
    let state = get_state_from_service(service.inner().clone()).await?;
    Ok(state.input)
}

async fn get_state_from_service(
    service: controller::ControllerService,
) -> Result<controller::ControllerState, String> {
    tauri::async_runtime::spawn_blocking(move || service.state())
        .await
        .map_err(|error| format!("Controller-Status konnte nicht abgerufen werden: {error}"))?
}

#[tauri::command]
async fn apply_trigger_preset(
    service: State<'_, controller::ControllerService>,
    name: String,
) -> Result<(), String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.apply_trigger_preset(name))
        .await
        .map_err(|error| format!("Trigger-Befehl konnte nicht ausgeführt werden: {error}"))?
}

#[tauri::command]
async fn test_controller_rumble(
    service: State<'_, controller::ControllerService>,
) -> Result<(), String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.test_rumble())
        .await
        .map_err(|error| format!("Rumble-Test konnte nicht ausgeführt werden: {error}"))?
}


#[cfg(feature = "fivem-xinput")]
use controller::virtual_output::VirtualOutputState;

#[cfg(feature = "fivem-xinput")]
#[tauri::command]
// Run helper/driver initialization away from Tauri's main UI thread.
async fn start_fivem_xinput(
    app: tauri::AppHandle,
    controller: State<'_, controller::ControllerService>,
    output: State<'_, VirtualOutputState>,
) -> Result<String, String> {
    let controller = controller.inner().clone();
    let output = output.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        controller::virtual_output::start(app, &controller, &output)
    })
    .await
    .map_err(|error| format!("FiveM-XInput-Start konnte nicht ausgeführt werden: {error}"))?
}

#[cfg(feature = "fivem-xinput")]
#[tauri::command]
async fn install_fivem_driver(app: tauri::AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || controller::virtual_output::install_driver(app))
        .await
        .map_err(|error| format!("Treiberinstallation konnte nicht ausgeführt werden: {error}"))?
}

#[cfg(feature = "fivem-xinput")]
#[tauri::command]
fn stop_fivem_xinput(output: State<'_, VirtualOutputState>) -> Result<(), String> {
    output.stop()
}

#[tauri::command]
fn set_fivem_local_drive_assist(
    service: State<'_, controller::ControllerService>,
    enabled: bool,
) -> Result<(), String> {
    service.set_local_drive_assist(enabled)
}

#[tauri::command]
fn get_fivem_local_drive_assist(
    service: State<'_, controller::ControllerService>,
) -> bool {
    service.local_drive_assist_enabled()
}

#[cfg(feature = "fivem-xinput")]
#[tauri::command]
fn remove_fivem_driver(
    app: tauri::AppHandle,
    output: State<'_, VirtualOutputState>,
) -> Result<(), String> {
    controller::virtual_output::uninstall(app, output.inner())
}

#[cfg(feature = "fivem-xinput")]
#[tauri::command]
fn get_fivem_xinput_status(output: State<'_, VirtualOutputState>) -> bool {
    output.is_running()
}


#[cfg(target_os = "windows")]
#[tauri::command]
async fn import_gta_vehicle_reference(
    app: tauri::AppHandle,
    edition: String,
    vehicles_file_name: String,
    handling_file_name: String,
    vehicles_xml: String,
    handling_xml: String,
) -> Result<games::vehicle_reference::ImportReport, String> {
    let edition = match edition.as_str() {
        "legacy" => games::vehicle_reference::GameEdition::Legacy,
        "enhanced" => games::vehicle_reference::GameEdition::Enhanced,
        _ => return Err("GTA-Edition muss legacy oder enhanced sein.".into()),
    };
    let database = tauri::async_runtime::spawn_blocking(move || {
        let mut imported = games::vehicle_meta_import::import_vehicle_meta(
            &vehicles_xml, &handling_xml, vehicles_file_name, handling_file_name
        )?;
        imported.edition = edition;
        let report = imported.validate()?;
        Ok::<_, String>((imported, report))
    }).await.map_err(|e| e.to_string())??;
    let (database, report) = database;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Result<games::vehicle_reference::ImportReport, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file_name = match edition {
            games::vehicle_reference::GameEdition::Legacy => "gta_legacy_vehicle_reference.json",
            games::vehicle_reference::GameEdition::Enhanced => "gta_enhanced_vehicle_reference.json",
        };
        let target = dir.join(file_name);
        let temp = dir.join(format!("{file_name}.tmp"));
        let raw = serde_json::to_vec_pretty(&database).map_err(|e| e.to_string())?;
        std::fs::write(&temp, raw).map_err(|e| e.to_string())?;

        // Build the next registry in memory first; publish it only after both
        // edition datasets validate, so a failed import keeps the old registry.
        let other_edition = match edition {
            games::vehicle_reference::GameEdition::Legacy => games::vehicle_reference::GameEdition::Enhanced,
            games::vehicle_reference::GameEdition::Enhanced => games::vehicle_reference::GameEdition::Legacy,
        };
        let other_name = match other_edition {
            games::vehicle_reference::GameEdition::Legacy => "gta_legacy_vehicle_reference.json",
            games::vehicle_reference::GameEdition::Enhanced => "gta_enhanced_vehicle_reference.json",
        };
        let mut databases = vec![database.clone()];
        let other_path = dir.join(other_name);
        if other_path.exists() {
            let other_raw = std::fs::read_to_string(other_path).map_err(|e| e.to_string())?;
            let other: games::vehicle_reference::VehicleReferenceDatabase =
                serde_json::from_str(&other_raw).map_err(|e| e.to_string())?;
            if other.edition != other_edition { return Err("Stored reference edition mismatch.".into()); }
            other.validate()?;
            databases.push(other);
        }
        games::vehicle_reference::set_reference_databases(databases)?;
        replace_file_atomically(&temp, &target)?;
        Ok(report)
    }).await.map_err(|e| e.to_string())?
}

#[cfg(target_os = "windows")]
#[tauri::command]
async fn load_gta_vehicle_reference(
    app: tauri::AppHandle,
) -> Result<Vec<games::vehicle_reference::ImportReport>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<games::vehicle_reference::ImportReport>, String> {
        let mut databases = Vec::new();
        for (edition, file_name) in [
            (games::vehicle_reference::GameEdition::Legacy, "gta_legacy_vehicle_reference.json"),
            (games::vehicle_reference::GameEdition::Enhanced, "gta_enhanced_vehicle_reference.json"),
        ] {
            let path = dir.join(file_name);
            if !path.exists() { continue; }
            let raw = std::fs::read_to_string(path).map_err(|e| format!("Fahrzeugreferenz konnte nicht gelesen werden: {e}"))?;
            let database: games::vehicle_reference::VehicleReferenceDatabase =
                serde_json::from_str(&raw).map_err(|e| format!("Fahrzeugreferenz ist beschädigt: {e}"))?;
            if database.edition != edition {
                return Err("Gespeicherte Fahrzeugreferenz enthält eine falsche GTA-Edition.".into());
            }
            databases.push(database);
        }
        let reports = databases.iter().map(|db| db.validate()).collect::<Result<Vec<_>, _>>()?;
        games::vehicle_reference::set_reference_databases(databases)?;
        Ok(reports)
    }).await.map_err(|e| e.to_string())?
}

#[cfg(target_os = "windows")]
#[tauri::command]
async fn start_fivem_telemetry(
    app: tauri::AppHandle,
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
) -> Result<games::telemetry_runtime::FiveMTelemetrySnapshot, String> {
    let pid = tauri::async_runtime::spawn_blocking(games::detection::find_fivem_process_id)
        .await.map_err(|e| e.to_string())??
        .ok_or("FiveM-GTA-Prozess wurde nicht gefunden.")?;
    let runtime = runtime.inner().clone();
    // Load the edition-separated GTA references and persisted role stores away
    // from the UI thread, then start the shared capture session.
    let _reference_reports = load_gta_vehicle_reference(app.clone()).await?;
    let app_for_store = app.clone();
    let store = tauri::async_runtime::spawn_blocking(move || -> Result<Option<games::vehicle_learning::VehicleLearningStores>, String> {
        let dir = app_for_store.path().app_config_dir().map_err(|e| e.to_string())?;
        let file = dir.join("fivem_vehicle_profiles.json");
        if !file.exists() { return Ok(None); }
        let raw = std::fs::read_to_string(file).map_err(|e| format!("Fahrzeug-Lernprofile konnten nicht gelesen werden: {e}"))?;
        let parsed = serde_json::from_str(&raw).map_err(|e| format!("Fahrzeug-Lernprofile sind beschädigt: {e}"))?;
        Ok(Some(parsed))
    }).await.map_err(|e| e.to_string())??;
    if let Some(store) = store { runtime.set_learning_store(store)?; }
    runtime.start(pid)?;
    runtime.snapshot()
}

#[cfg(target_os = "windows")]
#[tauri::command]
async fn stop_fivem_telemetry(
    service: State<'_, controller::ControllerService>,
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
) -> Result<(), String> {
    let service = service.inner().clone();
    let runtime = runtime.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Stop local assisted mode and native telemetry before dropping the
        // session. Both paths fail closed and neutralize the trigger outputs.
        let assist_result = service.set_local_drive_assist(false);
        let reset_result = service.set_vehicle_trigger_input(0.0, 0.0);
        let stop_result = runtime.stop();
        match (assist_result, reset_result, stop_result) {
            (Ok(()), Ok(()), Ok(())) => Ok(()),
            (assist, reset, stop) => {
                let errors = [assist.err(), reset.err(), stop.err()].into_iter().flatten().collect::<Vec<_>>();
                if errors.is_empty() { Ok(()) } else {
                    Err(format!("FiveM beendet; Sicherheits-Reset mit Fehler(n): {}", errors.join("; ")))
                }
            }
        }
    })
    .await
    .map_err(|error| format!("FiveM-Telemetrie konnte nicht sicher beendet werden: {error}"))?
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn get_fivem_telemetry_snapshot(
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
) -> Result<games::telemetry_runtime::FiveMTelemetrySnapshot, String> { runtime.snapshot() }

#[cfg(target_os = "windows")]
fn replace_file_atomically(source: &std::path::Path, destination: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing_file_name: *const u16, new_file_name: *const u16, flags: u32) -> i32;
    }
    let source_wide: Vec<u16> = source.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let destination_wide: Vec<u16> = destination.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let result = unsafe {
        MoveFileExW(
            source_wide.as_ptr(),
            destination_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(format!("Fahrzeug-Lernprofile konnten nicht sicher ersetzt werden: {}", std::io::Error::last_os_error()))
    } else {
        Ok(())
    }
}

#[cfg(target_os = "windows")]
#[tauri::command]
async fn label_fivem_vehicle(
    app: tauri::AppHandle,
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
    label: String,
) -> Result<usize, String> {
    let runtime_for_learning = runtime.inner().clone();
    let store = tauri::async_runtime::spawn_blocking(move || runtime_for_learning.label_current_vehicle(&label))
        .await.map_err(|e| e.to_string())??;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Result<usize, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let target = dir.join("fivem_vehicle_profiles.json");
        let temp = dir.join("fivem_vehicle_profiles.json.tmp");
        let raw = serde_json::to_vec_pretty(&store).map_err(|e| e.to_string())?;
        std::fs::write(&temp, raw).map_err(|e| e.to_string())?;
        replace_file_atomically(&temp, &target)?;
        Ok(store.self_store.profiles.len() + store.ambient_store.profiles.len())
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_game_profiles(
    app: tauri::AppHandle,
) -> Result<Vec<games::profile::GameProfile>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(
        move || -> Result<Vec<games::profile::GameProfile>, String> {
            let file = dir.join("profiles.json");
            if !file.exists() {
                return Ok(games::profile::default_profiles());
            }
            let raw = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        },
    )
    .await
    .map_err(|error| format!("Spielprofile konnten nicht geladen werden: {error}"))?
}

#[tauri::command]
async fn get_fivem_process_id() -> Result<Option<u32>, String> {
    tauri::async_runtime::spawn_blocking(games::detection::find_fivem_process_id)
        .await.map_err(|error| format!("FiveM-PID-Erkennung konnte nicht abgeschlossen werden: {error}"))?
}

#[tauri::command]
async fn is_fivem_running() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(games::detection::is_fivem_running)
        .await.map_err(|error| format!("FiveM-Erkennung konnte nicht abgeschlossen werden: {error}"))?
}

#[tauri::command]
async fn get_running_game_profile(
    app: tauri::AppHandle,
) -> Result<Option<games::profile::GameProfile>, String> {
    let profiles = get_game_profiles(app).await?;
    tauri::async_runtime::spawn_blocking(move || {
        games::detection::detect_running_profile(&profiles)
    })
    .await
    .map_err(|error| format!("Spielerkennung konnte nicht abgeschlossen werden: {error}"))?
}

#[tauri::command]
async fn save_game_profile(
    app: tauri::AppHandle,
    profile: games::profile::GameProfile,
) -> Result<(), String> {
    profile.validate().map_err(str::to_string)?;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;

    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join("profiles.json");
        let mut profiles = if file.exists() {
            let raw = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
            serde_json::from_str::<Vec<games::profile::GameProfile>>(&raw).map_err(|error| {
                format!(
                    "Die gespeicherten Spielprofile sind beschädigt. Die Datei wurde nicht überschrieben: {error}"
                )
            })?
        } else {
            games::profile::default_profiles()
        };
        if let Some(existing) = profiles.iter_mut().find(|item| item.id == profile.id) {
            *existing = profile;
        } else {
            profiles.push(profile);
        }
        let raw = serde_json::to_string_pretty(&profiles).map_err(|e| e.to_string())?;
        std::fs::write(file, raw).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| format!("Spielprofil konnte nicht gespeichert werden: {error}"))?
}


#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct HapticSettings {
    enabled: bool,
    intensity: u8,
}

impl Default for HapticSettings {
    fn default() -> Self { Self { enabled: false, intensity: 70 } }
}

#[tauri::command]
async fn get_haptic_settings(
    app: tauri::AppHandle,
    service: State<'_, controller::ControllerService>,
) -> Result<HapticSettings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let settings = tauri::async_runtime::spawn_blocking(move || {
        let file = dir.join("haptics.json");
        if !file.exists() { return Ok(HapticSettings::default()); }
        let raw = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        serde_json::from_str(&raw).map_err(|e| format!("Haptik-Einstellungen sind beschädigt: {e}"))
    }).await.map_err(|e| e.to_string())??;
    service.set_haptic_profile(settings.enabled, settings.intensity)?;
    Ok(settings)
}

#[tauri::command]
async fn save_haptic_settings(
    app: tauri::AppHandle,
    service: State<'_, controller::ControllerService>,
    settings: HapticSettings,
) -> Result<(), String> {
    if settings.intensity > 100 { return Err("Haptik-Intensität muss zwischen 0 und 100 liegen.".into()); }
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let raw = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("haptics.json"), raw).map_err(|e| e.to_string())
    }).await.map_err(|e| e.to_string())??;
    service.set_haptic_profile(settings.enabled, settings.intensity)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    diagnostics::record("native", "run_entered");
    let controller_service = controller::ControllerService::new()
        .expect("HID-Controller-Dienst konnte nicht initialisiert werden");

    // Shared local telemetry runtime: bridge events and UI snapshots must use
    // the same session state. Both handles share the same bounded mutex state.
    let telemetry_runtime = games::telemetry_runtime::FiveMTelemetryRuntime::default();
    // Both bridge and Tauri state share the same bounded runtime interior.
    // The bridge is independent of the HID input worker.
    fivem_bridge::start(controller_service.clone(), std::sync::Arc::new(telemetry_runtime.clone()));

    diagnostics::record("native", "controller_service_created");
    let builder = tauri::Builder::default()
        .manage(controller_service)
        .manage(telemetry_runtime.clone())
        .setup(|app| {
            // Load the saved app-level opt-in once at startup. Any read or schema
            // error is fail-closed; the user can explicitly grant it again in the UI.
            let granted = app.path().app_config_dir().ok()
                .and_then(|dir| games::hud_capture_consent::load(&dir).ok())
                .map(|consent| consent.granted)
                .unwrap_or(false);
            app.manage(games::hud_capture_consent::RuntimeConsent::new(granted));
            Ok(())
        })
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());

    #[cfg(feature = "fivem-xinput")]
    let builder = builder
        .manage(VirtualOutputState::default())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Never terminate the helper while FiveM is active.
                api.prevent_close();
                let output = window.state::<VirtualOutputState>().inner().clone();
                let app = window.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    let result = tauri::async_runtime::spawn_blocking(move || output.stop()).await;
                    match result {
                        Ok(Ok(())) => app.exit(0),
                        Ok(Err(message)) => {
                            let _ = app.emit("helper-shutdown-blocked", message);
                        }
                        Err(error) => {
                            let _ = app.emit(
                                "helper-shutdown-blocked",
                                format!("Sicheres Beenden fehlgeschlagen: {error}"),
                            );
                        }
                    }
                });
            }
        });

    #[cfg(feature = "fivem-xinput")]
    let builder = builder.invoke_handler(tauri::generate_handler![
        write_startup_diagnostic,
        get_haptic_settings,
        save_haptic_settings,
        get_runtime_status,
        get_controller_state,
        get_hid_latency_metrics,
        reset_hid_latency_metrics,
        get_controller_snapshot,
        get_detected_controllers,
        get_controller_input,
        apply_trigger_preset,
        test_controller_rumble,
        set_fivem_local_drive_assist,
        get_fivem_local_drive_assist,
        start_fivem_xinput,
        install_fivem_driver,
        stop_fivem_xinput,
        remove_fivem_driver,
        get_fivem_xinput_status,
        get_game_profiles,
        get_running_game_profile,
        is_fivem_running,
        get_fivem_process_id,
        start_fivem_telemetry,
        stop_fivem_telemetry,
        get_fivem_telemetry_snapshot,
        get_fivem_hud_capture_consent,
        set_fivem_hud_capture_consent,
        process_fivem_hud_frame,
        import_gta_vehicle_reference,
        load_gta_vehicle_reference,
        label_fivem_vehicle,
        save_game_profile
    ]);

    #[cfg(not(feature = "fivem-xinput"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        write_startup_diagnostic,
        get_haptic_settings,
        save_haptic_settings,
        get_runtime_status,
        get_controller_state,
        get_hid_latency_metrics,
        reset_hid_latency_metrics,
        get_controller_snapshot,
        get_detected_controllers,
        get_controller_input,
        apply_trigger_preset,
        test_controller_rumble,
        set_fivem_local_drive_assist,
        get_fivem_local_drive_assist,
        get_game_profiles,
        get_running_game_profile,
        get_fivem_process_id,
        start_fivem_telemetry,
        stop_fivem_telemetry,
        get_fivem_telemetry_snapshot,
        get_fivem_hud_capture_consent,
        set_fivem_hud_capture_consent,
        process_fivem_hud_frame,
        import_gta_vehicle_reference,
        load_gta_vehicle_reference,
        label_fivem_vehicle,
        save_game_profile
    ]);

    diagnostics::record("native", "builder_configured_before_run");
    builder.run(tauri::generate_context!())
        .expect("error while running Controller Hub");
}
