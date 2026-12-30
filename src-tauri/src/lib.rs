// Keep updater shutdown and helper lifecycle changes in the signed development release path.
// Installer hook updates are included in the development release workflow path filter.
mod controller;
mod diagnostics;
mod games;
mod learning_engine;
mod learning_host;
mod haptics;
#[cfg(feature = "fivem-telemetry")]
mod fivem_bridge;


use serde::Serialize;
use tauri::{Manager, State};
#[cfg(feature = "xinput-compatibility")]
use tauri::Emitter;

const MAX_PROFILE_STORE_BYTES: u64 = games::profile::MAX_PROFILE_STORE_BYTES;
const MAX_CONTROLLER_COMPATIBILITY_SETTINGS_BYTES: u64 = 4 * 1024;
const MAX_HAPTIC_SETTINGS_BYTES: u64 = 4 * 1024;

fn read_bounded_bytes(path: &std::path::Path, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if metadata.len() > limit {
        return Err(format!("Datei überschreitet das Größenlimit von {limit} Bytes."));
    }
    let mut bytes = Vec::with_capacity(metadata.len().min(limit) as usize);
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("Datei überschreitet das Größenlimit von {limit} Bytes."));
    }
    Ok(bytes)
}

fn read_bounded_text(path: &std::path::Path, limit: u64) -> Result<String, String> {
    String::from_utf8(read_bounded_bytes(path, limit)?)
        .map_err(|error| format!("Datei enthält ungültiges UTF-8: {error}"))
}

fn load_startup_profiles(config_dir: &std::path::Path) -> Result<Vec<games::profile::GameProfile>, String> {
    let profiles_path = config_dir.join("profiles.json");
    if !profiles_path.exists() {
        return Ok(games::profile::default_profiles());
    }
    let raw = read_bounded_text(&profiles_path, MAX_PROFILE_STORE_BYTES)?;
    let profiles = serde_json::from_str::<Vec<games::profile::GameProfile>>(&raw)
        .map_err(|error| format!("Profile JSON ist ungültig: {error}"))?;
    games::profile::validate_profiles(&profiles)?;
    Ok(profiles)
}

fn write_file_atomically(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().ok_or_else(|| "Zieldatei besitzt keinen übergeordneten Ordner.".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let name = path.file_name().and_then(|name| name.to_str())
        .ok_or_else(|| "Ungültiger Zieldateiname.".to_string())?;
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?.as_nanos()
    );
    let temp = parent.join(format!("{name}.{nonce}.tmp"));
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)
            .map_err(|error| error.to_string())?;
        file.write_all(bytes).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        replace_file_atomically(&temp, path)
    })();
    if result.is_err() && temp.exists() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LearningHostStatus {
    state: &'static str,
    error: Option<String>,
}

static LEARNING_LIFECYCLE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tauri::command]
async fn set_learning_enabled(
    app: tauri::AppHandle,
    host: State<'_, learning_host::LearningHost>,
    service: State<'_, controller::ControllerService>,
    enabled: bool,
) -> Result<(), String> {
    // Serialize the host transition together with the service-ingress update.
    // LearningHost protects its worker internally, but the Tauri command also
    // has to prevent a stale ingress clone from being attached after a stop.
    let _lifecycle_guard = LEARNING_LIFECYCLE_LOCK.lock().await;
    let host = host.inner().clone();
    let service = service.inner().clone();
    let store_path = app.path().app_config_dir()
        .map_err(|error| error.to_string())?
        .join("learning_engine_v2.json");
    tauri::async_runtime::spawn_blocking(move || {
        if enabled {
            host.set_enabled(true, store_path.clone())?;
            let Some(ingress) = host.ingress() else {
                let _ = host.set_enabled(false, store_path);
                return Err("Learning host started without an ingress handle".to_string());
            };
            if let Err(error) = service.set_learning_ingress(Some(ingress)) {
                let _ = host.set_enabled(false, store_path);
                return Err(error);
            }
            Ok(())
        } else {
            // Detach the producer before stopping the worker so no new
            // completion can race with the host's shutdown.
            service.set_learning_ingress(None)?;
            host.set_enabled(false, store_path)
        }
    })
    .await
    .map_err(|error| format!("Learning lifecycle task failed: {error}"))?
}

