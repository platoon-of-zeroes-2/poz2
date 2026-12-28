//! Community and Steam Workshop maps: finding their `.sga` archives, reading what the lobby
//! shows of them, and telling a good one from a broken one.
//!
//! These files come from strangers and from interrupted downloads, so nothing in one may
//! stop the game. Every archive is measured against its own size before the ordinary reader
//! allocates by its numbers ([`open_map_archive`]), and what still goes wrong costs that one
//! map a line in [`CommunityMapScan::skipped`].
//!
//! **Looking** ([`scan_community_maps`]) reads the small `.info` and `.options` files and
//! hashes the archive. **Checking** ([`check_map_file`], `poz2 map-check`) also decodes the
//! terrain and every checksum.
//!
//! **The hash** of a map is the SHA-256 of its archive's bytes, the number `sha256sum`
//! prints: two players hold the same map exactly when it is equal. It does not depend on the
//! file's name or place, so a Workshop download matches a copy sent by hand.

use crate::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use poz2_vfs::{
    COH2_STEAM_APP_ID, HostOs, SgaArchive, SgaFileEntry, StorageType, normalize_vfs_path, sha256_file_hex,
    sha256_parts_hex,
};

use crate::catalog::{ScenarioFiles, catalog_entry, catalog_ord, count_points, read_info};
use crate::{
    COVER_CELL_HEAVY, COVER_CELL_LIGHT, EbpFolderIndex, MapCatalogEntry, RgbaImage, START_BUBBLE_RADIUS_M,
    ScenarioInfo, ScenarioMap, decode_minimap_tga, parse_info_lua,
};

/// Environment override for [`user_maps_dir`].
pub const MAPS_DIR_ENV: &str = "POZ2_MAPS_DIR";

const GAME_DOCUMENTS: &str = "My Games/Company of Heroes 2/mods/scenarios";
const SCAN_DEPTH: usize = 6;
/// The largest retail map is 608 m a side.
const MAX_MAP_SIDE_M: f32 = 4096.0;
const MAX_TOC_BYTES: u64 = 16 << 20;
/// The largest community `.sgb` seen unpacks to 95 MB.
const MAX_SCENARIO_BYTES: u32 = 512 << 20;
const MAX_TEXT_BYTES: u32 = 4 << 20;
const MAX_PICTURE_BYTES: u32 = 64 << 20;
const MAX_PICTURE_SIDE: u16 = 4096;
const MAX_CHUNK_DEPTH: usize = 32;

// ---------------------------------------------------------------------------------------
// where maps lie
// ---------------------------------------------------------------------------------------

/// Whose folder a map was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CommunityMapSource {
    /// The player's own [`user_maps_dir`].
    UserFolder,
    /// The game's `mods/scenarios` folder, where it keeps Workshop subscriptions.
    Subscription,
    /// Steam's `workshop/content/231430`.
    Workshop,
    /// `mods` in the install, or in a compact asset folder.
    GameFolder,
}

impl CommunityMapSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::UserFolder => "maps folder",
            Self::Subscription => "Workshop subscription",
            Self::Workshop => "Steam Workshop",
            Self::GameFolder => "game folder",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunityMapRoot {
    pub path: PathBuf,
    pub source: CommunityMapSource,
}

/// The environment the map folders depend on.
#[derive(Debug, Clone, Default)]
struct MapDirEnv {
    explicit: Option<OsString>,
    data_dir: Option<OsString>,
    xdg_config_home: Option<OsString>,
    xdg_data_home: Option<OsString>,
    home: Option<OsString>,
    appdata: Option<OsString>,
    userprofile: Option<OsString>,
    onedrive: Option<OsString>,
}

impl MapDirEnv {
    fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name);
        Self {
            explicit: var(MAPS_DIR_ENV),
            data_dir: var(poz2_vfs::DATA_DIR_ENV),
            xdg_config_home: var("XDG_CONFIG_HOME"),
            xdg_data_home: var("XDG_DATA_HOME"),
            home: var("HOME"),
            appdata: var("APPDATA"),
            userprofile: var("USERPROFILE"),
            onedrive: var("OneDrive"),
        }
    }
}

fn set(value: &Option<OsString>) -> Option<PathBuf> {
    value.as_ref().filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn resolve_user_maps_dir(os: HostOs, vars: &MapDirEnv) -> Option<PathBuf> {
    if let Some(dir) = set(&vars.explicit) {
        return Some(dir);
    }
    if let Some(dir) = set(&vars.data_dir) {
        return Some(dir.join("maps"));
    }
    let config = match os {
        HostOs::Windows => {
            set(&vars.appdata).or_else(|| Some(set(&vars.userprofile)?.join("AppData").join("Roaming")))?
        }
        // The XDG spec ignores relative values.
        HostOs::Unix => set(&vars.xdg_config_home)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(set(&vars.home)?.join(".config")))?,
    };
    Some(config.join("poz2").join("maps"))
}

/// The folder a player drops map `.sga` files into: `~/.config/poz2/maps` on Linux,
/// `%APPDATA%\poz2\maps` on Windows, `maps` in `$POZ2_DATA_DIR` for a portable install.
/// `$POZ2_MAPS_DIR` names another.
pub fn user_maps_dir() -> Option<PathBuf> {
    resolve_user_maps_dir(HostOs::current(), &MapDirEnv::from_process())
}

/// Every folder community maps may lie in, the player's own first. `coh2_dir` is the install
/// in use. Folders that do not exist are left out.
pub fn community_map_roots(coh2_dir: Option<&Path>) -> Vec<CommunityMapRoot> {
    let libraries = poz2_vfs::steam::candidate_library_roots();
    let mut roots = roots_from(HostOs::current(), &MapDirEnv::from_process(), coh2_dir, &libraries);
    let mut seen = BTreeSet::new();
    roots.retain(|r| r.path.is_dir() && seen.insert(real_path(&r.path)));
    roots
}

