//! Bounded Steam VDF/ACF installation discovery (no Steam API required).
use super::{DiscoveryError, DiscoveredInstallation, GamePlatformProvider};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_VDF_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TOKENS: usize = 100_000;
const MAX_DEPTH: usize = 16;
const MAX_LIBRARIES: usize = 64;
const MAX_MANIFESTS: usize = 20_000;
const MAX_FIELD_BYTES: usize = 512;
const MAX_NAME_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Value { Scalar(String), Object(Vec<(String, Value)>) }

struct Parser<'a> { input: &'a [u8], cursor: usize, tokens: usize }

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self { Self { input: input.as_bytes(), cursor: 0, tokens: 0 } }

    fn parse(mut self) -> Result<Value, DiscoveryError> {
        let object = self.parse_object(0, false)?;
        self.skip_space();
        if self.cursor != self.input.len() { return Err(DiscoveryError::InvalidData("trailing VDF content")); }
        Ok(Value::Object(object))
    }

    fn parse_object(&mut self, depth: usize, expect_close: bool) -> Result<Vec<(String, Value)>, DiscoveryError> {
        if depth > MAX_DEPTH { return Err(DiscoveryError::LimitExceeded("VDF nesting depth")); }
        let mut entries = Vec::new();
        loop {
            self.skip_space();
            if self.cursor >= self.input.len() {
                if expect_close { return Err(DiscoveryError::InvalidData("unterminated VDF object")); }
                break;
            }
            if self.input[self.cursor] == b'}' {
                if !expect_close { return Err(DiscoveryError::InvalidData("unexpected closing brace")); }
                self.cursor += 1;
                break;
            }
            let key = self.read_string()?;
            self.skip_space();
            if self.cursor >= self.input.len() { return Err(DiscoveryError::InvalidData("missing VDF value")); }
            let value = if self.input[self.cursor] == b'{' {
                self.cursor += 1;
                Value::Object(self.parse_object(depth + 1, true)?)
            } else {
                Value::Scalar(self.read_string()?)
            };
            entries.push((key, value));
        }
        Ok(entries)
    }

    fn read_string(&mut self) -> Result<String, DiscoveryError> {
        self.skip_space();
        self.tokens += 1;
        if self.tokens > MAX_TOKENS { return Err(DiscoveryError::LimitExceeded("VDF token count")); }
        if self.cursor >= self.input.len() { return Err(DiscoveryError::InvalidData("missing VDF string")); }
        let quoted = self.input[self.cursor] == b'"';
        if quoted { self.cursor += 1; }
        let mut output = Vec::new();
        while self.cursor < self.input.len() {
            let byte = self.input[self.cursor];
            self.cursor += 1;
            if quoted && byte == b'"' { return String::from_utf8(output).map_err(|_| DiscoveryError::InvalidData("VDF is not UTF-8")); }
            if !quoted && (byte.is_ascii_whitespace() || byte == b'{' || byte == b'}') {
                self.cursor -= 1;
                break;
            }
            if byte == b'\\' && quoted {
                if self.cursor >= self.input.len() { return Err(DiscoveryError::InvalidData("invalid VDF escape")); }
                let escaped = self.input[self.cursor];
                self.cursor += 1;
                match escaped { b'"' | b'\\' => output.push(escaped), _ => { output.push(b'\\'); output.push(escaped); } }
            } else { output.push(byte); }
            if output.len() > MAX_FIELD_BYTES { return Err(DiscoveryError::LimitExceeded("VDF field length")); }
        }
        if quoted { return Err(DiscoveryError::InvalidData("unterminated VDF string")); }
        if output.is_empty() { return Err(DiscoveryError::InvalidData("empty VDF token")); }
        String::from_utf8(output).map_err(|_| DiscoveryError::InvalidData("VDF is not UTF-8"))
    }

    fn skip_space(&mut self) {
        loop {
            while self.cursor < self.input.len() && self.input[self.cursor].is_ascii_whitespace() { self.cursor += 1; }
            if self.input.get(self.cursor..self.cursor + 2) == Some(b"//") {
                while self.cursor < self.input.len() && self.input[self.cursor] != b'\n' { self.cursor += 1; }
            } else { break; }
        }
    }
}