#[tauri::command]
fn get_learning_status(
    host: State<'_, learning_host::LearningHost>,
) -> LearningHostStatus {
    LearningHostStatus {
        state: host.state_label(),
        error: host.last_error(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeStatus {
    app_version: &'static str,
    platform: &'static str,
    controller_backend: String,
    controller_connected: bool,
    implementation_stage: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HapticLearningDiagnostics {
    dropped_haptic_completions: u64,
    dropped_learning_observations: u64,
}

#[tauri::command]
fn get_haptic_learning_diagnostics(
    service: State<'_, controller::ControllerService>,
) -> HapticLearningDiagnostics {
    HapticLearningDiagnostics {
        dropped_haptic_completions: service.dropped_haptic_completions(),
        dropped_learning_observations: service.dropped_learning_observations(),
    }
}

#[tauri::command]
fn get_pending_haptic_feedback(
    service: State<'_, controller::ControllerService>,
) -> Option<controller::service::PendingHapticFeedbackStatus> {
    service.pending_haptic_feedback()
}

#[tauri::command]
fn submit_haptic_feedback(
    service: State<'_, controller::ControllerService>,
    request_id: u64,
    feedback: String,
) -> Result<(), String> {
    let feedback = match feedback.as_str() {
        "positive" => learning_engine::UserFeedback::Positive,
        "neutral" => learning_engine::UserFeedback::Neutral,
        "negative" => learning_engine::UserFeedback::Negative,
        _ => return Err("Ungültige Haptik-Bewertung.".into()),
    };
    service.submit_haptic_feedback(request_id, feedback)
}

#[tauri::command]
fn write_startup_diagnostic(component: String, message: String) {
    diagnostics::record(&component, &message);
}

fn runtime_status_for_device_count(device_count: usize) -> RuntimeStatus {
    RuntimeStatus {
        app_version: env!("CARGO_PKG_VERSION"),
        platform: if cfg!(target_os = "windows") {
            "Windows 11"
        } else {
            "Unsupported platform"
        },        controller_backend: if cfg!(target_os = "windows") {            "windows_hidapi_usb_worker".into()
        } else {
            "unsupported_platform".into()
        },
        controller_connected: device_count > 0,
        implementation_stage: if cfg!(target_os = "windows") {
            "Single-worker USB HID input/output service"
        } else {
            "Windows required for controller access"
        },
    }
}

#[tauri::command]
async fn get_runtime_status(
    service: State<'_, controller::ControllerService>,
) -> Result<RuntimeStatus, String> {
    let service = service.inner().clone();
    let device_count = tauri::async_runtime::spawn_blocking(move || {
        service.state().map(|state| state.devices.len())
    })
    .await
    .map_err(|error| format!("Controller-Status konnte nicht abgerufen werden: {error}"))??;
    Ok(runtime_status_for_device_count(device_count))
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


#[cfg(feature = "xinput-compatibility")]
use controller::virtual_output::VirtualOutputState;

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
async fn start_xinput_compatibility(
    app: tauri::AppHandle,
    controller: State<'_, controller::ControllerService>,
    output: State<'_, VirtualOutputState>,
    profile: Option<games::profile::GameProfile>,
) -> Result<String, String> {
    let controller = controller.inner().clone();
    let output = output.inner().clone();
    let profile = profile.unwrap_or_else(|| games::profile::default_profiles().remove(0));
    profile.validate().map_err(str::to_string)?;
    tauri::async_runtime::spawn_blocking(move || {
        controller::virtual_output::start(app, &controller, &output, &profile)
    })
    .await
    .map_err(|error| format!("XInput-Kompatibilitätsdienst konnte nicht gestartet werden: {error}"))?
}

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
async fn stop_xinput_compatibility(
    app: tauri::AppHandle,
    output: State<'_, VirtualOutputState>,
) -> Result<String, String> {
    let output = output.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        output.stop()?;
        #[cfg(target_os = "windows")]
        let status_path = controller::virtual_output::hidhide_status_path()?;
        #[cfg(not(target_os = "windows"))]
        let status_path = app.path().app_local_data_dir()
            .map_err(|error| error.to_string())?
            .join("hidhide-recovery-status.txt");
        if status_path.exists() {
            return std::fs::read_to_string(status_path)
                .map(|status| status.trim().to_string())
                .map_err(|error| format!("HidHide-Wiederherstellungsstatus konnte nicht gelesen werden: {error}"));
        }
        Ok("XInput-Helper beendet. Es liegt keine ausstehende HidHide-Wiederherstellung vor.".into())
    })
    .await
    .map_err(|error| format!("XInput-Stopp konnte nicht abgeschlossen werden: {error}"))?
}

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
fn update_xinput_profile(
    output: State<'_, VirtualOutputState>,
    profile: Option<games::profile::GameProfile>,
) -> Result<(), String> {
    let profile = profile.unwrap_or_else(|| games::profile::default_profiles().remove(0));
    profile.validate().map_err(str::to_string)?;
    output.update_profile(&profile)
}

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
fn get_xinput_compatibility_status(output: State<'_, VirtualOutputState>) -> bool {
    output.is_running()
}

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
async fn recover_hidhide_now(app: tauri::AppHandle) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        return tauri::async_runtime::spawn_blocking(move || {
            match controller::virtual_output::recover_hidhide_on_startup(&app)? {
                Some(message) => Ok(message),
                None => {
                    let status_path = controller::virtual_output::hidhide_status_path()?;
                    if status_path.exists() {
                        std::fs::read_to_string(status_path)
                            .map(|status| status.trim().to_string())                            .map_err(|error| format!("HidHide-Wiederherstellungsstatus konnte nicht gelesen werden: {error}"))
                    } else {                        Ok("Keine ausstehende HidHide-Wiederherstellung.".into())
                    }
                }
            }
        })
        .await
        .map_err(|error| format!("HidHide-Wiederherstellung konnte nicht abgeschlossen werden: {error}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("HidHide-Wiederherstellung ist nur unter Windows verfügbar.".into())
    }
}

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
async fn get_hidhide_recovery_status(app: tauri::AppHandle) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let legacy_state = app.path().app_local_data_dir()
            .map_err(|error| error.to_string())?
            .join("hidhide-mask-state.json");
        if legacy_state.exists() {
            return Ok(
                "Alter HidHide-Wiederherstellungsdatensatz aus einer früheren Version in AppData gefunden. Aus Sicherheitsgründen nicht automatisch ausgeführt; bitte manuell prüfen.".into()
            );
        }
    }
    #[cfg(target_os = "windows")]
    let state_path = controller::virtual_output::hidhide_state_path()?;
    #[cfg(not(target_os = "windows"))]
    let state_path = app.path().app_local_data_dir()
        .map_err(|error| error.to_string())?
        .join("hidhide-mask-state.json");
    if state_path.exists() {
        return Ok("HidHide-Wiederherstellung ausstehend. Der physische Controller ist möglicherweise noch maskiert.".into());
    }
    #[cfg(target_os = "windows")]
    let status_path = controller::virtual_output::hidhide_status_path()?;
    #[cfg(not(target_os = "windows"))]
    let status_path = state_path.with_file_name("hidhide-recovery-status.txt");
    if status_path.exists() {
        return std::fs::read_to_string(status_path)
            .map(|status| status.trim().to_string())
            .map_err(|error| format!("Letzter HidHide-Wiederherstellungsstatus konnte nicht gelesen werden: {error}"));
    }
    Ok("Keine ausstehende HidHide-Wiederherstellung. Es liegt kein gespeicherter Maskierungszustand vor.".into())
}

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
async fn install_hidhide_driver(app: tauri::AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || controller::virtual_output::install_hidhide(app))
        .await
        .map_err(|error| format!("HidHide-Installation konnte nicht ausgeführt werden: {error}"))?
}

#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
async fn install_xinput_driver(app: tauri::AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || controller::virtual_output::install_driver(app))
        .await
        .map_err(|error| format!("Treiberinstallation konnte nicht ausgeführt werden: {error}"))?
}


#[cfg(feature = "xinput-compatibility")]
#[tauri::command]
fn remove_xinput_driver(
    app: tauri::AppHandle,
    output: State<'_, VirtualOutputState>,
) -> Result<(), String> {
    controller::virtual_output::uninstall(app, output.inner())
}