fn roots_from(
    os: HostOs,
    vars: &MapDirEnv,
    coh2_dir: Option<&Path>,
    libraries: &[PathBuf],
) -> Vec<CommunityMapRoot> {
    use CommunityMapSource as S;
    let mut roots = Vec::new();
    let mut add = |path: PathBuf, source| roots.push(CommunityMapRoot { path, source });
    if let Some(dir) = resolve_user_maps_dir(os, vars) {
        add(dir, S::UserFolder);
    }
    let homes = [set(&vars.userprofile), set(&vars.onedrive), set(&vars.home)];
    for home in homes.iter().flatten() {
        add(home.join("Documents").join(GAME_DOCUMENTS), S::Subscription);
    }
    if os == HostOs::Unix {
        // Feral's native Linux version of the game keeps its own copy of the tree.
        let data = set(&vars.xdg_data_home)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(set(&vars.home)?.join(".local/share")));
        if let Some(data) = data {
            let game = data.join("feral-interactive/CompanyOfHeroes2");
            add(game.join("AppData/mods/scenarios"), S::Subscription);
        }
    }
    let from_install = coh2_dir.and_then(|d| Some(d.parent()?.parent()?.to_path_buf()));
    let steamapps = libraries.iter().map(|l| l.join("steamapps")).chain(from_install);
    for apps in steamapps {
        // Proton keeps a Windows home for the game.
        let users = apps.join("compatdata").join(COH2_STEAM_APP_ID).join("pfx/drive_c/users");
        for user in sorted_children(&users) {
            add(user.join("Documents").join(GAME_DOCUMENTS), S::Subscription);
        }
        add(apps.join("workshop/content").join(COH2_STEAM_APP_ID), S::Workshop);
    }
    if let Some(dir) = coh2_dir {
        add(dir.join("mods"), S::GameFolder);
    }
    roots
}

fn real_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn sorted_children(dir: &Path) -> Vec<PathBuf> {
    let read = std::fs::read_dir(dir).into_iter().flatten();
    let mut paths: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
}

/// `.sga` files under `dir`, in path order. Links to folders are not followed.
fn find_archives(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    for path in sorted_children(dir) {
        let link = path.is_symlink();
        if path.is_dir() {
            if !link {
                find_archives(&path, depth - 1, out);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sga")) && path.is_file() {
            out.push(path);
        }
    }
}

// ---------------------------------------------------------------------------------------
// what is known of a map
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueLevel {
    /// Playable, but not as good as it should be.
    Warning,
    /// Not playable.
    Error,
}

/// Something wrong with a map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapIssue {
    pub level: IssueLevel,
    pub text: String,
}

/// One starting position, in engine metres from the middle of the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapSpawn {
    /// `1000 + slot` in Relic's files.
    pub owner_id: i32,
    pub x: f32,
    pub z: f32,
}

/// What `poz2 map-check` reads out of a map's terrain.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSummary {
    /// Height samples along x and z.
    pub height_samples: (usize, usize),
    pub height_range_m: (f32, f32),
    /// Different territory sectors on the ground.
    pub sectors: usize,
    /// Share of the map a squad can walk on, `None` when the map does not say.
    pub passable: Option<f32>,
    pub cover_cells: usize,
    pub light_cells: usize,
    pub heavy_cells: usize,
    pub negative_cells: usize,
    /// Walls, fences, wrecks and the like that give cover one by one.
    pub cover_objects: usize,
    pub placed_entities: usize,
}

/// One community map.
#[derive(Debug, Clone)]
pub struct CommunityMap {
    /// The `.sga` (or loose `.sgb`) it came from.
    pub file: PathBuf,
    /// The map's identity, 64 hex digits; see the module's notes.
    pub sha256: String,
    /// What the lobby lists. Its name is resolved without the game's string table.
    pub entry: MapCatalogEntry,
    pub width_m: f32,
    pub height_m: f32,
    pub spawns: Vec<MapSpawn>,
    /// Points that can be captured, resource and victory points included.
    pub capture_points: usize,
    /// Files of the archive outside `data/scenarios/`. A map has no use for any: laid over
    /// the game, they change it for whoever has this map, and lockstep breaks.
    pub foreign_files: usize,
    /// Files of the archive lie where the game keeps its own multiplayer maps
    /// (`scenarios/mp/`, not its `community` folder), so it may replace one.
    pub among_official: bool,
    /// Filled by [`check_map_file`] only.
    pub terrain: Option<TerrainSummary>,
    pub issues: Vec<MapIssue>,
}

impl CommunityMap {
    /// Nothing is wrong that keeps a match from being played on it.
    pub fn is_playable(&self) -> bool {
        self.issues.iter().all(|i| i.level != IssueLevel::Error)
    }

    /// The archive only adds a map: it neither replaces one of the game's nor changes
    /// anything else of it, so having it mounted cannot alter another match.
    pub fn only_adds_a_map(&self) -> bool {
        self.foreign_files == 0 && !self.among_official
    }

    /// The minimap picture, when the map carries one. Reads the file again.
    pub fn load_minimap(&self) -> Option<RgbaImage> {
        let path = self.entry.minimap_path.as_deref()?;
        guarded(|| {
            let files = MapFiles::open(&self.file)?;
            let bytes = files.read(path, MAX_PICTURE_BYTES)?;
            let side = |at: usize| bytes.get(at..at + 2).map_or(u16::MAX, |b| u16::from_le_bytes([b[0], b[1]]));
            // The decoder allocates by the size the header claims.
            if side(12).max(side(14)) > MAX_PICTURE_SIDE {
                return Err("the minimap picture is too large".into());
            }
            decode_minimap_tga(&bytes).ok_or_else(|| "the minimap picture cannot be read".into())
        })
        .ok()
    }

    fn issue(&mut self, level: IssueLevel, text: impl Into<String>) {
        self.issues.push(MapIssue { level, text: text.into() });
    }
}

