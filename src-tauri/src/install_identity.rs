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
    if !executable
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(APP_EXECUTABLE_NAME))
    {
        return false;
    }

    let actual = normalized_path(executable);
    program_files_roots.iter().any(|root| {
        normalized_path(&expected_executable_path(root, version)) == actual
    })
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