#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
static GTA_REFERENCE_IMPORT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(feature = "fivem-telemetry")]
static GTA_TELEMETRY_LIFECYCLE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
static GTA_LEARNING_STORE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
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
        let _import_guard = GTA_REFERENCE_IMPORT_LOCK.lock()
            .map_err(|_| "GTA-Fahrzeugreferenz-Import-Sperre beschädigt.".to_owned())?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file_name = match edition {
            games::vehicle_reference::GameEdition::Legacy => "gta_legacy_vehicle_reference.json",
            games::vehicle_reference::GameEdition::Enhanced => "gta_enhanced_vehicle_reference.json",
        };
        let target = dir.join(file_name);
        let nonce = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos()
        );
        let temp = dir.join(format!("{file_name}.{nonce}.tmp"));
        let rollback_temp = dir.join(format!("{file_name}.{nonce}.rollback"));
        let raw = serde_json::to_vec_pretty(&database).map_err(|e| e.to_string())?;

        // Validate the complete next registry before touching either persistent
        // state or the live registry.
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
            let other = games::vehicle_reference::read_reference_database(&other_path, other_edition)?;
            databases.push(other);
        }

        // Stage and flush the new file before replacing the current edition.
        write_file_atomically(&temp, &raw)
            .map_err(|error| format!("Fahrzeugreferenz konnte nicht sicher vorbereitet werden: {error}"))?;
        // Commit disk state and publish the in-memory registry as one
        // recoverable transaction. A failed registry publish restores the
        // previous file or removes the newly-created file.
        let commit_result = replace_file_and_publish_transactionally(&temp, &target, &rollback_temp, || {
            games::vehicle_reference::set_reference_databases(databases)
        });
        if commit_result.is_err() && temp.exists() {
            let _ = std::fs::remove_file(&temp);
        }
        commit_result?;
        Ok(report)
    }).await.map_err(|e| e.to_string())?
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
async fn load_gta_vehicle_reference(
    app: tauri::AppHandle,
) -> Result<Vec<games::vehicle_reference::ImportReport>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<games::vehicle_reference::ImportReport>, String> {
        let _import_guard = GTA_REFERENCE_IMPORT_LOCK.lock()
            .map_err(|_| "GTA-Fahrzeugreferenz-Import-Sperre beschädigt.".to_owned())?;
        let mut databases = Vec::new();
        for (edition, file_name) in [
            (games::vehicle_reference::GameEdition::Legacy, "gta_legacy_vehicle_reference.json"),
            (games::vehicle_reference::GameEdition::Enhanced, "gta_enhanced_vehicle_reference.json"),
        ] {
            let path = dir.join(file_name);
            if !path.exists() { continue; }
            let database = games::vehicle_reference::read_reference_database(&path, edition)
                .map_err(|error| format!("Fahrzeugreferenz ist beschädigt: {error}"))?;
            databases.push(database);
        }
        let reports = databases.iter().map(|db| db.validate()).collect::<Result<Vec<_>, _>>()?;
        games::vehicle_reference::set_reference_databases(databases)?;
        Ok(reports)    }).await.map_err(|e| e.to_string())?
}
#[cfg(all(target_os = "windows", feature = "game-hud-capture"))]
#[tauri::command]
fn resolve_active_game_hud_target(
    coordinator: State<'_, games::session_coordinator::GameSessionCoordinator>,
) -> Result<games::session_coordinator::ResolvedGameSession, String> {
    let target = coordinator.resolve_unique_active_game()?;
    if !games::process_lifecycle_adapter::process_identity_is_current(
        target.process_id,
        target.process_started_at_100ns,
    ) {
        return Err("Die erkannte Spielprozess-Identität ist nicht mehr aktuell. HUD-Aufnahme wurde abgebrochen.".into());
    }
    Ok(target)
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
fn get_fivem_hud_capture_consent(
    consent: State<'_, games::hud_capture_consent::RuntimeConsent>,
) -> games::hud_capture_consent::HudCaptureConsent {
    games::hud_capture_consent::HudCaptureConsent {
        schema_version: 1,
        granted: consent.is_granted(),
    }
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
async fn set_fivem_hud_capture_consent(
    app: tauri::AppHandle,
    consent: State<'_, games::hud_capture_consent::RuntimeConsent>,
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
    granted: bool,
) -> Result<games::hud_capture_consent::HudCaptureConsent, String> {
    // Revoke in memory before disk I/O so an in-flight OCR task cannot
    // repopulate telemetry while the preference write is still pending.
    if !granted {
        consent.set_granted(false);
        runtime.clear_hud_telemetry();
    }
    let dir = app.path().app_config_dir().map_err(|error| error.to_string())?;
    let saved = tauri::async_runtime::spawn_blocking(move ||
        games::hud_capture_consent::save(&dir, granted)
    ).await.map_err(|error| format!("HUD-Freigabe-Speicherung fehlgeschlagen: {error}"))??;
    if saved.granted {
        consent.set_granted(true);
    }
    Ok(saved)
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
async fn process_fivem_hud_frame(
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
    consent: State<'_, games::hud_capture_consent::RuntimeConsent>,
) -> Result<Option<games::hud_ocr::HudReading>, String> {
    let consent_generation = consent.generation_if_granted()
        .ok_or("HUD-Aufnahme ist nicht freigegeben. Bitte erteile zuerst die ausdrückliche Freigabe.")?;
    let runtime = runtime.inner().clone();
    let capture_consent = consent.inner().clone();
    let (process_id, process_started_at_100ns) = runtime.begin_hud_ocr_frame()
        .ok_or("HUD-Aufnahme ist nicht verfügbar, läuft bereits oder wurde gerade erst ausgeführt.")?;

    let worker_runtime = runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let worker_consent = capture_consent;
        let result = (|| -> Result<Option<games::hud_ocr::HudReading>, String> {
            if !worker_consent.is_granted_for_generation(consent_generation) {
                return Err("HUD-Aufnahme wurde während des Starts widerrufen oder neu freigegeben.".into());
            }
            // Revalidate the full process identity immediately before capture;
            // PID reuse or a replaced FiveM session must fail closed.
            let live = games::fivem_adapter::find_fivem_process_identity()?
                .ok_or("FiveM-GTA-Prozess wurde vor der HUD-Aufnahme beendet.")?;
            if live.pid != process_id || live.started_at_100ns != process_started_at_100ns {
                return Err("FiveM-Prozessidentität hat sich vor der HUD-Aufnahme geändert.".into());
            }
            let frame = games::hud_capture::capture_one_frame_for_process(
                process_id,
                worker_consent.clone(),
                consent_generation,
            )?;
            if !worker_consent.is_granted_for_generation(consent_generation) {
                return Err("HUD-Aufnahme wurde während der Bildaufnahme widerrufen.".into());
            }
            // The PID can exit or be reused while WGC is starting. Revalidate
            // immediately after capture before interpreting pixels from it.
            let after_capture = games::fivem_adapter::find_fivem_process_identity()?
                .ok_or("FiveM-GTA-Prozess wurde während der HUD-Aufnahme beendet.")?;
            if after_capture.pid != process_id || after_capture.started_at_100ns != process_started_at_100ns {
                return Err("FiveM-Prozessidentität hat sich während der HUD-Aufnahme geändert.".into());
            }
            let text = games::hud_ocr::recognize_bgra(frame.width, frame.height, &frame.bgra)?;
            let Some(reading) = games::hud_ocr::parse_hud_text(&text) else {
                return Ok(None);
            };
            // Recheck consent and process identity after OCR so neither a
            // revoke/re-grant nor a FiveM restart can publish an old frame.
            if !worker_consent.is_granted_for_generation(consent_generation) {
                return Err("HUD-Aufnahme wurde während der Auswertung widerrufen oder neu freigegeben.".into());
            }
            let after_ocr = games::fivem_adapter::find_fivem_process_identity()?
                .ok_or("FiveM-GTA-Prozess wurde während der OCR-Auswertung beendet.")?;
            if after_ocr.pid != process_id || after_ocr.started_at_100ns != process_started_at_100ns {
                return Err("FiveM-Prozessidentität hat sich während der OCR-Auswertung geändert.".into());
            }
            worker_runtime.ingest_hud_vehicle_state(
                &worker_consent,
                consent_generation,
                process_id,
                process_started_at_100ns,
                reading.speed_kmh,
                reading.rpm,
                reading.gear,
            )?;
            Ok(Some(reading))
        })();
        worker_runtime.finish_hud_ocr_frame(process_id, process_started_at_100ns);
        result
    })
    .await
    .unwrap_or_else(|error| {
        // A panic in the blocking worker skips its normal finish callback.
        // Release the reservation here so a later manual capture can recover.
        runtime.finish_hud_ocr_frame(process_id, process_started_at_100ns);
        Err(format!("HUD-Aufnahme/OCR-Arbeiter ist fehlgeschlagen: {error}"))
    })
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
async fn start_fivem_telemetry(
    app: tauri::AppHandle,
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
) -> Result<games::telemetry_runtime::FiveMTelemetrySnapshot, String> {
    // Use the same lock order as consent updates: profile state first, then
    // telemetry lifecycle. This prevents a stale consent snapshot from starting
    // audio capture after the user has just revoked permission.
    let _profile_guard = PROFILE_MUTATION_LOCK.lock().await;
    let _telemetry_guard = GTA_TELEMETRY_LIFECYCLE_LOCK.lock().await;
    let process = tauri::async_runtime::spawn_blocking(games::fivem_adapter::find_fivem_process_identity)
        .await.map_err(|e| e.to_string())??
        .ok_or("FiveM-GTA-Prozess wurde nicht gefunden.")?;
    let pid = process.pid;
    let process_started_at_100ns = process.started_at_100ns;
    let runtime = runtime.inner().clone();
    // The FiveM audio path is governed by the same explicit per-profile
    // consent as the generic session coordinator. No audio capture is started
    // when the GTA/FiveM profile has no affirmative opt-in.
    let profiles = load_game_profiles(app.clone()).await?;
    let audio_capture_allowed = profiles.iter()
        .find(|profile| profile.id == "gta-v")
        .is_some_and(|profile| profile.audio_capture_enabled);
    // Load the edition-separated GTA references and persisted role stores away
    // from the UI thread, then start the shared capture session.
    let _reference_reports = load_gta_vehicle_reference(app.clone()).await?;
    // Serialize the persisted model load with vehicle-label writes so a
    // startup read cannot overwrite a concurrently completed training update.
    let learning_guard = GTA_LEARNING_STORE_LOCK.lock().await;
    let app_for_store = app.clone();
    let store = tauri::async_runtime::spawn_blocking(move || -> Result<Option<games::vehicle_learning::VehicleLearningStores>, String> {
        let dir = app_for_store.path().app_config_dir().map_err(|e| e.to_string())?;
        let file = dir.join("fivem_vehicle_profiles.json");
        if !file.exists() { return Ok(None); }
        let raw = read_bounded_text(&file, games::profile::MAX_PROFILE_STORE_BYTES)
            .map_err(|error| format!("Fahrzeug-Lernprofile konnten nicht sicher gelesen werden: {error}"))?;
        let parsed: games::vehicle_learning::VehicleLearningStores =
            serde_json::from_str(&raw).map_err(|e| format!("Fahrzeug-Lernprofile sind beschädigt: {e}"))?;
        parsed.validate()?;
        Ok(Some(parsed))
    }).await.map_err(|e| e.to_string())??;
    if let Some(store) = store { runtime.set_learning_store(store)?; }
    drop(learning_guard);
    runtime.start(pid, process_started_at_100ns, audio_capture_allowed)?;
    runtime.snapshot()
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
async fn stop_fivem_telemetry(
    service: State<'_, controller::ControllerService>,
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
) -> Result<(), String> {
    let _telemetry_guard = GTA_TELEMETRY_LIFECYCLE_LOCK.lock().await;
    let service = service.inner().clone();
    let runtime = runtime.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Stop sending adaptive trigger values before dropping the telemetry
        // session. Even if the output queue is unavailable, still stop the
        // session and report both failures; the bridge watchdog remains a
        // second independent reset path.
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

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
fn get_fivem_telemetry_snapshot(
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
) -> Result<games::telemetry_runtime::FiveMTelemetrySnapshot, String> { runtime.snapshot() }

#[cfg(feature = "fivem-telemetry")]
#[tauri::command]
fn set_fivem_local_drive_assist(
    service: State<'_, controller::ControllerService>,
    enabled: bool,
) -> Result<(), String> {
    service.set_local_drive_assist(enabled)
}

#[cfg(feature = "fivem-telemetry")]
#[tauri::command]
fn get_fivem_local_drive_assist(
    service: State<'_, controller::ControllerService>,
) -> bool {
    service.local_drive_assist_enabled()
}

#[cfg(feature = "fivem-telemetry")]
#[tauri::command]
fn set_gta_vehicle_reference_edition(
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
    edition: String,
) -> Result<(), String> {
    let edition = match edition.as_str() {
        "legacy" => games::vehicle_reference::GameEdition::Legacy,
        "enhanced" => games::vehicle_reference::GameEdition::Enhanced,
        _ => return Err("GTA-Edition muss legacy oder enhanced sein.".into()),
    };
    runtime.set_reference_edition(edition)
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
fn replace_file_and_publish_transactionally<F>(
    staged: &std::path::Path,
    target: &std::path::Path,
    rollback_temp: &std::path::Path,
    publish: F,
) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String>,
{
    let previous = if target.exists() {
        Some(read_bounded_bytes(target, games::vehicle_reference::MAX_REFERENCE_DATABASE_BYTES)?)
    } else {
        None
    };
    replace_file_atomically(staged, target)?;
    if let Err(publish_error) = publish() {
        let rollback_result: Result<(), String> = match previous {
            Some(previous_bytes) => (|| -> Result<(), String> {
                use std::io::Write;
                let mut rollback = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(rollback_temp)
                    .map_err(|error| error.to_string())?;
                rollback.write_all(&previous_bytes).map_err(|error| error.to_string())?;
                rollback.sync_all().map_err(|error| error.to_string())?;
                drop(rollback);
                replace_file_atomically(rollback_temp, target)
            })(),
            None => std::fs::remove_file(target).map_err(|error| error.to_string()),
        };
        return match rollback_result {
            Ok(()) => Err(format!("Registry-Veröffentlichung fehlgeschlagen; Datei wurde zurückgesetzt: {publish_error}")),
            Err(rollback_error) => Err(format!("KRITISCH: Registry-Veröffentlichung fehlgeschlagen: {publish_error}; Dateizurücksetzung fehlgeschlagen: {rollback_error}. Rollback-Datei: {}", rollback_temp.display())),
        };
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn replace_file_atomically(source: &std::path::Path, destination: &std::path::Path) -> Result<(), String> {
    std::fs::rename(source, destination).map_err(|error| format!("Datei konnte nicht atomar ersetzt werden: {error}"))
}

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

fn rollback_after_persist_failure(
    context: &str,
    persist_result: Result<(), String>,
    rollback: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    match persist_result {
        Ok(()) => Ok(()),
        Err(persist_error) => {
            let rollback = rollback();
            Err(format!(
                "{context}: {persist_error}. Runtime-Rollback: {}",
                rollback.err().unwrap_or_else(|| "OK".into()),
            ))
        }
    }
}

#[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
#[tauri::command]
async fn label_fivem_vehicle(
    app: tauri::AppHandle,
    runtime: State<'_, games::telemetry_runtime::FiveMTelemetryRuntime>,
    label: String,
) -> Result<usize, String> {
    // Serialize labeling with telemetry stop/start and audio-consent changes.
    // Keep the global lock order identical to start_fivem_telemetry:
    // telemetry lifecycle first, then the learning-store mutation lock.
    let _telemetry_guard = GTA_TELEMETRY_LIFECYCLE_LOCK.lock().await;
    let _learning_guard = GTA_LEARNING_STORE_LOCK.lock().await;
    // Resolve the persistence destination before mutating the in-memory model.
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let previous_store = runtime.learning_store()?;    let runtime_for_learning = runtime.inner().clone();
    let store = tauri::async_runtime::spawn_blocking(move || runtime_for_learning.label_current_vehicle(&label))
        .await.map_err(|e| e.to_string())??;
    let profile_count = store.self_store.profiles.len() + store.ambient_store.profiles.len();    let persist_result = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let target = dir.join("fivem_vehicle_profiles.json");
        let raw = serde_json::to_vec_pretty(&store).map_err(|e| e.to_string())?;
        write_file_atomically(&target, &raw)
    })
    .await
    .map_err(|error| format!("Fahrzeug-Lernpersistenz-Task fehlgeschlagen: {error}"))
    .and_then(|result| result);
    rollback_after_persist_failure(
        "Fahrzeug-Lernprofil konnte nicht gespeichert werden",
        persist_result,
        || runtime.set_learning_store(previous_store),
    )?;
    Ok(profile_count)
}

async fn persist_game_profiles(
    app: &tauri::AppHandle,
    profiles: Vec<games::profile::GameProfile>,
) -> Result<(), String> {
    let dir = app.path().app_config_dir().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        games::profile::validate_profiles(&profiles)?;
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let file = dir.join("profiles.json");
        let raw = serde_json::to_vec_pretty(&profiles).map_err(|error| error.to_string())?;
        write_file_atomically(&file, &raw)
    })
    .await
    .map_err(|error| error.to_string())?
}


static PROFILE_MUTATION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn load_game_profiles(app: tauri::AppHandle) -> Result<Vec<games::profile::GameProfile>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(
        move || -> Result<Vec<games::profile::GameProfile>, String> {
            let file = dir.join("profiles.json");
            if !file.exists() {
                return Ok(games::profile::default_profiles());
            }
            let raw = read_bounded_text(&file, MAX_PROFILE_STORE_BYTES)?;
            let profiles: Vec<games::profile::GameProfile> =
                serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            games::profile::validate_profiles(&profiles)?;
            Ok(profiles)
        },
    )
    .await
    .map_err(|error| format!("Spielprofile konnten nicht geladen werden: {error}"))?
}

#[tauri::command]
async fn get_game_profiles(
    app: tauri::AppHandle,
) -> Result<Vec<games::profile::GameProfile>, String> {
    let _guard = PROFILE_MUTATION_LOCK.lock().await;
    load_game_profiles(app).await
}


#[tauri::command]
async fn set_game_audio_capture_consent(
    app: tauri::AppHandle,
    sessions: State<'_, games::session_coordinator::GameSessionCoordinator>,
    profile_id: String,
    enabled: bool,
) -> Result<(), String> {
    if profile_id.trim().is_empty() {
        return Err("Spielprofil-ID darf nicht leer sein.".into());
    }
    #[cfg(feature = "fivem-telemetry")]
    let telemetry_profile_id = profile_id.clone();
    let _profile_guard = PROFILE_MUTATION_LOCK.lock().await;
    let previous_profiles = load_game_profiles(app.clone()).await?;
    #[cfg(feature = "fivem-telemetry")]
    let previous_telemetry_consent = previous_profiles.iter()
        .find(|profile| profile.id == telemetry_profile_id)
        .map(|profile| profile.audio_capture_enabled);
    let dir = app.path().app_config_dir().map_err(|error| error.to_string())?;
    let profiles = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<games::profile::GameProfile>, String> {
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let file = dir.join("profiles.json");
        let mut profiles = if file.exists() {
            let raw = read_bounded_text(&file, MAX_PROFILE_STORE_BYTES)?;
            let profiles: Vec<games::profile::GameProfile> = serde_json::from_str(&raw)
                .map_err(|error| format!("Gespeicherte Spielprofile sind beschädigt: {error}"))?;
            games::profile::validate_profiles(&profiles)?;
            profiles
        } else {
            games::profile::default_profiles()
        };
        let profile = profiles.iter_mut().find(|profile| profile.id == profile_id)
            .ok_or_else(|| format!("Spielprofil '{profile_id}' wurde nicht gefunden."))?;
        profile.audio_capture_enabled = enabled;
        games::profile::validate_profiles(&profiles)?;
        let raw = serde_json::to_vec_pretty(&profiles).map_err(|error| error.to_string())?;
        write_file_atomically(&file, &raw)?;
        Ok(profiles)
    }).await.map_err(|error| format!("Audio-Freigabe konnte nicht gespeichert werden: {error}"))??;

    // Persistence and runtime policy must not diverge. If the coordinator cannot
    // acknowledge the new policy, restore the previous on-disk profile snapshot.
    if let Err(apply_error) = sessions.update_profiles(profiles.clone()) {
        let rollback = persist_game_profiles(&app, previous_profiles.clone()).await;
        let runtime_rollback = sessions.update_profiles(previous_profiles);
        return Err(format!(
            "Audio-Freigabe konnte nicht vollständig angewendet werden: {apply_error}. Persistenz-Rollback: {}; Runtime-Rollback: {}",
            rollback.err().unwrap_or_else(|| "OK".into()),
            runtime_rollback.err().unwrap_or_else(|| "OK".into()),
        ));
    }
    #[cfg(feature = "fivem-telemetry")]
    if telemetry_profile_id == "gta-v" {
        let _telemetry_guard = GTA_TELEMETRY_LIFECYCLE_LOCK.lock().await;
        if let Err(telemetry_error) = app.state::<games::telemetry_runtime::FiveMTelemetryRuntime>()
            .set_audio_capture_consent(enabled)
        {
            let rollback = persist_game_profiles(&app, previous_profiles.clone()).await;
            let runtime_rollback = sessions.update_profiles(previous_profiles);
            let telemetry_rollback = previous_telemetry_consent
                .map(|previous| app.state::<games::telemetry_runtime::FiveMTelemetryRuntime>()
                    .set_audio_capture_consent(previous))
                .unwrap_or(Ok(()));
            return Err(format!(
                "FiveM-Audio-Freigabe konnte nicht angewendet werden: {telemetry_error}. Persistenz-Rollback: {}; Runtime-Rollback: {}; FiveM-Rollback: {}",
                rollback.err().unwrap_or_else(|| "OK".into()),
                runtime_rollback.err().unwrap_or_else(|| "OK".into()),
                telemetry_rollback.err().unwrap_or_else(|| "OK".into()),
            ));
        }
    }
    Ok(())
}

#[cfg(feature = "fivem-adapter")]
#[tauri::command]
async fn get_fivem_process_id() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        games::fivem_adapter::find_fivem_process_identity().map(|process| {
            process.map(|identity| format!("{}:{}", identity.pid, identity.started_at_100ns))
        })
    })
    .await
    .map_err(|error| format!("FiveM-Prozessidentität konnte nicht ermittelt werden: {error}"))?
}

