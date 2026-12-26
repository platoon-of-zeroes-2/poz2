//! Native POZ2 mod packs: the versioned `poz2-mod.toml` / `poz2-mod.json` manifest, its
//! deterministic content hash, discovery and the explicit load order.
//!
//! A pack is a folder with one manifest and the override files the manifest names. The
//! files are plain TOML or JSON; `poz2_sim::mod_overrides` gives them meaning. This module
//! only knows that they are text, so it needs nothing from the simulation.
//!
//! **Lockstep.** Two peers may play together only when they run the same packs in the same
//! order. [`NativeModPack::content_hash`] names one pack's content and [`mod_set_hash`] a
//! whole load order. Both ignore what cannot change a match: where the pack is installed,
//! the order the manifest lists its files in, TOML versus JSON for the manifest, comments
//! in the manifest, Windows line ends and a byte order mark. They cover everything else,
//! and the simulation parses exactly the override text that was hashed.
//!
//! The pack's scenario scripts ([`SCENARIO_DIR`]) are hashed too, though no manifest lists
//! them: a match finds them by itself. A broken script is hashed as it stands and reported by
//! [`crate::ScenarioFile::load_pack`]. No other file the manifest does not list is read or hashed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scenario_manifest::SCENARIO_DIR;

/// Manifest format this build reads. A manifest states it as `format = 1`.
pub const MANIFEST_FORMAT: u32 = 1;
pub const MANIFEST_TOML: &str = "poz2-mod.toml";
pub const MANIFEST_JSON: &str = "poz2-mod.json";

/// Largest manifest or override file read, so a stray archive is refused, not loaded.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ID_LEN: usize = 64;
/// `mods/<pack>` and `mods/<group>/<pack>` (`mods/examples/sample-balance-mod`).
const SCAN_DEPTH: usize = 2;

const PACK_HASH_TAG: &[u8] = b"poz2-mod-pack-v1";
const SET_HASH_TAG: &[u8] = b"poz2-mod-set-v1";
/// Stands between the override files and the scenario scripts. It is no file path, so no
/// override file can pass for it, and a pack without scripts hashes as it always did.
const SCRIPTS_HASH_TAG: &[u8] = b"poz2-mod-scripts-v1";

/// Why a mod pack or a load order was refused. The text names the file and the field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModManifestError {
    #[error("{}: {message}", path.display())]
    Read { path: PathBuf, message: String },
    #[error("{}: {message}", path.display())]
    Parse { path: PathBuf, message: String },
    #[error("{}: {field}: {message}", path.display())]
    Invalid {
        path: PathBuf,
        field: String,
        message: String,
    },
    #[error(
        "{}: mod id '{id}' is already used by {}; remove one of the two",
        path.display(),
        first.display()
    )]
    DuplicateId {
        id: String,
        path: PathBuf,
        first: PathBuf,
    },
    #[error("mod load order: {0}")]
    LoadOrder(String),
}

/// What a pack may contain. `poz2_sim` holds each pack to its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ModPackKind {
    /// Changes numbers of squads, weapons and commander abilities that exist.
    Balance,
    /// The same, and may add squads.
    Tuning,
    /// The same, and may add squads and custom factions.
    Faction,
    /// Maps. Override files are optional.
    MapPack,
}

impl ModPackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balance => "balance",
            Self::Tuning => "tuning",
            Self::Faction => "faction",
            Self::MapPack => "map_pack",
        }
    }
}

impl TryFrom<String> for ModPackKind {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' '], "_")
            .as_str()
        {
            "balance" => Ok(Self::Balance),
            "tuning" => Ok(Self::Tuning),
            "faction" => Ok(Self::Faction),
            "map_pack" | "mappack" => Ok(Self::MapPack),
            _ => Err(format!(
                "unknown kind '{value}' (use balance, tuning, faction or map_pack)"
            )),
        }
    }
}

impl From<ModPackKind> for String {
    fn from(kind: ModPackKind) -> Self {
        kind.as_str().to_string()
    }
}

/// `major.minor.patch`, compared number by number (`1.10.0` is newer than `1.9.0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ModVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl TryFrom<String> for ModVersion {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let bad = || format!("version '{value}' is not of the form 1.2.3");
        let mut parts = value.split('.').map(|part| {
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| part.parse::<u32>().ok()).flatten()
        });
        let mut next = || parts.next().flatten().ok_or_else(bad);
        let version = Self {
            major: next()?,
            minor: next()?,
            patch: next()?,
        };
        if parts.next().is_some() {
            return Err(bad());
        }
        Ok(version)
    }
}

impl From<ModVersion> for String {
    fn from(version: ModVersion) -> Self {
        version.to_string()
    }
}

