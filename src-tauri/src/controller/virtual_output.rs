use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex,
};
use std::thread::JoinHandle;
use std::time::Duration;

use super::service::ControllerService;

#[cfg(target_os = "windows")]
fn windows_program_data_dir() -> Result<std::path::PathBuf, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const FOLDERID_PROGRAM_DATA: Guid = Guid {
        data1: 0x62AB5D82,
        data2: 0xFDC1,
        data3: 0x4DC3,
        data4: [0xA9, 0xDD, 0x07, 0x0D, 0x1D, 0x49, 0x5D, 0x97],
    };

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(
            folder_id: *const Guid,
            flags: u32,
            token: isize,
            path: *mut *mut u16,
        ) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(memory: *mut c_void);
    }

    let mut raw_path: *mut u16 = std::ptr::null_mut();
    let result = unsafe {
        SHGetKnownFolderPath(&FOLDERID_PROGRAM_DATA, 0, 0, &mut raw_path)
    };
    if result < 0 || raw_path.is_null() {
        return Err(format!("Windows-ProgramData-Pfad konnte nicht ermittelt werden (HRESULT 0x{:08X}).", result as u32));
    }

    let mut length = 0usize;
    unsafe {
        while *raw_path.add(length) != 0 {
            length += 1;
        }
    }
    let path = unsafe { std::ffi::OsString::from_wide(std::slice::from_raw_parts(raw_path, length)) };
    unsafe { CoTaskMemFree(raw_path.cast()) };
    Ok(std::path::PathBuf::from(path))
}

#[cfg(target_os = "windows")]
fn windows_program_files_dirs() -> Result<Vec<std::path::PathBuf>, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(
            folder_id: *const Guid,
            flags: u32,
            token: isize,
            path: *mut *mut u16,
        ) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(memory: *mut c_void);
    }

    const FOLDER_IDS: [Guid; 2] = [
        Guid {
            data1: 0x6D809377,
            data2: 0x6AF0,
            data3: 0x444B,
            data4: [0x89, 0x57, 0xA3, 0x77, 0x3F, 0x02, 0x20, 0x0E],
        },
        Guid {
            data1: 0x7C5A40EF,
            data2: 0xA0FB,
            data3: 0x4BFC,
            data4: [0x87, 0x4A, 0xC0, 0xF2, 0xE0, 0xB9, 0xFA, 0x8E],
        },
    ];

    let mut directories = Vec::new();
    for folder_id in &FOLDER_IDS {
        let mut raw_path: *mut u16 = std::ptr::null_mut();
        let result = unsafe { SHGetKnownFolderPath(folder_id, 0, 0, &mut raw_path) };
        if result < 0 || raw_path.is_null() {
            continue;
        }
        let mut length = 0usize;
        unsafe {
            while *raw_path.add(length) != 0 {
                length += 1;
            }
        }
        let path = unsafe {
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(raw_path, length))
        };
        unsafe { CoTaskMemFree(raw_path.cast()) };
        let path = std::path::PathBuf::from(path);
        if path.is_dir() {
            directories.push(path);
        }
    }

    if directories.is_empty() {
        return Err("Windows-ProgramFiles-Verzeichnisse konnten nicht ermittelt werden.".into());
    }
    Ok(directories)
}

#[cfg(target_os = "windows")]
fn ensure_per_machine_install(app_executable: &std::path::Path) -> Result<(), String> {
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    let executable = app_executable.canonicalize()
        .map_err(|error| format!("Controller-Hub-Programmdatei konnte nicht aufgelöst werden: {error}"))?;
    if !executable.is_file() {
        return Err("Controller-Hub-Programmdatei ist keine reguläre Datei.".into());
    }

    let roots = windows_program_files_dirs()?
        .into_iter()
        .map(|directory| directory.canonicalize()
            .map_err(|error| format!("ProgramFiles-Pfad konnte nicht aufgelöst werden: {error}")))
        .collect::<Result<Vec<_>, _>>()?;
    if crate::install_identity::is_expected_install_executable(&executable, &roots, VERSION) {
        return Ok(());
    }

    Err(format!(
        "Der erhöhte Controller-Hub-Helper ist nur aus der exakten {}-Per-Machine-Installation zulässig. Erwartet wird '{}\\{}'. Bitte installiere den passenden Stable-/Dev-Kanal mit dem Per-Machine-Installer.",
        crate::install_identity::product_directory_for_version(VERSION),
        crate::install_identity::product_directory_for_version(VERSION),
        crate::install_identity::APP_EXECUTABLE_NAME
    ))
}

#[cfg(target_os = "windows")]
pub fn hidhide_state_path() -> Result<std::path::PathBuf, String> {
    Ok(windows_program_data_dir()?
        .join("ControllerHub")
        .join("Recovery")
        .join("hidhide-mask-state.json"))
}

#[cfg(target_os = "windows")]
pub fn hidhide_status_path() -> Result<std::path::PathBuf, String> {
    Ok(hidhide_state_path()?.with_file_name("hidhide-recovery-status.txt"))
}

#[derive(Clone, Default)]
pub struct VirtualOutputState {
    // Serialize complete start/stop lifecycles. The session mutex protects
    // ownership data; this separate gate prevents two concurrent starts from
    // both passing stale-session recovery and launching duplicate UAC helpers.
    session: Arc<Mutex<Option<Session>>>,
    lifecycle: Arc<Mutex<()>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ProfileMapping {
    left_deadzone: f32,
    right_deadzone: f32,
    invert_x: bool,
    invert_y: bool,
}

impl From<&crate::games::profile::GameProfile> for ProfileMapping {
    fn from(profile: &crate::games::profile::GameProfile) -> Self {
        Self {
            left_deadzone: profile.deadzone_left,
            right_deadzone: profile.deadzone_right,
            invert_x: profile.invert_x,
            invert_y: profile.invert_y,
        }
    }
}

fn validate_single_usb_dualsense(
    state: &crate::controller::model::ControllerState,
) -> Result<(), String> {
    let supported_usb_devices = state.devices.iter().filter(|device| {
        matches!(&device.connection, crate::controller::model::ConnectionType::Usb)
            && device.vendor_id == 0x054c
            && (device.product_id == 0x0ce6 || device.product_id == 0x0df2)
    }).count();

    match supported_usb_devices {
        1 => Ok(()),
        0 => Err("Bitte verbinde zuerst genau einen DualSense per USB.".into()),
        _ => Err("Mehrere DualSense-Controller wurden erkannt. Die XInput-Kompatibilität bleibt deaktiviert, bis nur ein Controller angeschlossen ist.".into()),
    }
}

impl ProfileMapping {
    fn control_frame(self, generation: u64) -> [u8; 64] {
        let line = format!(
            "CONFIG:{generation}:{:.6}:{:.6}:{}:{}",
            self.left_deadzone,
            self.right_deadzone,
            u8::from(self.invert_x),
            u8::from(self.invert_y),
        );
        let mut frame = [0u8; 64];
        frame[0] = 0x7f;
        let bytes = line.as_bytes();
        let length = bytes.len().min(frame.len() - 1);
        frame[1..1 + length].copy_from_slice(&bytes[..length]);
        frame
    }
}

/// Profile changes are state, not events: only the newest configuration matters.
/// A one-slot mailbox coalesces rapid updates and tracks helper acknowledgements.
#[derive(Clone, Default)]
struct ProfileMappingMailbox(Arc<(Mutex<ProfileMappingMailboxState>, Condvar)>);

#[derive(Default)]
struct ProfileMappingMailboxState {
    next_generation: u64,
    pending: Option<(u64, ProfileMapping)>,
    acknowledged_generation: u64,
    failure: Option<String>,
}

impl ProfileMappingMailbox {
    fn publish(&self, mapping: ProfileMapping) -> u64 {
        let mut state = (self.0).0.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.next_generation = state.next_generation.saturating_add(1).max(1);
        let generation = state.next_generation;
        state.pending = Some((generation, mapping));
        generation
    }

    fn take_latest(&self) -> Option<(u64, ProfileMapping)> {
        (self.0).0.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pending.take()
    }

    fn acknowledge(&self, generation: u64) {
        let mut state = (self.0).0.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.acknowledged_generation = state.acknowledged_generation.max(generation);
        (self.0).1.notify_all();
    }

    fn fail(&self, error: String) {
        let mut state = (self.0).0.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.failure.is_none() {
            state.failure = Some(error);
        }
        (self.0).1.notify_all();
    }

    fn wait_for_acknowledgement(&self, generation: u64, timeout: Duration) -> Result<(), String> {
        let state = (self.0).0.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (state, result) = (self.0).1.wait_timeout_while(state, timeout, |state| {
            state.acknowledged_generation < generation && state.failure.is_none()
        }).unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.acknowledged_generation >= generation {
            Ok(())
        } else if let Some(error) = &state.failure {
            Err(format!("XInput-Profilübergabe abgebrochen: {error}"))
        } else if result.timed_out() {
            Err(format!("Der XInput-Helper hat die Profilkonfiguration {generation} nicht innerhalb des Zeitlimits bestätigt."))
        } else {
            Err("Die Bestätigung der XInput-Profilkonfiguration wurde unterbrochen.".into())
        }
    }
}

struct Session {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    mapping_updates: Option<ProfileMappingMailbox>,
    helper_pid: u32,
    mask_state_path: std::path::PathBuf,
}

impl VirtualOutputState {
    pub fn is_running(&self) -> bool {
        let owned_session_running = self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|session| session.worker.as_ref().is_some_and(|worker| !worker.is_finished()));
        // UI status reads must remain in-memory and non-blocking. Process safety
        // checks are performed only by explicit start/stop/update operations.
        owned_session_running
    }

    pub fn update_profile(&self, profile: &crate::games::profile::GameProfile) -> Result<(), String> {
        profile.validate().map_err(str::to_string)?;
        let guard = self.session.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = guard.as_ref().ok_or_else(|| "XInput-Kompatibilität läuft nicht.".to_string())?;
        if session.worker.as_ref().is_none_or(|worker| worker.is_finished()) {
            return Err("Die XInput-Sitzung ist nicht mehr aktiv; Profiländerung wurde nicht übertragen.".into());
        }
        let mailbox = session.mapping_updates.as_ref()
            .cloned()
            .ok_or_else(|| "Die laufende XInput-Sitzung unterstützt keine Profilaktualisierung.".to_string())?;
        drop(guard);
        let generation = mailbox.publish(ProfileMapping::from(profile));
        mailbox.wait_for_acknowledgement(generation, Duration::from_millis(750))
    }

    pub fn stop(&self) -> Result<(), String> {
        let _lifecycle = self.lifecycle.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut guard = self.session.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if guard.is_none() {
            #[cfg(target_os = "windows")]
            {
                if helper_process_exists()? {
                    return Err("Ein verwaister oder fremder XInput-Helfer ist aktiv. Ohne bestätigte Sitzungszuordnung wird er nicht beendet; Schließen und Update bleiben gesperrt.".into());
                }
                let recovery_path = hidhide_state_path()?;
                if recovery_path.exists() {
                    return Err("Ein ausstehender HidHide-Wiederherstellungsdatensatz wurde gefunden, obwohl keine aktive Sitzung zugeordnet ist. Bitte zuerst die HidHide-Wiederherstellung ausführen; Schließen und Update bleiben gesperrt.".into());
                }
                return Ok(());
            }
            #[cfg(not(target_os = "windows"))]
            return Ok(());
        }

        let session = guard.as_mut().expect("session checked above");
        session.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = session.worker.take() {
            worker.join().map_err(|_| "Der XInput-Datenstream konnte nicht sauber beendet werden. Die Sitzungszuordnung bleibt erhalten.".to_string())?;
        }

        #[cfg(target_os = "windows")]
        wait_for_helper_exit(session.helper_pid, 12)
            .map_err(|error| format!("{error} Die Sitzungszuordnung bleibt erhalten; bitte den Helferstatus prüfen und erneut versuchen."))?;

        // A missing recovery record is the helper's confirmation that HidHide
        // entries were restored. If it remains, do not report stop/update safe.
        if session.mask_state_path.exists() {
            return Err("Der XInput-Helfer wurde beendet, aber der HidHide-Wiederherstellungsstatus ist noch vorhanden. Die Geräte-Maskierung konnte nicht bestätigt zurückgesetzt werden; Schließen und Update bleiben gesperrt.".into());
        }

        // Only release ownership after the exact helper PID is confirmed exited
        // and its HidHide recovery record has been removed.
        *guard = None;
        Ok(())
    }
}