#[cfg(feature = "fivem-adapter")]
#[tauri::command]
async fn is_fivem_running() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(games::fivem_adapter::is_fivem_running)
        .await.map_err(|error| format!("FiveM-Erkennung konnte nicht abgeschlossen werden: {error}"))?
}

#[tauri::command]
async fn get_running_compatibility_target(
    app: tauri::AppHandle,
) -> Result<Option<games::compatibility::RunningCompatibilityTarget>, String> {
    let profiles = get_game_profiles(app).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let backend_available = cfg!(feature = "xinput-compatibility");
        let target = games::detection::detect_running_compatibility_target(
            backend_available,
            &profiles,
        )?;
        #[cfg(feature = "fivem-adapter")]
        {
            let adapter_matches = games::fivem_adapter::find_fivem_compatibility_match()?
                .into_iter()
                .collect::<Vec<_>>();
            return Ok(games::detection::resolve_adapter_process_matches(
                &profiles,
                target,
                &adapter_matches,
                backend_available,
            ));
        }
        #[cfg(not(feature = "fivem-adapter"))]
        {
            Ok(target)
        }
    })
    .await
    .map_err(|error| format!("Automatische Controller-Kompatibilität konnte nicht geprüft werden: {error}"))?
}

#[tauri::command]
async fn get_running_game_profile(
    app: tauri::AppHandle,
) -> Result<Option<games::profile::GameProfile>, String> {
    let profiles = get_game_profiles(app).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let detected = games::detection::detect_running_profile(&profiles)?;
        #[cfg(feature = "fivem-adapter")]
        {
            if detected.is_some() {
                return Ok(detected);
            }
            if let Some(adapter_match) = games::fivem_adapter::find_fivem_compatibility_match()? {
                let mut matches = profiles.iter().filter(|profile| profile.id == adapter_match.profile_id);
                if let Some(profile) = matches.next() {
                    if matches.next().is_none() {
                        return Ok(Some(profile.clone()));
                    }
                }
            }
        }
        Ok(detected)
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
    let _profile_guard = PROFILE_MUTATION_LOCK.lock().await;
    let previous_profiles = load_game_profiles(app.clone()).await?;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;

    let profiles = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<games::profile::GameProfile>, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;        let file = dir.join("profiles.json");
        let mut profiles = if file.exists() {
            let raw = read_bounded_text(&file, MAX_PROFILE_STORE_BYTES)?;
            let profiles: Vec<games::profile::GameProfile> = serde_json::from_str(&raw).map_err(|error| {
                format!(                    "Die gespeicherten Spielprofile sind beschädigt. Die Datei wurde nicht überschrieben: {error}"
                )
            })?;
            games::profile::validate_profiles(&profiles)?;
            profiles
        } else {
            games::profile::default_profiles()
        };
        if let Some(existing) = profiles.iter_mut().find(|item| item.id == profile.id) {
            // Audio consent is managed by its dedicated explicit opt-in command.
            // Saving unrelated profile settings must not silently revoke it.
            let audio_capture_enabled = existing.audio_capture_enabled;
            *existing = profile;
            existing.audio_capture_enabled = audio_capture_enabled;
        } else {
            let mut profile = profile;
            // New profiles never inherit audio consent from caller-supplied data.
            profile.audio_capture_enabled = false;
            profiles.push(profile);
        }
        games::profile::validate_profiles(&profiles)?;
        let raw = serde_json::to_vec_pretty(&profiles).map_err(|e| e.to_string())?;
        write_file_atomically(&file, &raw)?;
        Ok(profiles)
    })
    .await
    .map_err(|error| format!("Spielprofil konnte nicht gespeichert werden: {error}"))??;

    // Apply the new profile policy before changing process discovery filters.
    // The coordinator acknowledgement closes the window in which a newly
    // discovered process could otherwise be evaluated against stale consent.
    if let Some(coordinator) = app.try_state::<games::session_coordinator::GameSessionCoordinator>() {
        if let Err(apply_error) = coordinator.update_profiles(profiles.clone()) {
            let rollback = persist_game_profiles(&app, previous_profiles.clone()).await;
            let runtime_rollback = coordinator.update_profiles(previous_profiles);
            return Err(format!(
                "Spielprofil wurde gespeichert, aber die Laufzeitübernahme ist fehlgeschlagen: {apply_error}. Persistenz-Rollback: {}; Runtime-Rollback: {}",
                rollback.err().unwrap_or_else(|| "OK".into()),
                runtime_rollback.err().unwrap_or_else(|| "OK".into()),
            ));
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(monitor) = app.try_state::<games::process_lifecycle_adapter::ProcessLifecycleMonitor>() {
        monitor.update_executable_names(
            profiles.iter().flat_map(|profile| profile.executable_names.iter().cloned()),
        );
    }

    Ok(())
}


#[tauri::command]
async fn delete_game_profile(
    app: tauri::AppHandle,
    profile_id: String,
) -> Result<(), String> {
    let _profile_guard = PROFILE_MUTATION_LOCK.lock().await;
    let previous_profiles = load_game_profiles(app.clone()).await?;
    let mut profiles = previous_profiles.clone();
    games::profile::remove_profile(&mut profiles, &profile_id)?;
    persist_game_profiles(&app, profiles.clone()).await?;

    if let Some(coordinator) = app.try_state::<games::session_coordinator::GameSessionCoordinator>() {
        if let Err(apply_error) = coordinator.update_profiles(profiles.clone()) {
            let rollback = persist_game_profiles(&app, previous_profiles.clone()).await;
            let runtime_rollback = coordinator.update_profiles(previous_profiles);
            return Err(format!(
                "Spielprofil wurde gelöscht, aber die Laufzeitübernahme ist fehlgeschlagen: {apply_error}. Persistenz-Rollback: {}; Runtime-Rollback: {}",
                rollback.err().unwrap_or_else(|| "OK".into()),
                runtime_rollback.err().unwrap_or_else(|| "OK".into()),
            ));
        }
    }

    #[cfg(target_os = "windows")]
    if let Some(monitor) = app.try_state::<games::process_lifecycle_adapter::ProcessLifecycleMonitor>() {
        monitor.update_executable_names(
            profiles.iter().flat_map(|profile| profile.executable_names.iter().cloned()),
        );
    }

    Ok(())
}


#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ControllerCompatibilitySettings {
    // Keep the public JSON spelling aligned with the TypeScript API. Serde's
    // automatic camelCase conversion lowercases the "I" in XInput.
    #[serde(rename = "universalXInputEnabled", alias = "universalXinputEnabled")]
    universal_xinput_enabled: bool,
}