impl fmt::Display for ModVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Another pack this one builds on: `"base-pack"`, or
/// `{ id = "base-pack", min_version = "1.2.0" }`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "DependencyEntry")]
pub struct ModDependency {
    pub id: String,
    pub min_version: Option<ModVersion>,
}

#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "a dependency is a mod id, or a table with `id` and an optional `min_version` such as \"1.2.3\""
)]
enum DependencyEntry {
    Id(String),
    Full(DependencyTable),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DependencyTable {
    id: String,
    #[serde(default)]
    min_version: Option<ModVersion>,
}

impl From<DependencyEntry> for ModDependency {
    fn from(entry: DependencyEntry) -> Self {
        match entry {
            DependencyEntry::Id(id) => Self {
                id,
                min_version: None,
            },
            DependencyEntry::Full(DependencyTable { id, min_version }) => Self { id, min_version },
        }
    }
}

impl ModDependency {
    /// Why the packs loaded so far do not meet this dependency, or `None`.
    pub fn unmet<'a>(
        &self,
        mut loaded: impl Iterator<Item = (&'a str, ModVersion)>,
    ) -> Option<String> {
        let Some((_, have)) = loaded.find(|(id, _)| *id == self.id) else {
            return Some(format!(
                "needs mod '{}' loaded before it, and it is not",
                self.id
            ));
        };
        self.min_version.filter(|min| have < *min).map(|min| {
            format!(
                "needs mod '{}' {min} or newer, and {have} is loaded",
                self.id
            )
        })
    }
}

/// A parsed and validated manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModPackManifest {
    /// Always [`MANIFEST_FORMAT`].
    pub format: u32,
    /// Lower-case id, unique among installed packs (`a-z`, `0-9`, `-`, `_`).
    pub id: String,
    pub name: String,
    pub version: ModVersion,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub kind: ModPackKind,
    /// Packs that must be loaded before this one. Sorted after loading.
    #[serde(default)]
    pub dependencies: Vec<ModDependency>,
    /// Override files, relative to the pack folder. Sorted after loading.
    #[serde(default)]
    pub overrides: Vec<String>,
}

/// One override file, as hashed: UTF-8 with `\n` line ends and no byte order mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModOverrideFile {
    /// Path as the manifest states it.
    pub path: String,
    pub text: String,
}

impl ModOverrideFile {
    /// Parse the file as TOML or JSON, by its extension.
    pub fn parse<T: DeserializeOwned>(&self) -> Result<T, String> {
        parse_text(Path::new(&self.path), &self.text)
    }
}

/// A loaded native mod pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeModPack {
    pub manifest: ModPackManifest,
    /// Folder the pack was read from. Not part of the hash.
    pub root: PathBuf,
    /// Override files, sorted by path.
    pub files: Vec<ModOverrideFile>,
    /// SHA-256 of the manifest, the override files and the scenario scripts, 64 lower-case hex
    /// digits.
    pub content_hash: String,
}

/// Identity of a pack in a match, small enough to send to every peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedMod {
    pub id: String,
    pub version: ModVersion,
    pub content_hash: String,
}

impl AppliedMod {
    /// `id@1.2.3`: how a lobby lists the pack.
    pub fn label(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }
}

impl NativeModPack {
    /// Load and validate the pack in `root`.
    pub fn load(root: &Path) -> Result<Self, ModManifestError> {
        let toml = root.join(MANIFEST_TOML);
        let json = root.join(MANIFEST_JSON);
        let path = match (toml.is_file(), json.is_file()) {
            (true, false) => toml,
            (false, true) => json,
            (true, true) => {
                return Err(ModManifestError::Read {
                    path: root.to_path_buf(),
                    message: format!("has both {MANIFEST_TOML} and {MANIFEST_JSON}; keep one"),
                });
            }
            (false, false) => {
                return Err(ModManifestError::Read {
                    path: root.to_path_buf(),
                    message: format!("has no {MANIFEST_TOML} or {MANIFEST_JSON}"),
                });
            }
        };
        let text = read_text(&path)?;
        let mut manifest: ModPackManifest =
            parse_text(&path, &text).map_err(|message| ModManifestError::Parse {
                path: path.clone(),
                message,
            })?;
        manifest.validate(&path)?;

        let mut files = Vec::with_capacity(manifest.overrides.len());
        for (i, rel) in manifest.overrides.iter().enumerate() {
            check_inside(root, rel)
                .map_err(|message| invalid(&path, &format!("overrides[{i}]"), message))?;
            files.push(ModOverrideFile {
                path: rel.clone(),
                text: read_text(&root.join(rel))?,
            });
        }
        let content_hash = content_hash(&manifest, &files, &read_scripts(root)?);
        Ok(Self {
            manifest,
            root: root.to_path_buf(),
            files,
            content_hash,
        })
    }

