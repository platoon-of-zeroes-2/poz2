//! Finding a legitimate local Company of Heroes 2 installation on Windows and Linux
//! (Milestone 54: registry, every drive letter, both `libraryfolders.vdf` formats,
//! Flatpak and Snap Steam, `/mnt/*` libraries, and a path the player saved).

use std::path::{Path, PathBuf};

use crate::{Result, VfsError};

pub const COH2_STEAM_APP_ID: &str = "231430";
const COH2_DIR_NAME: &str = "Company of Heroes 2";
const MODULE_FILE_NAME: &str = "RelicCoH2.module";
/// The archive every install has and the setup screen looks for.
pub const ATTRIB_ARCHIVE_NAME: &str = "AttribArchive.sga";
/// Optional one-line file beside the executable naming the CoH2 folder.
pub const COH2_PATH_FILE_NAME: &str = "coh2_path.txt";
/// Environment override for `profiles.json` (shared with the client's lobby).
pub const PROFILE_PATH_ENV: &str = "POZ2_PROFILE_PATH";
/// Key in `profiles.json` holding the folder the player picked on the setup screen.
pub const PROFILE_COH2_DIR_KEY: &str = "coh2_dir";

/// Where a found install came from (written to the startup log).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallSource {
    CommandLine,
    EnvVar,
    SavedProfile,
    PathFileBesideExe,
    WindowsUninstallKey,
    SteamLibrary,
}

impl InstallSource {
    pub fn label(self) -> &'static str {
        match self {
            InstallSource::CommandLine => "--coh2-dir",
            InstallSource::EnvVar => "COH2_DIR",
            InstallSource::SavedProfile => "profiles.json coh2_dir",
            InstallSource::PathFileBesideExe => "coh2_path.txt beside the executable",
            InstallSource::WindowsUninstallKey => "Windows uninstall registry key",
            InstallSource::SteamLibrary => "Steam library",
        }
    }
}

/// A found install and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredInstall {
    pub path: PathBuf,
    pub source: InstallSource,
}

/// Auto-discover a legitimate local Company of Heroes 2 installation on Linux or Windows.
///
/// Search order:
/// 1. Explicit `override_dir` (CLI `--coh2-dir`; an invalid one is an error, never skipped)
/// 2. `COH2_DIR` environment variable
/// 3. `coh2_dir` saved in `profiles.json` by the setup screen, then `coh2_path.txt`
///    beside the executable
/// 4. Windows: the Steam registry keys, CoH2's uninstall key, the standard Program Files
///    folders and `X:\SteamLibrary`-style folders on every drive `C:`..`Z:`;
///    Linux: `~/.local/share/Steam`, `~/.steam/{steam,root}`, Flatpak and Snap Steam,
///    `/mnt/*`, `/media/$USER/*` and `/run/media/$USER/*` libraries.
///    Every Steam root's `libraryfolders.vdf` (old and new format) adds its libraries.
pub fn discover_coh2_install(override_dir: Option<&Path>) -> Result<PathBuf> {
    discover_coh2_install_detailed(override_dir).map(|found| found.path)
}

/// [`discover_coh2_install`] that also says where the install came from.
pub fn discover_coh2_install_detailed(override_dir: Option<&Path>) -> Result<DiscoveredInstall> {
    if let Some(dir) = override_dir {
        return normalize_coh2_dir(dir)
            .map(|path| DiscoveredInstall { path, source: InstallSource::CommandLine })
            .ok_or(VfsError::InstallNotFound);
    }
    let found = |path: Option<PathBuf>, source| path.map(|path| DiscoveredInstall { path, source });

    if let Some(env_dir) = std::env::var_os("COH2_DIR").filter(|v| !v.is_empty())
        && let Some(hit) = found(normalize_coh2_dir(Path::new(&env_dir)), InstallSource::EnvVar)
    {
        return Ok(hit);
    }
    if let Some(saved) = profiles_json_path().and_then(|p| saved_coh2_dir_from_profiles(&p))
        && let Some(hit) = found(normalize_coh2_dir(&saved), InstallSource::SavedProfile)
    {
        return Ok(hit);
    }
    if let Some(text) = crate::paths::exe_dir()
        .and_then(|dir| std::fs::read_to_string(dir.join(COH2_PATH_FILE_NAME)).ok())
        && let Some(line) = parse_coh2_path_file(&text)
        && let Some(hit) = found(normalize_coh2_dir(&line), InstallSource::PathFileBesideExe)
    {
        return Ok(hit);
    }
    #[cfg(windows)]
    for dir in windows::uninstall_key_install_dirs() {
        if let Some(hit) = found(normalize_coh2_dir(&dir), InstallSource::WindowsUninstallKey) {
            return Ok(hit);
        }
    }
    for library in candidate_library_roots() {
        if let Some(dir) = coh2_dir_in_library(&library) {
            return Ok(DiscoveredInstall { path: dir, source: InstallSource::SteamLibrary });
        }
    }
    Err(VfsError::InstallNotFound)
}