impl Default for ControllerCompatibilitySettings {
    fn default() -> Self { Self { universal_xinput_enabled: true } }
}

#[tauri::command]
async fn get_controller_compatibility_settings(
    app: tauri::AppHandle,
) -> Result<ControllerCompatibilitySettings, String> {
    let dir = app.path().app_config_dir().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let file = dir.join("controller_compatibility.json");
        if !file.exists() { return Ok(ControllerCompatibilitySettings::default()); }
        let raw = read_bounded_text(&file, MAX_CONTROLLER_COMPATIBILITY_SETTINGS_BYTES)?;
        serde_json::from_str(&raw).map_err(|error| format!("Controller-Kompatibilitätseinstellungen sind beschädigt: {error}"))
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn save_controller_compatibility_settings(
    app: tauri::AppHandle,
    settings: ControllerCompatibilitySettings,
) -> Result<(), String> {
    let dir = app.path().app_config_dir().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let target = dir.join("controller_compatibility.json");
        let raw = serde_json::to_vec_pretty(&settings).map_err(|error| error.to_string())?;
        write_file_atomically(&target, &raw)
            .map_err(|error| format!("Controller-Kompatibilitätseinstellungen konnten nicht atomar gespeichert werden: {error}"))
    }).await.map_err(|error| error.to_string())?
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