    /// The pack's identity for a lobby or a match.
    pub fn identity(&self) -> AppliedMod {
        AppliedMod {
            id: self.manifest.id.clone(),
            version: self.manifest.version,
            content_hash: self.content_hash.clone(),
        }
    }
}

impl ModPackManifest {
    /// Check every field, then sort `dependencies` and `overrides`: neither list's order
    /// means anything, so it must not reach the hash.
    fn validate(&mut self, path: &Path) -> Result<(), ModManifestError> {
        if self.format != MANIFEST_FORMAT {
            return Err(invalid(
                path,
                "format",
                format!(
                    "this build reads mod format {MANIFEST_FORMAT}, the file says {}",
                    self.format
                ),
            ));
        }
        check_mod_id(&self.id).map_err(|m| invalid(path, "id", m))?;
        if self.name.trim().is_empty() {
            return Err(invalid(path, "name", "must not be empty".into()));
        }
        self.dependencies.sort();
        let mut seen = BTreeSet::new();
        for dep in &self.dependencies {
            check_mod_id(&dep.id).map_err(|m| invalid(path, "dependencies", m))?;
            if dep.id == self.id {
                return Err(invalid(
                    path,
                    "dependencies",
                    "a mod cannot depend on itself".into(),
                ));
            }
            if !seen.insert(dep.id.as_str()) {
                return Err(invalid(
                    path,
                    "dependencies",
                    format!("'{}' is listed twice", dep.id),
                ));
            }
        }
        if self.overrides.is_empty() && self.kind != ModPackKind::MapPack {
            return Err(invalid(
                path,
                "overrides",
                format!("a {} mod needs at least one file", self.kind.as_str()),
            ));
        }
        self.overrides.sort();
        let mut seen = BTreeSet::new();
        for rel in &self.overrides {
            check_override_path(rel).map_err(|m| invalid(path, "overrides", m))?;
            // Windows and macOS would open one file for two spellings.
            if !seen.insert(rel.to_ascii_lowercase()) {
                return Err(invalid(
                    path,
                    "overrides",
                    format!("'{rel}' is listed twice"),
                ));
            }
        }
        Ok(())
    }
}

/// Packs found on disk, and the folders that hold a broken one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModPackDiscovery {
    /// Valid packs, sorted by id.
    pub packs: Vec<NativeModPack>,
    /// One entry per refused pack, for the player to read. Never fatal.
    pub errors: Vec<ModManifestError>,
}

impl ModPackDiscovery {
    /// Look for packs in each root and one folder below it. A missing root is skipped.
    /// When two packs share an id the one found first (earlier root, then path order)
    /// stays and the other is reported.
    pub fn scan<'a>(roots: impl IntoIterator<Item = &'a Path>) -> Self {
        let mut found = Self::default();
        let mut visited = BTreeSet::new();
        for root in roots {
            // The workspace folder may also be the native one.
            let key = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            if visited.insert(key) {
                found.scan_dir(root, SCAN_DEPTH);
            }
        }
        let mut unique: BTreeMap<String, NativeModPack> = BTreeMap::new();
        for pack in std::mem::take(&mut found.packs) {
            match unique.get(&pack.manifest.id) {
                Some(first) => found.errors.push(ModManifestError::DuplicateId {
                    id: pack.manifest.id,
                    path: pack.root,
                    first: first.root.clone(),
                }),
                None => {
                    unique.insert(pack.manifest.id.clone(), pack);
                }
            }
        }
        found.packs = unique.into_values().collect();
        found
    }

    fn scan_dir(&mut self, dir: &Path, depth: usize) {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.errors.push(ModManifestError::Read {
                    path: dir.to_path_buf(),
                    message: format!("cannot list the folder: {e}"),
                });
                return;
            }
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_dir())
            .collect();
        children.sort();
        for child in children {
            if child.join(MANIFEST_TOML).is_file() || child.join(MANIFEST_JSON).is_file() {
                match NativeModPack::load(&child) {
                    Ok(pack) => self.packs.push(pack),
                    Err(e) => self.errors.push(e),
                }
            } else if depth > 1 {
                self.scan_dir(&child, depth - 1);
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&NativeModPack> {
        self.packs.iter().find(|pack| pack.manifest.id == id)
    }

    /// The packs `ids` names, in that order: the first is applied first, so a later one wins
    /// where both set the same value. Refuses an unknown or repeated id and a dependency
    /// that is missing, too old or listed after the pack that needs it.
    pub fn load_order<S: AsRef<str>>(
        &self,
        ids: &[S],
    ) -> Result<Vec<NativeModPack>, ModManifestError> {
        let mut order: Vec<NativeModPack> = Vec::with_capacity(ids.len());
        for id in ids.iter().map(AsRef::as_ref) {
            let pack = self.get(id).ok_or_else(|| {
                ModManifestError::LoadOrder(format!("mod '{id}' is not installed"))
            })?;
            if order.iter().any(|p| p.manifest.id == id) {
                return Err(ModManifestError::LoadOrder(format!(
                    "mod '{id}' is listed twice"
                )));
            }
            for dep in &pack.manifest.dependencies {
                let loaded = order
                    .iter()
                    .map(|p| (p.manifest.id.as_str(), p.manifest.version));
                if let Some(why) = dep.unmet(loaded) {
                    return Err(ModManifestError::LoadOrder(format!("mod '{id}' {why}")));
                }
            }
            order.push(pack.clone());
        }
        Ok(order)
    }
}

/// One hash for a whole load order, for a lobby to compare. No mods has a hash as well, so
/// an unmodded peer never matches a modded one.
pub fn mod_set_hash<'a>(mods: impl IntoIterator<Item = &'a AppliedMod>) -> String {
    let mut hasher = Sha256::new();
    hash_part(&mut hasher, SET_HASH_TAG);
    for applied in mods {
        hash_part(&mut hasher, applied.id.as_bytes());
        hash_part(&mut hasher, applied.version.to_string().as_bytes());
        hash_part(&mut hasher, applied.content_hash.as_bytes());
    }
    hex(&hasher.finalize())
}

