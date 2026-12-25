//! Native POZ2 mods and retail Company of Heroes 2 `.sga` tuning packs.
//!
//! Native mods live in `<data dir>/mods/<mod-folder>/` (`~/.local/share/poz2/mods` on
//! Linux, `%APPDATA%\poz2\mods` on Windows; override with
//! `POZ2_MODS_DIR`). Each folder has a `mod.json`, an optional `tuning.json`,
//! and optional `data/` and `attrib/` trees that overlay the VFS.
//!
//! Overlay order for an enabled stack, lowest priority first:
//! 1. base game entries already mounted by [`Vfs::mount`](crate::Vfs::mount)
//! 2. mod `.sga` archives
//! 3. mod loose `data/` and `attrib/` files
//!
//! Within one layer, a higher `priority` wins. Equal priorities break ties by
//! mod id, then root path, so the same set of mods always merges the same way.
//! Loose files beat archives from any priority. Nothing here writes to a CoH2
//! install.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::sga::SgaArchive;
use crate::vfs::{Vfs, VfsEntry, VfsSource};
use crate::{COH2_STEAM_APP_ID, normalize_vfs_path};

const SCAN_DEPTH: usize = 6;

/// What a mod is for. Parsed case-insensitively from `mod.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ModKind {
    TuningPack,
    AssetOverride,
    WinCondition,
    MapPack,
    Mixed,
}

impl ModKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TuningPack => "tuning_pack",
            Self::AssetOverride => "asset_override",
            Self::WinCondition => "win_condition",
            Self::MapPack => "map_pack",
            Self::Mixed => "mixed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        match normalized.as_str() {
            "tuning_pack" | "tuningpack" => Some(Self::TuningPack),
            "asset_override" | "assetoverride" => Some(Self::AssetOverride),
            "win_condition" | "wincondition" => Some(Self::WinCondition),
            "map_pack" | "mappack" => Some(Self::MapPack),
            "mixed" => Some(Self::Mixed),
            _ => None,
        }
    }
}

impl TryFrom<String> for ModKind {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or_else(|| format!("unknown mod_type '{value}'"))
    }
}

impl From<ModKind> for String {
    fn from(kind: ModKind) -> Self {
        kind.as_str().to_string()
    }
}

fn default_version() -> String {
    "0.0.0".to_string()
}

fn default_priority() -> i32 {
    100
}

fn default_enabled() -> bool {
    true
}

/// `mod.json` for one native mod, or the synthetic manifest of a retail `.sga`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    /// Higher values win. Default `100`.
    #[serde(default = "default_priority")]
    pub priority: i32,
    /// Default `true`. Disabled mods stay in the registry but are not mounted or merged.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub mod_type: ModKind,
}

/// Per-unit stat overrides. `None` means "leave the lower-priority value alone".
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct UnitOverride {
    #[serde(default)]
    pub hp: Option<f64>,
    #[serde(default)]
    pub speed: Option<f64>,
    #[serde(default)]
    pub cost_mp: Option<f64>,
    #[serde(default)]
    pub cost_fuel: Option<f64>,
    #[serde(default)]
    pub popcap: Option<f64>,
    #[serde(default)]
    pub damage: Option<f64>,
    #[serde(default)]
    pub range: Option<f64>,
    #[serde(default)]
    pub accuracy: Option<f64>,
    #[serde(default)]
    pub penetration: Option<f64>,
    #[serde(default)]
    pub cooldown: Option<f64>,
    #[serde(default)]
    pub armor_front: Option<f64>,
    #[serde(default)]
    pub armor_rear: Option<f64>,
    #[serde(default)]
    pub sight: Option<f64>,
}

impl UnitOverride {
    fn has_override(self) -> bool {
        self.hp.is_some()
            || self.speed.is_some()
            || self.cost_mp.is_some()
            || self.cost_fuel.is_some()
            || self.popcap.is_some()
            || self.damage.is_some()
            || self.range.is_some()
            || self.accuracy.is_some()
            || self.penetration.is_some()
            || self.cooldown.is_some()
            || self.armor_front.is_some()
            || self.armor_rear.is_some()
            || self.sight.is_some()
    }

    fn overlay_with(&mut self, higher: Self) {
        overlay_opt(&mut self.hp, higher.hp);
        overlay_opt(&mut self.speed, higher.speed);
        overlay_opt(&mut self.cost_mp, higher.cost_mp);
        overlay_opt(&mut self.cost_fuel, higher.cost_fuel);
        overlay_opt(&mut self.popcap, higher.popcap);
        overlay_opt(&mut self.damage, higher.damage);
        overlay_opt(&mut self.range, higher.range);
        overlay_opt(&mut self.accuracy, higher.accuracy);
        overlay_opt(&mut self.penetration, higher.penetration);
        overlay_opt(&mut self.cooldown, higher.cooldown);
        overlay_opt(&mut self.armor_front, higher.armor_front);
        overlay_opt(&mut self.armor_rear, higher.armor_rear);
        overlay_opt(&mut self.sight, higher.sight);
    }
}

fn overlay_opt<T: Copy>(dst: &mut Option<T>, src: Option<T>) {
    if let Some(value) = src {
        *dst = Some(value);
    }
}

/// Human-readable tuning patch from `<mod-folder>/tuning.json`.
///
/// Unit overrides live under `units`, keyed by unit, squad, or entity id.
/// Global fields apply to the whole match. Absent fields do not clear a
/// lower-priority mod's value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ModTuningPatch {
    #[serde(default)]
    pub units: BTreeMap<String, UnitOverride>,
    #[serde(default)]
    pub manpower_income_mult: Option<f64>,
    #[serde(default)]
    pub fuel_income_mult: Option<f64>,
    #[serde(default)]
    pub munitions_income_mult: Option<f64>,
    #[serde(default)]
    pub popcap_override: Option<f64>,
    #[serde(default)]
    pub vp_start_override: Option<f64>,
    #[serde(default)]
    pub damage_mult: Option<f64>,
}