/// True when `dir` holds `RelicCoH2.module` and `CoH2/Archives/AttribArchive.sga`.
pub fn is_valid_coh2_dir(dir: &Path) -> bool {
    dir.join(MODULE_FILE_NAME).is_file() && attrib_archive_path(dir).is_some()
}

/// `CoH2/Archives/AttribArchive.sga` under `dir` (any letter case).
pub fn attrib_archive_path(dir: &Path) -> Option<PathBuf> {
    let coh2 = child_ci(dir, "CoH2")?;
    let archives = child_ci(&coh2, "Archives")?;
    child_ci(&archives, ATTRIB_ARCHIVE_NAME).filter(|p| p.is_file())
}

/// `parent/name`, matching `name` without regard to letter case (Linux copies made
/// by other tools sometimes differ in case).
fn child_ci(parent: &Path, name: &str) -> Option<PathBuf> {
    let exact = parent.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|entry| entry.path())
}

/// Turn whatever folder a player picked into the CoH2 install folder: the install
/// itself, one of its subfolders (`CoH2`, `CoH2/Archives`, `bin`), the
/// `AttribArchive.sga` file, a Steam library (`D:\SteamLibrary`) or `steamapps/common`.
pub fn normalize_coh2_dir(picked: &Path) -> Option<PathBuf> {
    let trimmed = trim_path_text(&picked.to_string_lossy());
    let picked = PathBuf::from(trimmed);
    let mut cursor: Option<&Path> = Some(picked.as_path());
    for _ in 0..4 {
        let Some(dir) = cursor else { break };
        if is_valid_coh2_dir(dir) {
            return Some(dir.to_path_buf());
        }
        cursor = dir.parent();
    }
    for nested in [
        picked.join(COH2_DIR_NAME),
        picked.join("common").join(COH2_DIR_NAME),
        picked.join("steamapps").join("common").join(COH2_DIR_NAME),
    ] {
        if is_valid_coh2_dir(&nested) {
            return Some(nested);
        }
    }
    coh2_dir_in_library(&picked)
}

/// Why a folder the player typed is not a CoH2 install (shown on the setup screen).
pub fn explain_invalid_coh2_dir(picked: &Path) -> String {
    let text = trim_path_text(&picked.to_string_lossy());
    if text.is_empty() {
        return "Type or paste the path of your \"Company of Heroes 2\" folder.".to_string();
    }
    let path = Path::new(&text);
    if !path.exists() {
        return format!("That folder does not exist: {text}");
    }
    if path.join(MODULE_FILE_NAME).is_file() {
        return format!(
            "Found {MODULE_FILE_NAME} but not CoH2/Archives/{ATTRIB_ARCHIVE_NAME}. In Steam, right-click Company of Heroes 2 > Properties > Installed Files > Verify integrity."
        );
    }
    format!(
        "No Company of Heroes 2 files in {text}. Pick the folder that holds RelicCoH2.exe (usually ...\\steamapps\\common\\Company of Heroes 2)."
    )
}