fn retain_helper_session(state: &VirtualOutputState, helper_pid: u32, mask_state_path: &std::path::Path) {
    let mut current = state.session.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if current.is_none() {
        *current = Some(Session {
            stop: Arc::new(AtomicBool::new(true)),
            worker: None,
            mapping_updates: None,
            helper_pid,
            mask_state_path: mask_state_path.to_path_buf(),
        });
    }
}

#[cfg(target_os = "windows")]
pub fn recover_hidhide_on_startup(app: &tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri::Manager;

    // Older builds stored the recovery journal in user-writable AppData.
    // Never replay that untrusted journal automatically: it could have been
    // edited to unhide a device or change a pre-existing global HidHide state.
    let legacy_state = app.path().app_local_data_dir()
        .map_err(|error| format!("Alter HidHide-Wiederherstellungspfad konnte nicht ermittelt werden: {error}"))?
        .join("hidhide-mask-state.json");
    if legacy_state.exists() {
        return Err(
            "Ein alter HidHide-Wiederherstellungsdatensatz aus einer früheren Version liegt noch in AppData. Er wird aus Sicherheitsgründen nicht automatisch ausgeführt. Bitte den HidHide-Zustand prüfen und den alten Datensatz erst nach manueller Prüfung entfernen.".into()
        );
    }

    let state_path = hidhide_state_path()?;
    if !state_path.exists() {
        return Ok(None);
    }

    // The previous helper may still be running briefly after its client
    // disappears. Wait once for all matching processes rather than spawning
    // repeated PowerShell queries in a polling loop.
    wait_for_helper_processes_exit(12)?;

    let helper_result = run_elevated_helper_command(
        app,
        &[
            "--restore-hidhide".into(),
            state_path.to_string_lossy().into_owned(),
            std::env::current_exe()
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .into_owned(),
        ],
    )?;
    if helper_result.exit_code != 0 || state_path.exists() {
        let detail = if helper_result.stderr.trim().is_empty() {
            helper_result.stdout.trim().to_string()
        } else {
            helper_result.stderr.trim().to_string()
        };
        return Err(if detail.is_empty() {
            "HidHide-Wiederherstellung konnte nicht bestätigt werden. Der physische Controller kann weiterhin maskiert sein.".into()
        } else {
            format!("HidHide-Wiederherstellung fehlgeschlagen: {detail}")
        });
    }
    let status_path = state_path.with_file_name("hidhide-recovery-status.txt");
    let status = std::fs::read_to_string(&status_path)
        .map(|message| message.trim().to_string())
        .unwrap_or_else(|_| "HidHide-Wiederherstellung abgeschlossen. Der genaue Gerätestatus konnte nicht ausgelesen werden.".into());
    Ok(Some(status))
}

fn pipe_server_pid_matches(expected: u32, actual: u32) -> bool {
    expected != 0 && actual != 0 && expected == actual
}

// Diagnostic-only token logon identifier; never used to authorize the named-pipe connection.
#[cfg(target_os = "windows")]
fn current_token_authentication_id() -> Option<String> {
    use std::{ffi::c_void, mem::size_of, ptr};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Luid {
        low_part: u32,
        high_part: i32,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        fn GetTokenInformation(
            token: *mut c_void,
            information_class: u32,
            information: *mut c_void,
            information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_STATISTICS: u32 = 10;
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }

    // TOKEN_STATISTICS starts with TokenId, followed by AuthenticationId (LUID).
    let mut buffer = [0u64; 16];
    let mut returned = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TOKEN_STATISTICS,
            buffer.as_mut_ptr().cast(),
            size_of::<[u64; 16]>() as u32,
            &mut returned,
        )
    };
    let result = if ok != 0 && returned >= 16 {
        let authentication_id = unsafe {
            std::ptr::read_unaligned(buffer.as_ptr().cast::<u8>().add(8).cast::<Luid>())
        };
        Some(format!("{:08X}:{:08X}", authentication_id.high_part as u32, authentication_id.low_part))
    } else {
        None
    };
    unsafe { CloseHandle(token); }
    result
}

#[cfg(target_os = "windows")]
fn named_pipe_namespace_probe(pipe_path: &str) -> String {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt};

    #[repr(C)]
    struct Win32FindDataW {
        attributes: u32,
        creation_time: [u32; 2],
        last_access_time: [u32; 2],
        last_write_time: [u32; 2],
        file_size_high: u32,
        file_size_low: u32,
        reserved0: u32,
        reserved1: u32,
        file_name: [u16; 260],
        alternate_file_name: [u16; 14],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn FindFirstFileW(pattern: *const u16, data: *mut Win32FindDataW) -> *mut std::ffi::c_void;
        fn FindNextFileW(find_file: *mut std::ffi::c_void, data: *mut Win32FindDataW) -> i32;
        fn FindClose(find_file: *mut std::ffi::c_void) -> i32;
    }

    const INVALID_HANDLE_VALUE: *mut std::ffi::c_void = -1isize as *mut std::ffi::c_void;
    let pattern: Vec<u16> = OsStr::new(r"\\.\pipe\*").encode_wide().chain(Some(0)).collect();
    let mut data: Win32FindDataW = unsafe { std::mem::zeroed() };
    let handle = unsafe { FindFirstFileW(pattern.as_ptr(), &mut data) };
    if handle == INVALID_HANDLE_VALUE {
        return format!("enumeration=failed win32={}", std::io::Error::last_os_error().raw_os_error().unwrap_or_default());
    }

    let target = pipe_path.rsplit('\\').next().unwrap_or(pipe_path);
    let mut exact = false;
    let mut matching_prefix = Vec::new();
    loop {
        let end = data.file_name.iter().position(|unit| *unit == 0).unwrap_or(data.file_name.len());
        let name = String::from_utf16_lossy(&data.file_name[..end]);
        if name.eq_ignore_ascii_case(target) {
            exact = true;
        }
        if name.to_ascii_lowercase().starts_with("controllerhub-xinput-") && matching_prefix.len() < 8 {
            matching_prefix.push(name);
        }
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            break;
        }
    }
    unsafe { FindClose(handle); }
    format!("enumeration=ok exactPipeVisible={} matchingControllerHubPipes={}", exact, if matching_prefix.is_empty() { "none".to_string() } else { matching_prefix.join(",") })
}

#[cfg(target_os = "windows")]
fn create_windows_named_pipe_server(pipe_path: &str) -> std::io::Result<std::fs::File> {
    use std::{ffi::OsStr, os::windows::{ffi::OsStrExt, io::FromRawHandle}};
    use std::os::raw::c_void;

    #[repr(C)]
    struct SecurityAttributes { length: u32, descriptor: *mut c_void, inherit: i32 }

    #[link(name = "advapi32")]
    extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string: *const u16, revision: u32, descriptor: *mut *mut c_void, size: *mut u32
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(name: *const u16, open_mode: u32, pipe_mode: u32,
            max_instances: u32, out_size: u32, in_size: u32, timeout: u32,
            attributes: *mut SecurityAttributes) -> *mut c_void;
        fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
        fn GetNamedPipeClientProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
    let sddl: Vec<u16> = OsStr::new("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)S:(ML;;NW;;;ME)")
        .encode_wide().chain(Some(0)).collect();
    let mut descriptor = std::ptr::null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut descriptor, std::ptr::null_mut()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut attributes = SecurityAttributes {
        length: std::mem::size_of::<SecurityAttributes>() as u32,
        descriptor,
        inherit: 0,
    };
    let name: Vec<u16> = OsStr::new(pipe_path).encode_wide().chain(Some(0)).collect();
    let handle = unsafe { CreateNamedPipeW(name.as_ptr(), 0x00000003, 0, 1, 4096, 4096, 0, &mut attributes) };
    unsafe { LocalFree(descriptor); }
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { std::fs::File::from_raw_handle(handle) })
}