impl ModTuningPatch {
    /// Overlay `higher` onto `self`. Each `Some` field in `higher` replaces that field.
    pub fn apply_higher(&mut self, higher: &Self) {
        for (id, over) in &higher.units {
            if !over.has_override() {
                continue;
            }
            match self.units.get_mut(id) {
                Some(existing) => existing.overlay_with(*over),
                None => {
                    self.units.insert(id.clone(), *over);
                }
            }
        }
        overlay_opt(&mut self.manpower_income_mult, higher.manpower_income_mult);
        overlay_opt(&mut self.fuel_income_mult, higher.fuel_income_mult);
        overlay_opt(
            &mut self.munitions_income_mult,
            higher.munitions_income_mult,
        );
        overlay_opt(&mut self.popcap_override, higher.popcap_override);
        overlay_opt(&mut self.vp_start_override, higher.vp_start_override);
        overlay_opt(&mut self.damage_mult, higher.damage_mult);
    }
}

/// Where a record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModOrigin {
    /// Folder under the POZ2 mods directory.
    Native,
    /// `.sga` found in a CoH2 `mods` folder, Proton prefix, or Steam Workshop.
    RetailSga,
}

/// One discovered mod, native or retail.
#[derive(Debug, Clone, PartialEq)]
pub struct ModRecord {
    pub manifest: ModManifest,
    pub origin: ModOrigin,
    /// Native mod folder, or the parent directory of a retail `.sga`.
    pub root: PathBuf,
    pub tuning: Option<ModTuningPatch>,
    /// Archives that belong to this mod, in path order.
    pub sga_paths: Vec<PathBuf>,
    /// When set, `<root>/data` and `<root>/attrib` overlay the VFS.
    pub loose_overlay: bool,
}

/// Every mod found for this process.
///
/// [`ModRegistry::mods`](ModRegistry::mods) is sorted by descending priority, then
/// ascending id. Merging still applies lowest priority first so the higher one wins.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModRegistry {
    pub mods: Vec<ModRecord>,
}

impl ModRegistry {
    /// Discover native mods and retail `.sga` packs.
    ///
    /// `coh2_dir` is the Company of Heroes 2 install. When it is `None`, discovery
    /// tries [`discover_coh2_install`](crate::discover_coh2_install) and continues
    /// with native mods either way. Missing folders are skipped.
    ///
    /// Retail search paths:
    /// - `<coh2_dir>/mods`
    /// - `~/Documents/My Games/Company of Heroes 2/mods`
    /// - `steamapps/workshop/content/231430`
    /// - Proton `steamapps/compatdata/231430/pfx/.../My Games/Company of Heroes 2/mods`
    pub fn discover(coh2_dir: Option<&Path>) -> Self {
        let detected = match coh2_dir {
            Some(dir) => Some(dir.to_path_buf()),
            None => crate::discover_coh2_install(None).ok(),
        };
        let override_dir = std::env::var_os("POZ2_MODS_DIR").map(PathBuf::from);
        let home = home_dir();
        let data_dir = crate::paths::poz2_data_dir();
        let mut native = resolve_native_mods_dir(override_dir.as_deref(), data_dir.as_deref());
        // Milestone 76: a player who has not started v0.76+ yet keeps the pre-rebrand
        // `opencoh2/mods` folder in play until the data folder is migrated.
        if override_dir.as_deref().is_none_or(|d| d.as_os_str().is_empty())
            && !native.is_dir()
            && let Some(read) = crate::paths::poz2_data_file_for_read("mods")
        {
            native = read;
        }
        Self::discover_roots(detected.as_deref(), Some(&native), home.as_deref())
    }

    fn discover_roots(
        coh2_dir: Option<&Path>,
        native_mods_dir: Option<&Path>,
        home: Option<&Path>,
    ) -> Self {
        let mut mods = Vec::new();
        let mut claimed = BTreeSet::new();
        if let Some(dir) = native_mods_dir {
            load_native_mods(dir, &mut mods, &mut claimed);
        }
        load_retail_mods(&retail_roots(coh2_dir, home), &mut mods, &mut claimed);
        mods.sort_by(display_order);
        Self { mods }
    }

    /// Discover native mod packs (`poz2-mod.toml` / `poz2-mod.json`) in
    /// [`native_mods_dir`] and, when given, a workspace `mods/` folder.
    ///
    /// Packs are separate from [`ModRegistry::mods`]: they change the simulation, so nothing
    /// is active until a load order names it
    /// ([`ModPackDiscovery::load_order`](crate::ModPackDiscovery::load_order)).
    pub fn discover_native_packs(workspace_mods: Option<&Path>) -> crate::ModPackDiscovery {
        let native = native_mods_dir();
        let roots = std::iter::once(native.as_path()).chain(workspace_mods);
        crate::ModPackDiscovery::scan(roots)
    }

    /// Enabled mods, highest priority first (registry order, filtered).
    pub fn enabled(&self) -> impl Iterator<Item = &ModRecord> {
        self.mods.iter().filter(|record| record.manifest.enabled)
    }

    /// Merge every enabled tuning patch. Higher priority wins per field.
    /// Equal priority: the greater mod id wins, then the greater root path.
    pub fn merged_tuning_patch(&self) -> ModTuningPatch {
        let mut merged = ModTuningPatch::default();
        for record in self.enabled_apply_order() {
            if let Some(patch) = &record.tuning {
                merged.apply_higher(patch);
            }
        }
        merged
    }

    fn enabled_apply_order(&self) -> Vec<&ModRecord> {
        let mut mods: Vec<&ModRecord> = self
            .mods
            .iter()
            .filter(|record| record.manifest.enabled)
            .collect();
        mods.sort_by(|a, b| apply_order(a, b));
        mods
    }
}

/// Directory scanned for native `mod.json` packs.
///
/// `POZ2_MODS_DIR` wins. Otherwise this is
/// `mods` in the POZ2 data folder ([`crate::poz2_data_dir`]).
pub fn native_mods_dir() -> PathBuf {
    let override_dir = std::env::var_os("POZ2_MODS_DIR").map(PathBuf::from);
    resolve_native_mods_dir(override_dir.as_deref(), crate::paths::poz2_data_dir().as_deref())
}

fn resolve_native_mods_dir(override_dir: Option<&Path>, data_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = override_dir
        && !dir.as_os_str().is_empty()
    {
        return dir.to_path_buf();
    }
    match data_dir {
        Some(dir) => dir.join("mods"),
        None => PathBuf::from("poz2").join("mods"),
    }
}

