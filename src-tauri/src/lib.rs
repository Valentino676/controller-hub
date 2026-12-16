mod controller;
mod games;

use serde::Serialize;
use tauri::Manager;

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
async fn get_runtime_status() -> RuntimeStatus {
    // Keep this command cheap: controller discovery is performed by its own
    // blocking task and the frontend uses that result as the connection source.
    RuntimeStatus {
        app_version: env!("CARGO_PKG_VERSION"),
        platform: if cfg!(target_os = "windows") { "Windows 11" } else { "Unsupported platform" },
        controller_backend: if cfg!(target_os = "windows") {
            "windows_hidapi_usb_experimental".into()
        } else {
            "unsupported_platform".into()
        },
        controller_connected: false,
        implementation_stage: if cfg!(target_os = "windows") {
            "USB HID detection and experimental input/output path"
        } else {
            "Windows required for controller access"
        },
    }
}

#[tauri::command]
async fn get_controller_snapshot() -> Result<controller::ControllerSnapshot, String> {
    tauri::async_runtime::spawn_blocking(controller::ControllerService::snapshot)
        .await
        .map_err(|error| format!("Controller-Abfrage fehlgeschlagen: {error}"))
}

#[tauri::command]
async fn get_detected_controllers() -> Result<Vec<controller::DetectedController>, String> {
    tauri::async_runtime::spawn_blocking(controller::ControllerService::devices)
        .await
        .map_err(|error| format!("USB-Erkennung fehlgeschlagen: {error}"))?
}

#[tauri::command]
async fn get_controller_input() -> Result<Option<controller::ControllerInput>, String> {
    tauri::async_runtime::spawn_blocking(controller::ControllerService::read_input)
        .await
        .map_err(|error| format!("Controller-Eingabe konnte nicht gelesen werden: {error}"))?
}

#[tauri::command]
async fn apply_trigger_preset(name: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        controller::ControllerService::apply_trigger_preset(&name)
    })
    .await
    .map_err(|error| format!("Trigger-Befehl konnte nicht ausgeführt werden: {error}"))?
}

#[tauri::command]
async fn test_controller_rumble() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(controller::ControllerService::test_rumble)
        .await
        .map_err(|error| format!("Rumble-Test konnte nicht ausgeführt werden: {error}"))?
}

#[tauri::command]
async fn get_game_profiles(
    app: tauri::AppHandle,
) -> Result<Vec<games::profile::GameProfile>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;

    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<games::profile::GameProfile>, String> {
        let file = dir.join("profiles.json");
        if !file.exists() {
            return Ok(games::profile::default_profiles());
        }
        let raw = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        serde_json::from_str(&raw).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| format!("Spielprofile konnten nicht geladen werden: {error}"))?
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .invoke_handler(tauri::generate_handler![
            get_runtime_status,
            get_controller_snapshot,
            get_detected_controllers,
            get_controller_input,
            apply_trigger_preset,
            test_controller_rumble,
            get_game_profiles,
            save_game_profile
        ])
        .run(tauri::generate_context!())
        .expect("error while running Controller Hub");
}