/// An archive that gave no map, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedArchive {
    pub file: PathBuf,
    pub why: String,
}

/// What [`scan_community_maps`] found.
#[derive(Debug, Clone, Default)]
pub struct CommunityMapScan {
    /// Playable maps, ordered like the lobby's list: by players, then name. No scenario path
    /// and no hash appears twice.
    pub maps: Vec<CommunityMap>,
    /// Broken archives, and maps another archive already gives in a different version.
    pub skipped: Vec<SkippedArchive>,
    /// Further copies of a map already found.
    pub duplicates: usize,
}

impl CommunityMapScan {
    pub fn by_hash(&self, sha256: &str) -> Option<&CommunityMap> {
        self.maps.iter().find(|m| m.sha256.eq_ignore_ascii_case(sha256))
    }
}

/// Look through `roots` for map archives. Archives without a map in them (skins, tuning
/// packs) are passed over in silence. When two archives give one scenario path, the first
/// root's wins. Reads every archive once in full, for its hash: run it off the main thread.
pub fn scan_community_maps(roots: &[CommunityMapRoot]) -> CommunityMapScan {
    let mut scan = CommunityMapScan::default();
    let mut files = Vec::new();
    for root in roots {
        find_archives(&root.path, SCAN_DEPTH, &mut files);
    }
    let mut seen_files = BTreeSet::new();
    let mut hashes: BTreeSet<String> = BTreeSet::new();
    let mut paths: BTreeMap<String, PathBuf> = BTreeMap::new();
    for file in files {
        if !seen_files.insert(real_path(&file)) {
            continue;
        }
        let skip = |why: String| SkippedArchive { file: file.clone(), why };
        let maps = match guarded(|| read_maps(&MapFiles::open(&file)?)) {
            Ok(maps) => maps,
            Err(why) => {
                scan.skipped.push(skip(why));
                continue;
            }
        };
        if maps.is_empty() {
            continue;
        }
        if !hashes.insert(maps[0].sha256.clone()) {
            scan.duplicates += 1;
            continue;
        }
        for map in maps {
            if let Some(bad) = map.issues.iter().find(|i| i.level == IssueLevel::Error) {
                scan.skipped.push(skip(format!("{}: {}", map.entry.display_name, bad.text)));
            } else if let Some(other) = paths.get(&map.entry.scenario_path) {
                scan.skipped.push(skip(format!(
                    "{}: another version of this map is in {}",
                    map.entry.display_name,
                    other.display()
                )));
            } else {
                paths.insert(map.entry.scenario_path.clone(), file.clone());
                scan.maps.push(map);
            }
        }
    }
    scan.maps.sort_by(|a, b| catalog_ord(&a.entry, &b.entry));
    scan
}

/// Check one map file thoroughly: an `.sga`, or an `.sgb` with its `.info` beside it. Every
/// checksum is tested and the terrain is decoded. `ebp_folders` names the blueprint folders
/// of the installed game; without it props whose cover only their folder tells are missed.
///
/// `Err` is a file that cannot be read as a map at all; a broken map in a readable file has
/// [`IssueLevel::Error`] issues.
pub fn check_map_file(file: &Path, ebp_folders: Option<&EbpFolderIndex>) -> Result<Vec<CommunityMap>, String> {
    let (files, mut maps, damaged) = guarded(|| {
        let files = MapFiles::open(file)?;
        let maps = read_maps(&files)?;
        let damaged = files.damaged();
        Ok((files, maps, damaged))
    })?;
    if maps.is_empty() {
        return Err("no scenario (.sgb) inside".into());
    }
    for map in &mut maps {
        for text in &damaged {
            map.issue(IssueLevel::Error, text.clone());
        }
        match guarded(|| read_terrain(&files, map, ebp_folders)) {
            Ok((terrain, issues)) => {
                map.terrain = Some(terrain);
                map.issues.extend(issues);
            }
            Err(why) => map.issue(IssueLevel::Error, format!("the terrain cannot be read: {why}")),
        }
        map.issues.sort_by_key(|i| std::cmp::Reverse(i.level));
    }
    Ok(maps)
}

/// `work`, with a panic in one of the format readers turned into an error.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the file is damaged".into()))
}

// ---------------------------------------------------------------------------------------
// reading files that may be damaged
// ---------------------------------------------------------------------------------------

/// The files of one map archive, or of one loose scenario, by VFS path.
enum MapFiles {
    Archive {
        file: PathBuf,
        archive: SgaArchive,
        index: BTreeMap<String, usize>,
    },
    Loose {
        file: PathBuf,
        files: BTreeMap<String, PathBuf>,
    },
}

impl MapFiles {
    fn open(file: &Path) -> Result<Self, String> {
        let is = |ext: &str| file.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
        if is("sgb") {
            return Self::open_loose(file);
        }
        if !is("sga") {
            return Err("not a map file: expected .sga or .sgb".into());
        }
        let archive = open_map_archive(file)?;
        let index = archive.files.iter().enumerate().map(|(i, f)| (vfs_path(f), i)).collect();
        Ok(Self::Archive { file: file.to_path_buf(), archive, index })
    }