/// What a peer announces for a load order: [`mod_set_hash`], or `""` without mods, which is
/// also what a build that knows no mods sends.
pub fn lobby_set_hash(mods: &[AppliedMod]) -> String {
    if mods.is_empty() {
        String::new()
    } else {
        mod_set_hash(mods)
    }
}

/// The scenario scripts of the pack in `root`: the files [`crate::ScenarioFile::load_pack`]
/// looks at, read as text and not parsed. One that cannot be read refuses the pack, since its
/// hash would hide a difference.
fn read_scripts(root: &Path) -> Result<Vec<ModOverrideFile>, ModManifestError> {
    let dir = root.join(SCENARIO_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let fail = |e: std::io::Error| ModManifestError::Read {
        path: dir.clone(),
        message: format!("cannot list the folder: {e}"),
    };
    let mut scripts = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(fail)? {
        let file = entry.map_err(fail)?.path();
        let is_script = file.extension().is_some_and(|ext| ext == "toml" || ext == "json");
        let Some(name) = file.file_name().filter(|_| is_script && file.is_file()) else {
            continue;
        };
        // One spelling on every system: '/' between the folder and the name. The case stays,
        // because scripts are asked in the order of their names.
        let rel = format!("{SCENARIO_DIR}/{}", name.to_string_lossy());
        check_inside(root, &rel).map_err(|message| ModManifestError::Read {
            path: file.clone(),
            message,
        })?;
        scripts.push(ModOverrideFile {
            path: rel,
            text: read_text(&file)?,
        });
    }
    Ok(scripts)
}

/// A link may not lead out of the pack: a peer's copy would hold other content.
fn check_inside(root: &Path, rel: &str) -> Result<(), String> {
    let inside = root
        .join(rel)
        .canonicalize()
        .and_then(|f| Ok(f.starts_with(root.canonicalize()?)));
    match inside {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("'{rel}' leads outside the mod folder")),
        Err(e) => Err(format!("cannot open '{rel}': {e}")),
    }
}

fn content_hash(
    manifest: &ModPackManifest,
    files: &[ModOverrideFile],
    scripts: &[ModOverrideFile],
) -> String {
    let mut hasher = Sha256::new();
    hash_part(&mut hasher, PACK_HASH_TAG);
    // The validated manifest in one fixed spelling: struct field order, sorted lists.
    let canonical = serde_json::to_vec(manifest).expect("a manifest is plain strings");
    hash_part(&mut hasher, &canonical);
    hash_files(&mut hasher, files);
    if !scripts.is_empty() {
        hash_part(&mut hasher, SCRIPTS_HASH_TAG);
        hash_files(&mut hasher, scripts);
    }
    hex(&hasher.finalize())
}

/// Path and text of each file, in path order.
fn hash_files(hasher: &mut Sha256, files: &[ModOverrideFile]) {
    let mut sorted: Vec<&ModOverrideFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    for file in sorted {
        hash_part(hasher, file.path.as_bytes());
        hash_part(hasher, file.text.as_bytes());
    }
}

