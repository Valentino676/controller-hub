mod controller;
mod games;

use controller::virtual_output::VirtualOutputState;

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
fn get_runtime_status() -> RuntimeStatus {
    RuntimeStatus {
        app_version: env!("CARGO_PKG_VERSION"),
        platform: if cfg!(target_os = "windows") { "Windows 11" } else { "Unsupported platform" },
        controller_backend: if cfg!(target_os = "windows") {
            "windows_hidapi_usb_experimental".into()
        } else {
            "unsupported_platform".into()
        },
        controller_connected: controller::ControllerService::snapshot().connected,
        implementation_stage: if cfg!(target_os = "windows") {
            "USB HID detection and experimental input/output path"
        } else {
            "Windows required for controller access"
        },
    }
}

#[tauri::command]
fn get_controller_snapshot() -> controller::ControllerSnapshot {
    controller::ControllerService::snapshot()
}

#[tauri::command]
fn get_detected_controllers() -> Result<Vec<controller::DetectedController>, String> {
    controller::ControllerService::devices()
}

#[tauri::command]
fn get_controller_input() -> Result<Option<controller::ControllerInput>, String> {
    controller::ControllerService::read_input()
}

#[tauri::command]
fn apply_trigger_preset(name: String) -> Result<(), String> {
    controller::ControllerService::apply_trigger_preset(&name)
}

#[tauri::command]
fn test_controller_rumble() -> Result<(), String> {
    controller::ControllerService::test_rumble()
}

#[tauri::command]
fn start_fivem_xinput(app: tauri::AppHandle, state: tauri::State<'_, VirtualOutputState>) -> Result<(), String> {
    controller::virtual_output::start(app, &state)
}

#[tauri::command]
fn stop_fivem_xinput(state: tauri::State<'_, VirtualOutputState>) {
    state.stop();
}

#[tauri::command]
fn remove_fivem_driver(app: tauri::AppHandle, state: tauri::State<'_, VirtualOutputState>) -> Result<(), String> {
    controller::virtual_output::uninstall(app, &state)
}

#[tauri::command]
fn get_fivem_xinput_status(state: tauri::State<'_, VirtualOutputState>) -> bool {
    state.is_running()
}

#[tauri::command]
fn get_game_profiles(app: tauri::AppHandle) -> Result<Vec<games::profile::GameProfile>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let file = dir.join("profiles.json");
    if !file.exists() {
        return Ok(games::profile::default_profiles());
    }
    let raw = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_game_profile(
    app: tauri::AppHandle,
    profile: games::profile::GameProfile,
) -> Result<(), String> {
    profile.validate().map_err(str::to_string)?;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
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
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(VirtualOutputState::default())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .invoke_handler(tauri::generate_handler![
            get_runtime_status,
            get_controller_snapshot,
            get_detected_controllers,
            get_controller_input,
            apply_trigger_preset,
            test_controller_rumble,
            start_fivem_xinput,
            stop_fivem_xinput,
            remove_fivem_driver,
            get_fivem_xinput_status,
            get_game_profiles,
            save_game_profile
        ])
        .run(tauri::generate_context!())
        .expect("error while running Controller Hub");
}