fn home_dir() -> Option<PathBuf> {
    crate::paths::home_dir()
}

fn display_order(a: &ModRecord, b: &ModRecord) -> std::cmp::Ordering {
    b.manifest
        .priority
        .cmp(&a.manifest.priority)
        .then_with(|| a.manifest.id.cmp(&b.manifest.id))
        .then_with(|| a.root.cmp(&b.root))
        .then_with(|| a.sga_paths.cmp(&b.sga_paths))
}

fn apply_order(a: &ModRecord, b: &ModRecord) -> std::cmp::Ordering {
    a.manifest
        .priority
        .cmp(&b.manifest.priority)
        .then_with(|| a.manifest.id.cmp(&b.manifest.id))
        .then_with(|| a.root.cmp(&b.root))
        .then_with(|| a.sga_paths.cmp(&b.sga_paths))
}

fn load_native_mods(dir: &Path, out: &mut Vec<ModRecord>, claimed: &mut BTreeSet<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = read
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    children.sort();
    for child in children {
        if !child.is_dir() {
            continue;
        }
        let Some(manifest) = load_manifest(&child.join("mod.json")) else {
            continue;
        };
        let mut sga_paths = collect_sga_files(&child);
        sga_paths.retain(|path| claimed.insert(path_key(path)));
        out.push(ModRecord {
            manifest,
            origin: ModOrigin::Native,
            root: child.clone(),
            tuning: load_tuning(&child.join("tuning.json")),
            sga_paths,
            loose_overlay: true,
        });
    }
}

fn load_retail_mods(roots: &[PathBuf], out: &mut Vec<ModRecord>, claimed: &mut BTreeSet<PathBuf>) {
    let mut found = Vec::new();
    for root in roots {
        walk_sga(root, SCAN_DEPTH, &mut found);
    }
    found.sort();
    found.dedup();
    for sga in found {
        if !claimed.insert(path_key(&sga)) {
            continue;
        }
        out.push(retail_record(&sga));
    }
}

fn retail_record(sga: &Path) -> ModRecord {
    let parent = sga.parent();
    let shared_mods_dir = parent
        .and_then(|path| path.file_name())
        .is_some_and(|name| name.eq_ignore_ascii_case("mods"));
    let manifest = if shared_mods_dir {
        None
    } else {
        parent.and_then(|path| load_manifest(&path.join("mod.json")))
    };
    let tuning = if shared_mods_dir {
        None
    } else {
        parent.and_then(|path| load_tuning(&path.join("tuning.json")))
    };
    ModRecord {
        manifest: manifest.unwrap_or_else(|| synthetic_manifest(sga)),
        origin: ModOrigin::RetailSga,
        root: parent.unwrap_or(sga).to_path_buf(),
        tuning,
        sga_paths: vec![sga.to_path_buf()],
        loose_overlay: false,
    }
}

fn synthetic_manifest(sga: &Path) -> ModManifest {
    let author = if path_has_component(sga, "workshop") || path_has_component(sga, "subscriptions")
    {
        "Steam Workshop"
    } else {
        "Retail"
    };
    let mod_type = infer_retail_mod_kind(sga);
    // Custom map packs are purely additive and safe to enable automatically;
    // retail tuning packs (including ArdennesAssault.sga and subscribed Workshop packs),
    // win-conditions, and fatality/asset packs default to opt-in so vanilla multiplayer
    // balance stays intact until the user selects a pack in the lobby or CLI.
    let enabled = mod_type == ModKind::MapPack;
    ModManifest {
        id: retail_mod_id(sga),
        name: sga_display_name(sga),
        version: "retail".to_string(),
        author: author.to_string(),
        description: format!("Retail CoH2 archive {}", sga.display()),
        priority: default_priority(),
        enabled,
        mod_type,
    }
}

fn infer_retail_mod_kind(sga: &Path) -> ModKind {
    if path_has_component(sga, "scenarios") {
        ModKind::MapPack
    } else if path_has_component(sga, "gamemode") {
        ModKind::WinCondition
    } else if path_has_component(sga, "fatalities")
        || path_has_component(sga, "skin")
        || path_has_component(sga, "decals")
        || path_has_component(sga, "faceplates")
    {
        ModKind::AssetOverride
    } else {
        ModKind::TuningPack
    }
}

fn is_hex_guid(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sga_display_name(path: &Path) -> String {
    if let Ok(archive) = SgaArchive::open(path) {
        let name = archive.name.trim();
        if !name.is_empty() && !is_hex_guid(name) {
            return name.to_string();
        }
    }
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "sga".to_string())
}

fn retail_mod_id(sga: &Path) -> String {
    let stem = sga
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sga".to_string());
    let parent = sga
        .parent()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let raw = if parent.is_empty() || parent.eq_ignore_ascii_case("mods") {
        format!("sga:{stem}")
    } else {
        format!("sga:{parent}:{stem}")
    };
    sanitize_mod_id(&raw)
}

fn sanitize_mod_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.') {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "sga".to_string()
    } else {
        out
    }
}

fn path_has_component(path: &Path, name: &str) -> bool {
    path.components().any(|component| match component {
        std::path::Component::Normal(text) => text.eq_ignore_ascii_case(name),
        _ => false,
    })
}

fn load_manifest(path: &Path) -> Option<ModManifest> {
    let text = read_text(path)?;
    let mut manifest: ModManifest = serde_json::from_str(&text).ok()?;
    manifest.id = manifest.id.trim().to_string();
    manifest.name = manifest.name.trim().to_string();
    if manifest.id.is_empty() || manifest.name.is_empty() {
        return None;
    }
    Some(manifest)
}

fn load_tuning(path: &Path) -> Option<ModTuningPatch> {
    let text = read_text(path)?;
    serde_json::from_str(&text).ok()
}

fn read_text(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.trim_start_matches('\u{feff}').to_string())
}

fn retail_roots(coh2_dir: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(dir) = coh2_dir {
        roots.push(dir.join("mods"));
        if let Some(steamapps) = steamapps_from_install(dir) {
            push_steamapps_roots(&mut roots, &steamapps);
        }
    }
    if let Some(home) = home {
        roots.push(home.join("Documents/My Games/Company of Heroes 2/mods"));
        roots.push(home.join("My Documents/My Games/Company of Heroes 2/mods"));
        for steam in steam_roots(home) {
            push_steamapps_roots(&mut roots, &steam.join("steamapps"));
        }
    }
    dedup_paths(roots)
}