fn validate_haptic_settings(settings: HapticSettings) -> Result<HapticSettings, String> {
    if settings.intensity > 100 {
        return Err("Haptik-Intensität muss zwischen 0 und 100 liegen.".into());
    }
    Ok(settings)
}

static HAPTIC_SETTINGS_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tauri::command]
async fn get_haptic_settings(
    app: tauri::AppHandle,
    service: State<'_, controller::ControllerService>,
) -> Result<HapticSettings, String> {
    let _settings_guard = HAPTIC_SETTINGS_LOCK.lock().await;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let settings = tauri::async_runtime::spawn_blocking(move || {
        let file = dir.join("haptics.json");
        if !file.exists() { return Ok(HapticSettings::default()); }
        let raw = read_bounded_text(&file, MAX_HAPTIC_SETTINGS_BYTES)?;
        let settings: HapticSettings = serde_json::from_str(&raw)
            .map_err(|e| format!("Haptik-Einstellungen sind beschädigt: {e}"))?;
        validate_haptic_settings(settings)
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
    let settings = validate_haptic_settings(settings)?;
    let _settings_guard = HAPTIC_SETTINGS_LOCK.lock().await;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let previous = {
        let read_dir = dir.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<HapticSettings, String> {
            let file = read_dir.join("haptics.json");
            if !file.exists() { return Ok(HapticSettings::default()); }
            let raw = read_bounded_text(&file, MAX_HAPTIC_SETTINGS_BYTES)?;
            let previous: HapticSettings = serde_json::from_str(&raw)
                .map_err(|error| format!("Haptik-Einstellungen sind beschädigt: {error}"))?;
            if previous.intensity > 100 {
                return Err("Gespeicherte Haptik-Intensität liegt außerhalb des gültigen Bereichs.".into());
            }
            Ok(previous)
        }).await.map_err(|error| error.to_string())??
    };

    // Apply runtime state first. Only publish the new persistent settings after
    // the controller service has accepted them; restore the prior runtime state
    // if the atomic file write fails.
    service.set_haptic_profile(settings.enabled, settings.intensity)?;
    let write_result = tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let raw = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
        write_file_atomically(&dir.join("haptics.json"), &raw)
    })
    .await
    .map_err(|error| format!("Haptik-Persistenz-Task fehlgeschlagen: {error}"))
    .and_then(|result| result);
    rollback_after_persist_failure(
        "Haptik-Einstellungen konnten nicht gespeichert werden",
        write_result,
        || service.set_haptic_profile(previous.enabled, previous.intensity),
    )?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    diagnostics::record("native", "run_entered");
    let controller_service = controller::ControllerService::new()
        .expect("HID-Controller-Dienst konnte nicht initialisiert werden");
    let game_event_runtime = std::sync::Arc::new(
        controller::game_event_runtime::GameEventRuntime::new(controller_service.clone()),
    );
    let (process_adapter, process_mapper) =
        games::process_lifecycle_adapter::adapter_registration();
    game_event_runtime
        .register_adapter(
            process_adapter,
            games::event_core::SourceTrust::LocalProcess,
            process_mapper,
        )
        .expect("process lifecycle adapter registration failed");
    games::process_audio_adapter::register_with_runtime(&game_event_runtime)
        .expect("process audio adapter registration failed");

    // FiveM telemetry state and the loopback bridge exist only in the    // development integration build; the universal controller core is clean.
    #[cfg(feature = "fivem-telemetry")]
    let telemetry_runtime = games::telemetry_runtime::FiveMTelemetryRuntime::default();
    #[cfg(feature = "fivem-telemetry")]
    {
        let (fivem_adapter, fivem_mapper) = fivem_bridge::adapter_registration();        game_event_runtime
            .register_adapter(
                fivem_adapter,
                games::event_core::SourceTrust::Unverified,
                fivem_mapper,
            )
            .expect("FiveM event adapter registration failed");
    }
    #[cfg(feature = "fivem-telemetry")]
    if let Err(error) = fivem_bridge::start(
        controller_service.clone(),
        std::sync::Arc::new(telemetry_runtime.clone()),
        game_event_runtime.clone(),
    ) {
        diagnostics::record("game_bridge", &format!("startup_failed: {error}"));
    }

    diagnostics::record("native", "controller_service_created");
    let builder = tauri::Builder::default()
        .manage(controller_service)
        .manage(game_event_runtime)
        .manage(learning_host::LearningHost::default())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());

    #[cfg(feature = "fivem-telemetry")]
    let builder = builder.manage(telemetry_runtime.clone());

    let builder = builder.setup(|app| {
        #[cfg(feature = "fivem-telemetry")]
        {
            // Persisted consent is loaded once. Missing, unreadable, or invalid
            // state defaults to deny; it never grants Windows capture permission.
            let granted = match app.path().app_config_dir() {
                Ok(config_dir) => match games::hud_capture_consent::load(&config_dir) {
                    Ok(consent) => consent.granted,
                    Err(error) => {
                        diagnostics::record("fivem_hud_capture", &format!("consent_rejected_default_deny:{error}"));
                        false
                    }
                },
                Err(error) => {
                    diagnostics::record("fivem_hud_capture", &format!("config_dir_unavailable_default_deny:{error}"));
                    false
                }
            };
            app.manage(games::hud_capture_consent::RuntimeConsent::new(granted));
        }
        #[cfg(all(windows, feature = "xinput-compatibility"))]
        {
            match controller::virtual_output::recover_hidhide_on_startup(&app.handle()) {
                Ok(Some(message)) => diagnostics::record("hidhide_recovery", &message),
                Ok(None) => {}
                Err(error) => diagnostics::record("hidhide_recovery", &format!("recovery_pending:{error}")),
            }
        }
        #[cfg(windows)]
        {
            let profiles = match app.path().app_config_dir() {
                Ok(config_dir) => match load_startup_profiles(&config_dir) {
                    Ok(profiles) => profiles,
                    Err(error) => {
                        diagnostics::record(
                            "process_lifecycle",
                            &format!("profile_store_rejected; automatic profile matching disabled: {error}"),
                        );
                        // A rejected profile store must not silently activate
                        // built-in executable mappings. Keep the controller app
                        // available, but disable automatic process-profile matching.
                        Vec::new()
                    }
                },
                Err(error) => {
                    // Process tracking is optional; a config-path failure must
                    // not prevent the controller app itself from starting.
                    diagnostics::record(
                        "process_lifecycle",
                        &format!("config_dir_unavailable; automatic profile matching disabled: {error}"),
                    );
                    Vec::new()
                }
            };
            // Derive process-monitor targets from the same validated profile set
            // given to the session coordinator. An empty set deliberately keeps
            // automatic matching disabled when persistent configuration is rejected.
            let executable_names = profiles.iter()
                .flat_map(|profile| profile.executable_names.iter().cloned())
                .collect::<Vec<_>>();
            let runtime = app.state::<std::sync::Arc<controller::game_event_runtime::GameEventRuntime>>()
                .inner().clone();

            match games::session_coordinator::GameSessionCoordinator::new(
                runtime.clone(),
                profiles,
            ) {
                Ok(coordinator) => {
                    let observer = coordinator.observer();
                    app.manage(coordinator);
                    match games::process_lifecycle_adapter::ProcessLifecycleMonitor::start_with_observer(
                        runtime.clone(),
                        executable_names.clone(),
                        observer,
                    ) {
                        Ok(monitor) => { app.manage(monitor); }
                        Err(error) => {
                            diagnostics::record("process_lifecycle", &format!("monitor_start_failed:{error}"));
                        }
                    }
                }
                Err(error) => {
                    diagnostics::record("game_sessions", &format!("coordinator_start_failed:{error}"));
                    match games::process_lifecycle_adapter::ProcessLifecycleMonitor::start(
                        runtime,
                        executable_names,
                    ) {
                        Ok(monitor) => { app.manage(monitor); }
                        Err(error) => {
                            diagnostics::record("process_lifecycle", &format!("monitor_start_failed:{error}"));
                        }
                    }
                }
            }
        }
        Ok(())
    });

    #[cfg(feature = "xinput-compatibility")]
    let builder = builder
        .manage(VirtualOutputState::default())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Never terminate a live virtual-controller helper without confirming its shutdown.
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

    #[cfg(feature = "xinput-compatibility")]
    let builder = builder.invoke_handler(tauri::generate_handler![
        write_startup_diagnostic,
        set_learning_enabled,
        get_learning_status,
        get_haptic_learning_diagnostics,
        get_pending_haptic_feedback,
        submit_haptic_feedback,
        get_haptic_settings,
        save_haptic_settings,
        get_controller_compatibility_settings,
        save_controller_compatibility_settings,
        get_runtime_status,
        get_controller_state,
        get_hid_latency_metrics,
        reset_hid_latency_metrics,
        get_controller_snapshot,
        get_detected_controllers,
        get_controller_input,
        apply_trigger_preset,
        test_controller_rumble,
        start_xinput_compatibility,
        stop_xinput_compatibility,
        get_xinput_compatibility_status,
        update_xinput_profile,
        get_hidhide_recovery_status,
        recover_hidhide_now,
        install_xinput_driver,
        install_hidhide_driver,
        #[cfg(feature = "xinput-compatibility")]
        remove_xinput_driver,
        get_game_profiles,
        delete_game_profile,
        set_game_audio_capture_consent,
        get_running_game_profile,
        get_running_compatibility_target,
        #[cfg(all(target_os = "windows", feature = "game-hud-capture"))]
        resolve_active_game_hud_target,
        #[cfg(feature = "fivem-adapter")]
        is_fivem_running,
        #[cfg(feature = "fivem-adapter")]
        get_fivem_process_id,
        #[cfg(feature = "fivem-telemetry")]
        start_fivem_telemetry,
        #[cfg(feature = "fivem-telemetry")]
        stop_fivem_telemetry,
        #[cfg(feature = "fivem-telemetry")]
        get_fivem_telemetry_snapshot,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        get_fivem_hud_capture_consent,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        set_fivem_hud_capture_consent,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        process_fivem_hud_frame,
        #[cfg(feature = "fivem-telemetry")]
        set_fivem_local_drive_assist,
        #[cfg(feature = "fivem-telemetry")]
        get_fivem_local_drive_assist,
        #[cfg(feature = "fivem-telemetry")]
        set_gta_vehicle_reference_edition,
        #[cfg(feature = "fivem-telemetry")]
        import_gta_vehicle_reference,
        #[cfg(feature = "fivem-telemetry")]
        load_gta_vehicle_reference,
        #[cfg(feature = "fivem-telemetry")]
        label_fivem_vehicle,
        save_game_profile    ]);

    #[cfg(not(feature = "xinput-compatibility"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        write_startup_diagnostic,
        set_learning_enabled,
        get_learning_status,        get_haptic_learning_diagnostics,
        get_pending_haptic_feedback,
        submit_haptic_feedback,
        get_haptic_settings,
        save_haptic_settings,
        get_controller_compatibility_settings,
        save_controller_compatibility_settings,
        get_runtime_status,
        get_controller_state,
        get_hid_latency_metrics,
        reset_hid_latency_metrics,
        get_controller_snapshot,
        get_detected_controllers,
        get_controller_input,
        apply_trigger_preset,
        test_controller_rumble,
        get_game_profiles,
        delete_game_profile,
        set_game_audio_capture_consent,
        get_running_game_profile,
        get_running_compatibility_target,
        #[cfg(all(target_os = "windows", feature = "game-hud-capture"))]
        resolve_active_game_hud_target,
        #[cfg(feature = "fivem-adapter")]
        is_fivem_running,
        #[cfg(feature = "fivem-adapter")]
        get_fivem_process_id,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        start_fivem_telemetry,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        stop_fivem_telemetry,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        get_fivem_telemetry_snapshot,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        get_fivem_hud_capture_consent,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        set_fivem_hud_capture_consent,
        #[cfg(all(target_os = "windows", feature = "fivem-telemetry"))]
        process_fivem_hud_frame,
        #[cfg(feature = "fivem-telemetry")]
        set_fivem_local_drive_assist,
        #[cfg(feature = "fivem-telemetry")]
        get_fivem_local_drive_assist,
        #[cfg(feature = "fivem-telemetry")]
        set_gta_vehicle_reference_edition,
        #[cfg(feature = "fivem-telemetry")]
        import_gta_vehicle_reference,
        #[cfg(feature = "fivem-telemetry")]
        load_gta_vehicle_reference,
        #[cfg(feature = "fivem-telemetry")]
        label_fivem_vehicle,
        save_game_profile
    ]);

    diagnostics::record("native", "builder_configured_before_run");
    builder.run(tauri::generate_context!())
        .expect("error while running Controller Hub");
}