    fn open_loose(file: &Path) -> Result<Self, String> {
        if !file.is_file() {
            return Err("no such file".into());
        }
        let stem = file.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        let dir = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut files = BTreeMap::new();
        for path in sorted_children(dir) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            let ours = name.strip_prefix(&stem).is_some_and(|rest| rest.starts_with(['.', '_']));
            if ours && path.is_file() {
                files.insert(format!("data/scenarios/mp/{stem}/{name}"), path);
            }
        }
        Ok(Self::Loose { file: file.to_path_buf(), files })
    }

    fn file(&self) -> &Path {
        match self {
            Self::Archive { file, .. } | Self::Loose { file, .. } => file,
        }
    }

    fn paths(&self) -> Vec<&str> {
        match self {
            Self::Archive { index, .. } => index.keys().map(String::as_str).collect(),
            Self::Loose { files, .. } => files.keys().map(String::as_str).collect(),
        }
    }

    /// The bytes of `path`, refused when they are more than `limit`.
    fn read(&self, path: &str, limit: u32) -> Result<Vec<u8>, String> {
        let missing = || format!("{path} is missing");
        let too_large = || format!("{path} is too large");
        match self {
            Self::Archive { archive, index, .. } => {
                let entry = &archive.files[*index.get(path).ok_or_else(missing)?];
                if entry.compressed_len.max(entry.uncompressed_len) > limit {
                    return Err(too_large());
                }
                archive.read_file(entry, true).map_err(|e| e.to_string())
            }
            Self::Loose { files, .. } => {
                let file = files.get(path).ok_or_else(missing)?;
                let len = file.metadata().map_err(|e| e.to_string())?.len();
                if len > u64::from(limit) {
                    return Err(too_large());
                }
                std::fs::read(file).map_err(|e| e.to_string())
            }
        }
    }

    fn hash(&self) -> Result<String, String> {
        match self {
            Self::Archive { file, .. } => sha256_file_hex(file).map_err(|e| e.to_string()),
            Self::Loose { files, .. } => {
                let mut parts = Vec::new();
                for path in files.keys() {
                    parts.push(path.clone().into_bytes());
                    parts.push(self.read(path, MAX_SCENARIO_BYTES)?);
                }
                Ok(sha256_parts_hex(parts.iter().map(Vec::as_slice)))
            }
        }
    }

    /// Files of an archive whose checksum is wrong.
    fn damaged(&self) -> Vec<String> {
        let Self::Archive { archive, .. } = self else { return Vec::new() };
        let bad = |f: &&SgaFileEntry| {
            // As stored: the checksum is over the packed bytes.
            let stored = SgaFileEntry { storage_type: StorageType::Stored, ..(*f).clone() };
            archive.read_file(&stored, true).is_err()
        };
        archive.files.iter().filter(bad).map(|f| format!("{} is damaged", vfs_path(f))).collect()
    }
}

impl ScenarioFiles for MapFiles {
    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        self.read(path, MAX_TEXT_BYTES).ok()
    }

    fn has_file(&self, path: &str) -> bool {
        match self {
            Self::Archive { index, .. } => index.contains_key(path),
            Self::Loose { files, .. } => files.contains_key(path),
        }
    }
}

fn vfs_path(f: &SgaFileEntry) -> String {
    let (alias, path) = (normalize_vfs_path(&f.alias), &f.path);
    if alias.is_empty() || *path == alias || path.starts_with(&format!("{alias}/")) {
        path.clone()
    } else {
        format!("{alias}/{path}")
    }
}

/// [`SgaArchive::open`] for a file nobody vouches for: its table of contents is measured
/// first, so a damaged count is an error and not an allocation of gigabytes, and every
/// file must lie inside the archive (a download cut short is found here).
fn open_map_archive(path: &Path) -> Result<SgaArchive, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut f = File::open(path).map_err(io)?;
    let len = f.metadata().map_err(io)?.len();
    let mut header = [0u8; 0x98];
    f.read_exact(&mut header).map_err(|_| "not an SGA archive: too short".to_string())?;
    if &header[..8] != b"_ARCHIVE" {
        return Err("not an SGA archive".into());
    }
    let u32_at = |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let toc_len = u64::from(u32_at(&header, 0x8c));
    if !(40..=MAX_TOC_BYTES).contains(&toc_len) || toc_len + 0x98 > len {
        return Err("damaged table of contents".into());
    }
    let mut toc = vec![0u8; toc_len as usize];
    f.seek(SeekFrom::Start(0x98)).map_err(io)?;
    f.read_exact(&mut toc).map_err(io)?;
    let field = |i: usize| u32_at(&toc, i * 4) as usize;
    let fits = |at: usize, count: usize, size: usize| {
        count.checked_mul(size).and_then(|n| n.checked_add(at)).is_some_and(|end| end <= toc.len())
    };
    let (folder_at, folders) = (field(2), field(3));
    let files = field(5);
    if field(1) > 16 || !fits(field(0), field(1), 148) || !fits(folder_at, folders, 20) || !fits(field(4), files, 30) {
        return Err("damaged table of contents".into());
    }
    // The reader walks each folder's span of files once a root: overlapping spans of a
    // damaged table would keep it busy for minutes.
    let span = |i: usize| {
        let row = folder_at + i * 20;
        (u32_at(&toc, row + 16) as usize).min(files).saturating_sub(u32_at(&toc, row + 12) as usize)
    };
    if (0..folders).map(span).sum::<usize>() > files.saturating_mul(4) {
        return Err("damaged table of contents".into());
    }
    let archive = SgaArchive::open(path).map_err(|e| e.to_string())?;
    let inside = |f: &SgaFileEntry| {
        archive.data_offset + u64::from(f.data_rel_offset) + u64::from(f.compressed_len) <= len
    };
    match archive.files.iter().find(|f| !inside(f)) {
        Some(f) => Err(format!("cut short: {} is not complete", vfs_path(f))),
        None => Ok(archive),
    }
}