/// Strip surrounding whitespace and quotes (paths pasted from Explorer's "Copy as
/// path" arrive quoted) and a `file://` prefix from a file manager.
pub fn trim_path_text(text: &str) -> String {
    let t = text.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    let t = t.strip_prefix("file://").unwrap_or(t);
    let t = t.trim_end_matches(['\r', '\n']);
    if t.len() > 1 && (t.ends_with('/') || t.ends_with('\\')) && !t.ends_with(":\\") {
        t[..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

/// The first non-empty, non-comment (`#`) line of `coh2_path.txt`.
pub fn parse_coh2_path_file(text: &str) -> Option<PathBuf> {
    text.lines()
        .map(trim_path_text)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .map(PathBuf::from)
}

/// `$POZ2_PROFILE_PATH`, else `profiles.json` in the data folder.
pub fn profiles_json_path() -> Option<PathBuf> {
    std::env::var_os(PROFILE_PATH_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| crate::paths::poz2_data_file("profiles.json"))
}

/// The `coh2_dir` a previous setup screen saved in `profiles.json`.
pub fn saved_coh2_dir_from_profiles(profiles_json: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(profiles_json).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value
        .get(PROFILE_COH2_DIR_KEY)?
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

/// Save `coh2_dir` into `profiles.json`, keeping every other key the lobby stored.
pub fn save_coh2_dir_to_profiles(profiles_json: &Path, coh2_dir: &Path) -> std::io::Result<()> {
    let mut root = std::fs::read_to_string(profiles_json)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    root[PROFILE_COH2_DIR_KEY] = serde_json::Value::String(coh2_dir.to_string_lossy().into_owned());
    if let Some(parent) = profiles_json.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(&root).map_err(std::io::Error::other)?;
    let tmp = profiles_json.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, profiles_json)
}

/// The CoH2 folder inside one Steam library root (`<lib>/steamapps/common/...`), using
/// `appmanifest_231430.acf`'s `installdir` when present.
fn coh2_dir_in_library(library: &Path) -> Option<PathBuf> {
    let steamapps = child_ci(library, "steamapps")?;
    let common = child_ci(&steamapps, "common")?;
    let manifest = steamapps.join(format!("appmanifest_{COH2_STEAM_APP_ID}.acf"));
    let installdir = std::fs::read_to_string(manifest)
        .ok()
        .and_then(|text| vdf_find_string(&parse_vdf(&text), "installdir"));
    for name in installdir.iter().map(String::as_str).chain([COH2_DIR_NAME]) {
        if let Some(dir) = child_ci(&common, name).filter(|d| is_valid_coh2_dir(d)) {
            return Some(dir);
        }
    }
    None
}

/// Every Steam library root worth checking, standard roots first, each followed by
/// the libraries its `libraryfolders.vdf` lists. Duplicates removed.
pub fn candidate_library_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for steam_root in candidate_steam_roots() {
        push_unique(&mut roots, steam_root.clone());
        for vdf in [
            steam_root.join("steamapps").join("libraryfolders.vdf"),
            steam_root.join("config").join("libraryfolders.vdf"),
        ] {
            if let Ok(content) = std::fs::read_to_string(&vdf) {
                for lib in parse_library_folders_vdf(&content) {
                    push_unique(&mut roots, lib);
                }
            }
        }
    }
    roots
}

fn push_unique(list: &mut Vec<PathBuf>, path: PathBuf) {
    let key = path_key(&path);
    if !list.iter().any(|p| path_key(p) == key) {
        list.push(path);
    }
}

/// Comparison key: Windows paths are case-insensitive and mix `/` and `\`.
fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
    } else {
        s.trim_end_matches('/').to_string()
    }
}

/// Steam install roots (the folder holding `steam.exe` / `steam.sh`) and library
/// folders that live in conventional places.
fn candidate_steam_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        windows::steam_roots()
    }
    #[cfg(not(windows))]
    {
        let home = crate::paths::home_dir();
        let user = std::env::var_os("USER").map(PathBuf::from);
        let mut mounts = Vec::new();
        for base in [Some(PathBuf::from("/mnt")), user.as_ref().map(|u| Path::new("/media").join(u)), user.as_ref().map(|u| Path::new("/run/media").join(u)), Some(PathBuf::from("/media"))].into_iter().flatten() {
            if let Ok(entries) = std::fs::read_dir(&base) {
                let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                dirs.sort();
                mounts.extend(dirs);
            }
        }
        unix_steam_roots(home.as_deref(), &mounts)
    }
}

/// Linux / Unix Steam roots for `home` plus library folders on each mounted drive.
pub fn unix_steam_roots(home: Option<&Path>, mounts: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(h) = home {
        for rel in [
            ".local/share/Steam",
            ".steam/steam",
            ".steam/root",
            ".steam/debian-installation",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
            ".var/app/com.valvesoftware.Steam/data/Steam",
            "snap/steam/common/.local/share/Steam",
        ] {
            roots.push(h.join(rel));
        }
    }
    for mount in mounts {
        for rel in ["SteamLibrary", "Steam", "steam", "Games/SteamLibrary", "games/SteamLibrary", "SteamGames"] {
            roots.push(mount.join(rel));
        }
        // A drive whose root is itself a library (`/mnt/games/steamapps`).
        roots.push(mount.clone());
    }
    roots
}

