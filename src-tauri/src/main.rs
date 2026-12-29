#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn relaunch_from_machine_install() -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let current = std::env::current_exe()
        .map_err(|error| format!("Laufender Programm-Pfad konnte nicht ermittelt werden: {error}"))?
        .canonicalize()
        .map_err(|error| format!("Laufender Programm-Pfad konnte nicht aufgelöst werden: {error}"))?;

    let program_files = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .ok_or_else(|| "Windows-ProgramFiles-Verzeichnis konnte nicht ermittelt werden.".to_string())?;
    let program_files = std::path::PathBuf::from(program_files)
        .canonicalize()
        .map_err(|error| format!("Windows-ProgramFiles-Verzeichnis konnte nicht aufgelöst werden: {error}"))?;

    let root_lower = program_files.to_string_lossy().trim_end_matches(|c| c == 92 as char || c == 47 as char).to_ascii_lowercase();
    let expected_product_dir = if env!("CARGO_PKG_VERSION").contains("-dev.") {
        "Controller Hub Dev"
    } else {
        "Controller Hub"
    };
    let expected_install_dir = program_files.join(expected_product_dir);
    let expected_install_lower = expected_install_dir.to_string_lossy().to_ascii_lowercase();
    let current_lower = current.to_string_lossy().to_ascii_lowercase();
    let expected_prefix = expected_install_lower.trim_end_matches(|c| c == 92 as char || c == 47 as char);
    if current_lower.starts_with(&(expected_prefix.to_string() + &(92 as char).to_string())) {
        return Ok(false);
    }

    let Some(file_name) = current.file_name() else {
        return Err("Dateiname der laufenden Controller-Hub-Anwendung fehlt.".into());
    };

    // Do not accept an arbitrary Program Files location as canonical. Stable
    // and Dev have separate product directories; a stale shortcut or a copy
    // from the other channel must be redirected to this build's own install.
    let candidate = expected_install_dir.join(file_name);
    if !candidate.is_file() {
        return Ok(false);
    }
    let candidate = candidate.canonicalize()
        .map_err(|error| format!("Per-Machine-Programmdatei konnte nicht aufgelöst werden: {error}"))?;
    let candidate_lower = candidate.to_string_lossy().to_ascii_lowercase();
    if !candidate_lower.starts_with(&(root_lower + &(92 as char).to_string())) {
        return Err("Die kanonische Controller-Hub-Installation liegt nicht unter Program Files.".into());
    }
    if current == candidate {
        return Ok(false);
    }
    let mut command = Command::new(&candidate);
    command.args(std::env::args_os().skip(1))
        .current_dir(candidate.parent().unwrap_or(&program_files))
        .creation_flags(CREATE_NO_WINDOW);
    command.spawn()
        .map_err(|error| format!("Per-Machine-Installation konnte nicht gestartet werden: {error}"))?;
    Ok(true)
}

fn main() {
    #[cfg(windows)]
    match relaunch_from_machine_install() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            // Do not silently continue into privileged controller operations
            // when the canonical installation path cannot be established.
            use std::ffi::OsStr;
            use std::os::windows::ffi::OsStrExt;
            #[link(name = "user32")]
            extern "system" {
                fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
            }
            let text = OsStr::new(&error).encode_wide().chain(Some(0)).collect::<Vec<_>>();
            let caption = OsStr::new("Controller Hub").encode_wide().chain(Some(0)).collect::<Vec<_>>();
            unsafe { MessageBoxW(0, text.as_ptr(), caption.as_ptr(), 0x10); }
            return;
        }
    }

    controller_hub_lib::run();
}