fn steamapps_from_install(coh2_dir: &Path) -> Option<PathBuf> {
    let common = coh2_dir.parent()?;
    if !file_name_eq(common, "common") {
        return None;
    }
    let steamapps = common.parent()?;
    if file_name_eq(steamapps, "steamapps") {
        Some(steamapps.to_path_buf())
    } else {
        None
    }
}

fn file_name_eq(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|file_name| file_name.eq_ignore_ascii_case(name))
}

fn steam_roots(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
}

fn push_steamapps_roots(roots: &mut Vec<PathBuf>, steamapps: &Path) {
    roots.push(steamapps.join("workshop/content").join(COH2_STEAM_APP_ID));
    let users = steamapps
        .join("compatdata")
        .join(COH2_STEAM_APP_ID)
        .join("pfx/drive_c/users");
    if let Ok(read) = std::fs::read_dir(&users) {
        let mut entries: Vec<_> = read.filter_map(|entry| entry.ok()).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let user = entry.path();
            if !user.is_dir() {
                continue;
            }
            for docs in ["Documents", "My Documents"] {
                roots.push(user.join(docs).join("My Games/Company of Heroes 2/mods"));
            }
        }
    }
    roots.push(users.join("steamuser/Documents/My Games/Company of Heroes 2/mods"));
    roots.push(users.join("steamuser/My Documents/My Games/Company of Heroes 2/mods"));
}

fn dedup_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for path in paths {
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen.insert(key) {
            out.push(path);
        }
    }
    out
}

fn collect_sga_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk_sga(root, SCAN_DEPTH, &mut found);
    found.sort();
    found.dedup();
    found
}

fn walk_sga(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 || !root.is_dir() {
        return;
    }
    let Ok(read) = std::fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<_> = read.filter_map(|entry| entry.ok()).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            if path.is_file() && is_sga(&path) {
                out.push(path);
            }
            continue;
        }
        if file_type.is_dir() {
            walk_sga(&path, depth - 1, out);
        } else if file_type.is_file() && is_sga(&path) {
            out.push(path);
        }
    }
}

fn is_sga(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sga"))
}

fn path_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Same alias/path join as base VFS mounting.
fn join_vfs_path(alias: &str, rel_path: &str) -> String {
    let alias = normalize_vfs_path(alias);
    let rel = normalize_vfs_path(rel_path);
    if alias.is_empty() || rel == alias || rel.starts_with(&format!("{alias}/")) {
        rel
    } else {
        format!("{alias}/{rel}")
    }
}

impl Vfs {
    /// Mount every enabled mod. Returns how many file entries were written into the VFS.
    ///
    /// Replacements count. Disabled mods are skipped. Loose `data/` and `attrib/`
    /// files are applied after mod archives, so they win over `.sga` bytes from
    /// any priority. Base archives already in this VFS stay on disk untouched.
    pub fn mount_mod_overlay(&mut self, mods: &ModRegistry) -> usize {
        let ordered = mods.enabled_apply_order();
        let mut mounted = 0;
        for record in &ordered {
            for sga in &record.sga_paths {
                mounted += self.mount_sga(sga);
            }
        }
        for record in &ordered {
            if record.loose_overlay {
                mounted += self.mount_loose_dir(&record.root);
            }
        }
        mounted
    }

    /// Overlay loose files from `dir`.
    ///
    /// A directory named `data` or `attrib` is indexed under that VFS prefix.
    /// Any other directory is treated as a mod root: only its `data/` and
    /// `attrib/` children are mounted. Returns the number of files inserted.
    pub fn mount_loose_dir(&mut self, dir: &Path) -> usize {
        if !dir.is_dir() {
            return 0;
        }
        let name = dir
            .file_name()
            .and_then(|file_name| file_name.to_str())
            .unwrap_or("");
        let name_lc = name.to_ascii_lowercase();
        if name_lc == "data" || name_lc == "attrib" {
            return index_loose_tree(self, dir, &name_lc);
        }
        let mut mounted = 0;
        for sub in ["data", "attrib"] {
            let child = dir.join(sub);
            if child.is_dir() {
                mounted += index_loose_tree(self, &child, sub);
            }
        }
        mounted
    }

    /// Overlay every file in one `.sga`. Returns how many entries were inserted.
    /// A missing or unreadable archive inserts nothing.
    pub fn mount_sga(&mut self, sga_path: &Path) -> usize {
        let Ok(archive) = SgaArchive::open(sga_path) else {
            return 0;
        };
        let arc = Arc::new(archive);
        let mut mounted = 0;
        for (idx, file) in arc.files.iter().enumerate() {
            let vfs_path = join_vfs_path(&file.alias, &file.path);
            if self.insert_override(VfsEntry {
                vfs_path,
                uncompressed_len: u64::from(file.uncompressed_len),
                source: VfsSource::ArchiveEntry {
                    archive: Arc::clone(&arc),
                    entry_index: idx,
                },
            }) {
                mounted += 1;
            }
        }
        if !self
            .archives
            .iter()
            .any(|existing| existing.path == arc.path)
        {
            self.archives.push(arc);
        }
        mounted
    }
}

fn index_loose_tree(vfs: &mut Vfs, dir: &Path, prefix: &str) -> usize {
    let mut mounted = 0;
    index_loose_tree_inner(vfs, dir, dir, prefix, &mut mounted);
    mounted
}