fn read_vdf(path: &Path) -> Result<Value, DiscoveryError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| DiscoveryError::Io(error.to_string()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(DiscoveryError::InvalidData("VDF path is not a regular file"));
    }
    if metadata.len() > MAX_VDF_BYTES { return Err(DiscoveryError::LimitExceeded("VDF file size")); }
    let bytes = fs::read(path).map_err(|error| DiscoveryError::Io(error.to_string()))?;
    if bytes.len() as u64 > MAX_VDF_BYTES { return Err(DiscoveryError::LimitExceeded("VDF file size")); }
    let text = std::str::from_utf8(&bytes).map_err(|_| DiscoveryError::InvalidData("VDF is not UTF-8"))?;
    Parser::new(text).parse()
}

fn object(value: &Value) -> Option<&[(String, Value)]> {
    if let Value::Object(entries) = value { Some(entries) } else { None }
}
fn scalar(value: &Value) -> Option<&str> {
    if let Value::Scalar(text) = value { Some(text) } else { None }
}
fn field<'a>(entries: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    entries.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)).map(|(_, value)| value)
}

fn library_paths(steam_root: &Path) -> Result<Vec<PathBuf>, DiscoveryError> {
    let mut paths = BTreeSet::new();
    let canonical_root = steam_root.canonicalize().map_err(|error| DiscoveryError::Io(error.to_string()))?;
    paths.insert(canonical_root.clone());
    let file = canonical_root.join("steamapps").join("libraryfolders.vdf");
    if !file.exists() { return Ok(paths.into_iter().collect()); }
    let parsed = read_vdf(&file)?;
    let root = object(&parsed).and_then(|entries| field(entries, "libraryfolders"))
        .and_then(object).ok_or(DiscoveryError::InvalidData("libraryfolders root missing"))?;
    let mut count = 0usize;
    for (_, value) in root {
        count += 1;
        if count > MAX_LIBRARIES { return Err(DiscoveryError::LimitExceeded("Steam library count")); }
        let raw_path = match value {
            Value::Scalar(path) => Some(path.as_str()),
            Value::Object(entries) => field(entries, "path").and_then(scalar),
        };
        let Some(raw_path) = raw_path else { continue; };
        let candidate = PathBuf::from(raw_path);
        if !candidate.is_absolute() { continue; }
        if let Ok(canonical) = candidate.canonicalize() { paths.insert(canonical); }
    }
    Ok(paths.into_iter().collect())
}