#[cfg(all(test, target_os = "windows", feature = "fivem-telemetry"))]
mod vehicle_reference_transaction_tests {
    use super::replace_file_and_publish_transactionally;
    use crate::games::vehicle_reference::MAX_REFERENCE_DATABASE_BYTES;
    use std::path::PathBuf;

    fn test_paths(label: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let nonce = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let directory = std::env::temp_dir().join(format!("controller-hub-reference-{label}-{nonce}"));
        std::fs::create_dir_all(&directory).unwrap();
        (
            directory.clone(),
            directory.join("target.json"),
            directory.join("staged.json"),
            directory.join("rollback.json"),
        )
    }

    #[test]
    fn restores_previous_reference_file_when_registry_publish_fails() {
        let (directory, target, staged, rollback) = test_paths("existing");
        std::fs::write(&target, b"previous").unwrap();
        std::fs::write(&staged, b"replacement").unwrap();

        let error = replace_file_and_publish_transactionally(
            &staged,
            &target,
            &rollback,
            || Err("simulated registry failure".into()),
        ).unwrap_err();

        assert!(error.contains("Datei wurde zurückgesetzt"));
        assert_eq!(std::fs::read(&target).unwrap(), b"previous");
        assert!(!staged.exists());
        assert!(!rollback.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rejects_oversized_rollback_snapshot_before_replacing_target() {
        let (directory, target, staged, rollback) = test_paths("oversized-rollback");
        let file = std::fs::File::create(&target).unwrap();
        file.set_len(MAX_REFERENCE_DATABASE_BYTES + 1).unwrap();
        drop(file);
        std::fs::write(&staged, b"replacement").unwrap();

        let error = replace_file_and_publish_transactionally(
            &staged,
            &target,
            &rollback,
            || Ok(()),
        ).unwrap_err();
        assert!(error.contains("Größenlimit"));
        assert_eq!(std::fs::read(&staged).unwrap(), b"replacement");
        assert!(!rollback.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn removes_new_reference_file_when_registry_publish_fails_without_previous_file() {
        let (directory, target, staged, rollback) = test_paths("new");
        std::fs::write(&staged, b"replacement").unwrap();

        let error = replace_file_and_publish_transactionally(
            &staged,
            &target,
            &rollback,
            || Err("simulated registry failure".into()),
        ).unwrap_err();

        assert!(error.contains("Datei wurde zurückgesetzt"));
        assert!(!target.exists());
        assert!(!staged.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }
}


#[cfg(test)]
mod user_data_persistence_tests {
    use super::{read_bounded_text, write_file_atomically, MAX_PROFILE_STORE_BYTES};

    fn test_path(label: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let directory = std::env::temp_dir().join(format!(
            "controller-hub-user-data-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("profiles.json");
        (directory, file)
    }

    #[test]
    fn runtime_state_is_rolled_back_when_persistence_task_fails() {
        let mut rollback_called = false;
        let error = super::rollback_after_persist_failure(
            "simulated persistence failure",
            Err("worker task failed".into()),
            || {
                rollback_called = true;
                Ok(())
            },
        )
        .unwrap_err();

        assert!(rollback_called);
        assert!(error.contains("worker task failed"));
        assert!(error.contains("Runtime-Rollback: OK"));
    }

    #[test]
    fn successful_persistence_does_not_run_runtime_rollback() {
        let mut rollback_called = false;
        super::rollback_after_persist_failure("unused", Ok(()), || {
            rollback_called = true;
            Ok(())
        })
        .unwrap();

        assert!(!rollback_called);
    }

    #[test]
    fn profile_file_replacement_is_atomic_and_readable() {
        let (directory, file) = test_path("atomic");
        std::fs::write(&file, b"old").unwrap();
        write_file_atomically(&file, b"new").unwrap();
        assert_eq!(read_bounded_text(&file, MAX_PROFILE_STORE_BYTES).unwrap(), "new");
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn profile_file_reader_rejects_oversized_files() {
        let (directory, file) = test_path("oversized");
        let handle = std::fs::File::create(&file).unwrap();
        handle.set_len(MAX_PROFILE_STORE_BYTES + 1).unwrap();
        drop(handle);
        assert!(read_bounded_text(&file, MAX_PROFILE_STORE_BYTES).unwrap_err().contains("Größenlimit"));
        std::fs::remove_dir_all(directory).unwrap();
    }
}


#[cfg(test)]
mod atomic_file_write_tests {
    use super::write_file_atomically;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn atomically_replaces_existing_file_and_cleans_staging_files() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "controller-hub-atomic-write-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();        let target = directory.join("settings.json");

        let result = (|| {
            write_file_atomically(&target, b"{\"enabled\":false}")?;
            write_file_atomically(&target, b"{\"enabled\":true}")?;
            let saved = std::fs::read(&target).map_err(|error| error.to_string())?;
            if saved != b"{\"enabled\":true}" {
                return Err("atomic replacement did not publish the new contents".to_string());            }
            let entries = std::fs::read_dir(&directory)
                .map_err(|error| error.to_string())?
                .count();
            if entries != 1 {
                return Err("atomic replacement left temporary files behind".to_string());
            }
            Ok::<(), String>(())
        })();

        let _ = std::fs::remove_dir_all(&directory);
        result.unwrap();
    }
}


#[cfg(test)]
mod startup_profile_loading_tests {
    use super::load_startup_profiles;

    fn directory(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "controller-hub-startup-profiles-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn missing_profile_file_uses_discoverable_defaults() {
        let path = directory("missing");
        let profiles = load_startup_profiles(&path).unwrap();
        assert!(!profiles.is_empty());
        assert!(profiles.iter().any(|profile| !profile.executable_names.is_empty()));
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn startup_profile_loading_rejects_oversized_store() {
        let path = directory("oversized");
        let file = path.join("profiles.json");
        let handle = std::fs::File::create(&file).unwrap();
        handle.set_len(super::MAX_PROFILE_STORE_BYTES + 1).unwrap();
        drop(handle);
        assert!(load_startup_profiles(&path).unwrap_err().contains("Größenlimit"));
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn startup_profile_loading_rejects_invalid_profile_collections() {
        let path = directory("invalid");
        let file = path.join("profiles.json");
        std::fs::write(&file, r#"[{"id":"bad","displayName":"Bad","executableNames":[],"preferredStrategy":"native_first","deadzoneLeft":0.1,"deadzoneRight":0.1,"invertX":false,"invertY":false}]"#).unwrap();
        assert!(load_startup_profiles(&path).unwrap_err().contains("valid executable"));
        std::fs::remove_dir_all(path).unwrap();
    }
}



#[cfg(test)]
mod haptic_settings_validation_tests {
    use super::{validate_haptic_settings, HapticSettings};

    #[test]
    fn runtime_status_reflects_the_current_controller_device_count() {
        assert!(!super::runtime_status_for_device_count(0).controller_connected);
        assert!(super::runtime_status_for_device_count(1).controller_connected);
    }

    #[test]
    fn rejects_persisted_haptic_intensity_above_one_hundred() {
        let error = validate_haptic_settings(HapticSettings {
            enabled: true,
            intensity: 101,
        }).unwrap_err();
        assert!(error.contains("zwischen 0 und 100"));
    }

    #[test]
    fn accepts_valid_haptic_intensity_boundaries() {
        for intensity in [0, 100] {
            let settings = validate_haptic_settings(HapticSettings {
                enabled: true,
                intensity,
            }).unwrap();
            assert_eq!(settings.intensity, intensity);
        }
    }
}

#[cfg(test)]
mod controller_compatibility_settings_tests {
    use super::ControllerCompatibilitySettings;

    #[test]
    fn settings_round_trip_uses_frontend_xinput_spelling() {
        let settings = ControllerCompatibilitySettings { universal_xinput_enabled: false };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(json, r#"{"universalXInputEnabled":false}"#);
        let decoded: ControllerCompatibilitySettings = serde_json::from_str(&json).unwrap();
        assert!(!decoded.universal_xinput_enabled);
    }

    #[test]
    fn settings_reader_accepts_legacy_serde_camel_case_spelling() {
        let decoded: ControllerCompatibilitySettings =
            serde_json::from_str(r#"{"universalXinputEnabled":true}"#).unwrap();
        assert!(decoded.universal_xinput_enabled);
    }
}