fn index_loose_tree_inner(
    vfs: &mut Vfs,
    base: &Path,
    dir: &Path,
    prefix: &str,
    mounted: &mut usize,
) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.filter_map(|entry| entry.ok()).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() && !file_type.is_symlink() {
            index_loose_tree_inner(vfs, base, &path, prefix, mounted);
            continue;
        }
        if file_type.is_symlink() && path.is_dir() {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let rel = path.strip_prefix(base).unwrap_or(&path);
        let rel_str = rel.to_string_lossy();
        let vfs_path = join_vfs_path(prefix, &rel_str);
        let len = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        if vfs.insert_override(VfsEntry {
            vfs_path,
            uncompressed_len: len,
            source: VfsSource::LooseFile(path),
        }) {
            *mounted += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!("poz2-mod-{nanos}-{n}"));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    const BASE_MODULE: &str = "\
[global]

[data:common]
required = 1
folder = data

[attrib:attrib]
required = 1
folder = attrib
";

    fn write_base_install(root: &Path) {
        std::fs::create_dir_all(root.join("data/units")).unwrap();
        std::fs::create_dir_all(root.join("attrib/ebps")).unwrap();
        std::fs::write(root.join("RelicCoH2.module"), BASE_MODULE).unwrap();
        std::fs::write(root.join("data/units/conscript.txt"), b"base").unwrap();
        std::fs::write(root.join("data/keep.txt"), b"keep").unwrap();
        std::fs::write(root.join("attrib/ebps/conscript.rgd"), b"rgd-base").unwrap();
    }

    fn write_mod(dir: &Path, manifest: &str, tuning: Option<&str>) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("mod.json"), manifest).unwrap();
        if let Some(tuning) = tuning {
            std::fs::write(dir.join("tuning.json"), tuning).unwrap();
        }
    }

    fn manifest(id: &str, priority: i32, enabled: bool, kind: &str) -> String {
        format!(
            r#"{{
  "id": "{id}",
  "name": "{id}",
  "version": "1.0.0",
  "author": "test",
  "description": "{id}",
  "priority": {priority},
  "enabled": {enabled},
  "mod_type": "{kind}"
}}"#
        )
    }

    fn tuning_mod(id: &str, priority: i32, enabled: bool, tuning: ModTuningPatch) -> ModRecord {
        ModRecord {
            manifest: ModManifest {
                id: id.to_string(),
                name: id.to_string(),
                version: "1.0.0".to_string(),
                author: "test".to_string(),
                description: String::new(),
                priority,
                enabled,
                mod_type: ModKind::TuningPack,
            },
            origin: ModOrigin::Native,
            root: PathBuf::from(id),
            tuning: Some(tuning),
            sga_paths: Vec::new(),
            loose_overlay: false,
        }
    }

    fn write_stored_sga(
        path: &Path,
        archive_name: &str,
        alias: &str,
        files: &[(&str, &str, &[u8])],
    ) {
        use byteorder::{LittleEndian, WriteBytesExt};
        use std::io::Write;

        assert!(!files.is_empty());
        let mut strings = Vec::new();
        let mut folder_offs = Vec::new();
        let mut name_offs = Vec::new();
        let mut data_blob = Vec::new();
        let mut data_offs = Vec::new();
        let mut crcs = Vec::new();
        for (folder, name, bytes) in files {
            folder_offs.push(strings.len() as u32);
            strings.extend(folder.as_bytes());
            strings.push(0);
            name_offs.push(strings.len() as u32);
            strings.extend(name.as_bytes());
            strings.push(0);
            data_offs.push(data_blob.len() as u32);
            crcs.push(crc32fast::hash(bytes));
            data_blob.extend_from_slice(bytes);
        }

        let n = files.len();
        let toc_off = 40u32;
        let fld_off = toc_off + 148;
        let fil_off = fld_off + 20 * n as u32;
        let str_off = fil_off + 30 * n as u32;

        let mut toc = Vec::new();
        toc.write_u32::<LittleEndian>(toc_off).unwrap();
        toc.write_u32::<LittleEndian>(1).unwrap();
        toc.write_u32::<LittleEndian>(fld_off).unwrap();
        toc.write_u32::<LittleEndian>(n as u32).unwrap();
        toc.write_u32::<LittleEndian>(fil_off).unwrap();
        toc.write_u32::<LittleEndian>(n as u32).unwrap();
        toc.write_u32::<LittleEndian>(str_off).unwrap();
        toc.write_u32::<LittleEndian>(strings.len() as u32).unwrap();
        toc.write_u32::<LittleEndian>(0).unwrap();
        toc.write_u32::<LittleEndian>(0).unwrap();

        let mut alias_buf = [0u8; 64];
        let alias_bytes = alias.as_bytes();
        alias_buf[..alias_bytes.len().min(63)]
            .copy_from_slice(&alias_bytes[..alias_bytes.len().min(63)]);
        toc.extend_from_slice(&alias_buf);
        let mut toc_name = [0u8; 64];
        let shown = archive_name.as_bytes();
        toc_name[..shown.len().min(63)].copy_from_slice(&shown[..shown.len().min(63)]);
        toc.extend_from_slice(&toc_name);
        toc.write_u32::<LittleEndian>(0).unwrap();
        toc.write_u32::<LittleEndian>(n as u32).unwrap();
        toc.write_u32::<LittleEndian>(0).unwrap();
        toc.write_u32::<LittleEndian>(n as u32).unwrap();
        toc.write_u32::<LittleEndian>(0).unwrap();

        for (i, &off) in folder_offs.iter().enumerate().take(n) {
            toc.write_u32::<LittleEndian>(off).unwrap();
            toc.write_u32::<LittleEndian>(0).unwrap();
            toc.write_u32::<LittleEndian>(0).unwrap();
            toc.write_u32::<LittleEndian>(i as u32).unwrap();
            toc.write_u32::<LittleEndian>(i as u32 + 1).unwrap();
        }
        for i in 0..n {
            toc.write_u32::<LittleEndian>(name_offs[i]).unwrap();
            toc.write_u32::<LittleEndian>(data_offs[i]).unwrap();
            let len = files[i].2.len() as u32;
            toc.write_u32::<LittleEndian>(len).unwrap();
            toc.write_u32::<LittleEndian>(len).unwrap();
            toc.write_u32::<LittleEndian>(0).unwrap();
            toc.write_u8(1).unwrap();
            toc.write_u8(0).unwrap();
            toc.write_u32::<LittleEndian>(crcs[i]).unwrap();
            toc.write_u32::<LittleEndian>(0).unwrap();
        }
        toc.extend_from_slice(&strings);
        assert_eq!(toc.len(), str_off as usize + strings.len());

        let data_offset = (0x98 + toc.len()) as u32;
        let mut header = Vec::new();
        header.write_all(b"_ARCHIVE").unwrap();
        header.write_u32::<LittleEndian>(7).unwrap();
        let mut units = [0u16; 64];
        for (i, byte) in archive_name.bytes().take(63).enumerate() {
            units[i] = u16::from(byte);
        }
        for unit in units {
            header.write_u16::<LittleEndian>(unit).unwrap();
        }
        header.write_u32::<LittleEndian>(toc.len() as u32).unwrap();
        header.write_u32::<LittleEndian>(data_offset).unwrap();
        header.write_u32::<LittleEndian>(0).unwrap();
        assert_eq!(header.len(), 0x98);

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut bytes = header;
        bytes.extend_from_slice(&toc);
        bytes.extend_from_slice(&data_blob);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn mod_manifest_json_defaults_and_kind_spellings() {
        for (raw, kind) in [
            ("tuning_pack", ModKind::TuningPack),
            ("TuningPack", ModKind::TuningPack),
            ("tuning-pack", ModKind::TuningPack),
            ("asset_override", ModKind::AssetOverride),
            ("WinCondition", ModKind::WinCondition),
            ("map_pack", ModKind::MapPack),
            ("Mixed", ModKind::Mixed),
        ] {
            let json = format!(
                r#"{{"id":"a","name":"A","version":"1","author":"t","description":"d","mod_type":"{raw}"}}"#
            );
            let parsed: ModManifest = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed.mod_type, kind);
            assert_eq!(parsed.priority, 100);
            assert!(parsed.enabled);
        }

        let minimal = r#"{"id":"a","name":"A","mod_type":"mixed"}"#;
        let parsed: ModManifest = serde_json::from_str(minimal).unwrap();
        assert_eq!(parsed.version, "0.0.0");
        assert_eq!(parsed.author, "");
        assert_eq!(parsed.description, "");
        assert_eq!(parsed.priority, 100);
        assert!(parsed.enabled);
        assert_eq!(parsed.mod_type, ModKind::Mixed);

        let bad = r#"{"id":"a","name":"A","mod_type":"nope"}"#;
        assert!(serde_json::from_str::<ModManifest>(bad).is_err());
    }

    #[test]
    fn native_mods_dir_uses_override_then_the_data_dir() {
        let data = Path::new("/users/example/.local/share/poz2");
        assert_eq!(
            resolve_native_mods_dir(Some(Path::new("/mods")), Some(data)),
            PathBuf::from("/mods")
        );
        assert_eq!(
            resolve_native_mods_dir(Some(Path::new("")), Some(data)),
            data.join("mods")
        );
        assert_eq!(
            resolve_native_mods_dir(None, None),
            PathBuf::from("poz2").join("mods")
        );
    }

    #[test]
    fn discovers_native_mods_and_retail_sga_in_priority_order() {
        let tmp = TempDir::new();
        let home = tmp.path().join("home");
        let steamapps = home.join("SteamLibrary/steamapps");
        let coh2 = steamapps.join("common/Company of Heroes 2");
        let native = tmp.path().join("native-mods");

        write_mod(
            &native.join("alpha"),
            &manifest("alpha", 20, true, "tuning_pack"),
            Some(r#"{"units":{"conscript":{"speed":3}},"manpower_income_mult":1.25}"#),
        );
        write_mod(
            &native.join("beta"),
            &manifest("beta", 80, true, "AssetOverride"),
            Some(r#"{"units":{"conscript":{"hp":400}}}"#),
        );
        write_mod(
            &native.join("gamma"),
            &manifest("gamma", 200, false, "mixed"),
            Some(r#"{"units":{"conscript":{"hp":1}},"damage_mult":9}"#),
        );
        write_mod(
            &native.join("broken"),
            &manifest("broken", 90, true, "map_pack"),
            Some("{"),
        );

        std::fs::create_dir_all(coh2.join("mods")).unwrap();
        std::fs::write(coh2.join("mods/basepack.sga"), b"not an sga").unwrap();
        let workshop = steamapps.join("workshop/content/231430/55/ws.sga");
        write_stored_sga(
            &workshop,
            "Workshop Pack",
            "data",
            &[("units", "note.txt", b"ws")],
        );
        let proton = steamapps.join(
            "compatdata/231430/pfx/drive_c/users/steamuser/Documents/My Games/Company of Heroes 2/mods/proton.sga",
        );
        std::fs::create_dir_all(proton.parent().unwrap()).unwrap();
        std::fs::write(&proton, b"not an sga").unwrap();
        let jd = steamapps.join(
            "compatdata/231430/pfx/drive_c/users/jd/Documents/My Games/Company of Heroes 2/mods/jdmod.sga",
        );
        std::fs::create_dir_all(jd.parent().unwrap()).unwrap();
        std::fs::write(&jd, b"not an sga").unwrap();
        let docs = home.join("Documents/My Games/Company of Heroes 2/mods/docs.sga");
        std::fs::create_dir_all(docs.parent().unwrap()).unwrap();
        std::fs::write(&docs, b"not an sga").unwrap();

        let registry = ModRegistry::discover_roots(Some(&coh2), Some(&native), Some(&home));
        let ids: Vec<_> = registry
            .mods
            .iter()
            .map(|record| record.manifest.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                "gamma",
                "sga:55:ws",
                "sga:basepack",
                "sga:docs",
                "sga:jdmod",
                "sga:proton",
                "broken",
                "beta",
                "alpha",
            ]
        );

        let gamma = registry
            .mods
            .iter()
            .find(|record| record.manifest.id == "gamma")
            .unwrap();
        assert!(!gamma.manifest.enabled);
        assert_eq!(gamma.origin, ModOrigin::Native);
        assert_eq!(gamma.manifest.mod_type, ModKind::Mixed);
        assert!(gamma.tuning.is_some());

        let beta = registry
            .mods
            .iter()
            .find(|record| record.manifest.id == "beta")
            .unwrap();
        assert_eq!(beta.manifest.mod_type, ModKind::AssetOverride);
        assert_eq!(
            beta.tuning.as_ref().unwrap().units["conscript"].hp,
            Some(400.0)
        );
        assert!(beta.loose_overlay);

        let broken = registry
            .mods
            .iter()
            .find(|record| record.manifest.id == "broken")
            .unwrap();
        assert!(broken.manifest.enabled);
        assert!(broken.tuning.is_none());
        assert_eq!(broken.manifest.mod_type, ModKind::MapPack);

        let ws = registry
            .mods
            .iter()
            .find(|record| record.manifest.id == "sga:55:ws")
            .unwrap();
        assert_eq!(ws.origin, ModOrigin::RetailSga);
        assert_eq!(ws.manifest.name, "Workshop Pack");
        assert_eq!(ws.manifest.author, "Steam Workshop");
        assert_eq!(ws.manifest.mod_type, ModKind::TuningPack);
        assert!(!ws.manifest.enabled);
        assert!(!ws.loose_overlay);
        assert_eq!(ws.sga_paths.len(), 1);

        let docs_mod = registry
            .mods
            .iter()
            .find(|record| record.manifest.id == "sga:docs")
            .unwrap();
        assert_eq!(docs_mod.manifest.author, "Retail");
        assert_eq!(docs_mod.manifest.priority, 100);

        let patch = registry.merged_tuning_patch();
        assert_eq!(patch.units["conscript"].hp, Some(400.0));
        assert_eq!(patch.units["conscript"].speed, Some(3.0));
        assert_eq!(patch.manpower_income_mult, Some(1.25));
        assert_eq!(patch.damage_mult, None);
    }

    #[test]
    fn loose_overlay_overrides_base_and_keeps_untouched_files() {
        let tmp = TempDir::new();
        let base = tmp.path().join("coh2");
        let mods = tmp.path().join("mods");
        write_base_install(&base);
        write_mod(
            &mods.join("low"),
            &manifest("low", 10, true, "asset_override"),
            None,
        );
        std::fs::create_dir_all(mods.join("low/data/units")).unwrap();
        std::fs::write(mods.join("low/data/units/conscript.txt"), b"low").unwrap();
        std::fs::write(mods.join("low/data/extra.txt"), b"extra").unwrap();
        write_mod(
            &mods.join("high"),
            &manifest("high", 40, true, "tuning_pack"),
            None,
        );
        std::fs::create_dir_all(mods.join("high/data/units")).unwrap();
        std::fs::create_dir_all(mods.join("high/attrib/ebps")).unwrap();
        std::fs::write(mods.join("high/data/units/conscript.txt"), b"high").unwrap();
        std::fs::write(mods.join("high/attrib/ebps/conscript.rgd"), b"rgd-high").unwrap();

        let registry = ModRegistry::discover_roots(Some(&base), Some(&mods), Some(tmp.path()));
        let mut vfs = Vfs::mount(&base, "english").unwrap();
        assert_eq!(vfs.read("data/units/conscript.txt").unwrap(), b"base");
        assert_eq!(vfs.mount_mod_overlay(&registry), 4);

        assert_eq!(vfs.read("data/units/conscript.txt").unwrap(), b"high");
        assert_eq!(vfs.read("units/conscript.txt").unwrap(), b"high");
        assert_eq!(vfs.read("data/keep.txt").unwrap(), b"keep");
        assert_eq!(vfs.read("data/extra.txt").unwrap(), b"extra");
        assert_eq!(vfs.read("attrib/ebps/conscript.rgd").unwrap(), b"rgd-high");
        assert!(vfs.read("data/missing.txt").is_err());

        match &vfs.get("data/units/conscript.txt").unwrap().source {
            VfsSource::LooseFile(path) => {
                assert!(path.ends_with("high/data/units/conscript.txt"));
            }
            other => panic!("expected loose override, got {other:?}"),
        }
        match &vfs.get("data/extra.txt").unwrap().source {
            VfsSource::LooseFile(path) => assert!(path.ends_with("low/data/extra.txt")),
            other => panic!("expected low-priority extra file, got {other:?}"),
        }
        match &vfs.get("data/keep.txt").unwrap().source {
            VfsSource::LooseFile(path) => assert!(path.starts_with(&base)),
            other => panic!("expected untouched base file, got {other:?}"),
        }

        let paths: Vec<_> = vfs.iter().map(|entry| entry.vfs_path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "attrib/ebps/conscript.rgd",
                "data/extra.txt",
                "data/keep.txt",
                "data/units/conscript.txt",
            ]
        );
        assert_eq!(vfs.file_count(), 4);
    }

    #[test]
    fn disabled_mods_are_not_mounted() {
        let tmp = TempDir::new();
        let base = tmp.path().join("coh2");
        let mods = tmp.path().join("mods");
        write_base_install(&base);
        write_mod(
            &mods.join("enabled"),
            &manifest("enabled", 10, true, "mixed"),
            None,
        );
        std::fs::create_dir_all(mods.join("enabled/data/units")).unwrap();
        std::fs::write(mods.join("enabled/data/units/conscript.txt"), b"enabled").unwrap();
        write_mod(
            &mods.join("off"),
            &manifest("off", 99, false, "tuning_pack"),
            None,
        );
        std::fs::create_dir_all(mods.join("off/data/units")).unwrap();
        std::fs::write(mods.join("off/data/units/conscript.txt"), b"disabled").unwrap();
        std::fs::write(mods.join("off/data/keep.txt"), b"disabled").unwrap();

        let registry = ModRegistry::discover_roots(Some(&base), Some(&mods), Some(tmp.path()));
        assert!(
            registry
                .mods
                .iter()
                .any(|record| record.manifest.id == "off" && !record.manifest.enabled)
        );
        let mut vfs = Vfs::mount(&base, "english").unwrap();
        assert_eq!(vfs.mount_mod_overlay(&registry), 1);
        assert_eq!(vfs.read("data/units/conscript.txt").unwrap(), b"enabled");
        assert_eq!(vfs.read("data/keep.txt").unwrap(), b"keep");
        assert_eq!(vfs.read("attrib/ebps/conscript.rgd").unwrap(), b"rgd-base");
    }

    #[test]
    fn tuning_patches_merge_by_priority_per_field() {
        let low_unit = UnitOverride {
            hp: Some(100.0),
            speed: Some(2.0),
            cost_mp: Some(240.0),
            cost_fuel: Some(10.0),
            popcap: Some(5.0),
            damage: Some(8.0),
            range: Some(35.0),
            accuracy: Some(0.4),
            penetration: Some(1.0),
            cooldown: Some(1.5),
            armor_front: Some(2.0),
            armor_rear: Some(1.0),
            sight: Some(42.0),
        };
        let mut low_patch = ModTuningPatch {
            manpower_income_mult: Some(1.5),
            fuel_income_mult: Some(1.1),
            munitions_income_mult: Some(0.8),
            popcap_override: Some(100.0),
            vp_start_override: Some(500.0),
            damage_mult: Some(1.0),
            ..ModTuningPatch::default()
        };
        low_patch.units.insert("conscript".to_string(), low_unit);
        low_patch.units.insert(
            "rifleman".to_string(),
            UnitOverride {
                hp: Some(80.0),
                ..UnitOverride::default()
            },
        );

        let mut mid_patch = ModTuningPatch::default();
        mid_patch.units.insert(
            "conscript".to_string(),
            UnitOverride {
                hp: Some(150.0),
                cost_mp: Some(999.0),
                ..UnitOverride::default()
            },
        );

        let mut high_patch = ModTuningPatch {
            vp_start_override: Some(250.0),
            damage_mult: Some(0.8),
            ..ModTuningPatch::default()
        };
        high_patch.units.insert(
            "conscript".to_string(),
            UnitOverride {
                hp: Some(250.0),
                damage: Some(4.0),
                accuracy: Some(0.9),
                ..UnitOverride::default()
            },
        );
        high_patch.units.insert(
            "scout".to_string(),
            UnitOverride {
                speed: Some(5.0),
                ..UnitOverride::default()
            },
        );

        let mut off_patch = ModTuningPatch {
            damage_mult: Some(9.0),
            manpower_income_mult: Some(9.0),
            ..ModTuningPatch::default()
        };
        off_patch.units.insert(
            "conscript".to_string(),
            UnitOverride {
                hp: Some(1.0),
                ..UnitOverride::default()
            },
        );

        let registry = ModRegistry {
            mods: vec![
                tuning_mod("low", 10, true, low_patch),
                tuning_mod("mid", 10, true, mid_patch),
                tuning_mod("high", 50, true, high_patch),
                tuning_mod("off", 100, false, off_patch),
            ],
        };
        let merged = registry.merged_tuning_patch();
        assert_eq!(
            merged.units["conscript"],
            UnitOverride {
                hp: Some(250.0),
                speed: Some(2.0),
                cost_mp: Some(999.0),
                cost_fuel: Some(10.0),
                popcap: Some(5.0),
                damage: Some(4.0),
                range: Some(35.0),
                accuracy: Some(0.9),
                penetration: Some(1.0),
                cooldown: Some(1.5),
                armor_front: Some(2.0),
                armor_rear: Some(1.0),
                sight: Some(42.0),
            }
        );
        assert_eq!(merged.units["rifleman"].hp, Some(80.0));
        assert_eq!(merged.units["scout"].speed, Some(5.0));
        assert_eq!(merged.units["scout"].hp, None);
        assert_eq!(merged.manpower_income_mult, Some(1.5));
        assert_eq!(merged.fuel_income_mult, Some(1.1));
        assert_eq!(merged.munitions_income_mult, Some(0.8));
        assert_eq!(merged.popcap_override, Some(100.0));
        assert_eq!(merged.vp_start_override, Some(250.0));
        assert_eq!(merged.damage_mult, Some(0.8));
    }

    #[test]
    fn mod_sga_overrides_base_and_loose_files_override_sga() {
        let tmp = TempDir::new();
        let base = tmp.path().join("coh2");
        let mods = tmp.path().join("mods");
        write_base_install(&base);

        write_mod(
            &mods.join("low-sga"),
            &manifest("low-sga", 10, true, "tuning_pack"),
            None,
        );
        write_stored_sga(
            &mods.join("low-sga/pack.sga"),
            "Low Pack",
            "data",
            &[
                ("units", "conscript.txt", b"from-low-sga"),
                ("", "only_sga.txt", b"from-low-sga"),
            ],
        );
        write_mod(
            &mods.join("high-sga"),
            &manifest("high-sga", 20, true, "tuning_pack"),
            None,
        );
        write_stored_sga(
            &mods.join("high-sga/pack.sga"),
            "High Pack",
            "data",
            &[("", "only_sga.txt", b"from-high-sga")],
        );
        write_mod(
            &mods.join("loose"),
            &manifest("loose", 30, true, "asset_override"),
            None,
        );
        std::fs::create_dir_all(mods.join("loose/data/units")).unwrap();
        std::fs::write(mods.join("loose/data/units/conscript.txt"), b"from-loose").unwrap();
        write_mod(
            &mods.join("off"),
            &manifest("off", 99, false, "tuning_pack"),
            None,
        );
        write_stored_sga(
            &mods.join("off/pack.sga"),
            "Off Pack",
            "data",
            &[
                ("units", "conscript.txt", b"nope"),
                ("", "only_sga.txt", b"nope"),
            ],
        );
        std::fs::create_dir_all(mods.join("off/data")).unwrap();
        std::fs::write(mods.join("off/data/keep.txt"), b"nope").unwrap();

        let registry = ModRegistry::discover_roots(Some(&base), Some(&mods), Some(tmp.path()));
        assert!(
            registry
                .mods
                .iter()
                .any(|record| record.manifest.id == "off" && !record.manifest.enabled)
        );
        let mut vfs = Vfs::mount(&base, "english").unwrap();
        assert_eq!(vfs.mount_mod_overlay(&registry), 4);
        assert_eq!(vfs.archive_count(), 2);
        assert_eq!(vfs.read("data/units/conscript.txt").unwrap(), b"from-loose");
        assert_eq!(vfs.read("data/only_sga.txt").unwrap(), b"from-high-sga");
        assert_eq!(vfs.read("data/keep.txt").unwrap(), b"keep");

        match &vfs.get("data/only_sga.txt").unwrap().source {
            VfsSource::ArchiveEntry { .. } => {}
            other => panic!("expected sga entry, got {other:?}"),
        }
        match &vfs.get("data/units/conscript.txt").unwrap().source {
            VfsSource::LooseFile(path) => assert!(path.ends_with("loose/data/units/conscript.txt")),
            other => panic!("expected loose file over sga, got {other:?}"),
        }
    }
}