fn valid_install_dir(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_NAME_BYTES || value == "." || value == ".." { return false; }
    let path = Path::new(value);
    path.components().count() == 1 && matches!(path.components().next(), Some(Component::Normal(_)))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SteamProvider;

impl GamePlatformProvider for SteamProvider {
    fn provider_id(&self) -> &'static str { "steam" }

    fn discover_installations(&self, provider_root: &Path) -> Result<Vec<DiscoveredInstallation>, DiscoveryError> {
        let libraries = library_paths(provider_root)?;
        let mut found = Vec::new();
        let mut manifest_count = 0usize;
        for library in libraries {
            let steamapps = library.join("steamapps");
            let entries = match fs::read_dir(&steamapps) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries {
                let entry = entry.map_err(|error| DiscoveryError::Io(error.to_string()))?;
                // Manifests must be regular files. Do not follow symlinks from a
                // writable Steam library into arbitrary locations.
                let is_regular_file = entry.file_type().map(|kind| kind.is_file()).unwrap_or(false);
                if !is_regular_file { continue; }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with("appmanifest_") || !name.ends_with(".acf") { continue; }
                manifest_count += 1;
                if manifest_count > MAX_MANIFESTS { return Err(DiscoveryError::LimitExceeded("Steam manifest count")); }
                let parsed = match read_vdf(&entry.path()) { Ok(value) => value, Err(_) => continue };
                let Some(state) = object(&parsed).and_then(|entries| field(entries, "AppState")).and_then(object) else { continue; };
                let Some(app_id) = field(state, "appid").and_then(scalar) else { continue; };
                if app_id.is_empty() || app_id.len() > 20 || !app_id.bytes().all(|byte| byte.is_ascii_digit()) { continue; }
                let Some(display_name) = field(state, "name").and_then(scalar) else { continue; };
                if display_name.trim().is_empty() || display_name.len() > MAX_NAME_BYTES { continue; }
                let Some(install_dir) = field(state, "installdir").and_then(scalar) else { continue; };
                if !valid_install_dir(install_dir) { continue; }
                let common_root = steamapps.join("common");
                let candidate = common_root.join(install_dir);
                let canonical = match candidate.canonicalize() { Ok(path) => path, Err(_) => continue };
                let canonical_common = match common_root.canonicalize() { Ok(path) => path, Err(_) => continue };
                if !canonical.starts_with(&canonical_common) || !canonical.is_dir() { continue; }
                found.push(DiscoveredInstallation {
                    provider_id: "steam".into(),
                    external_game_id: app_id.to_string(),
                    display_name: display_name.to_string(),
                    install_root: canonical,
                });
            }
        }
        found.sort_by(|a, b| a.external_game_id.cmp(&b.external_game_id).then(a.install_root.cmp(&b.install_root)));
        found.dedup_by(|a, b| a.external_game_id == b.external_game_id && a.install_root == b.install_root);
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "controller-hub-steam-discovery-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn parses_legacy_and_modern_library_folder_entries() {
        let parsed = Parser::new(r#""libraryfolders" { "0" "C:\\Steam" "1" { "path" "D:\\SteamLibrary" "apps" { "10" "1" } } }"#).parse().unwrap();
        let root = object(&parsed).and_then(|entries| field(entries, "libraryfolders")).unwrap();
        let entries = object(root).unwrap();
        assert_eq!(scalar(&entries[0].1), Some(r"C:\\Steam"));
        assert_eq!(field(object(&entries[1].1).unwrap(), "path").and_then(scalar), Some(r"D:\\SteamLibrary"));
    }

    #[test]
    fn rejects_traversal_install_directory() {
        assert!(!valid_install_dir("../outside"));
        assert!(!valid_install_dir("nested/game"));
        assert!(valid_install_dir("GameFolder"));
    }

    #[test]
    fn discovers_manifests_across_multiple_libraries() {
        let root = temp_dir();
        let library = root.join("Library");
        let steamapps = library.join("steamapps");
        let game = steamapps.join("common").join("Example Game");
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&root.join("steamapps")).unwrap();
        fs::write(root.join("steamapps/libraryfolders.vdf"), format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" }} }}"#,
            library.to_string_lossy().replace('\\', "\\\\")
        )).unwrap();
        fs::write(steamapps.join("appmanifest_123.acf"), r#""AppState" { "appid" "123" "name" "Example Game" "installdir" "Example Game" }"#).unwrap();
        let result = SteamProvider.discover_installations(&root).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].external_game_id, "123");
        assert_eq!(result[0].display_name, "Example Game");
        assert_eq!(result[0].install_root, game.canonicalize().unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignores_invalid_manifest_and_nonexistent_install() {
        let root = temp_dir();
        let steamapps = root.join("steamapps");
        fs::create_dir_all(&steamapps).unwrap();
        fs::write(steamapps.join("appmanifest_123.acf"), r#""AppState" { "appid" "../bad" "name" "Bad" "installdir" "../escape" }"#).unwrap();
        assert!(SteamProvider.discover_installations(&root).unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parser_rejects_unterminated_and_oversized_fields() {
        assert!(Parser::new(r#""root" { "key" "value""#).parse().is_err());
        assert!(Parser::new(&format!(r#""{}" "x""#, "a".repeat(MAX_FIELD_BYTES + 1))).parse().is_err());
    }
}
