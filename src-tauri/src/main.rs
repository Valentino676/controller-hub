#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn relaunch_from_machine_install() -> Result<bool, String> {
    // Source/debug launches are used by local development and must remain
    // runnable without a pre-existing Program Files installation. Elevated
    // helper entry points independently enforce the protected install identity.
    if cfg!(debug_assertions) {
        return Ok(false);
    }

    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    let current = std::env::current_exe()
        .map_err(|error| format!("Laufender Programm-Pfad konnte nicht ermittelt werden: {error}"))?
        .canonicalize()
        .map_err(|error| format!("Laufender Programm-Pfad konnte nicht aufgelöst werden: {error}"))?;

    // Resolve the machine install root through Windows Known Folders. Process
    // environment variables are inherited from the caller and are not a trust
    // source for locating an executable that will be relaunched.
    let program_files = controller_hub_lib::install_identity::windows_program_files_root()?
        .canonicalize()
        .map_err(|error| format!("Windows-ProgramFiles-Verzeichnis konnte nicht aufgelöst werden: {error}"))?;

    let expected = controller_hub_lib::install_identity::expected_executable_path(&program_files, VERSION);
    if expected.is_file() {
        let canonical_expected = expected.canonicalize()
            .map_err(|error| format!("Per-Machine-Programmdatei konnte nicht aufgelöst werden: {error}"))?;
        if !canonical_expected.is_file() {
            return Err("Die erwartete Per-Machine-Programmdatei ist keine reguläre Datei.".into());
        }
        if !controller_hub_lib::install_identity::is_expected_install_executable(
            &canonical_expected,
            std::slice::from_ref(&program_files),
            VERSION,
        ) {
            return Err("Die kanonische Programmdatei stimmt nicht mit der erwarteten Stable-/Dev-Installation überein.".into());
        }
        if controller_hub_lib::install_identity::is_expected_install_executable(
            &current,
            std::slice::from_ref(&program_files),
            VERSION,
        ) {
            return Ok(false);
        }

        let mut command = Command::new(&canonical_expected);
        command.args(std::env::args_os().skip(1))
            .current_dir(canonical_expected.parent().unwrap_or(&program_files))
            .creation_flags(CREATE_NO_WINDOW);
        command.spawn()
            .map_err(|error| format!("Per-Machine-Installation konnte nicht gestartet werden: {error}"))?;
        return Ok(true);
    }

    Err(format!(
        "Die erwartete {}-Per-Machine-Installation wurde nicht gefunden. Die Anwendung wird aus Sicherheitsgründen nicht aus einem anderen Installationskanal oder einem beliebigen Pfad gestartet.",
        controller_hub_lib::install_identity::product_directory_for_version(VERSION)
    ))
}

fn main() {
    #[cfg(windows)]
    match relaunch_from_machine_install() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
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
