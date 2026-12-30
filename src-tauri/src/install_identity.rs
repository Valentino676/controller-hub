//! Shared, compile-time install identity for the Stable and Dev channels.
//!
//! The product directory and executable name are part of the install identity;
//! being somewhere below Program Files is not sufficient.

use std::path::{Path, PathBuf};

pub const APP_EXECUTABLE_NAME: &str = "Controller Hub.exe";

pub fn product_directory_for_version(version: &str) -> &'static str {
    if version.contains("-dev.") {
        "Controller Hub Dev"
    } else {
        "Controller Hub"
    }
}

pub fn expected_executable_path(program_files: &Path, version: &str) -> PathBuf {
    program_files
        .join(product_directory_for_version(version))
        .join(APP_EXECUTABLE_NAME)
}

fn normalized_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

pub fn is_expected_install_executable(
    executable: &Path,
    program_files_roots: &[PathBuf],
    version: &str,
) -> bool {
    let actual = normalized_path(executable);
    let expected_suffix = format!("\\{}", APP_EXECUTABLE_NAME.to_ascii_lowercase());
    if !actual.ends_with(&expected_suffix) {
        return false;
    }
    program_files_roots.iter().any(|root| {
        normalized_path(&expected_executable_path(root, version)) == actual
    })
}

#[cfg(windows)]
pub fn windows_program_files_root() -> Result<PathBuf, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // FOLDERID_ProgramFiles. Unlike ProgramFiles/ProgramW6432 environment
    // variables, SHGetKnownFolderPath resolves the OS-managed machine folder.
    const FOLDERID_PROGRAM_FILES: Guid = Guid {
        data1: 0x905E63B6,
        data2: 0xC1BF,
        data3: 0x494E,
        data4: [0xB2, 0x9C, 0x65, 0xB7, 0x32, 0xD3, 0xD2, 0x1A],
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
    let result = unsafe { SHGetKnownFolderPath(&FOLDERID_PROGRAM_FILES, 0, 0, &mut raw_path) };
    if result < 0 || raw_path.is_null() {
        return Err(format!(
            "Windows-ProgramFiles-Known-Folder konnte nicht ermittelt werden (HRESULT 0x{:08X}).",
            result as u32
        ));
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
    let path = PathBuf::from(path);
    if !path.is_dir() {
        return Err("Windows-ProgramFiles-Known-Folder ist kein vorhandenes Verzeichnis.".into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{expected_executable_path, is_expected_install_executable, product_directory_for_version};
    use std::path::PathBuf;

    #[test]
    fn stable_and_dev_use_distinct_product_directories() {
        assert_eq!(product_directory_for_version("1.0.0"), "Controller Hub");
        assert_eq!(product_directory_for_version("0.3.1-dev.1"), "Controller Hub Dev");
    }

    #[test]
    fn expected_executable_path_uses_the_installer_executable_name() {
        let roots = vec![PathBuf::from(r"C:\Program Files")];
        let expected = expected_executable_path(&roots[0], "0.3.1-dev.1");
        assert!(is_expected_install_executable(&expected, &roots, "0.3.1-dev.1"));
    }

    #[test]
    fn accepts_only_the_exact_channel_executable_path() {
        let roots = vec![PathBuf::from(r"C:\Program Files")];
        assert!(is_expected_install_executable(
            &PathBuf::from(r"c:\program files\controller hub dev\controller hub.exe"),
            &roots,
            "0.3.1-dev.1",
        ));
        assert!(!is_expected_install_executable(
            &PathBuf::from(r"C:\Program Files\Controller Hub\Controller Hub.exe"),
            &roots,
            "0.3.1-dev.1",
        ));
        assert!(!is_expected_install_executable(
            &PathBuf::from(r"C:\Program Files\Controller Hub Dev\Controller Hub.exe.backup"),
            &roots,
            "0.3.1-dev.1",
        ));
        assert!(!is_expected_install_executable(
            &PathBuf::from(r"C:\Program Files\Controller Hub Dev\Nested\Controller Hub.exe"),
            &roots,
            "0.3.1-dev.1",
        ));
    }
}