/// Length first, so no two different lists of parts feed the hasher the same bytes.
fn hash_part(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn invalid(path: &Path, field: &str, message: String) -> ModManifestError {
    ModManifestError::Invalid {
        path: path.to_path_buf(),
        field: field.to_string(),
        message,
    }
}

/// Whether `id` can name a mod, a squad or a faction.
pub fn check_mod_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if ok {
        return Ok(());
    }
    Err(format!(
        "'{id}' is not a valid id: use 1 to {MAX_ID_LEN} lower-case letters, digits, '-' or \
         '_', starting with a letter or digit"
    ))
}

fn check_override_path(rel: &str) -> Result<(), String> {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    if !rel.split('/').all(plain) {
        return Err(format!(
            "'{rel}' must be a path inside the mod folder: '/' between folders, only \
             letters, digits, '.', '_' and '-', no part starting with '.'"
        ));
    }
    if !rel.ends_with(".toml") && !rel.ends_with(".json") {
        return Err(format!("'{rel}' must end in .toml or .json"));
    }
    Ok(())
}

fn read_text(path: &Path) -> Result<String, ModManifestError> {
    let fail = |message: String| ModManifestError::Read {
        path: path.to_path_buf(),
        message,
    };
    let size = std::fs::metadata(path)
        .map_err(|e| fail(format!("cannot read the file: {e}")))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(fail(format!(
            "is {size} bytes; the limit is {MAX_FILE_BYTES}"
        )));
    }
    let bytes = std::fs::read(path).map_err(|e| fail(format!("cannot read the file: {e}")))?;
    let text = String::from_utf8(bytes).map_err(|_| fail("is not UTF-8 text".into()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Ok(text.replace("\r\n", "\n"))
}

fn parse_text<T: DeserializeOwned>(path: &Path, text: &str) -> Result<T, String> {
    let is_json = path.extension().is_some_and(|ext| ext == "json");
    if is_json {
        serde_json::from_str(text).map_err(|e| e.to_string())
    } else {
        toml::from_str(text).map_err(|e| e.to_string().trim_end().to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    #[test]
    fn a_lobby_announces_nothing_without_mods_and_the_set_hash_with_them() {
        let pack = |id: &str| AppliedMod {
            id: id.into(),
            version: ModVersion { major: 1, minor: 2, patch: 3 },
            content_hash: format!("hash of {id}"),
        };
        assert_eq!(lobby_set_hash(&[]), "");
        let (a, b) = (pack("a"), pack("b"));
        assert_eq!(a.label(), "a@1.2.3");
        let ab = lobby_set_hash(&[a.clone(), b.clone()]);
        assert_eq!(ab, mod_set_hash([&a, &b]));
        assert_ne!(ab, lobby_set_hash(&[b, a]), "the order is part of the set");
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("poz2-mod-pack-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, rel: &str, text: &str) -> &Self {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            self
        }

        fn load(&self, pack: &str) -> Result<NativeModPack, ModManifestError> {
            NativeModPack::load(&self.0.join(pack))
        }

        /// The error of a pack whose manifest is `manifest`, with `a.toml` beside it.
        fn refused(&self, manifest: &str) -> String {
            self.write("bad/poz2-mod.toml", manifest);
            self.write("bad/a.toml", "");
            self.load("bad").unwrap_err().to_string()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn manifest(id: &str, version: &str, extra: &str) -> String {
        format!(
            "format = 1\nid = \"{id}\"\nname = \"Test\"\nversion = \"{version}\"\n\
             kind = \"balance\"\n{extra}\n"
        )
    }

    fn simple(tmp: &TempDir, dir: &str, id: &str, version: &str, extra: &str) {
        let extra = format!("overrides = [\"a.toml\"]\n{extra}");
        tmp.write(
            &format!("{dir}/poz2-mod.toml"),
            &manifest(id, version, &extra),
        );
        tmp.write(&format!("{dir}/a.toml"), "x = 1\n");
    }

    #[test]
    fn a_full_manifest_parses() {
        let tmp = TempDir::new();
        tmp.write(
            "m/poz2-mod.toml",
            r#"
            format = 1
            id = "my-mod"
            name = "My Mod"
            version = "1.10.2"
            author = "Someone"
            description = "Tests."
            kind = "Map Pack"
            dependencies = ["zeta", { id = "alpha", min_version = "1.2.0" }]
            overrides = ["units/b.json", "a.toml"]
            "#,
        );
        tmp.write("m/units/b.json", r#"{"n": 2}"#)
            .write("m/a.toml", "n = 1");
        let pack = tmp.load("m").unwrap();
        assert_eq!(pack.manifest.kind, ModPackKind::MapPack);
        assert_eq!(pack.manifest.version.to_string(), "1.10.2");
        assert_eq!(pack.manifest.dependencies[0].id, "alpha");
        assert_eq!(pack.manifest.dependencies[1].min_version, None);
        let paths: Vec<&str> = pack.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["a.toml", "units/b.json"]);
        for (file, n) in pack.files.iter().zip([1, 2]) {
            assert_eq!(file.parse::<BTreeMap<String, i32>>().unwrap()["n"], n);
        }
        assert_eq!(pack.content_hash.len(), 64);
    }

    #[test]
    fn the_hash_ignores_what_cannot_change_a_match() {
        let tmp = TempDir::new();
        let toml = manifest("same", "1.0.0", "overrides = [\"b.toml\", \"a.toml\"]");
        tmp.write("one/poz2-mod.toml", &toml);
        tmp.write("one/a.toml", "x = 1\ny = 2\n")
            .write("one/b.toml", "z = 3\n");
        // Another folder, list order, manifest format and creation order, Windows line ends,
        // a byte order mark, and a file the manifest does not list.
        tmp.write("two/b.toml", "\u{feff}z = 3\r\n")
            .write("two/a.toml", "x = 1\r\ny = 2\r\n");
        tmp.write("two/README.md", "not listed");
        tmp.write(
            "two/poz2-mod.json",
            r#"{"kind":"balance","version":"1.0.0","name":"Test","id":"same","format":1,
                "overrides":["a.toml","b.toml"]}"#,
        );
        let (one, two) = (tmp.load("one").unwrap(), tmp.load("two").unwrap());
        assert_eq!(one.content_hash, two.content_hash);
        assert_eq!(one.files, two.files);
    }

    #[test]
    fn the_hash_is_fixed_across_builds_and_platforms() {
        // A changed value here means peers on the old and the new build no longer agree:
        // raise the version in the hash tags on purpose, never by accident.
        let tmp = TempDir::new();
        simple(&tmp, "m", "pinned", "1.0.0", "");
        let pack = tmp.load("m").unwrap();
        let mut hasher = Sha256::new();
        for part in [
            "poz2-mod-pack-v1",
            r#"{"format":1,"id":"pinned","name":"Test","version":"1.0.0","author":"","description":"","kind":"balance","dependencies":[],"overrides":["a.toml"]}"#,
            "a.toml",
            "x = 1\n",
        ] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
        assert_eq!(pack.content_hash, hex(&hasher.finalize()));
    }

    #[test]
    fn the_hash_sees_every_real_change() {
        let tmp = TempDir::new();
        let hash = |id: &str, version: &str, files: &[(&str, &str)]| {
            let _ = std::fs::remove_dir_all(tmp.0.join("m"));
            let names: Vec<String> = files.iter().map(|(n, _)| format!("\"{n}\"")).collect();
            let list = format!("overrides = [{}]", names.join(", "));
            tmp.write("m/poz2-mod.toml", &manifest(id, version, &list));
            for (name, text) in files {
                tmp.write(&format!("m/{name}"), text);
            }
            tmp.load("m").unwrap().content_hash
        };
        let all = [
            hash("m", "1.0.0", &[("a.toml", "x = 1\n"), ("b.toml", "")]),
            hash("n", "1.0.0", &[("a.toml", "x = 1\n"), ("b.toml", "")]),
            hash("m", "1.0.1", &[("a.toml", "x = 1\n"), ("b.toml", "")]),
            hash("m", "1.0.0", &[("a.toml", "x = 2\n"), ("b.toml", "")]),
            // The same bytes moved to the other file.
            hash("m", "1.0.0", &[("a.toml", ""), ("b.toml", "x = 1\n")]),
            hash("m", "1.0.0", &[("a.toml", "x = 1\n"), ("c.toml", "")]),
        ];
        assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), all.len());
    }

    /// BUG-726: two players whose scenario scripts differ must not pass for the same mods.
    #[test]
    fn the_hashes_cover_the_scenario_scripts() {
        let tmp = TempDir::new();
        let hash = |scripts: &[(&str, &str)]| {
            let _ = std::fs::remove_dir_all(tmp.0.join("m"));
            simple(&tmp, "m", "m", "1.0.0", "");
            for (name, text) in scripts {
                tmp.write(&format!("m/{name}"), text);
            }
            let pack = tmp.load("m").unwrap();
            (pack.content_hash.clone(), mod_set_hash([&pack.identity()]))
        };
        let (a, b) = (("scenarios/a.toml", "tick = 8\nteam = 0\n"), ("scenarios/b.json", "{\n}\n"));
        let both = hash(&[a, b]);
        let differ = [
            both.clone(),
            hash(&[]),
            hash(&[a]),
            // One byte of one script.
            hash(&[("scenarios/a.toml", "tick = 9\nteam = 0\n"), b]),
            hash(&[a, ("scenarios/b.json", "{\n }\n")]),
            // Another name, which may change the script that runs, and texts that change places.
            hash(&[("scenarios/c.toml", a.1), b]),
            hash(&[("scenarios/a.toml", b.1), ("scenarios/b.json", a.1)]),
        ];
        for part in [|h: &(String, String)| h.0.clone(), |h: &(String, String)| h.1.clone()] {
            assert_eq!(differ.iter().map(part).collect::<BTreeSet<_>>().len(), differ.len());
        }

        // Windows line ends, a byte order mark, the order the files were written in, and files
        // that are no scripts change nothing.
        let same = [
            ("scenarios/b.json", "\u{feff}{\r\n}\r\n"),
            ("scenarios/a.toml", "tick = 8\r\nteam = 0\r\n"),
            ("scenarios/README.md", "not a script"),
            ("scenarios/old/a.toml", "not looked at"),
        ];
        assert_eq!(hash(&same), both);
        assert_eq!(hash(&[("scenarios/README.md", "no scripts")]), hash(&[]));

        // What the script finder looks at is what is hashed.
        hash(&same);
        let (found, broken) = crate::ScenarioFile::load_pack(&tmp.0.join("m"));
        assert_eq!(found.len() + broken.len(), read_scripts(&tmp.0.join("m")).unwrap().len());

        // A script no hash can cover refuses the pack.
        std::fs::write(tmp.0.join("m/scenarios/a.toml"), [0xff, 0xfe]).unwrap();
        let error = tmp.load("m").unwrap_err().to_string();
        assert!(error.contains("a.toml") && error.contains("UTF-8"), "{error}");
    }

    #[test]
    fn malformed_manifests_say_what_is_wrong() {
        let tmp = TempDir::new();
        let ok = "overrides = [\"a.toml\"]";
        let cases = [
            (
                manifest("m", "1.0.0", ok).replace("format = 1", "format = 9"),
                "mod format 1",
            ),
            (
                manifest("m", "1.0.0", ok).replace("format = 1\n", ""),
                "missing field `format`",
            ),
            (manifest("My Mod", "1.0.0", ok), "not a valid id"),
            (manifest("m", "1.0", ok), "not of the form 1.2.3"),
            (manifest("m", "1.0.+3", ok), "not of the form 1.2.3"),
            (manifest("m", "1.0.0.0", ok), "not of the form 1.2.3"),
            (
                manifest("m", "1.0.0", ok).replace("balance", "cheats"),
                "unknown kind 'cheats'",
            ),
            (
                manifest("m", "1.0.0", ok).replace("\"Test\"", "\" \""),
                "name: must not be empty",
            ),
            (
                manifest("m", "1.0.0", &format!("{ok}\nauthr = \"x\"")),
                "authr",
            ),
            (manifest("m", "1.0.0", ""), "needs at least one file"),
            (
                manifest("m", "1.0.0", "overrides = [\"../a.toml\"]"),
                "inside the mod folder",
            ),
            (
                manifest("m", "1.0.0", "overrides = [\"/a.toml\"]"),
                "inside the mod folder",
            ),
            (
                manifest("m", "1.0.0", "overrides = ['x\\a.toml']"),
                "inside the mod folder",
            ),
            (
                manifest("m", "1.0.0", "overrides = [\"C:/a.toml\"]"),
                "inside the mod folder",
            ),
            (
                manifest("m", "1.0.0", "overrides = [\"a.lua\"]"),
                ".toml or .json",
            ),
            (
                manifest("m", "1.0.0", "overrides = [\"gone.toml\"]"),
                "cannot open 'gone.toml'",
            ),
            (
                manifest("m", "1.0.0", "overrides = [\"a.toml\", \"A.toml\"]"),
                "listed twice",
            ),
            (
                manifest("m", "1.0.0", &format!("{ok}\ndependencies = [\"m\"]")),
                "on itself",
            ),
            (
                manifest(
                    "m",
                    "1.0.0",
                    &format!("{ok}\ndependencies = [\"b\", \"b\"]"),
                ),
                "'b' is listed twice",
            ),
            (
                manifest(
                    "m",
                    "1.0.0",
                    &format!("{ok}\ndependencies = [{{ id = \"b\", min = 1 }}]"),
                ),
                "a dependency is a mod id",
            ),
            ("format = ".to_string(), "poz2-mod.toml"),
        ];
        for (text, want) in cases {
            let got = tmp.refused(&text);
            assert!(got.contains(want), "wanted {want:?} in {got:?}");
            assert!(got.contains("poz2-mod.toml"), "{got:?} names no file");
        }
        tmp.write("bad/poz2-mod.json", "{}");
        assert!(
            tmp.load("bad")
                .unwrap_err()
                .to_string()
                .contains("keep one")
        );
        assert!(tmp.load("absent").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_cannot_lead_out_of_the_pack() {
        let tmp = TempDir::new();
        tmp.write("secret.toml", "x = 1");
        tmp.write(
            "m/poz2-mod.toml",
            &manifest("m", "1.0.0", "overrides = [\"a.toml\"]"),
        );
        std::os::unix::fs::symlink(tmp.0.join("secret.toml"), tmp.0.join("m/a.toml")).unwrap();
        let error = tmp.load("m").unwrap_err().to_string();
        assert!(error.contains("outside the mod folder"), "{error}");

        simple(&tmp, "s", "s", "1.0.0", "");
        std::fs::create_dir(tmp.0.join("s/scenarios")).unwrap();
        std::os::unix::fs::symlink(tmp.0.join("secret.toml"), tmp.0.join("s/scenarios/a.toml")).unwrap();
        let error = tmp.load("s").unwrap_err().to_string();
        assert!(error.contains("outside the mod folder"), "{error}");
    }

    #[test]
    fn discovery_reports_broken_packs_and_keeps_the_rest() {
        let tmp = TempDir::new();
        simple(&tmp, "native/zulu", "zulu", "1.0.0", "");
        simple(&tmp, "native/alpha", "alpha", "1.0.0", "");
        tmp.write("native/broken/poz2-mod.toml", "id = 3");
        // A folder of the older `mod.json` system is not a pack.
        tmp.write("native/legacy/mod.json", "{}");
        simple(&tmp, "workspace/examples/sample", "sample", "1.0.0", "");
        simple(&tmp, "workspace/alpha-copy", "alpha", "2.0.0", "");
        let (native, workspace) = (tmp.0.join("native"), tmp.0.join("workspace"));
        let missing = tmp.0.join("missing");
        let found =
            ModPackDiscovery::scan([native.as_path(), &workspace, &missing, native.as_path()]);
        let ids: Vec<&str> = found.packs.iter().map(|p| p.manifest.id.as_str()).collect();
        assert_eq!(ids, ["alpha", "sample", "zulu"]);
        assert_eq!(found.get("alpha").unwrap().manifest.version.major, 1);
        assert_eq!(found.errors.len(), 2, "{:?}", found.errors);
        assert!(matches!(&found.errors[0], ModManifestError::Parse { .. }));
        assert!(
            matches!(&found.errors[1], ModManifestError::DuplicateId { id, .. } if id == "alpha")
        );
    }

    #[test]
    fn the_load_order_is_explicit_and_checked() {
        let tmp = TempDir::new();
        simple(&tmp, "base", "base", "1.9.0", "");
        simple(&tmp, "addon", "addon", "1.0.0", "dependencies = [\"base\"]");
        let newer = "dependencies = [{ id = \"base\", min_version = \"1.10.0\" }]";
        simple(&tmp, "newer", "newer", "1.0.0", newer);
        let found = ModPackDiscovery::scan([tmp.0.as_path()]);
        assert_eq!(found.errors, []);

        let order = found.load_order(&["base", "addon"]).unwrap();
        assert_eq!(order[1].manifest.id, "addon");
        for (ids, want) in [
            (vec!["addon", "base"], "needs mod 'base' loaded before it"),
            (vec!["addon"], "needs mod 'base' loaded before it"),
            (
                vec!["base", "newer"],
                "1.10.0 or newer, and 1.9.0 is loaded",
            ),
            (vec!["base", "base"], "listed twice"),
            (vec!["ghost"], "not installed"),
        ] {
            let error = found.load_order(&ids).unwrap_err().to_string();
            assert!(error.contains(want), "{ids:?}: {error}");
        }
    }

    #[test]
    fn the_set_hash_depends_on_the_mods_and_their_order() {
        let tmp = TempDir::new();
        simple(&tmp, "a", "a", "1.0.0", "");
        simple(&tmp, "b", "b", "1.0.0", "");
        let [a, b] = ["a", "b"].map(|dir| tmp.load(dir).unwrap().identity());
        let hashes = BTreeSet::from([
            mod_set_hash([]),
            mod_set_hash([&a]),
            mod_set_hash([&a, &b]),
            mod_set_hash([&b, &a]),
        ]);
        assert_eq!(hashes.len(), 4);
        assert_eq!(
            mod_set_hash([&a, &b]),
            mod_set_hash(&[a.clone(), b.clone()])
        );
    }
}