#[cfg(target_os = "windows")]
fn connect_windows_named_pipe_server(pipe: &std::fs::File, expected_client_pid: u32) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::os::raw::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
        fn GetNamedPipeClientProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
    }
    let handle = pipe.as_raw_handle() as *mut c_void;
    let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
    if connected == 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(535) { // ERROR_PIPE_CONNECTED
            return Err(error);
        }
    }
    let mut client_pid = 0u32;
    if unsafe { GetNamedPipeClientProcessId(handle, &mut client_pid) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if client_pid != expected_client_pid {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied,
            format!("Falscher Named-Pipe-Client: erwartet {expected_client_pid}, Windows meldet {client_pid}.")));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn start(
    app: tauri::AppHandle,
    controller: &ControllerService,
    state: &VirtualOutputState,
    profile: &crate::games::profile::GameProfile,
) -> Result<String, String> {
    use std::{
        fs::File,
        io::Write,
        process::Command,
        sync::mpsc,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    use tauri::Manager;

    // Hold this gate through UAC, pipe handshake and session registration so a
    // simultaneous stop/start cannot orphan or duplicate an elevated helper.
    let _lifecycle = state.lifecycle.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    // Recover a stale session automatically when its worker has already stopped
    // and the exact helper process is confirmed gone. Never discard ownership of
    // a live helper: it may still be providing controller input to a running game.
    let stale_session = {
        let mut current = state
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match current.as_ref() {
            Some(session) if session.worker.as_ref().is_some_and(|worker| !worker.is_finished()) => {
                return Ok("XInput-Kompatibilität läuft bereits.".into());
            }
            Some(_) => current.take(),
            None => None,
        }
    };
    if let Some(mut session) = stale_session {
        match helper_pid_running(session.helper_pid) {
            Ok(false) => {
                session.stop.store(true, Ordering::SeqCst);
                if let Some(worker) = session.worker.take() {
                    let _ = worker.join();
                }
                if let Err(error) = wait_for_helper_exit(session.helper_pid, 12) {
                    let mut current = state.session.lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    *current = Some(session);
                    return Err(format!("Die alte Helfersitzung konnte nicht vollständig bereinigt werden: {error}"));
                }
                // A dead helper does not prove that HidHide was restored. Keep
                // the recovery ownership record and refuse a fresh session until
                // the independent recovery path has removed it successfully.
                if session.mask_state_path.exists() {
                    let mut current = state.session.lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    *current = Some(session);
                    return Err("Der vorherige Helper ist beendet, aber die HidHide-Wiederherstellung ist noch offen. Es wird keine neue XInput-Sitzung gestartet.".into());
                }
            }
            Ok(true) => {
                let mut current = state.session.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *current = Some(session);
                return Err("Der vorherige XInput-Helfer läuft noch. Die Sitzung bleibt aus Sicherheitsgründen erhalten; bitte den Helferstatus prüfen und danach erneut stoppen.".into());
            }
            Err(error) => {
                let mut current = state.session.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *current = Some(session);
                return Err(format!("Der Status der vorherigen XInput-Sitzung konnte nicht sicher geprüft werden: {error}"));
            }
        }
    }
    if helper_process_exists()? {
        return Err("Ein vorhandener XInput-Helfer wurde erkannt. Er wird nicht automatisch beendet. Prüfe zuerst, ob noch eine Controller-Hub-Sitzung aktiv ist.".into());
    }

    // The HID worker deliberately fails closed when more than one supported
    // DualSense is attached. Do not mask those devices or launch a virtual
    // controller unless exactly one USB source can be forwarded.
    let controller_state = controller.state()?;
    validate_single_usb_dualsense(&controller_state)?;

    // Resolve the exact resource-relative path declared in tauri.dev.conf.json.
    // Tauri preserves "resources/" from the configured source path inside $RESOURCE.
    let bundled_helper = app.path()
        .resolve("resources/controller-hub-xinput-helper.exe", tauri::path::BaseDirectory::Resource)
        .map_err(|error| format!("Der gebündelte XInput-Helferpfad konnte nicht aufgelöst werden: {error}"))?;
    let bundled_helper = if bundled_helper.is_file() {
        bundled_helper
    } else {
        // Compatibility fallback for older package layouts that flattened resources.
        let flattened = app.path().resolve(
            "controller-hub-xinput-helper.exe",
            tauri::path::BaseDirectory::Resource,
        ).map_err(|error| format!("Alternativer Helper-Pfad konnte nicht aufgelöst werden: {error}"))?;
        if flattened.is_file() {
            flattened
        } else {
            return Err(format!(
                "Der XInput-Helfer fehlt im installierten Paket. Erwartet: {}. Zusätzlich geprüft: {}",
                bundled_helper.display(),
                flattened.display()
            ));
        }
    };

    // Stage the elevated helper only inside a machine-wide directory whose
    // ACL is created and protected by the elevated PowerShell bootstrap. The
    // normal user account receives read/execute only, so it cannot replace the
    // image after the UAC consent dialog but before Windows loads it.
    let program_data = windows_program_data_dir()?;
    let controller_hub_data = program_data.join("ControllerHub");
    let helper_runtime_dir = controller_hub_data.join("HelperRuntime");
    let recovery_dir = controller_hub_data.join("Recovery");
    let helper = helper_runtime_dir.join("controller-hub-xinput-helper.exe");
    let pid_file = helper_runtime_dir.join("helper-pid.txt");

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let helper_stderr = helper_runtime_dir.join(format!("helper-stderr-{nonce}.txt"));
    let helper_stdout = helper_runtime_dir.join(format!("helper-stdout-{nonce}.txt"));
    let pipe_name = format!("controllerhub-xinput-{}-{nonce}", std::process::id());
    let pipe_path = format!(r"\\.\pipe\{pipe_name}");
    // Create the rendezvous endpoint in the unelevated app before UAC starts
    // the helper. The elevated process connects as a client; both peer PIDs
    // are verified by the kernel on the connected pipe handle.
    let mut pipe_server = create_windows_named_pipe_server(&pipe_path)
        .map_err(|error| format!("Die XInput-Pipe konnte vor dem UAC-Start nicht erstellt werden: {error}"))?;
    // Keep diagnostics in ProgramData itself so failures while creating or protecting
    // ControllerHub\\HelperRuntime can still be reported to the unelevated app.
    // A per-launch filename prevents stale errors from earlier attempts being reused.
    let diagnostic = helper_runtime_dir.join(format!("ControllerHub-XInput-StagingError-{nonce}.txt"));
    let app_executable = std::env::current_exe()
        .map_err(|error| format!("Controller-Hub-Anwendungspfad konnte nicht ermittelt werden: {error}"))?;
    ensure_per_machine_install(&app_executable)?;
    let mask_state = hidhide_state_path()?;

    let escaped_source = bundled_helper.to_string_lossy().replace('\'', "''");
    let escaped_helper = helper.to_string_lossy().replace('\'', "''");
    let escaped_runtime = helper_runtime_dir.to_string_lossy().replace('\'', "''");
    let escaped_recovery = recovery_dir.to_string_lossy().replace('\'', "''");
    let escaped_pid_file = pid_file.to_string_lossy().replace('\'', "''");
    let escaped_app = app_executable.to_string_lossy().replace('\'', "''");
    let escaped_mask_state = mask_state.to_string_lossy().replace('\'', "''");

    let elevated_script = r#"
$ErrorActionPreference = 'Stop'
$source = '__SOURCE__'
$runtime = '__RUNTIME__'
$recovery = '__RECOVERY__'
$staged = '__STAGED__'
$pidFile = '__PIDFILE__'
$stderr = '__STDERR__'
$stdout = '__STDOUT__'
$app = '__APP__'
$state = '__STATE__'
$pipe = '__PIPE__'
$diagnostic = '__DIAGNOSTIC__'
$diagnosticReady = $false
trap {
    if ($diagnosticReady) {
        try {
            [System.IO.File]::WriteAllText($diagnostic, $_.Exception.ToString(), [System.Text.Encoding]::UTF8)
            Protect-File $diagnostic
        } catch {}
    }
    exit 1
}

function Assert-NoUntrustedDirectoryWriters([string]$path, [switch]$AllowCreateDirectories) {
    $acl = Get-Acl -LiteralPath $path
    $trustedWriters = @(
        'S-1-5-32-544',
        'S-1-5-18',
        'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    )
    $forbidden = [System.Security.AccessControl.FileSystemRights]::WriteData -bor
        [System.Security.AccessControl.FileSystemRights]::AppendData -bor
        [System.Security.AccessControl.FileSystemRights]::WriteAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::WriteExtendedAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::Delete -bor
        [System.Security.AccessControl.FileSystemRights]::DeleteSubdirectoriesAndFiles -bor
        [System.Security.AccessControl.FileSystemRights]::ChangePermissions -bor
        [System.Security.AccessControl.FileSystemRights]::TakeOwnership -bor
        [System.Security.AccessControl.FileSystemRights]::CreateFiles -bor
        [System.Security.AccessControl.FileSystemRights]::CreateDirectories

    # ProgramData may legitimately allow ordinary users to create a child directory.
    # That does not let them modify or delete an existing ControllerHub directory:
    # a pre-created path is independently rejected unless its owner and protected ACL
    # are trusted. Permit only this one parent-directory right; all other write rights
    # remain forbidden, including DeleteSubdirectoriesAndFiles and ChangePermissions.
    if ($AllowCreateDirectories) {
        $forbidden = $forbidden -band (-bnot [int][System.Security.AccessControl.FileSystemRights]::CreateDirectories)
    }

    foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
        $sid = $rule.IdentityReference.Value
        # ProgramData commonly grants CREATOR OWNER FullControl on children.
        # This is safe only when the ACE is inherit-only: the elevated creator of
        # the new ControllerHub directory is Administrators, not an untrusted user.
        $trustedCreatorOwner = $sid -eq 'S-1-3-0' -and
            (($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -ne 0)
        # Windows ProgramData can expose this exact Users ACE (GENERIC_WRITE
        # mapped to 0x116) on the parent directory. It permits ordinary
        # ProgramData entry creation, but is accepted only for the canonical
        # CommonApplicationData parent check; protected child directories are
        # always checked without this exception.
        $isDefaultProgramDataUsersAce = $AllowCreateDirectories -and
            $sid -eq 'S-1-5-32-545' -and
            [int]$rule.FileSystemRights -eq 278 -and
            $rule.InheritanceFlags -eq [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -and
            $rule.PropagationFlags -eq [System.Security.AccessControl.PropagationFlags]::None -and
            [string]::Equals(
                [System.IO.Path]::GetFullPath($path).TrimEnd('\'),
                [System.IO.Path]::GetFullPath([Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)).TrimEnd('\'),
                [System.StringComparison]::OrdinalIgnoreCase)
        if ($rule.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow -and
            $sid -notin $trustedWriters -and
            -not $trustedCreatorOwner -and
            -not $isDefaultProgramDataUsersAce -and
            (($rule.FileSystemRights -band $forbidden) -ne 0)) {
            throw "Protected directory has an untrusted write-capable ACE: $path ($sid; rights=$($rule.FileSystemRights); mask=$([int]$rule.FileSystemRights); inherited=$($rule.IsInherited); inheritance=$($rule.InheritanceFlags); propagation=$($rule.PropagationFlags))"
        }
    }
}

function Assert-TrustedDirectoryParent([string]$path) {
    $parent = Split-Path -Parent $path
    if ([string]::IsNullOrWhiteSpace($parent)) {
        throw "Protected directory has no verifiable parent: $path"
    }
    $parentItem = Get-Item -LiteralPath $parent -Force
    if (($parentItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Protected directory parent must not be a junction or symbolic link: $parent"
    }
    $parentAcl = Get-Acl -LiteralPath $parent
    $parentOwner = $parentAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    if ($parentOwner -notin @(
        'S-1-5-32-544',
        'S-1-5-18',
        'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    )) {
        throw "Protected directory parent has an untrusted owner: $parent"
    }
    Assert-NoUntrustedDirectoryWriters $parent -AllowCreateDirectories
}

function Protect-Directory([string]$path) {
    if (Test-Path -LiteralPath $path) {
        $item = Get-Item -LiteralPath $path -Force
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Protected directory must not be a junction or symbolic link: $path"
        }
        $existingAcl = Get-Acl -LiteralPath $path
        $existingOwner = $existingAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
        if ($existingOwner -ne 'S-1-5-32-544' -or -not $existingAcl.AreAccessRulesProtected) {
            throw "Existing protected directory has an untrusted owner or ACL: $path"
        }
        Assert-NoUntrustedDirectoryWriters $path
        # Existing directories with any untrusted write-capable ACE are rejected
        # before ACL changes. We do not normalize a potentially attacker-writable
        # directory in place because a concurrent writer could race that change.
        # Recovery files are independently owner/ACL checked before use.
    } else {
        [System.IO.Directory]::CreateDirectory($path) | Out-Null
        $created = Get-Item -LiteralPath $path -Force
        if (($created.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "New protected directory unexpectedly resolved to a reparse point: $path"
        }
        $createdAcl = Get-Acl -LiteralPath $path
        $createdOwner = $createdAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
        if ($createdOwner -ne 'S-1-5-32-544') {
            throw "New protected directory has an untrusted owner: $path"
        }
        Assert-NoUntrustedDirectoryWriters $path
    }

    $acl = New-Object System.Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    $admins = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')
    $system = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')
    $users = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-545')
    $inherit = [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit
    $acl.SetOwner($admins)
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($admins, [System.Security.AccessControl.FileSystemRights]::FullControl, $inherit, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($system, [System.Security.AccessControl.FileSystemRights]::FullControl, $inherit, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($users, [System.Security.AccessControl.FileSystemRights]::ReadAndExecute, $inherit, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $path -AclObject $acl

    $verified = Get-Item -LiteralPath $path -Force
    $verifiedAcl = Get-Acl -LiteralPath $path
    $verifiedOwner = $verifiedAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    if (($verified.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0 -or
        $verifiedOwner -ne 'S-1-5-32-544' -or
        -not $verifiedAcl.AreAccessRulesProtected) {
        throw "Protected directory failed its post-ACL owner/reparse validation: $path"
    }
    Assert-NoUntrustedDirectoryWriters $path
}

$root = Split-Path -Parent $runtime
Assert-TrustedDirectoryParent $root
Protect-Directory $root
Protect-Directory $runtime
Protect-Directory $recovery
if (Test-Path -LiteralPath $diagnostic) { Remove-Item -LiteralPath $diagnostic -Force }
$diagnosticReady = $true

function Normalize-WindowsPath([string]$path) {
    $fullPath = [System.IO.Path]::GetFullPath($path)
    if ($fullPath.StartsWith('\\?\UNC\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return '\\' + $fullPath.Substring(8)
    }
    if ($fullPath.StartsWith('\\?\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return $fullPath.Substring(4)
    }
    return $fullPath
}

function Open-TrustedSourcePath([string]$path, [string]$appPath) {
    $fullPath = Normalize-WindowsPath $path
    $fullAppPath = Normalize-WindowsPath $appPath
    if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf) -or
        -not (Test-Path -LiteralPath $fullAppPath -PathType Leaf)) {
        throw 'Bundled helper source or installed application is missing.'
    }

    $roots = @(
        [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles),
        [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
    ) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } |
        ForEach-Object { (Normalize-WindowsPath $_).TrimEnd('\\', '/') } |
        Select-Object -Unique
    $root = $null
    foreach ($candidate in $roots) {
        $prefix = $candidate.TrimEnd('\\', '/') + [System.IO.Path]::DirectorySeparatorChar
        if ($fullPath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) -and
            $fullAppPath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            $root = $candidate
            break
        }
    }
    if ($null -eq $root) {
        throw 'Bundled helper source is not under the same known Program Files root as Controller Hub.'
    }

    $trustedWriters = @('S-1-5-32-544', 'S-1-5-18', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
    $forbidden = [System.Security.AccessControl.FileSystemRights]::WriteData -bor
        [System.Security.AccessControl.FileSystemRights]::AppendData -bor
        [System.Security.AccessControl.FileSystemRights]::WriteAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::WriteExtendedAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::ChangePermissions -bor
        [System.Security.AccessControl.FileSystemRights]::TakeOwnership -bor
        [System.Security.AccessControl.FileSystemRights]::Delete -bor
        [System.Security.AccessControl.FileSystemRights]::DeleteSubdirectoriesAndFiles -bor
        [System.Security.AccessControl.FileSystemRights]::CreateFiles -bor
        [System.Security.AccessControl.FileSystemRights]::CreateDirectories

    # Open first and deny write/delete sharing. The same pinned stream is used
    # for the staged copy, so validation and copying cannot observe different
    # source-file contents.
    $sourceGuard = [System.IO.File]::Open(
        $fullPath, [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    try {
        if (-not ('ControllerHubNativePath' -as [type])) {
            Add-Type -TypeDefinition @'
using System.Text;
using Microsoft.Win32.SafeHandles;
using System.Runtime.InteropServices;
public static class ControllerHubNativePath {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    public static extern uint GetFinalPathNameByHandleW(
        SafeFileHandle hFile, StringBuilder path, uint pathLength, uint flags);
}
'@
        }
        $handlePathBuffer = [System.Text.StringBuilder]::new(32768)
        $handlePathLength = [ControllerHubNativePath]::GetFinalPathNameByHandleW(
            $sourceGuard.SafeFileHandle, $handlePathBuffer, [uint32]$handlePathBuffer.Capacity, 0)
        if ($handlePathLength -eq 0 -or $handlePathLength -ge $handlePathBuffer.Capacity) {
            throw 'Could not resolve the opened helper source handle to its final path.'
        }
        $handlePath = Normalize-WindowsPath $handlePathBuffer.ToString()
        if (-not [string]::Equals($handlePath, $fullPath, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw 'Opened helper source handle does not resolve to the expected install path.'
        }
        foreach ($candidatePath in @($fullPath, $fullAppPath)) {
            $currentPath = $candidatePath
            while ($true) {
                $item = Get-Item -LiteralPath $currentPath -Force
                if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                    throw "Trusted install path contains a junction or symbolic link: $currentPath"
                }
                $acl = Get-Acl -LiteralPath $currentPath
                $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
                if ($trustedWriters -notcontains $owner) {
                    throw "Trusted install path has an untrusted owner: $currentPath ($owner)"
                }
                foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
                    if ($rule.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow -and
                        (($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -eq 0) -and
                        $trustedWriters -notcontains $rule.IdentityReference.Value -and
                        (($rule.FileSystemRights -band $forbidden) -ne 0)) {
                        throw "Trusted install path is writable by an untrusted user: $currentPath"
                    }
                }
                if ([string]::Equals(
                    (Normalize-WindowsPath $currentPath).TrimEnd('\\', '/'),
                    $root,
                    [System.StringComparison]::OrdinalIgnoreCase)) { break }
                $parent = Split-Path -Parent $currentPath
                if ([string]::IsNullOrWhiteSpace($parent) -or $parent -eq $currentPath) {
                    throw 'Could not validate the complete trusted install path.'
                }
                $currentPath = $parent
            }
        }
        # Recheck the source path after opening it; the stream remains pinned
        # and denies write/delete sharing until the elevated launch completes.
        $sourceItem = Get-Item -LiteralPath $fullPath -Force
        if (($sourceItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 'Bundled helper source became a reparse point during validation.'
        }
        return $sourceGuard
    } catch {
        $sourceGuard.Dispose()
        throw
    }
}
function Assert-NotReparseFile([string]$path) {
    if (Test-Path -LiteralPath $path) {
        $item = Get-Item -LiteralPath $path -Force
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Protected file must not be a junction or symbolic link: $path"
        }
    }
}

function Protect-File([string]$path) {
    $acl = New-Object System.Security.AccessControl.FileSecurity
    $acl.SetAccessRuleProtection($true, $false)
    $admins = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')
    $system = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')
    $users = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-545')
    $acl.SetOwner($admins)
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($admins, [System.Security.AccessControl.FileSystemRights]::FullControl, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($system, [System.Security.AccessControl.FileSystemRights]::FullControl, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($users, [System.Security.AccessControl.FileSystemRights]::Read, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $path -AclObject $acl
}

$sourceGuard = Open-TrustedSourcePath $source $app
Assert-NotReparseFile $staged
Assert-NotReparseFile $pidFile
if (Test-Path -LiteralPath $pidFile) { Remove-Item -LiteralPath $pidFile -Force }
if (Test-Path -LiteralPath $stderr) { Remove-Item -LiteralPath $stderr -Force }
if (Test-Path -LiteralPath $stdout) { Remove-Item -LiteralPath $stdout -Force }
if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged -Force }
$sourceGuard.Position = 0
$stagedWriter = [System.IO.File]::Open(
    $staged, [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
try { $sourceGuard.CopyTo($stagedWriter) } finally { $stagedWriter.Dispose() }
Protect-File $staged
# Keep the staged image pinned against write/delete/replacement from the final
# hash verification until Windows has created the helper process. The parent
# runtime directory ACL remains the primary boundary; this closes the remaining
# staged-file replacement window during process creation.
$stagedGuard = [System.IO.File]::Open(
    $staged,
    [System.IO.FileMode]::Open,
    [System.IO.FileAccess]::Read,
    [System.IO.FileShare]::Read)
try {
    $sourceHash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    $stagedHash = (Get-FileHash -LiteralPath $staged -Algorithm SHA256).Hash
    if ($sourceHash -ne $stagedHash) { throw 'Elevated helper staging hash mismatch.' }

    $helperProcess = Start-Process -FilePath $staged -ArgumentList @('--pipe', $pipe, '--app-path', ('"' + $app + '"'), '--mask-state', ('"' + $state + '"')) -RedirectStandardError $stderr -RedirectStandardOutput $stdout -WindowStyle Hidden -PassThru
}
finally {
    $stagedGuard.Dispose()
    $sourceGuard.Dispose()
}
[System.IO.File]::WriteAllText($pidFile, [string]$helperProcess.Id, [System.Text.Encoding]::ASCII)
Protect-File $pidFile
"#;
    let escaped_diagnostic = diagnostic.to_string_lossy().replace('\'', "''");
    let elevated_script = elevated_script
        .replace("__DIAGNOSTIC__", &escaped_diagnostic)
        .replace("__SOURCE__", &escaped_source)
        .replace("__APP__", &escaped_app)
        .replace("__RUNTIME__", &escaped_runtime)
        .replace("__RECOVERY__", &escaped_recovery)
        .replace("__STAGED__", &escaped_helper)
        .replace("__PIDFILE__", &escaped_pid_file)
        .replace("__STDERR__", &helper_stderr.to_string_lossy().replace('\'', "''"))
        .replace("__STDOUT__", &helper_stdout.to_string_lossy().replace('\'', "''"))
        .replace("__APP__", &escaped_app)
        .replace("__STATE__", &escaped_mask_state)
        .replace("__PIPE__", &pipe_name);
    let script = format!(
        "$ErrorActionPreference = 'Stop'; try {{ $inner = @'\n{elevated_script}\n'@; $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($inner)); $adminShell = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand',$encoded) -WindowStyle Hidden -Verb RunAs -Wait -PassThru; if ($adminShell.ExitCode -ne 0) {{ throw ('Elevated helper staging failed with exit code ' + $adminShell.ExitCode) }}; $pidValue = (Get-Content -Raw -LiteralPath '{escaped_pid_file}').Trim(); if ($pidValue -notmatch '^[1-9][0-9]*$') {{ throw 'Elevated helper did not return a valid process ID.' }}; Write-Output ('PID:' + $pidValue) }} catch {{ [Console]::Error.WriteLine('START_ERROR: ' + $_.Exception.Message); exit 23 }}"
    );

    let launch = hidden_powershell_command()?
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("UAC-Helfer konnte nicht gestartet werden: {error}"))?;
    if !launch.status.success() {
        let stderr = String::from_utf8_lossy(&launch.stderr).trim().to_string();
        let staging_detail = std::fs::read_to_string(&diagnostic)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let detail = staging_detail.unwrap_or(stderr);
        return Err(if detail.is_empty() {
            "Die Administratorfreigabe wurde abgebrochen oder der Helfer konnte nicht gestartet werden.".into()
        } else {
            format!("Der Helfer konnte nicht gestartet werden: {detail}")
        });
    }
    let launch_stdout = String::from_utf8_lossy(&launch.stdout);
    let launched_pid: u32 = match launch_stdout.trim().strip_prefix("PID:").and_then(|value| value.trim().parse().ok()) {
        Some(pid) if pid > 0 => pid,
        _ => return Err(format!(
            "Windows hat keine verlässliche Prozess-ID für den erhöhten Helper zurückgegeben. Ausgabe: {}. Der Prozess wird nicht beendet; Start/Update bleiben bis zur manuellen Prüfung gesperrt.",
            launch_stdout.trim()
        )),
    };
    if let Err(error) = connect_windows_named_pipe_server(&pipe_server, launched_pid) {
        drop(pipe_server);
        if let Err(cleanup_error) = wait_for_helper_exit(launched_pid, 12) {
            retain_helper_session(state, launched_pid, &mask_state);
            return Err(format!("Keine authentifizierte Verbindung zum XInput-Helper: {error}. Helper-Ende nicht bestätigt: {cleanup_error}"));
        }
        let helper_detail = std::fs::read_to_string(&helper_stderr)
            .ok().map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
        return Err(format!("Keine authentifizierte Verbindung zum XInput-Helper: {error}. {}", helper_detail.unwrap_or_default()));
    }
    let mut pipe = pipe_server;

    let hello = match read_pipe_line(&mut pipe, Duration::from_secs(10)) {
        Ok(hello) => hello,
        Err(error) => {
            drop(pipe);
            if let Err(cleanup_error) = wait_for_helper_exit(launched_pid, 12) {
                retain_helper_session(state, launched_pid, &mask_state);
                return Err(format!("Keine Prozessbestätigung vom XInput-Helfer: {error}. Helper-Ende nicht bestätigt: {cleanup_error}"));
            }
            if mask_state.exists() { retain_helper_session(state, launched_pid, &mask_state); }
            return Err(format!("Keine Prozessbestätigung vom XInput-Helfer: {error}"));
        }
    };
    
#[cfg(test)]
mod pipe_server_authentication_tests {
    use super::pipe_server_pid_matches;

    #[test]
    fn accepts_only_the_kernel_authenticated_helper_pid() {
        assert!(pipe_server_pid_matches(4100, 4100));
        assert!(!pipe_server_pid_matches(4100, 4101));
        assert!(!pipe_server_pid_matches(0, 4100));
        assert!(!pipe_server_pid_matches(4100, 0));
    }
}

let helper_pid: u32 = match hello.strip_prefix("HELLO:")
        .and_then(|value| value.parse().ok())
        .filter(|pid| *pid > 0) {
            Some(pid) => pid,
            None => {
                drop(pipe);
                if let Err(cleanup_error) = wait_for_helper_exit(launched_pid, 12) {
                    retain_helper_session(state, launched_pid, &mask_state);
                    return Err(format!("Ungültige Prozessbestätigung vom XInput-Helfer: {hello}. Helper-Ende nicht bestätigt: {cleanup_error}"));
                }
                if mask_state.exists() { retain_helper_session(state, launched_pid, &mask_state); }
                return Err(format!("Ungültige Prozessbestätigung vom XInput-Helfer: {hello}"));
            }
        };

    if helper_pid != launched_pid {
        drop(pipe);
        if let Err(cleanup_error) = wait_for_helper_exit(launched_pid, 12) {
            retain_helper_session(state, launched_pid, &mask_state);
            return Err(format!("Die Prozess-ID des Helper-Pipes stimmt nicht mit dem gestarteten Prozess überein. Verbindung wurde verworfen. Helper-Ende nicht bestätigt: {cleanup_error}"));
        }
        if mask_state.exists() { retain_helper_session(state, launched_pid, &mask_state); }
        return Err("Die Prozess-ID des Helper-Pipes stimmt nicht mit dem gestarteten Prozess überein. Verbindung wurde verworfen.".into());
    }

    let configuration = format!(
        "CONFIG:{:.6}:{:.6}:{}:{}\n",
        profile.deadzone_left,
        profile.deadzone_right,
        u8::from(profile.invert_x),
        u8::from(profile.invert_y),
    );
    if let Err(error) = pipe.write_all(configuration.as_bytes()).and_then(|_| pipe.flush()) {
        drop(pipe);
        if let Err(cleanup_error) = wait_for_helper_exit(helper_pid, 12) {
            retain_helper_session(state, helper_pid, &mask_state);
            return Err(format!("Profilkonfiguration konnte nicht an den XInput-Helper übertragen werden: {error}. Helper-Ende nicht bestätigt: {cleanup_error}"));
        }
        if mask_state.exists() { retain_helper_session(state, helper_pid, &mask_state); }
        return Err(format!("Profilkonfiguration konnte nicht an den XInput-Helper übertragen werden: {error}"));
    }

    let response = match read_pipe_line(&mut pipe, Duration::from_secs(180)) {
        Ok(response) => response,
        Err(error) => {
            drop(pipe);
            if let Err(cleanup_error) = wait_for_helper_exit(helper_pid, 12) {
                retain_helper_session(state, helper_pid, &mask_state);
                return Err(format!("Keine Rückmeldung vom XInput-Helfer: {error}. Helper-Ende nicht bestätigt: {cleanup_error}"));
            }
            if mask_state.exists() { retain_helper_session(state, helper_pid, &mask_state); }
            return Err(format!("Keine Rückmeldung vom XInput-Helfer: {error}"));
        }
    };
    let Some(driver_outcome) = response.strip_prefix("READY:") else {
        drop(pipe);
        if let Err(cleanup_error) = wait_for_helper_exit(helper_pid, 12) {
            retain_helper_session(state, helper_pid, &mask_state);
            return Err(format!("XInput-Helfer konnte nicht gestartet werden: {response}. Helper-Ende nicht bestätigt: {cleanup_error}"));
        }
        if mask_state.exists() { retain_helper_session(state, helper_pid, &mask_state); }
        return Err(format!("XInput-Helfer konnte nicht gestartet werden: {response}"));
    };
    if driver_outcome.is_empty() {
        drop(pipe);
        if let Err(cleanup_error) = wait_for_helper_exit(helper_pid, 12) {
            retain_helper_session(state, helper_pid, &mask_state);
            return Err(format!("HIDMaestro hat keinen Treiberstatus zurückgegeben. Helper-Ende nicht bestätigt: {cleanup_error}"));
        }
        if mask_state.exists() { retain_helper_session(state, helper_pid, &mask_state); }
        return Err("HIDMaestro hat keinen Treiberstatus zurückgegeben.".into());
    }

    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let controller = controller.clone();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let mapping_mailbox = ProfileMappingMailbox::default();
    let worker_mapping_mailbox = mapping_mailbox.clone();
    let worker = std::thread::spawn(move || {
        stream_dualsense(pipe, controller, worker_stop, worker_mapping_mailbox, ready_tx);
    });

    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => {
            let mut current = state
                .session
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *current = Some(Session {
                stop,
                worker: Some(worker),
                mapping_updates: Some(mapping_mailbox),
                helper_pid,
                mask_state_path: mask_state.clone(),
            });
            Ok(format!("XInput-Bridge gestartet. HIDMaestro-Treiberstatus: {driver_outcome}. Bitte den virtuellen Controller in Windows und anschließend im Spiel prüfen."))
        }
        Ok(Err(error)) => {
            stop.store(true, Ordering::SeqCst);
            let _ = worker.join();
            let shutdown = wait_for_helper_exit(helper_pid, 12);
            if let Err(shutdown_error) = shutdown {
                retain_helper_session(state, helper_pid, &mask_state);
                return Err(format!("{error} Helper-Ende nicht bestätigt: {shutdown_error}"));
            }
            Err(error)
        }
        Err(error) => {
            stop.store(true, Ordering::SeqCst);
            let _ = worker.join();
            let shutdown = wait_for_helper_exit(helper_pid, 12);
            let detail = match shutdown {
                Ok(()) => String::new(),
                Err(shutdown_error) => {
                    retain_helper_session(state, helper_pid, &mask_state);
                    format!(" Helper-Ende nicht bestätigt: {shutdown_error}")
                }
            };
            Err(format!("DualSense-Eingabedaten konnten nicht an XInput übertragen werden: {error}.{detail}"))
        }
    }
}

#[cfg(target_os = "windows")]
fn hidden_powershell_command() -> Result<std::process::Command, String> {
    use std::os::windows::process::CommandExt;

    // PowerShell is an implementation detail of the privileged helper
    // bootstrap and process checks. Never create a user-visible console for it.
    // The UAC consent prompt remains managed by Windows and is not suppressed.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new(powershell_executable()?);
    command.creation_flags(CREATE_NO_WINDOW);
    Ok(command)
}

#[cfg(target_os = "windows")]
fn powershell_executable() -> Result<std::path::PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;

    // Never derive an elevated executable path from SystemRoot/WINDIR
    // environment variables: a caller can override those before launching
    // Controller Hub and redirect the UAC elevation flow to an attacker binary.
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }

    let mut buffer = vec![0u16; 32_768];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        return Err("Der echte Windows-Systemordner konnte nicht sicher ermittelt werden.".into());
    }
    let system_directory = std::ffi::OsString::from_wide(&buffer[..length as usize]);
    let executable = std::path::PathBuf::from(system_directory)
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let canonical = std::fs::canonicalize(&executable).map_err(|error| {
        format!("Windows PowerShell wurde am echten Systempfad nicht gefunden: {error}")
    })?;
    if !canonical.is_file() {
        return Err(format!(
            "Windows PowerShell wurde am erwarteten Systempfad nicht gefunden: {}",
            canonical.display()
        ));
    }
    Ok(canonical)
}

#[cfg(target_os = "windows")]
#[derive(serde::Deserialize)]
struct ElevatedHelperCommandResult {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

#[cfg(target_os = "windows")]
fn quote_windows_argument(value: &str) -> String {
    let mut quoted = String::from("\"");
    let mut backslashes = 0usize;
    for character in value.chars() {
        match character {
            '\\' => backslashes += 1,
            '\"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('\"');
                backslashes = 0;
            }
            _ => {
                quoted.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                quoted.push(character);
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('\"');
    quoted
}

#[cfg(target_os = "windows")]
fn ps_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(target_os = "windows")]
fn run_elevated_helper_command(
    app: &tauri::AppHandle,
    arguments: &[String],
) -> Result<ElevatedHelperCommandResult, String> {
    use tauri::Manager;

    if arguments.is_empty() {
        return Err("Es wurde kein Helper-Befehl angegeben.".into());
    }
    wait_for_helper_processes_exit(12)?;
    let app_executable = std::env::current_exe()
        .map_err(|error| format!("Controller-Hub-Anwendungspfad konnte nicht ermittelt werden: {error}"))?;
    ensure_per_machine_install(&app_executable)?;
    let resource_dir = app.path().resource_dir().map_err(|error| error.to_string())?;
    let candidates = [
        resource_dir.join("controller-hub-xinput-helper.exe"),
        resource_dir.join("resources").join("controller-hub-xinput-helper.exe"),
    ];
    let source = candidates.iter().find(|candidate| candidate.is_file()).cloned()
        .ok_or_else(|| format!(
            "Der Controller-Hub-Helper fehlt. Geprüft: {}",
            candidates.iter().map(|candidate| candidate.display().to_string()).collect::<Vec<_>>().join("; ")
        ))?;

    let program_data = windows_program_data_dir()?;
    let root = program_data.join("ControllerHub");
    let runtime = root.join("HelperRuntime");
    let recovery = root.join("Recovery");
    let staged = runtime.join("controller-hub-xinput-helper.exe");
    let result_file = runtime.join("helper-command-result.json");
    let stdout_file = runtime.join("helper-command-stdout.txt");
    let stderr_file = runtime.join("helper-command-stderr.txt");

    let escaped_source = ps_single_quote(&source.to_string_lossy());
    let escaped_app = ps_single_quote(&app_executable.to_string_lossy());
    let escaped_runtime = ps_single_quote(&runtime.to_string_lossy());
    let escaped_recovery = ps_single_quote(&recovery.to_string_lossy());
    let escaped_staged = ps_single_quote(&staged.to_string_lossy());
    let escaped_result = ps_single_quote(&result_file.to_string_lossy());
    let escaped_stdout = ps_single_quote(&stdout_file.to_string_lossy());
    let escaped_stderr = ps_single_quote(&stderr_file.to_string_lossy());
    let ps_arguments = arguments.iter()
        .map(|argument| ps_single_quote(&quote_windows_argument(argument)))
        .collect::<Vec<_>>()
        .join(", ");

    let inner = r#"
$ErrorActionPreference = 'Stop'
$source = __SOURCE__
$app = __APP__
$runtime = __RUNTIME__
$recovery = __RECOVERY__
$staged = __STAGED__
$resultFile = __RESULT__
$stdoutFile = __STDOUT__
$stderrFile = __STDERR__
$arguments = @(__ARGUMENTS__)

function Assert-NoUntrustedDirectoryWriters([string]$path, [switch]$AllowCreateDirectories) {
    $acl = Get-Acl -LiteralPath $path
    $trustedWriters = @(
        'S-1-5-32-544',
        'S-1-5-18',
        'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    )
    $forbidden = [System.Security.AccessControl.FileSystemRights]::WriteData -bor
        [System.Security.AccessControl.FileSystemRights]::AppendData -bor
        [System.Security.AccessControl.FileSystemRights]::WriteAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::WriteExtendedAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::Delete -bor
        [System.Security.AccessControl.FileSystemRights]::DeleteSubdirectoriesAndFiles -bor
        [System.Security.AccessControl.FileSystemRights]::ChangePermissions -bor
        [System.Security.AccessControl.FileSystemRights]::TakeOwnership -bor
        [System.Security.AccessControl.FileSystemRights]::CreateFiles -bor
        [System.Security.AccessControl.FileSystemRights]::CreateDirectories

    # ProgramData may legitimately allow ordinary users to create a child directory.
    # That does not let them modify or delete an existing ControllerHub directory:
    # a pre-created path is independently rejected unless its owner and protected ACL
    # are trusted. Permit only this one parent-directory right; all other write rights
    # remain forbidden, including DeleteSubdirectoriesAndFiles and ChangePermissions.
    if ($AllowCreateDirectories) {
        $forbidden = $forbidden -band (-bnot [int][System.Security.AccessControl.FileSystemRights]::CreateDirectories)
    }

    foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
        $sid = $rule.IdentityReference.Value
        # ProgramData commonly grants CREATOR OWNER FullControl on children.
        # This is safe only when the ACE is inherit-only: the elevated creator of
        # the new ControllerHub directory is Administrators, not an untrusted user.
        $trustedCreatorOwner = $sid -eq 'S-1-3-0' -and
            (($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -ne 0)
        # Windows ProgramData can expose this exact Users ACE (GENERIC_WRITE
        # mapped to 0x116) on the parent directory. It permits ordinary
        # ProgramData entry creation, but is accepted only for the canonical
        # CommonApplicationData parent check; protected child directories are
        # always checked without this exception.
        $isDefaultProgramDataUsersAce = $AllowCreateDirectories -and
            $sid -eq 'S-1-5-32-545' -and
            [int]$rule.FileSystemRights -eq 278 -and
            $rule.InheritanceFlags -eq [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -and
            $rule.PropagationFlags -eq [System.Security.AccessControl.PropagationFlags]::None -and
            [string]::Equals(
                [System.IO.Path]::GetFullPath($path).TrimEnd('\'),
                [System.IO.Path]::GetFullPath([Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)).TrimEnd('\'),
                [System.StringComparison]::OrdinalIgnoreCase)
        if ($rule.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow -and
            $sid -notin $trustedWriters -and
            -not $trustedCreatorOwner -and
            -not $isDefaultProgramDataUsersAce -and
            (($rule.FileSystemRights -band $forbidden) -ne 0)) {
            throw "Protected directory has an untrusted write-capable ACE: $path ($sid; rights=$($rule.FileSystemRights); mask=$([int]$rule.FileSystemRights); inherited=$($rule.IsInherited); inheritance=$($rule.InheritanceFlags); propagation=$($rule.PropagationFlags))"
        }
    }
}

function Assert-TrustedDirectoryParent([string]$path) {
    $parent = Split-Path -Parent $path
    if ([string]::IsNullOrWhiteSpace($parent)) {
        throw "Protected directory has no verifiable parent: $path"
    }
    $parentItem = Get-Item -LiteralPath $parent -Force
    if (($parentItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Protected directory parent must not be a junction or symbolic link: $parent"
    }
    $parentAcl = Get-Acl -LiteralPath $parent
    $parentOwner = $parentAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    if ($parentOwner -notin @(
        'S-1-5-32-544',
        'S-1-5-18',
        'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    )) {
        throw "Protected directory parent has an untrusted owner: $parent"
    }
    Assert-NoUntrustedDirectoryWriters $parent -AllowCreateDirectories
}

function Protect-Directory([string]$path) {
    if (Test-Path -LiteralPath $path) {
        $item = Get-Item -LiteralPath $path -Force
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Protected directory must not be a junction or symbolic link: $path"
        }
        $existingAcl = Get-Acl -LiteralPath $path
        $existingOwner = $existingAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
        if ($existingOwner -ne 'S-1-5-32-544' -or -not $existingAcl.AreAccessRulesProtected) {
            throw "Existing protected directory has an untrusted owner or ACL: $path"
        }
        # Do not rewrite an existing protected ACL until its current effective
        # write surface has been checked. Otherwise an untrusted writer could
        # race the ACL replacement while the directory is still writable.
        Assert-NoUntrustedDirectoryWriters $path
        # Existing directories with any untrusted write-capable ACE are rejected
        # before ACL changes. We do not normalize a potentially attacker-writable
        # directory in place because a concurrent writer could race that change.
        # Recovery files are independently owner/ACL checked before use.
    } else {
        [System.IO.Directory]::CreateDirectory($path) | Out-Null
        $created = Get-Item -LiteralPath $path -Force
        if (($created.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "New protected directory unexpectedly resolved to a reparse point: $path"
        }
        $createdAcl = Get-Acl -LiteralPath $path
        $createdOwner = $createdAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
        if ($createdOwner -ne 'S-1-5-32-544') {
            throw "New protected directory has an untrusted owner: $path"
        }
        Assert-NoUntrustedDirectoryWriters $path
    }
    $acl = New-Object System.Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    $admins = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')
    $system = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')
    $users = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-545')
    $inherit = [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit
    $acl.SetOwner($admins)
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($admins, [System.Security.AccessControl.FileSystemRights]::FullControl, $inherit, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($system, [System.Security.AccessControl.FileSystemRights]::FullControl, $inherit, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($users, [System.Security.AccessControl.FileSystemRights]::ReadAndExecute, $inherit, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $path -AclObject $acl
    $verified = Get-Item -LiteralPath $path -Force
    $verifiedAcl = Get-Acl -LiteralPath $path
    $verifiedOwner = $verifiedAcl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    if (($verified.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0 -or
        $verifiedOwner -ne 'S-1-5-32-544' -or
        -not $verifiedAcl.AreAccessRulesProtected) {
        throw "Protected directory failed its post-ACL owner/reparse validation: $path"
    }
    Assert-NoUntrustedDirectoryWriters $path
}

function Assert-NotReparseFile([string]$path) {
    if (Test-Path -LiteralPath $path) {
        $item = Get-Item -LiteralPath $path -Force
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Protected file must not be a junction or symbolic link: $path"
        }
    }
}

function Normalize-WindowsPath([string]$path) {
    $fullPath = [System.IO.Path]::GetFullPath($path)
    if ($fullPath.StartsWith('\\?\UNC\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return '\\' + $fullPath.Substring(8)
    }
    if ($fullPath.StartsWith('\\?\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return $fullPath.Substring(4)
    }
    return $fullPath
}

function Open-TrustedSourcePath([string]$path, [string]$appPath) {
    $fullPath = Normalize-WindowsPath $path
    $fullAppPath = Normalize-WindowsPath $appPath
    if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf) -or
        -not (Test-Path -LiteralPath $fullAppPath -PathType Leaf)) {
        throw 'Bundled helper source or installed application is missing.'
    }

    $roots = @(
        [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles),
        [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
    ) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } |
        ForEach-Object { (Normalize-WindowsPath $_).TrimEnd('\\', '/') } |
        Select-Object -Unique
    $root = $null
    foreach ($candidate in $roots) {
        $prefix = $candidate.TrimEnd('\\', '/') + [System.IO.Path]::DirectorySeparatorChar
        if ($fullPath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) -and
            $fullAppPath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            $root = $candidate
            break
        }
    }
    if ($null -eq $root) {
        throw 'Bundled helper source is not under the same known Program Files root as Controller Hub.'
    }

    $trustedWriters = @('S-1-5-32-544', 'S-1-5-18', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
    $forbidden = [System.Security.AccessControl.FileSystemRights]::WriteData -bor
        [System.Security.AccessControl.FileSystemRights]::AppendData -bor
        [System.Security.AccessControl.FileSystemRights]::WriteAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::WriteExtendedAttributes -bor
        [System.Security.AccessControl.FileSystemRights]::ChangePermissions -bor
        [System.Security.AccessControl.FileSystemRights]::TakeOwnership -bor
        [System.Security.AccessControl.FileSystemRights]::Delete -bor
        [System.Security.AccessControl.FileSystemRights]::DeleteSubdirectoriesAndFiles -bor
        [System.Security.AccessControl.FileSystemRights]::CreateFiles -bor
        [System.Security.AccessControl.FileSystemRights]::CreateDirectories

    # Open first and deny write/delete sharing. The same pinned stream is used
    # for the staged copy, so validation and copying cannot observe different
    # source-file contents.
    $sourceGuard = [System.IO.File]::Open(
        $fullPath, [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    try {
        foreach ($candidatePath in @($fullPath, $fullAppPath)) {
            $currentPath = $candidatePath
            while ($true) {
                $item = Get-Item -LiteralPath $currentPath -Force
                if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                    throw "Trusted install path contains a junction or symbolic link: $currentPath"
                }
                $acl = Get-Acl -LiteralPath $currentPath
                $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
                if ($trustedWriters -notcontains $owner) {
                    throw "Trusted install path has an untrusted owner: $currentPath ($owner)"
                }
                foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
                    if ($rule.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow -and
                        (($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -eq 0) -and
                        $trustedWriters -notcontains $rule.IdentityReference.Value -and
                        (($rule.FileSystemRights -band $forbidden) -ne 0)) {
                        throw "Trusted install path is writable by an untrusted user: $currentPath"
                    }
                }
                if ([string]::Equals(
                    (Normalize-WindowsPath $currentPath).TrimEnd('\\', '/'),
                    $root,
                    [System.StringComparison]::OrdinalIgnoreCase)) { break }
                $parent = Split-Path -Parent $currentPath
                if ([string]::IsNullOrWhiteSpace($parent) -or $parent -eq $currentPath) {
                    throw 'Could not validate the complete trusted install path.'
                }
                $currentPath = $parent
            }
        }
        # Recheck the source path after opening it; the stream remains pinned
        # and denies write/delete sharing until the elevated launch completes.
        $sourceItem = Get-Item -LiteralPath $fullPath -Force
        if (($sourceItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 'Bundled helper source became a reparse point during validation.'
        }
        return $sourceGuard
    } catch {
        $sourceGuard.Dispose()
        throw
    }
}


function Protect-File([string]$path) {
    $acl = New-Object System.Security.AccessControl.FileSecurity
    $acl.SetAccessRuleProtection($true, $false)
    $admins = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')
    $system = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')
    $users = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-545')
    $acl.SetOwner($admins)
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($admins, [System.Security.AccessControl.FileSystemRights]::FullControl, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($system, [System.Security.AccessControl.FileSystemRights]::FullControl, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($users, [System.Security.AccessControl.FileSystemRights]::Read, [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $path -AclObject $acl
}

$sourceGuard = Open-TrustedSourcePath $source $app
$root = Split-Path -Parent $runtime
Assert-TrustedDirectoryParent $root
Protect-Directory $root
Protect-Directory $runtime
Protect-Directory $recovery
Assert-NotReparseFile $source
Assert-NotReparseFile $staged
Assert-NotReparseFile $resultFile
Assert-NotReparseFile $stdoutFile
Assert-NotReparseFile $stderrFile
foreach ($path in @($resultFile, $stdoutFile, $stderrFile, $staged)) {
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }
}

$sourceGuard.Position = 0
$stagedWriter = [System.IO.File]::Open(
    $staged, [System.IO.FileMode]::CreateNew,
    [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
try { $sourceGuard.CopyTo($stagedWriter) } finally { $stagedWriter.Dispose() }
Protect-File $staged
# Hold a read-only, no-write/no-delete handle from the final hash check through
# process creation. The protected runtime ACL is the primary boundary; this
# handle closes the remaining staged-image replacement window.
$stagedGuard = [System.IO.File]::Open(
    $staged,
    [System.IO.FileMode]::Open,
    [System.IO.FileAccess]::Read,
    [System.IO.FileShare]::Read)
try {
    $sourceHash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    $stagedHash = (Get-FileHash -LiteralPath $staged -Algorithm SHA256).Hash
    if ($sourceHash -ne $stagedHash) { throw 'Elevated helper staging hash mismatch.' }

    $helperProcess = Start-Process -FilePath $staged -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru -RedirectStandardOutput $stdoutFile -RedirectStandardError $stderrFile
}
finally {
    $stagedGuard.Dispose()
    $sourceGuard.Dispose()
}
$utf8Strict = [System.Text.UTF8Encoding]::new($false, $true)
$helperStdout = if (Test-Path -LiteralPath $stdoutFile) { [System.IO.File]::ReadAllText($stdoutFile, $utf8Strict) } else { '' }
$helperStderr = if (Test-Path -LiteralPath $stderrFile) { [System.IO.File]::ReadAllText($stderrFile, $utf8Strict) } else { '' }
$record = [ordered]@{ exit_code = $helperProcess.ExitCode; stdout = $helperStdout; stderr = $helperStderr }
$json = ConvertTo-Json -InputObject $record -Compress -Depth 3
Protect-File $stdoutFile
Protect-File $stderrFile
[System.IO.File]::WriteAllText($resultFile, $json, [System.Text.UTF8Encoding]::new($false))
Protect-File $resultFile
"#;
    let inner = inner
        .replace("__SOURCE__", &escaped_source)
        .replace("__RUNTIME__", &escaped_runtime)
        .replace("__RECOVERY__", &escaped_recovery)
        .replace("__STAGED__", &escaped_staged)
        .replace("__RESULT__", &escaped_result)
        .replace("__STDOUT__", &escaped_stdout)
        .replace("__STDERR__", &escaped_stderr)
        .replace("__ARGUMENTS__", &ps_arguments);

    let escaped_result = result_file.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'; try {{ [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); $inner = @'\n{inner}\n'@; $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($inner)); $adminShell = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand',$encoded) -WindowStyle Hidden -Verb RunAs -Wait -PassThru; if ($adminShell.ExitCode -ne 0) {{ throw ('Elevated helper command failed with exit code ' + $adminShell.ExitCode) }} }} catch {{ [Console]::Error.WriteLine('START_ERROR: ' + $_.Exception.Message); exit 23 }}"
    );

    let output = hidden_powershell_command()?
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("Windows-UAC konnte nicht gestartet werden: {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            "Die Administratorfreigabe wurde abgebrochen oder der Helper konnte nicht gestartet werden.".into()
        } else {
            format!("Erhöhter Helper konnte nicht gestartet werden: {detail}")
        });
    }
    // Read the UTF-8 result file directly. Do not pipe JSON through the
    // unelevated PowerShell process: Windows PowerShell may transcode native
    // stdout using the active console code page and corrupt non-ASCII text.
    let result_bytes = std::fs::read(&result_file)
        .map_err(|error| format!("Ergebnisdatei des erhöhten Helpers konnte nicht gelesen werden: {error}"))?;
    serde_json::from_slice(&result_bytes).map_err(|error| {
        format!(
            "Ergebnis des erhöhten Helpers ist ungültig: {error}. stderr={}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[cfg(target_os = "windows")]
fn process_query(script: &str, process_label: &str) -> Result<bool, String> {
    let output = hidden_powershell_command()?
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|error| format!("{process_label}-Status konnte nicht geprüft werden: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!("{process_label}-Status ist unbekannt. PowerShell-Abfrage fehlgeschlagen; sicherheitsrelevante Aktion wurde blockiert.")),
    }
}

#[cfg(target_os = "windows")]
fn helper_process_exists() -> Result<bool, String> {
    process_query(
        "$p = @(Get-Process -Name controller-hub-xinput-helper -ErrorAction SilentlyContinue); if ($p.Count -gt 0) { exit 0 } else { exit 1 }",
        "XInput-Helfer",
    )
}

#[cfg(target_os = "windows")]
fn wait_for_helper_processes_exit(timeout_seconds: u32) -> Result<(), String> {
    let script = format!(
        "$p = @(Get-Process -Name controller-hub-xinput-helper -ErrorAction SilentlyContinue); if ($p.Count -gt 0) {{ $ids = @($p | ForEach-Object {{ $_.Id }}); Wait-Process -Id $ids -Timeout {timeout_seconds} -ErrorAction SilentlyContinue }}; if (@(Get-Process -Name controller-hub-xinput-helper -ErrorAction SilentlyContinue).Count -gt 0) {{ exit 1 }} else {{ exit 0 }}"
    );
    let output = hidden_powershell_command()?
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("Helper-Prozessstatus konnte nicht abgewartet werden: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(()),
        Some(1) => Err("Der vorherige XInput-Helper läuft noch. Die HidHide-Wiederherstellung wurde aus Sicherheitsgründen nicht parallel gestartet.".into()),
        _ => Err("Der Prozessstatus des vorherigen XInput-Helpers ist unbekannt; die Wiederherstellung wurde blockiert.".into()),
    }
}

#[cfg(target_os = "windows")]
fn helper_pid_running(pid: u32) -> Result<bool, String> {
    // A PID can be reused after a crash. Confirm both the PID and executable
    // identity before treating a process as our still-running elevated helper.
    process_query(
        &format!("$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($null -ne $p -and $p.ProcessName -eq 'controller-hub-xinput-helper') {{ exit 0 }} else {{ exit 1 }}"),
        "Zugeordneter XInput-Helfer",
    )
}

#[cfg(not(target_os = "windows"))]
fn helper_process_exists() -> Result<bool, String> { Ok(false) }

#[cfg(target_os = "windows")]
fn read_pipe_line(
    reader: &mut std::fs::File,
    timeout: std::time::Duration,
) -> Result<String, String> {
    use std::{io::Read, os::windows::io::AsRawHandle, time::Instant};

    #[link(name = "kernel32")]
    extern "system" {
        fn PeekNamedPipe(
            pipe: *mut std::ffi::c_void,
            buffer: *mut std::ffi::c_void,
            buffer_size: u32,
            bytes_read: *mut u32,
            total_available: *mut u32,
            bytes_left_this_message: *mut u32,
        ) -> i32;
    }

    let deadline = Instant::now() + timeout;
    let mut response = Vec::with_capacity(64);
    loop {
        let mut available = 0u32;
        let success = unsafe {
            PeekNamedPipe(
                reader.as_raw_handle() as *mut std::ffi::c_void,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if success == 0 {
            return Err(format!("Named-Pipe-Status konnte nicht gelesen werden: {}", std::io::Error::last_os_error()));
        }
        if available > 0 {
            let mut byte = [0u8; 1];
            reader.read_exact(&mut byte).map_err(|error| error.to_string())?;
            if byte[0] == b'\n' {
                return Ok(String::from_utf8_lossy(&response).trim().to_string());
            }
            if response.len() >= 2048 {
                return Err("Ungültige Rückmeldung vom XInput-Helfer.".into());
            }
            response.push(byte[0]);
        } else if Instant::now() >= deadline {
            return Err("Zeitüberschreitung beim Warten auf die Rückmeldung des XInput-Helfers.".into());
        } else {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(target_os = "windows")]
fn wait_for_helper_exit(pid: u32, timeout_seconds: u32) -> Result<(), String> {
    let script = format!(
        "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($null -ne $p -and $p.ProcessName -eq 'controller-hub-xinput-helper') {{ Wait-Process -Id {pid} -Timeout {timeout_seconds} -ErrorAction SilentlyContinue }}; $p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($null -ne $p -and $p.ProcessName -eq 'controller-hub-xinput-helper') {{ exit 1 }} else {{ exit 0 }}"
    );
    let result = hidden_powershell_command()?
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|error| format!("Helper-Prozessstatus konnte nicht geprüft werden: {error}"))?;
    match result.status.code() {
        Some(0) => Ok(()),
        Some(1) => Err("Der XInput-Helfer hat sein Prozessende nicht innerhalb des Zeitlimits bestätigt.".into()),
        _ => Err("Der Prozessstatus des XInput-Helfers ist unbekannt; das Ende konnte nicht bestätigt werden.".into()),
    }
}

#[cfg(target_os = "windows")]
fn stream_dualsense(
    mut pipe: std::fs::File,
    controller: ControllerService,
    stop: Arc<AtomicBool>,
    mapping_updates: ProfileMappingMailbox,
    ready: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    use std::{io::Write, time::Duration};

    let mut ready_sender = Some(ready);
    let mut last_report: Option<[u8; 64]> = None;
    let mut last_seen_report_at: Option<std::time::Instant> = None;
    let mut last_forward_at: Option<std::time::Instant> = None;
    let mut neutral_sent = false;
    let first_report_deadline = std::time::Instant::now() + Duration::from_secs(4);

    'stream: while !stop.load(Ordering::SeqCst) {
        if let Some((generation, mapping)) = mapping_updates.take_latest() {
            if let Err(error) = pipe.write_all(&mapping.control_frame(generation)) {
                crate::diagnostics::record_async("xinput_bridge", &format!("profile_update_pipe_failed: {error}"));
                mapping_updates.fail(format!("Profilkonfiguration konnte nicht geschrieben werden: {error}"));
                if let Some(sender) = ready_sender.take() {
                    let _ = sender.send(Err(format!("Profilaktualisierung konnte nicht an den XInput-Helper übertragen werden: {error}")));
                }
                break 'stream;
            }
        }
        if let Err(error) = poll_helper_rumble(&mut pipe, &controller, &mapping_updates) {
            crate::diagnostics::record_async("xinput_bridge", &format!("helper_rumble_pipe_failed: {error}"));
            mapping_updates.fail(format!("Helper-Rückkanal ausgefallen: {error}"));
            if let Some(sender) = ready_sender.take() {
                let _ = sender.send(Err(format!("Rumble-Rückkanal des XInput-Helfers ist ausgefallen: {error}")));
            }
            break;
        }

        // Wake immediately when the HID worker publishes a new report. The
        // bounded wait is only for bridge heartbeat and shutdown supervision;
        // it is not part of the controller input cadence.
        match controller.wait_for_input_report_with_age(
            last_seen_report_at,
            Duration::from_millis(8),
        ) {
            Some((report, report_age_us, received_at)) => {
                last_seen_report_at = Some(received_at);
                let now = std::time::Instant::now();
                let changed = last_report != Some(report);
                let heartbeat_due = last_forward_at
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(500));
                if changed || heartbeat_due {
                    let write_started = std::time::Instant::now();
                    if pipe.write_all(&report).is_err() {
                        if let Some(sender) = ready_sender.take() {
                            let _ = sender.send(Err("Die Verbindung zum XInput-Helfer wurde getrennt.".into()));
                        }
                        break;
                    }
                    let write_us = write_started.elapsed().as_micros().min(u64::MAX as u128) as u64;
                    controller.record_output_forward(report_age_us, write_us);
                    last_report = Some(report);
                    last_forward_at = Some(now);
                }
                neutral_sent = false;
                if let Some(sender) = ready_sender.take() {
                    let _ = sender.send(Ok(()));
                }
            }
            None => {
                let now = std::time::Instant::now();
                let heartbeat_due = last_forward_at
                    .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(500));
                if !neutral_sent || heartbeat_due {
                    let mut neutral = [0u8; 64];
                    neutral[0] = 0x01;
                    neutral[1..5].fill(128);
                    neutral[8] = 0x08;
                    if pipe.write_all(&neutral).is_err() {
                        break;
                    }
                    neutral_sent = true;
                    last_report = None;
                    last_forward_at = Some(now);
                }
                if ready_sender.is_some() && now >= first_report_deadline {
                    if let Some(sender) = ready_sender.take() {
                        let _ = sender.send(Err(
                            "Der DualSense hat innerhalb von vier Sekunden keine USB-Eingabedaten geliefert.".into()
                        ));
                    }
                    break;
                }
            }
        }
    }

    let mut neutral = [0u8; 64];
    neutral[0] = 0x01;
    neutral[1..5].fill(128);
    neutral[8] = 0x08;
    let _ = pipe.write_all(&neutral);
    let _ = controller.forward_game_rumble(0, 0);
    mapping_updates.fail("XInput-Stream wurde beendet, bevor die Profiländerung bestätigt wurde.".into());
}

fn parse_helper_rumble_line(line: &str) -> Option<(u8, u8)> {
    let mut parts = line.trim().split(':');
    if parts.next()? != "RUMBLE" { return None; }
    let left = parts.next()?.parse().ok()?;
    let right = parts.next()?.parse().ok()?;
    if parts.next().is_some() { return None; }
    Some((left, right))
}

#[cfg(target_os = "windows")]
fn poll_helper_rumble(pipe: &mut std::fs::File, controller: &ControllerService, mapping_updates: &ProfileMappingMailbox) -> Result<(), String> {
    use std::{io::Read, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn PeekNamedPipe(
            pipe: *mut std::ffi::c_void,
            buffer: *mut std::ffi::c_void,
            buffer_size: u32,
            bytes_read: *mut u32,
            total_available: *mut u32,
            bytes_left_this_message: *mut u32,
        ) -> i32;
    }

    let mut peek = [0u8; 64];
    let mut bytes_read = 0u32;
    let mut total_available = 0u32;
    let success = unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle() as *mut std::ffi::c_void,
            peek.as_mut_ptr() as *mut std::ffi::c_void,
            peek.len() as u32,
            &mut bytes_read,
            &mut total_available,
            std::ptr::null_mut(),
        )
    };
    if success == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let available = (bytes_read as usize).min(peek.len());
    let Some(newline) = peek[..available].iter().position(|byte| *byte == b'\n') else {
        return Ok(());
    };
    let mut line = vec![0u8; newline + 1];
    pipe.read_exact(&mut line).map_err(|error| error.to_string())?;
    let response = String::from_utf8_lossy(&line);
    if let Some((left, right)) = parse_helper_rumble_line(&response) {
        controller.forward_game_rumble(left, right)?;
    } else if let Some(generation) = response.trim().strip_prefix("CONFIG_APPLIED:")
        .and_then(|value| value.parse::<u64>().ok())
    {
        mapping_updates.acknowledge(generation);
    } else if response.trim().starts_with("ERROR:") {
        return Err(format!("XInput-Helper meldet einen Konfigurationsfehler: {}", response.trim()));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn poll_helper_rumble(_pipe: &mut std::fs::File, _controller: &ControllerService, _mapping_updates: &ProfileMappingMailbox) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn install_driver(app: tauri::AppHandle) -> Result<String, String> {
    let app_executable = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .to_string_lossy()
        .into_owned();
    let result = run_elevated_helper_command(&app, &["--install-driver".into(), app_executable])?;
    if result.exit_code != 0 {
        let detail = if result.stderr.trim().is_empty() {
            result.stdout.trim().to_string()
        } else {
            result.stderr.trim().to_string()
        };
        return Err(if detail.is_empty() {
            format!("HIDMaestro-Treiberinstallation fehlgeschlagen (Exitcode {}).", result.exit_code)
        } else {
            format!("HIDMaestro-Treiberinstallation fehlgeschlagen: {detail}")
        });
    }
    let detail = result.stdout.trim().to_string();
    Ok(if detail.is_empty() {
        "HIDMaestro-Treiberinstallation wurde erfolgreich abgeschlossen.".into()
    } else {
        format!("HIDMaestro-Treiberinstallation erfolgreich: {detail}")
    })
}

#[cfg(target_os = "windows")]
pub fn install_hidhide(app: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;

    let resource_dir = app.path().resource_dir().map_err(|error| error.to_string())?;
    let candidates = [
        resource_dir.join("resources").join("HidHide_1.5.230_x64.exe"),
        resource_dir.join("HidHide_1.5.230_x64.exe"),
    ];
    let installer = candidates.iter().find(|path| path.is_file()).cloned()
        .ok_or_else(|| format!(
            "Der mitgelieferte HidHide-Installer fehlt. Geprüft: {}",
            candidates.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join("; ")
        ))?;

    let result = run_elevated_helper_command(
        &app,
        &[
            "--install-hidhide".into(),
            installer.to_string_lossy().into_owned(),
            std::env::current_exe()
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .into_owned(),
        ],
    )?;
    let detail = result.stdout.trim().to_string();
    if result.exit_code == 3010 || result.exit_code == 1641 {
        return Ok(if detail.is_empty() {
            "HidHide wurde installiert. Windows muss neu gestartet werden, bevor der Controller-Kompatibilitätsmodus verwendet werden kann.".into()
        } else {
            detail
        });
    }
    if result.exit_code != 0 {
        let error = result.stderr.trim().to_string();
        return Err(if error.is_empty() {
            format!("HidHide-Installation fehlgeschlagen oder UAC wurde abgebrochen (Exitcode {}).", result.exit_code)
        } else {
            format!("HidHide-Installation fehlgeschlagen: {error}")
        });
    }
    Ok(if detail.is_empty() {
        "HidHide wurde installiert und der Treiberstatus erfolgreich geprüft.".into()
    } else {
        detail
    })
}

#[cfg(not(target_os = "windows"))]
pub fn install_hidhide(_app: tauri::AppHandle) -> Result<String, String> {
    Err("Die HidHide-Treiberinstallation ist nur unter Windows verfügbar.".into())
}

#[cfg(not(target_os = "windows"))]
pub fn install_driver(_app: tauri::AppHandle) -> Result<String, String> {
    Err("Die HIDMaestro-Treiberinstallation ist nur unter Windows verfügbar.".into())
}

#[cfg(target_os = "windows")]
pub fn uninstall(
    app: tauri::AppHandle,
    state: &VirtualOutputState,
) -> Result<(), String> {
    use tauri::Manager;

    let resource_dir = app.path().resource_dir().map_err(|error| error.to_string())?;
    let candidates = [
        resource_dir.join("HIDMaestroUninstall.exe"),
        resource_dir.join("resources").join("HIDMaestroUninstall.exe"),
    ];
    let uninstaller = candidates.iter().find(|candidate| candidate.is_file())
        .cloned()
        .ok_or_else(|| format!(
            "Der HIDMaestro-Uninstaller wurde an keinem erwarteten Speicherort gefunden. Geprüft: {}",
            candidates.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join("; ")
        ))?;

    state.stop()?;
    let result = run_elevated_helper_command(
        &app,
        &[
            "--uninstall-driver".into(),
            uninstaller.to_string_lossy().into_owned(),
            std::env::current_exe()
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .into_owned(),
        ],
    )?;
    if result.exit_code != 0 {
        let detail = if result.stderr.trim().is_empty() {
            result.stdout.trim().to_string()
        } else {
            result.stderr.trim().to_string()
        };
        return Err(if detail.is_empty() {
            format!("HIDMaestro-Deinstallation fehlgeschlagen (Exitcode {}).", result.exit_code)
        } else {
            format!("HIDMaestro-Deinstallation fehlgeschlagen: {detail}")
        });
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn uninstall(
    _app: tauri::AppHandle,
    _state: &VirtualOutputState,
) -> Result<(), String> {
    Err("Die HIDMaestro-Treiberverwaltung ist nur unter Windows verfügbar.".into())
}

#[cfg(not(target_os = "windows"))]
pub fn start(
    _app: tauri::AppHandle,
    _controller: &ControllerService,
    _state: &VirtualOutputState,
    _profile: &crate::games::profile::GameProfile,
) -> Result<String, String> {
    Err("Der XInput-Kompatibilitätsmodus ist nur unter Windows verfügbar.".into())
}


#[cfg(all(test, target_os = "windows"))]
mod windows_command_line_tests {
    use super::quote_windows_argument;

    #[test]
    fn quotes_paths_with_spaces_for_start_process() {
        assert_eq!(
            quote_windows_argument(r"C:\Program Files\Controller Hub\app.exe"),
            r#""C:\Program Files\Controller Hub\app.exe""#
        );
    }

    #[test]
    fn doubles_trailing_backslashes_before_closing_quote() {
        assert_eq!(
            quote_windows_argument(r"C:\Program Files\Controller Hub\\"),
            "\"C:\\Program Files\\Controller Hub\\\\\\\\\""
        );
    }
}

#[cfg(all(test, target_os = "windows"))]
mod per_machine_install_tests {
    use super::ensure_per_machine_install;

    #[test]
    fn rejects_test_runner_outside_program_files() {
        let executable = std::env::current_exe().unwrap();
        assert!(ensure_per_machine_install(&executable).unwrap_err().contains("Per-Machine"));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_helper_rumble_line, retain_helper_session, validate_single_usb_dualsense,
        VirtualOutputState,
    };
    use crate::controller::model::{ConnectionType, ControllerState, DetectedController};

    fn test_device(product_id: u16, connection: ConnectionType) -> DetectedController {
        DetectedController {
            name: "DualSense".into(),
            model: "DualSense".into(),
            connection,
            transport: "USB".into(),
            vendor_id: 0x054c,
            product_id,
            interface_number: 0,
        }
    }

    #[test]
    fn compatibility_requires_exactly_one_supported_usb_dualsense() {
        let state = |devices| ControllerState { devices, input: None, last_error: None };
        assert!(validate_single_usb_dualsense(&state(vec![])).is_err());
        assert!(validate_single_usb_dualsense(&state(vec![
            test_device(0x0ce6, ConnectionType::Usb),
        ])).is_ok());
        assert!(validate_single_usb_dualsense(&state(vec![
            test_device(0x0ce6, ConnectionType::Usb),
            test_device(0x0df2, ConnectionType::Usb),
        ])).is_err());
        assert!(validate_single_usb_dualsense(&state(vec![
            test_device(0x0ce6, ConnectionType::Bluetooth),
        ])).is_err());
        assert!(validate_single_usb_dualsense(&state(vec![
            test_device(0x0001, ConnectionType::Usb),
        ])).is_err());
    }

    #[test]
    fn profile_mapping_uses_a_fixed_size_control_frame() {
        let mapping = super::ProfileMapping {
            left_deadzone: 0.20,
            right_deadzone: 0.30,
            invert_x: true,
            invert_y: false,
        };
        let frame = mapping.control_frame(7);
        assert_eq!(frame.len(), 64);
        assert_eq!(frame[0], 0x7f);
        assert!(std::str::from_utf8(&frame[1..]).unwrap().starts_with("CONFIG:7:0.200000:0.300000:1:0"));
    }

    #[test]
    fn helper_rumble_protocol_accepts_only_two_motor_values() {
        assert_eq!(parse_helper_rumble_line("RUMBLE:12:240\n"), Some((12, 240)));
        assert_eq!(parse_helper_rumble_line("RUMBLE:0:0"), Some((0, 0)));
        assert_eq!(parse_helper_rumble_line("RUMBLE:12"), None);
        assert_eq!(parse_helper_rumble_line("RUMBLE:12:999"), None);
        assert_eq!(parse_helper_rumble_line("OTHER:12:20"), None);
    }

    #[test]
    fn concurrent_lifecycle_operations_are_serialized() {
        use std::sync::{atomic::{AtomicUsize, Ordering}, Arc, Barrier};
        use std::thread;
        use std::time::Duration;

        let state = VirtualOutputState::default();
        let barrier = Arc::new(Barrier::new(6));
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let workers = (0..5).map(|_| {
            let state = state.clone();
            let barrier = Arc::clone(&barrier);
            let active = Arc::clone(&active);
            let maximum = Arc::clone(&maximum);
            thread::spawn(move || {
                barrier.wait();
                let _gate = state.lifecycle.lock().unwrap();
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                maximum.fetch_max(now, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(3));
                active.fetch_sub(1, Ordering::SeqCst);
            })
        }).collect::<Vec<_>>();
        barrier.wait();
        for worker in workers { worker.join().unwrap(); }
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
    }
    use std::{fs, path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

    fn recovery_path() -> PathBuf {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("controller-hub-hidhide-recovery-{nonce}.json"))
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn stale_session_is_not_released_while_recovery_record_exists() {
        let state = VirtualOutputState::default();
        let path = recovery_path();
        fs::write(&path, "{}").unwrap();

        retain_helper_session(&state, 1, &path);
        assert!(!state.is_running(), "a retained recovery-only session is not an active stream");
        assert!(state.stop().is_err(), "stop must not claim success while HidHide recovery remains pending");
        assert!(state.session.lock().unwrap().is_some(), "session ownership must be retained");

        fs::remove_file(&path).unwrap();
        assert!(state.stop().is_ok(), "session can be released after recovery is confirmed");
        assert!(state.session.lock().unwrap().is_none());
    }

    #[test]
    fn recovery_only_session_is_not_reported_as_running() {
        let state = VirtualOutputState::default();
        let path = recovery_path();
        fs::write(&path, "{}").unwrap();
        retain_helper_session(&state, 1, &path);

        assert!(!state.is_running());
        fs::remove_file(path).unwrap();
    }
}


#[cfg(all(test, target_os = "windows"))]
mod powershell_path_tests {
    use super::powershell_executable;

    #[test]
    fn elevated_powershell_path_is_resolved_from_windows_system_directory() {
        let path = powershell_executable().expect("Windows PowerShell should exist in the system directory");
        let normalized = path.to_string_lossy().to_ascii_lowercase();
        assert!(path.is_absolute());
        assert!(path.is_file());
        assert!(normalized.ends_with(r"\windowspowershell\v1.0\powershell.exe"));
        assert!(normalized.contains(r"\system32\") || normalized.contains(r"\syswow64\"));
    }
}
#[cfg(test)]
mod profile_mapping_mailbox_tests {
    use super::{ProfileMapping, ProfileMappingMailbox};
    use std::time::Duration;

    #[test]
    fn game_profile_is_serialized_into_the_helper_control_frame() {
        let profile = crate::games::profile::GameProfile {
            id: "mapping-test".into(),
            display_name: "Mapping Test".into(),
            executable_names: vec!["mapping-test.exe".into()],
            preferred_strategy: "compatibility".into(),
            deadzone_left: 0.125,
            deadzone_right: 0.25,
            invert_x: true,
            invert_y: false,
            audio_capture_enabled: false,
        };
        let mapping = ProfileMapping::from(&profile);
        let frame = mapping.control_frame(9);
        let payload = std::str::from_utf8(&frame[1..]).unwrap();

        assert_eq!(frame[0], 0x7f);
        assert!(payload.starts_with("CONFIG:9:0.125000:0.250000:1:0"));
        assert!(frame[1 + payload.find('\0').unwrap_or(payload.len())..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn profile_update_fails_closed_when_helper_session_is_unavailable() {
        let state = super::VirtualOutputState::default();
        let profile = crate::games::profile::default_profiles().remove(0);
        let error = state.update_profile(&profile).unwrap_err();
        assert!(error.contains("läuft nicht"));
    }

    #[test]
    fn invalid_profile_is_rejected_before_helper_mailbox_update() {
        let state = super::VirtualOutputState::default();
        let mut profile = crate::games::profile::default_profiles().remove(0);
        profile.deadzone_left = 1.0;
        assert!(state.update_profile(&profile).unwrap_err().contains("Deadzone"));
    }

    #[test]
    fn profile_update_waits_for_matching_helper_acknowledgement() {
        let mailbox = ProfileMappingMailbox::default();
        let generation = mailbox.publish(ProfileMapping {
            left_deadzone: 0.10,
            right_deadzone: 0.20,
            invert_x: false,
            invert_y: false,
        });
        mailbox.acknowledge(generation);
        assert!(mailbox.wait_for_acknowledgement(generation, Duration::from_millis(1)).is_ok());
    }

    #[test]
    fn profile_update_is_released_when_helper_stream_fails() {
        let mailbox = ProfileMappingMailbox::default();
        let generation = mailbox.publish(ProfileMapping {
            left_deadzone: 0.10,
            right_deadzone: 0.20,
            invert_x: false,
            invert_y: false,
        });
        mailbox.fail("simulated pipe failure".into());
        let error = mailbox.wait_for_acknowledgement(generation, Duration::from_millis(5)).unwrap_err();
        assert!(error.contains("simulated pipe failure"));
    }

    #[test]
    fn profile_update_times_out_without_helper_acknowledgement() {
        let mailbox = ProfileMappingMailbox::default();
        let generation = mailbox.publish(ProfileMapping {
            left_deadzone: 0.10,
            right_deadzone: 0.20,
            invert_x: false,
            invert_y: false,
        });
        assert!(mailbox.wait_for_acknowledgement(generation, Duration::from_millis(1)).is_err());
    }

    #[test]
    fn rapid_profile_updates_coalesce_to_the_latest_configuration() {
        let mailbox = ProfileMappingMailbox::default();
        let first = mailbox.publish(ProfileMapping {
            left_deadzone: 0.10,
            right_deadzone: 0.20,
            invert_x: false,
            invert_y: false,
        });
        let latest = ProfileMapping {
            left_deadzone: 0.31,
            right_deadzone: 0.42,
            invert_x: true,
            invert_y: false,
        };
        let newest = mailbox.publish(latest);

        assert!(newest > first);
        assert_eq!(mailbox.take_latest(), Some((newest, latest)));
        assert_eq!(mailbox.take_latest(), None);
    }
}