/// Windows Steam roots: registry values first, then standard folders, then
/// `SteamLibrary`-style folders on every drive letter `C:`..`Z:`.
pub fn windows_steam_roots(registry_paths: &[String], existing_drives: &[char]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for p in registry_paths {
        let t = trim_path_text(p);
        if !t.is_empty() {
            roots.push(PathBuf::from(t.replace('/', "\\")));
        }
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    roots.push(PathBuf::from(r"C:\Program Files\Steam"));
    for &d in existing_drives {
        for rel in [
            r"SteamLibrary",
            r"Steam",
            r"Program Files (x86)\Steam",
            r"Program Files\Steam",
            r"Games\Steam",
            r"Games\SteamLibrary",
            r"SteamGames",
        ] {
            roots.push(PathBuf::from(format!("{d}:\\{rel}")));
        }
    }
    roots
}

/// The value of `name` in `reg query` output, e.g.
/// `    SteamPath    REG_SZ    c:/program files (x86)/steam`.
pub fn parse_reg_query_value(output: &str, name: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let t = line.trim();
        let rest = t.strip_prefix(name)?;
        // The name must be followed by whitespace, then a REG_* type.
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        let after_type = rest.strip_prefix("REG_EXPAND_SZ").or_else(|| rest.strip_prefix("REG_SZ"))?;
        let value = after_type.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::process::CommandExt;

    /// `CREATE_NO_WINDOW`: `reg.exe` must not flash a console over the game.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn reg_query(key: &str, value: &str) -> Option<String> {
        let out = std::process::Command::new("reg")
            .args(["query", key, "/v", value])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_reg_query_value(&String::from_utf8_lossy(&out.stdout), value)
    }

    pub(super) fn steam_roots() -> Vec<PathBuf> {
        let mut reg = Vec::new();
        for (key, value) in [
            (r"HKCU\Software\Valve\Steam", "SteamPath"),
            (r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
            (r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
        ] {
            reg.extend(reg_query(key, value));
        }
        for env in ["PROGRAMFILES(X86)", "PROGRAMFILES"] {
            if let Some(pf) = std::env::var_os(env).filter(|v| !v.is_empty()) {
                reg.push(PathBuf::from(pf).join("Steam").to_string_lossy().into_owned());
            }
        }
        let drives: Vec<char> = ('C'..='Z')
            .filter(|d| Path::new(&format!("{d}:\\")).exists())
            .collect();
        windows_steam_roots(&reg, &drives)
    }

    pub(super) fn uninstall_key_install_dirs() -> Vec<PathBuf> {
        [
            format!(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App {COH2_STEAM_APP_ID}"),
            format!(r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Steam App {COH2_STEAM_APP_ID}"),
        ]
        .iter()
        .filter_map(|key| reg_query(key, "InstallLocation"))
        .map(PathBuf::from)
        .collect()
    }
}

// ---------------------------------------------------------------------------
// Valve KeyValues (VDF) text
// ---------------------------------------------------------------------------

/// One parsed VDF value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VdfValue {
    Str(String),
    Obj(Vec<(String, VdfValue)>),
}

#[derive(Debug, PartialEq)]
enum VdfToken {
    Str(String),
    Open,
    Close,
}

fn vdf_tokens(content: &str) -> Vec<VdfToken> {
    let mut tokens = Vec::new();
    let mut chars = content.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            '{' => {
                chars.next();
                tokens.push(VdfToken::Open);
            }
            '}' => {
                chars.next();
                tokens.push(VdfToken::Close);
            }
            '"' => {
                chars.next();
                let mut val = String::new();
                while let Some(nc) = chars.next() {
                    match nc {
                        '\\' => match chars.next() {
                            Some('n') => val.push('\n'),
                            Some('t') => val.push('\t'),
                            Some(other) => val.push(other),
                            None => {}
                        },
                        '"' => break,
                        _ => val.push(nc),
                    }
                }
                tokens.push(VdfToken::Str(val));
            }
            '/' => {
                chars.next();
                if chars.peek() == Some(&'/') {
                    for nc in chars.by_ref() {
                        if nc == '\n' {
                            break;
                        }
                    }
                }
            }
            c if c.is_whitespace() => {
                chars.next();
            }
            '[' => {
                // Conditional suffixes like `[$WIN32]` are ignored.
                for nc in chars.by_ref() {
                    if nc == ']' {
                        break;
                    }
                }
            }
            _ => {
                let mut val = String::new();
                while let Some(&nc) = chars.peek() {
                    if nc.is_whitespace() || nc == '{' || nc == '}' || nc == '"' {
                        break;
                    }
                    val.push(nc);
                    chars.next();
                }
                tokens.push(VdfToken::Str(val));
            }
        }
    }
    tokens
}

/// Parse VDF text into its top-level key/value list. Malformed tails are dropped,
/// never fatal.
pub fn parse_vdf(content: &str) -> Vec<(String, VdfValue)> {
    fn object(tokens: &mut std::iter::Peekable<std::vec::IntoIter<VdfToken>>) -> Vec<(String, VdfValue)> {
        let mut out = Vec::new();
        while let Some(tok) = tokens.next() {
            match tok {
                VdfToken::Close => break,
                VdfToken::Open => {
                    // A stray block: parse and drop it.
                    object(tokens);
                }
                VdfToken::Str(key) => match tokens.next() {
                    Some(VdfToken::Str(v)) => out.push((key, VdfValue::Str(v))),
                    Some(VdfToken::Open) => {
                        let inner = object(tokens);
                        out.push((key, VdfValue::Obj(inner)));
                    }
                    Some(VdfToken::Close) | None => break,
                },
            }
        }
        out
    }
    let mut tokens = vdf_tokens(content).into_iter().peekable();
    object(&mut tokens)
}

/// The first string value named `key` (any case), searched depth-first.
fn vdf_find_string(entries: &[(String, VdfValue)], key: &str) -> Option<String> {
    for (k, v) in entries {
        match v {
            VdfValue::Str(s) if k.eq_ignore_ascii_case(key) => return Some(s.clone()),
            VdfValue::Obj(inner) => {
                if let Some(found) = vdf_find_string(inner, key) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

/// Extract library root paths from Valve's `libraryfolders.vdf`, in either format:
///
/// - new (2021+): `"libraryfolders" { "0" { "path" "D:\\SteamLibrary" ... } }`
/// - old: `"LibraryFolders" { "TimeNextStatsReport" "..." "1" "D:\\SteamLibrary" }`
///
/// Backslash escapes are decoded (`C:\\SteamLibrary` becomes `C:\SteamLibrary`).
pub fn parse_library_folders_vdf(content: &str) -> Vec<PathBuf> {
    fn is_index(key: &str) -> bool {
        !key.is_empty() && key.chars().all(|c| c.is_ascii_digit())
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut push = |p: &str| {
        let p = p.trim();
        if !p.is_empty() && !paths.iter().any(|q| q.as_os_str() == p) {
            paths.push(PathBuf::from(p));
        }
    };
    let top = parse_vdf(content);
    // The root object, whatever its exact name and case; bare files too.
    let roots: Vec<&Vec<(String, VdfValue)>> = top
        .iter()
        .filter_map(|(k, v)| match v {
            VdfValue::Obj(inner) if k.eq_ignore_ascii_case("libraryfolders") => Some(inner),
            _ => None,
        })
        .collect();
    let entries: Vec<&(String, VdfValue)> = if roots.is_empty() {
        top.iter().collect()
    } else {
        roots.into_iter().flatten().collect()
    };
    for (key, value) in entries {
        match value {
            VdfValue::Str(s) if is_index(key) => push(s),
            VdfValue::Str(s) if key.eq_ignore_ascii_case("path") => push(s),
            VdfValue::Obj(inner) if is_index(key) => {
                if let Some((_, VdfValue::Str(s))) = inner.iter().find(|(k, _)| k.eq_ignore_ascii_case("path")) {
                    push(s);
                }
            }
            _ => {}
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW_FORMAT: &str = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"/users/user/.local/share/Steam"
		"label"		""
		"contentid"		"2216146930102311452"
		"apps"
		{
			"228980"		"552719019"
		}
	}
	"1"
	{
		"path"		"D:\\SteamLibrary"
		"apps"
		{
			"231430"		"30000000000"
		}
	}
	"2"
	{
		"path"		"E:\\Games\\Steam \"Library\""
	}
}
"#;

    const OLD_FORMAT: &str = r#"
"LibraryFolders"
{
	"TimeNextStatsReport"		"1612345678"
	"ContentStatsID"		"-4553211234567890"
	"1"		"D:\\SteamLibrary"
	"2"		"F:\\Steam Games\\Library"
}
"#;

    #[test]
    fn parses_linux_and_windows_vdf_paths() {
        let libs = parse_library_folders_vdf(NEW_FORMAT);
        assert_eq!(libs.len(), 3, "{libs:?}");
        assert_eq!(libs[0], PathBuf::from("/users/user/.local/share/Steam"));
        assert_eq!(libs[1], PathBuf::from(r"D:\SteamLibrary"));
        assert_eq!(libs[2], PathBuf::from(r#"E:\Games\Steam "Library""#));
    }

    #[test]
    fn parses_the_old_pre_2021_vdf_format_and_skips_stats_keys() {
        let libs = parse_library_folders_vdf(OLD_FORMAT);
        assert_eq!(libs, vec![PathBuf::from(r"D:\SteamLibrary"), PathBuf::from(r"F:\Steam Games\Library")]);
    }

    #[test]
    fn vdf_escaped_backslashes_become_single_and_multiple_drives_are_kept() {
        let text = "\"libraryfolders\"\n{\n\"0\" { \"path\" \"C:\\\\Program Files (x86)\\\\Steam\" }\n\"1\" { \"path\" \"C:\\\\SteamLibrary\" }\n\"2\" { \"path\" \"G:\\\\SteamLibrary\" }\n\"3\" { \"path\" \"C:\\\\SteamLibrary\" }\n}";
        let libs = parse_library_folders_vdf(text);
        assert_eq!(
            libs,
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"C:\SteamLibrary"),
                PathBuf::from(r"G:\SteamLibrary"),
            ],
            "escapes decoded, duplicates dropped"
        );
        for lib in &libs {
            assert!(!lib.to_string_lossy().contains(r"\\"), "{lib:?} kept a doubled backslash");
        }
    }

    #[test]
    fn vdf_tolerates_comments_conditionals_crlf_and_truncation() {
        let text = "// written by Steam\r\n\"libraryfolders\" [$WIN32]\r\n{\r\n\t\"0\"\r\n\t{\r\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\r\n\t}\r\n\t\"1\"\r\n\t{\r\n\t\t\"path\"\t\t\"E:\\\\Lib";
        let libs = parse_library_folders_vdf(text);
        assert_eq!(libs[0], PathBuf::from(r"D:\SteamLibrary"));
        assert!(parse_library_folders_vdf("").is_empty());
        assert!(parse_library_folders_vdf("}}}{{{").is_empty());
    }

    #[test]
    fn appmanifest_installdir_is_found() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"231430\"\n\t\"name\"\t\t\"Company of Heroes 2\"\n\t\"installdir\"\t\t\"Company of Heroes 2\"\n}";
        assert_eq!(vdf_find_string(&parse_vdf(acf), "installdir").as_deref(), Some("Company of Heroes 2"));
    }

    #[test]
    fn reg_query_output_is_parsed() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Valve\\Steam\r\n    SteamPath    REG_SZ    c:/program files (x86)/steam\r\n\r\n";
        assert_eq!(parse_reg_query_value(out, "SteamPath").as_deref(), Some("c:/program files (x86)/steam"));
        let out = "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Valve\\Steam\n    InstallPath    REG_SZ    C:\\Program Files (x86)\\Steam\n";
        assert_eq!(parse_reg_query_value(out, "InstallPath").as_deref(), Some(r"C:\Program Files (x86)\Steam"));
        assert_eq!(parse_reg_query_value(out, "SteamPath"), None);
        assert_eq!(parse_reg_query_value("    SteamPathX    REG_SZ    x", "SteamPath"), None);
    }

    #[test]
    fn windows_roots_cover_registry_standard_folders_and_every_drive() {
        let roots = windows_steam_roots(&["c:/program files (x86)/steam".into()], &['C', 'D', 'Z']);
        assert_eq!(roots[0], PathBuf::from(r"c:\program files (x86)\steam"));
        let names: Vec<String> = roots.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        for want in [r"C:\Program Files\Steam", r"D:\SteamLibrary", r"Z:\SteamLibrary", r"D:\Program Files (x86)\Steam", r"Z:\Games\Steam"] {
            assert!(names.iter().any(|n| n == want), "{want} missing from {names:?}");
        }
        assert!(!names.iter().any(|n| n.starts_with("E:")), "only existing drives");
    }

    #[test]
    fn unix_roots_cover_native_flatpak_snap_and_mounted_libraries() {
        let roots = unix_steam_roots(Some(Path::new("/users/friend")), &[PathBuf::from("/mnt/games")]);
        for want in [
            "/users/friend/.local/share/Steam",
            "/users/friend/.steam/steam",
            "/users/friend/.steam/root",
            "/users/friend/.var/app/com.valvesoftware.Steam/.local/share/Steam",
            "/users/friend/snap/steam/common/.local/share/Steam",
            "/mnt/games/SteamLibrary",
            "/mnt/games",
        ] {
            assert!(roots.contains(&PathBuf::from(want)), "{want} missing");
        }
        assert!(unix_steam_roots(None, &[]).is_empty());
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-steam-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A fake install: only the two marker files, empty.
    fn fake_install(at: &Path) {
        std::fs::create_dir_all(at.join("CoH2").join("Archives")).unwrap();
        std::fs::write(at.join(MODULE_FILE_NAME), b"").unwrap();
        std::fs::write(at.join("CoH2").join("Archives").join(ATTRIB_ARCHIVE_NAME), b"").unwrap();
    }

    #[test]
    fn picked_folders_normalize_to_the_install() {
        let root = scratch("normalize");
        let library = root.join("SteamLibrary");
        let install = library.join("steamapps").join("common").join(COH2_DIR_NAME);
        std::fs::create_dir_all(&install).unwrap();
        assert!(!is_valid_coh2_dir(&install));
        std::fs::write(install.join(MODULE_FILE_NAME), b"").unwrap();
        assert!(!is_valid_coh2_dir(&install), "the module alone is not enough");
        assert!(explain_invalid_coh2_dir(&install).contains("Verify integrity"));
        fake_install(&install);
        assert!(is_valid_coh2_dir(&install));
        for picked in [
            install.clone(),
            install.join("CoH2"),
            install.join("CoH2").join("Archives"),
            install.join("CoH2").join("Archives").join(ATTRIB_ARCHIVE_NAME),
            library.clone(),
            library.join("steamapps"),
            library.join("steamapps").join("common"),
        ] {
            assert_eq!(normalize_coh2_dir(&picked).as_deref(), Some(install.as_path()), "picked {picked:?}");
        }
        let quoted = format!("  \"{}\"  ", install.display());
        assert_eq!(normalize_coh2_dir(Path::new(&quoted)).as_deref(), Some(install.as_path()));
        assert_eq!(normalize_coh2_dir(&root.join("nothing-here")), None);
        assert!(explain_invalid_coh2_dir(&root.join("nothing-here")).contains("does not exist"));
        assert!(explain_invalid_coh2_dir(&root).contains("No Company of Heroes 2 files"));
        assert_eq!(coh2_dir_in_library(&library).as_deref(), Some(install.as_path()));
        assert_eq!(discover_coh2_install(Some(&library)).unwrap(), install);
        assert!(discover_coh2_install(Some(&root.join("nothing-here"))).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn coh2_dir_round_trips_through_profiles_json_keeping_other_keys() {
        let root = scratch("profiles");
        let profiles = root.join("data").join("profiles.json");
        assert_eq!(saved_coh2_dir_from_profiles(&profiles), None);
        std::fs::create_dir_all(profiles.parent().unwrap()).unwrap();
        std::fs::write(&profiles, r#"{"version":3,"active_profile":"Main","profiles":[]}"#).unwrap();
        let picked = PathBuf::from(r"D:\SteamLibrary\steamapps\common\Company of Heroes 2");
        save_coh2_dir_to_profiles(&profiles, &picked).unwrap();
        assert_eq!(saved_coh2_dir_from_profiles(&profiles), Some(picked));
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&profiles).unwrap()).unwrap();
        assert_eq!(v["active_profile"], "Main");
        assert_eq!(v["version"], 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn coh2_path_txt_and_pasted_text_are_trimmed() {
        assert_eq!(parse_coh2_path_file("# where CoH2 lives\n\n  \"D:\\Games\\Company of Heroes 2\\\"  \r\n"), Some(PathBuf::from(r"D:\Games\Company of Heroes 2")));
        assert_eq!(parse_coh2_path_file("\n# nothing\n"), None);
        assert_eq!(trim_path_text("file:///mnt/games/x/\n"), "/mnt/games/x");
        assert_eq!(trim_path_text(r"D:\"), r"D:\");
        assert_eq!(trim_path_text("/"), "/");
    }
}