/// Whether the chunks of a scenario nest sanely. The chunky reader recurses into folders and
/// trusts the header size, and a stack overflow cannot be caught.
fn check_chunks(bytes: &[u8]) -> Result<(), String> {
    let damaged = || "damaged scenario file".to_string();
    let u32_at = |at: usize| -> Option<usize> {
        let b = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let start = u32_at(24).ok_or_else(damaged)?;
    let head = u32_at(28).ok_or_else(damaged)?;
    if head != 28 {
        return Err(damaged());
    }
    let mut open = vec![(start, bytes.len(), 0usize)];
    while let Some((mut at, end, depth)) = open.pop() {
        while at + head <= end {
            let size = u32_at(at + 12).ok_or_else(damaged)?;
            let name = u32_at(at + 16).ok_or_else(damaged)?;
            let data = at + head + name;
            if data + size > end || depth > MAX_CHUNK_DEPTH {
                return Err(damaged());
            }
            if bytes.get(at..at + 4) == Some(b"FOLD") {
                open.push((data, data + size, depth + 1));
            }
            at = data + size;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// reading a map
// ---------------------------------------------------------------------------------------

/// Every scenario of `files` as far as its small files tell. Empty for an archive that is no
/// map.
fn read_maps(files: &MapFiles) -> Result<Vec<CommunityMap>, String> {
    let paths = files.paths();
    let scenarios: Vec<&str> =
        paths.iter().copied().filter(|p| p.starts_with("data/scenarios/") && p.ends_with(".sgb")).collect();
    if scenarios.is_empty() {
        return Ok(Vec::new());
    }
    let foreign_files = paths.iter().filter(|p| !p.starts_with("data/scenarios/")).count();
    let official = |p: &&str| p.starts_with("data/scenarios/mp/") && !p.starts_with("data/scenarios/mp/community/");
    let among_official = matches!(files, MapFiles::Archive { .. }) && paths.iter().any(official);
    let sha256 = files.hash()?;
    let read = |path: &&str| CommunityMap { foreign_files, among_official, ..read_map(files, path, &sha256) };
    let mut maps: Vec<CommunityMap> = scenarios.iter().map(read).collect();
    for map in &mut maps {
        check_archive(map);
    }
    Ok(maps)
}

fn read_map(files: &MapFiles, path: &str, sha256: &str) -> CommunityMap {
    let base = path.trim_end_matches(".sgb");
    let text = read_info(files, base);
    let info = parse_info_lua(text.as_deref().unwrap_or_default());
    let is_start = |name: &str| name.to_ascii_lowercase().contains("starting_position");
    let starts = info.points.iter().filter(|p| is_start(&p.ebp_name));
    let mut map = CommunityMap {
        file: files.file().to_path_buf(),
        sha256: sha256.to_string(),
        entry: catalog_entry(files, path, text.as_deref().unwrap_or_default(), &info, None),
        width_m: info.playable_width,
        height_m: info.playable_height,
        spawns: starts.map(|p| MapSpawn { owner_id: p.owner_id, x: p.x, z: p.y }).collect(),
        capture_points: count_points(&info.points).capture,
        foreign_files: 0,
        among_official: false,
        terrain: None,
        issues: Vec::new(),
    };
    if text.is_none() {
        map.issue(IssueLevel::Error, "its .info file is missing or unreadable, so it has no starts and no points");
    } else {
        check_layout(&mut map, &info);
    }
    map
}

fn size_is_sane(map: &CommunityMap) -> bool {
    [map.width_m, map.height_m].iter().all(|side| (32.0..=MAX_MAP_SIDE_M).contains(side))
}

/// What the `.info` file alone tells about a map being playable.
fn check_layout(map: &mut CommunityMap, info: &ScenarioInfo) {
    use IssueLevel::{Error, Warning};
    let (width, height) = (map.width_m, map.height_m);
    if !size_is_sane(map) {
        map.issue(Error, format!("impossible size {width} x {height} m"));
    }
    let starts = map.spawns.clone();
    match starts.len() {
        0 | 1 => map.issue(Error, format!("{} starting position(s); a match needs two", starts.len())),
        n if n > 8 => map.issue(Error, format!("{n} starting positions; a match has at most 8 players")),
        n if n % 2 == 1 => map.issue(Warning, format!("{n} starting positions: the teams are uneven")),
        _ => {}
    }
    for (i, s) in starts.iter().enumerate() {
        // Written so that a NaN counts as outside.
        let margin = (width * 0.5 - s.x.abs()).min(height * 0.5 - s.z.abs());
        let at = format!("start {} at ({:.0}, {:.0})", i + 1, s.x, s.z);
        if !s.x.is_finite() || !s.z.is_finite() || margin < 0.0 {
            map.issue(Error, format!("{at} is off the map"));
        } else if margin < START_BUBBLE_RADIUS_M {
            map.issue(
                Warning,
                format!("{at} is {margin:.0} m from the edge; a base needs {START_BUBBLE_RADIUS_M:.0} m"),
            );
        }
        if starts[..i].iter().any(|o| (o.x - s.x).phypot(o.z - s.z) < 1.0) {
            map.issue(Error, format!("{at} lies on another start"));
        }
    }
    if starts.len() >= 2 && info.max_players as usize != starts.len() {
        map.issue(Warning, format!("made for {} players but has {} starts", info.max_players, starts.len()));
    }
    let (vp, fuel, mun) = (map.entry.vp_count, map.entry.fuel_count, map.entry.mun_count);
    if map.capture_points == 0 {
        map.issue(Error, "no point to capture");
    } else if vp == 0 {
        map.issue(Warning, "no victory points: it can only be won by annihilation");
    }
    if map.capture_points > 0 && (fuel == 0 || mun == 0) {
        map.issue(Warning, format!("{fuel} fuel and {mun} munitions points"));
    }
    if map.entry.minimap_path.is_none() {
        map.issue(Warning, "no minimap picture");
    }
}

/// What else the archive would do to the game.
fn check_archive(map: &mut CommunityMap) {
    if map.among_official {
        map.issue(IssueLevel::Warning, "uses a place among the game's own maps and may replace one");
    }
    if map.foreign_files > 0 {
        let text = format!("{} file(s) that are no part of a map and would change the game", map.foreign_files);
        map.issue(IssueLevel::Warning, text);
    }
}

fn read_terrain(
    files: &MapFiles,
    map: &CommunityMap,
    ebp_folders: Option<&EbpFolderIndex>,
) -> Result<(TerrainSummary, Vec<MapIssue>), String> {
    if !size_is_sane(map) {
        return Err("the map's size is impossible".into());
    }
    let path = &map.entry.scenario_path;
    let bytes = files.read(path, MAX_SCENARIO_BYTES)?;
    check_chunks(&bytes)?;
    let base = path.trim_end_matches(".sgb");
    let info = parse_info_lua(&read_info(files, base).unwrap_or_default());
    let loaded = ScenarioMap::from_sgb_bytes_with_folders(base.to_string(), info, &bytes, ebp_folders)
        .map_err(|e| e.to_string())?;
    drop(bytes);

    let mut issues = Vec::new();
    let mut warn = |text: String| issues.push(MapIssue { level: IssueLevel::Warning, text });
    let sectors: BTreeSet<u8> =
        loaded.territory.iter().flat_map(|t| &t.sectors).copied().filter(|&s| s != 0).collect();
    if sectors.is_empty() {
        warn("no territory sectors: points give no ground and no supply lines".into());
    }
    match &loaded.impass {
        Some(grid) => {
            for (i, s) in map.spawns.iter().enumerate() {
                if !grid.is_passable_world(s.x, s.z, map.width_m, map.height_m) {
                    warn(format!("start {} stands on ground squads cannot walk on", i + 1));
                }
            }
        }
        None => warn("no pathfinding grid".into()),
    }
    let field = &loaded.heightfield;
    if !field.min_height.is_finite() || !field.max_height.is_finite() {
        return Err("no usable heights".into());
    }
    let cells = &loaded.cover.cells;
    let count = |level: u8| cells.iter().filter(|&&c| c == level).count();
    let summary = TerrainSummary {
        height_samples: (field.width, field.height),
        height_range_m: (field.min_height, field.max_height),
        sectors: sectors.len(),
        passable: loaded.impass.as_ref().map(|g| g.passable_ratio()),
        cover_cells: cells.len(),
        light_cells: count(COVER_CELL_LIGHT),
        heavy_cells: count(COVER_CELL_HEAVY),
        negative_cells: loaded.cover.negative_cell_count(),
        cover_objects: loaded.cover.objects.len(),
        placed_entities: loaded.placed_entities.len(),
    };
    Ok((summary, issues))
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_vfs::asset_packer::write_archive;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("poz2-community-maps-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn root(&self, source: CommunityMapSource) -> CommunityMapRoot {
            CommunityMapRoot { path: self.0.clone(), source }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn crc(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    /// An SGA archive at `to` with `entries` of `(path below data/, bytes)`.
    fn write_sga(to: &Path, entries: &[(String, Vec<u8>)]) {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        let raw = to.with_extension("raw");
        let mut data = Vec::new();
        let mut files = Vec::new();
        for (path, bytes) in entries {
            files.push(SgaFileEntry {
                path: path.clone(),
                alias: "data".into(),
                data_rel_offset: data.len() as u32,
                compressed_len: bytes.len() as u32,
                uncompressed_len: bytes.len() as u32,
                mtime: 0,
                verification_type: 1,
                storage_type: StorageType::Stored,
                crc32: crc(bytes),
            });
            data.extend_from_slice(bytes);
        }
        std::fs::write(&raw, &data).unwrap();
        let all: Vec<usize> = (0..files.len()).collect();
        let source = SgaArchive {
            path: raw.clone(),
            name: "map".into(),
            version: 7,
            data_offset: 0,
            block_size: 262_144,
            tocs: Vec::new(),
            files,
        };
        write_archive(&source, &all, to, &mut |_| Ok(())).unwrap();
        std::fs::remove_file(raw).unwrap();
    }

    fn chunk(kind: &[u8; 4], id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = [&kind[..], id].concat();
        for v in [1, payload.len() as u32, 0, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(payload);
        out
    }

    fn chunky(roots: &[u8]) -> Vec<u8> {
        let mut out = b"Relic Chunky\r\n\x1a\0".to_vec();
        for v in [3u32, 0, 36, 28, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(roots);
        out
    }

    /// A scenario of nothing but a flat 2x2 height field.
    fn flat_sgb() -> Vec<u8> {
        let mut heights = Vec::new();
        for v in [2u32, 2] {
            heights.extend_from_slice(&v.to_le_bytes());
        }
        for v in [1.0f32; 4] {
            heights.extend_from_slice(&v.to_le_bytes());
        }
        let mut inner = chunk(b"DATA", b"HFLD", &heights);
        for id in [b"HITE", b"TERR", b"GEWD", b"SCEN"] {
            inner = chunk(b"FOLD", id, &inner);
        }
        chunky(&inner)
    }

    const START: &str = "starting_position_shared_territory";
    const LAYOUT: [(&str, f32, f32); 5] = [
        (START, -80.0, 0.0),
        (START, 80.0, 0.0),
        ("victory_point", 0.0, 0.0),
        ("territory_fuel_point", 0.0, 40.0),
        ("territory_munitions_point", 0.0, -40.0),
    ];

    fn info(name: &str, side: f32, points: &[(&str, f32, f32)]) -> Vec<u8> {
        let mut text =
            format!("HeaderInfo = \n{{\nscenarioname = \"{name}\",\nmaxplayers = 2,\nmapsize = \n{{\n{side},\n{side},\n}},\n");
        text += "point_positions = \n{\n";
        for (i, (ebp, x, y)) in points.iter().enumerate() {
            let owner = if *ebp == START { 1000 + i } else { 0 };
            text += &format!("{{\nx = {x},\ny = {y},\nowner_id = {owner},\nebp_name = \"{ebp}\",\n}},\n");
        }
        (text + "},\n}\n").into_bytes()
    }

    fn map_files(stem: &str, info: Vec<u8>) -> Vec<(String, Vec<u8>)> {
        let base = format!("scenarios/mp/community/{stem}/{stem}");
        vec![(format!("{base}.sgb"), flat_sgb()), (format!("{base}.info"), info)]
    }

    fn good_map(to: &Path, stem: &str) {
        write_sga(to, &map_files(stem, info(stem, 256.0, &LAYOUT)));
    }

    fn texts(map: &CommunityMap, level: IssueLevel) -> Vec<&str> {
        map.issues.iter().filter(|i| i.level == level).map(|i| i.text.as_str()).collect()
    }

    #[test]
    fn a_map_archive_is_found_with_its_starts_points_and_hash() {
        let dir = TempDir::new("found");
        let file = dir.0.join("deep/er/snowy.sga");
        good_map(&file, "2p_snowy");
        write_sga(&dir.0.join("skin.sga"), &[("art/skin.rgt".into(), b"paint".to_vec())]);
        std::fs::write(dir.0.join("readme.txt"), b"hello").unwrap();

        let scan = scan_community_maps(&[dir.root(CommunityMapSource::UserFolder)]);
        assert_eq!(scan.skipped, []);
        assert_eq!(scan.maps.len(), 1);
        let map = &scan.maps[0];
        assert!(map.is_playable() && map.only_adds_a_map());
        assert_eq!(map.entry.scenario_path, "data/scenarios/mp/community/2p_snowy/2p_snowy.sgb");
        assert_eq!((map.width_m, map.height_m), (256.0, 256.0));
        assert_eq!((map.entry.vp_count, map.entry.fuel_count, map.entry.mun_count), (1, 1, 1));
        assert_eq!(map.spawns.len(), 2);
        assert_eq!(map.spawns[0], MapSpawn { owner_id: 1000, x: -80.0, z: 0.0 });
        assert_eq!(map.sha256, sha256_file_hex(&file).unwrap());
        assert!(scan.by_hash(&map.sha256.to_uppercase()).is_some());
        assert!(map.load_minimap().is_none());
    }

    #[test]
    fn the_hash_follows_the_content_and_not_the_name() {
        let dir = TempDir::new("hash");
        good_map(&dir.0.join("a.sga"), "2p_one");
        std::fs::copy(dir.0.join("a.sga"), dir.0.join("copy.sga")).unwrap();
        good_map(&dir.0.join("b.sga"), "2p_two");
        let scan = scan_community_maps(&[dir.root(CommunityMapSource::Workshop)]);
        assert_eq!((scan.maps.len(), scan.duplicates), (2, 1));
        assert_ne!(scan.maps[0].sha256, scan.maps[1].sha256);
    }

    #[test]
    fn the_first_folder_wins_when_two_versions_of_a_map_exist() {
        let (mine, workshop) = (TempDir::new("mine"), TempDir::new("workshop"));
        good_map(&mine.0.join("z.sga"), "2p_same");
        write_sga(&workshop.0.join("a.sga"), &map_files("2p_same", info("older", 256.0, &LAYOUT)));
        let scan = scan_community_maps(&[
            mine.root(CommunityMapSource::UserFolder),
            workshop.root(CommunityMapSource::Workshop),
        ]);
        assert_eq!(scan.maps.len(), 1);
        assert!(scan.maps[0].file.starts_with(&mine.0));
        assert!(scan.skipped[0].why.contains("another version"));
    }

    #[test]
    fn a_layout_nobody_can_play_is_an_error() {
        let dir = TempDir::new("layout");
        let check = |info: Vec<u8>| {
            let file = dir.0.join("m.sga");
            write_sga(&file, &map_files("2p_m", info));
            check_map_file(&file, None).unwrap().remove(0)
        };
        let good = check(info("m", 256.0, &LAYOUT));
        assert!(good.is_playable(), "{:?}", good.issues);
        assert_eq!(good.terrain.as_ref().unwrap().height_samples, (2, 2));

        let lonely = check(info("m", 256.0, &LAYOUT[1..]));
        assert!(texts(&lonely, IssueLevel::Error)[0].contains("a match needs two"));
        let bare = check(info("m", 256.0, &LAYOUT[..2]));
        assert!(texts(&bare, IssueLevel::Error)[0].contains("no point to capture"));
        let small = check(info("m", 100.0, &LAYOUT));
        assert!(texts(&small, IssueLevel::Error)[0].contains("off the map"));
        for side in [f32::NAN, f32::INFINITY, -5.0, 0.0, 1.0e9] {
            assert!(!check(info("m", side, &LAYOUT)).is_playable(), "{side}");
        }
        let edge = check(info("m", 180.0, &LAYOUT));
        assert!(edge.is_playable());
        assert!(texts(&edge, IssueLevel::Warning).iter().any(|t| t.contains("from the edge")));
        let no_vp = check(info("m", 256.0, &[LAYOUT[0], LAYOUT[1], LAYOUT[3]]));
        assert!(no_vp.is_playable());
        assert!(texts(&no_vp, IssueLevel::Warning).iter().any(|t| t.contains("no victory points")));
    }

    #[test]
    fn an_archive_that_changes_the_game_is_told_apart() {
        let dir = TempDir::new("foreign");
        let mut files = map_files("2p_m", info("m", 256.0, &LAYOUT));
        files.push(("art/tank.rgt".into(), b"x".to_vec()));
        write_sga(&dir.0.join("m.sga"), &files);
        let scan = scan_community_maps(&[dir.root(CommunityMapSource::Workshop)]);
        assert!(scan.maps[0].is_playable() && !scan.maps[0].only_adds_a_map());

        let place = |(path, bytes): (String, Vec<u8>)| (path.replace("/community/", "/"), bytes);
        write_sga(
            &dir.0.join("m.sga"),
            &map_files("2p_m", info("m", 256.0, &LAYOUT)).into_iter().map(place).collect::<Vec<_>>(),
        );
        let scan = scan_community_maps(&[dir.root(CommunityMapSource::Workshop)]);
        assert!(scan.maps[0].is_playable() && !scan.maps[0].only_adds_a_map());
    }

    #[test]
    fn a_flipped_byte_in_the_terrain_is_reported() {
        let dir = TempDir::new("crc");
        let file = dir.0.join("m.sga");
        good_map(&file, "2p_m");
        let mut bytes = std::fs::read(&file).unwrap();
        let at = bytes.windows(4).position(|w| w == b"HFLD").unwrap() + 40;
        bytes[at] ^= 1;
        std::fs::write(&file, bytes).unwrap();
        let map = check_map_file(&file, None).unwrap().remove(0);
        assert!(texts(&map, IssueLevel::Error).iter().any(|t| t.contains("2p_m.sgb is damaged")));
    }

    #[test]
    fn no_damage_to_an_archive_can_stop_the_scan() {
        let dir = TempDir::new("damage");
        let file = dir.0.join("m.sga");
        good_map(&file, "2p_m");
        let good = std::fs::read(&file).unwrap();
        let roots = [dir.root(CommunityMapSource::Workshop)];
        // Cut short anywhere.
        for len in (0..good.len()).step_by(7) {
            std::fs::write(&file, &good[..len]).unwrap();
            let scan = scan_community_maps(&roots);
            assert_eq!((scan.maps.len(), scan.skipped.len()), (0, 1), "cut at {len}");
            assert!(check_map_file(&file, None).is_err());
        }
        // Any byte wrong: whatever comes of it, it comes back.
        for at in 0..good.len() {
            for value in [0x00, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                std::fs::write(&file, &bad).unwrap();
                scan_community_maps(&roots);
                let _ = check_map_file(&file, None);
            }
        }
    }

    #[test]
    fn a_scenario_nested_too_deep_is_refused_before_it_is_read() {
        let mut inner = Vec::new();
        for _ in 0..20_000 {
            inner = chunk(b"FOLD", b"DEEP", &inner);
        }
        assert!(check_chunks(&chunky(&inner)).is_err());
        assert!(check_chunks(&flat_sgb()).is_ok());
        assert!(check_chunks(b"Relic Chunky").is_err());
    }

    #[test]
    fn a_loose_scenario_is_checked_with_the_files_beside_it() {
        let dir = TempDir::new("loose");
        let sgb = dir.0.join("2p_m.sgb");
        std::fs::write(&sgb, flat_sgb()).unwrap();
        let map = check_map_file(&sgb, None).unwrap().remove(0);
        assert!(texts(&map, IssueLevel::Error)[0].contains(".info"));
        std::fs::write(dir.0.join("2p_m.info"), info("m", 256.0, &LAYOUT)).unwrap();
        std::fs::write(dir.0.join("2p_mountain.info"), b"another map").unwrap();
        let map = check_map_file(&sgb, None).unwrap().remove(0);
        assert!(map.is_playable(), "{:?}", map.issues);
        let hash = map.sha256.clone();
        assert_eq!(check_map_file(&sgb, None).unwrap()[0].sha256, hash);
        std::fs::write(dir.0.join("2p_m.info"), info("n", 256.0, &LAYOUT)).unwrap();
        assert_ne!(check_map_file(&sgb, None).unwrap()[0].sha256, hash);
        assert!(check_map_file(&dir.0.join("missing.sgb"), None).is_err());
        assert!(check_map_file(&dir.0, None).is_err());
    }

    #[test]
    fn the_folders_of_steam_proton_and_the_player_are_all_looked_in() {
        let env = |pairs: &[(&str, &str)]| {
            let get = |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| OsString::from(p.1));
            MapDirEnv {
                explicit: get("explicit"),
                data_dir: get("data"),
                xdg_config_home: get("xdg"),
                home: get("home"),
                appdata: get("appdata"),
                ..MapDirEnv::default()
            }
        };
        let dir = |os, pairs: &[(&str, &str)]| resolve_user_maps_dir(os, &env(pairs));
        let unix = HostOs::Unix;
        assert_eq!(dir(unix, &[("home", "/h")]), Some("/h/.config/poz2/maps".into()));
        assert_eq!(dir(unix, &[("home", "/h"), ("xdg", "/x")]), Some("/x/poz2/maps".into()));
        assert_eq!(dir(unix, &[("home", "/h"), ("xdg", "rel")]), Some("/h/.config/poz2/maps".into()));
        assert_eq!(dir(unix, &[("home", "/h"), ("data", "/d")]), Some("/d/maps".into()));
        assert_eq!(dir(unix, &[("explicit", "/e"), ("data", "/d")]), Some("/e".into()));
        assert_eq!(dir(unix, &[]), None);
        let roaming = PathBuf::from("R").join("poz2").join("maps");
        assert_eq!(dir(HostOs::Windows, &[("appdata", "R")]), Some(roaming));

        let steam = TempDir::new("steam");
        let users = steam.0.join("steamapps/compatdata/231430/pfx/drive_c/users/steamuser");
        std::fs::create_dir_all(&users).unwrap();
        let install = steam.0.join("steamapps/common/Company of Heroes 2");
        let roots = roots_from(unix, &env(&[("home", "/h")]), Some(&install), &[]);
        let has = |path: PathBuf, source| assert!(roots.contains(&CommunityMapRoot { path, source }));
        has(steam.0.join("steamapps/workshop/content/231430"), CommunityMapSource::Workshop);
        has(users.join("Documents").join(GAME_DOCUMENTS), CommunityMapSource::Subscription);
        has(Path::new("/h/Documents").join(GAME_DOCUMENTS), CommunityMapSource::Subscription);
        has(install.join("mods"), CommunityMapSource::GameFolder);
        assert_eq!(roots[0].source, CommunityMapSource::UserFolder);
    }

    /// Reads whatever maps this machine has; none is a pass.
    #[test]
    fn real_subscriptions_are_read_without_trouble() {
        let roots = community_map_roots(None);
        let scan = scan_community_maps(&roots);
        for map in &scan.maps {
            assert_eq!(map.sha256.len(), 64);
            assert!(map.spawns.len() >= 2);
        }
    }
}
