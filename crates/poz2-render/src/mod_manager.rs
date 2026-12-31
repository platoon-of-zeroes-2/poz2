//! The in-game manager of native mod packs (`poz2-mod.toml` / `poz2-mod.json`): which packs
//! are installed, which are on, in what order, and putting them on a match's stats.
//!
//! [`ModManager`] lives in [`LobbyState::native_mods`]. Its active list is always a load
//! order that applied cleanly to this player's game: an edit that would break it is refused
//! with the reason, so a broken pack costs an error line and never a match.
//!
//! **Matches.** Every launch loads its stats from the archives again and
//! [`prepare_launch`] puts the active packs on that fresh copy, after the older
//! `tuning.json` patch. Nothing of a modded match reaches the next one.
//!
//! **Multiplayer.** A LAN host announces its packs in the lobby and refuses anyone with
//! another set ([`poz2_net::ModSet`]). Dedicated-server and online sessions have no such
//! check yet, so they always play vanilla.
//!
//! **Hot reload.** [`ModManager::reload_active`] reads the active packs from disk again for a
//! match that is running; [`crate::mod_hotreload`] decides whether it may.
//!
//! **Screen.** The lobby's Mods button opens this panel. It lists the packs together with the
//! older `mod.json` folders and `.sga` archives of [`LobbyState::mod_registry`], by kind and
//! name behind a few tabs. Buttons name a mod by its id, never by its line, so whatever the tab
//! or the page shows, a click is about the card under it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;
use poz2_net::ModSet;
use poz2_sim::ArmyStatsDb;
use poz2_vfs::{AppliedMod, ModKind, ModManifestError, ModOrigin, ModPackDiscovery, ModPackKind, ModRecord, NativeModPack};
use serde::{Deserialize, Serialize};

use crate::bug_report;
use crate::lobby::hints::Hint;
use crate::lobby::online::{BAD, OFF_BG};
use crate::lobby::war_room::segment;
use crate::lobby::widgets::{button, row};
use crate::lobby::window::{FOOT_BUTTON, LIST_WINDOW, TAB_H, column, grow, scroll_list, shade, window};
use crate::lobby::{self, BRASS, LaunchMatchRequest, LobbyState, MUTED, NetMode, PAPER, ROW_BG, ROW_ON, STEEL_EDGE};
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{Face, Ink, Skin, ThemedButton, hairline};

/// Holds the enabled packs, next to `last_lobby.json` in the config folder.
const SAVE_FILE: &str = "mods_enabled.json";
const ROWS_PER_PAGE: usize = 6;
const ALL_OFF: &str = "Every mod is off.";
/// Pixels for one notch of the wheel.
const NOTCH: f32 = 36.0;

/// `mods_enabled.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedOrder {
    version: u32,
    /// Pack ids, first applied first.
    enabled: Vec<String>,
}

/// The installed native packs and the load order the player chose.
#[derive(Default)]
pub struct ModManager {
    /// Folders searched, the player's own first.
    roots: Vec<PathBuf>,
    /// `None` keeps the choice in memory (tests, captures).
    save_path: Option<PathBuf>,
    found: ModPackDiscovery,
    /// Packs in play, first applied first.
    active: Vec<NativeModPack>,
    /// The stats of an unmodded match, to check packs against.
    vanilla: Option<Box<ArmyStatsDb>>,
    /// Why a well-formed pack does not work on this game, by id.
    problems: BTreeMap<String, String>,
    /// Result of the last edit, for the player.
    notice: String,
    filter: ModFilter,
    /// Page of the list as `filter` leaves it.
    page: usize,
    /// The Hot-Reload button was pressed; [`crate::mod_hotreload`] takes it.
    pub hot_reload_requested: bool,
}

/// What a button of the panel does.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub enum ModAction {
    Toggle(String),
    /// The same for a `mod.json` folder or an `.sga` archive.
    ToggleArchive(String),
    Up(String),
    Down(String),
    /// Every mod off, in all tabs.
    DisableAll,
    Rescan,
    HotReload,
    OpenFolder,
    PreviousPage,
    NextPage,
    Show(ModFilter),
    Close,
}

impl ModManager {
    /// The manager of a starting client, with the saved packs already put on `stats`, the
    /// stats of the first match. `capture` runs (pictures, FPS bench) neither read nor write
    /// the player's choice.
    pub fn start(stats: &mut ArmyStatsDb, capture: bool) -> Self {
        let save_path = lobby::default_last_lobby_path().map(|path| path.with_file_name(SAVE_FILE));
        let roots = if capture { Vec::new() } else { mod_roots(save_path.as_deref()) };
        let mut manager = Self::open(roots, save_path.filter(|_| !capture), stats.clone());
        if let Err(why) = manager.apply(stats) {
            eprintln!("Warning: no native mods in this match: {why}");
        }
        for problem in manager.found.errors.iter().map(ToString::to_string).chain(manager.problems.values().cloned()) {
            eprintln!("Warning: mod pack refused: {problem}");
        }
        if !manager.active.is_empty() {
            println!("Native mods: {}", manager.mod_set().describe());
        }
        manager
    }

    pub(crate) fn open(roots: Vec<PathBuf>, save_path: Option<PathBuf>, vanilla: ArmyStatsDb) -> Self {
        let saved = save_path.as_deref().and_then(load_order_file).unwrap_or_default();
        let mut manager = Self {
            roots,
            save_path,
            vanilla: Some(Box::new(vanilla)),
            ..Self::default()
        };
        manager.scan();
        // The file keeps a pack that is missing today until the player changes something.
        let left_out = manager.settle(&saved.enabled);
        manager.notice = left_out_note("Not loaded", &left_out);
        manager
    }

    fn scan(&mut self) {
        self.found = ModPackDiscovery::scan(self.roots.iter().map(PathBuf::as_path));
        self.find_problems();
    }

    /// Try every installed pack, with what it depends on, against this player's game.
    fn find_problems(&mut self) {
        self.problems.clear();
        for pack in &self.found.packs {
            let id = &pack.manifest.id;
            let mut order = Vec::new();
            with_dependencies(&self.found, id, &mut BTreeSet::new(), &mut order);
            if let Err(why) = self.check(&order) {
                self.problems.insert(id.clone(), why);
            }
        }
    }

    /// The packs `ids` names, if they load in this order and apply to this player's game.
    fn check(&self, ids: &[String]) -> Result<Vec<NativeModPack>, String> {
        let packs = self.found.load_order(ids).map_err(|e| e.to_string())?;
        if let Some(vanilla) = &self.vanilla {
            vanilla.as_ref().clone().apply_mod_packs(&packs).map_err(|e| e.to_string())?;
        }
        Ok(packs)
    }

    /// Make `wanted` the load order, without the packs that do not work in it. Returns those
    /// with the reason.
    fn settle(&mut self, wanted: &[String]) -> Vec<(String, String)> {
        let mut kept: Vec<String> = Vec::new();
        let mut left_out = Vec::new();
        self.active.clear();
        for id in wanted {
            kept.push(id.clone());
            match self.check(&kept) {
                Ok(packs) => self.active = packs,
                Err(why) => {
                    kept.pop();
                    left_out.push((id.clone(), why));
                }
            }
        }
        left_out
    }

    fn active_ids(&self) -> Vec<String> {
        self.active.iter().map(|pack| pack.manifest.id.clone()).collect()
    }

    /// The active packs as a lobby announces them.
    pub fn mod_set(&self) -> ModSet {
        let applied: Vec<AppliedMod> = self.active.iter().map(NativeModPack::identity).collect();
        ModSet::of(&applied)
    }

    /// Put the active packs on `stats`: a match's own fresh copy, after its tuning patch.
    /// On an error `stats` is unchanged.
    pub(crate) fn apply(&mut self, stats: &mut ArmyStatsDb) -> Result<(), String> {
        let vanilla = stats.clone();
        let result = stats.apply_mod_packs(&self.active);
        self.vanilla = Some(Box::new(vanilla));
        match result {
            Ok(_) => Ok(()),
            Err(e) => {
                // The older tuning mods changed under the packs; show the player which fail.
                self.find_problems();
                Err(e.to_string())
            }
        }
    }

    /// Turn `id` on (at the end of the order, after the packs it needs) or off (with the
    /// packs that need it).
    fn toggle(&mut self, id: &str) -> Result<(), String> {
        let mut order = self.active_ids();
        if order.iter().any(|on| on == id) {
            order.retain(|on| on != id);
            let left_out = self.settle(&order);
            self.notice = left_out_note(&format!("{id} is off. Also turned off"), &left_out);
            return Ok(());
        }
        let mut seen: BTreeSet<String> = order.iter().cloned().collect();
        let before = order.len();
        with_dependencies(&self.found, id, &mut seen, &mut order);
        self.active = self.check(&order)?;
        let needed = &order[before..order.len() - 1];
        self.notice = if needed.is_empty() {
            format!("{id} is on.")
        } else {
            format!("{id} is on, with the mods it needs: {}.", needed.join(", "))
        };
        Ok(())
    }

    fn shift(&mut self, id: &str, up: bool) -> Result<(), String> {
        let mut order = self.active_ids();
        let Some(from) = order.iter().position(|on| on == id) else {
            return Ok(());
        };
        let to = if up { from.checked_sub(1) } else { Some(from + 1).filter(|to| *to < order.len()) };
        let Some(to) = to else {
            return Ok(());
        };
        order.swap(from, to);
        self.active = self.check(&order).map_err(|why| format!("Order kept: {why}"))?;
        self.notice = format!("{id} is now number {} in the load order.", to + 1);
        Ok(())
    }

    fn rescan(&mut self) {
        let order = self.active_ids();
        self.scan();
        let left_out = self.settle(&order);
        let found = format!("Found {} pack(s). Turned off", self.found.packs.len());
        self.notice = left_out_note(&found, &left_out);
    }

    /// Read the active packs from disk again and put them on `base`, a fresh and tuned copy of
    /// the stats. All or nothing: when a pack is broken, or `accept` refuses the result, the
    /// packs in play stay as they were and the error says which file and field is wrong.
    pub fn reload_active(
        &mut self,
        base: ArmyStatsDb,
        accept: impl FnOnce(&ArmyStatsDb) -> Result<(), String>,
    ) -> Result<ArmyStatsDb, String> {
        let found = ModPackDiscovery::scan(self.roots.iter().map(PathBuf::as_path));
        for pack in self.active.iter().filter(|pack| found.get(&pack.manifest.id).is_none()) {
            NativeModPack::load(&pack.root).map_err(|e| e.to_string())?;
        }
        let packs = found.load_order(&self.active_ids()).map_err(|e| e.to_string())?;
        let mut stats = base.clone();
        stats.apply_mod_packs(&packs).map_err(|e| e.to_string())?;
        accept(&stats)?;
        self.found = found;
        self.active = packs;
        self.vanilla = Some(Box::new(base));
        self.find_problems();
        Ok(stats)
    }

    /// Folders of the active packs, first applied first.
    pub fn active_roots(&self) -> impl Iterator<Item = &Path> {
        self.active.iter().map(|pack| pack.root.as_path())
    }

    /// What the panel says about the last thing done.
    pub fn set_notice(&mut self, notice: &str) {
        self.notice = notice.to_string();
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.save_path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let saved = SavedOrder { version: 1, enabled: self.active_ids() };
        // Renamed into place, so a crash mid-write leaves the old choice.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&saved)?)?;
        std::fs::rename(&tmp, path)
    }
}

fn load_order_file(path: &Path) -> Option<SavedOrder> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Folders that may hold packs: the player's mods folder, `mods` in the config folder, and
/// the `mods` that came with the program or the checkout it was built in.
fn mod_roots(config_file: Option<&Path>) -> Vec<PathBuf> {
    let exe_dir = poz2_vfs::paths::exe_dir();
    let checkout = exe_dir
        .iter()
        .flat_map(|dir| dir.ancestors())
        .find(|dir| dir.join("Cargo.toml").is_file() && dir.join("mods").is_dir());
    std::iter::once(poz2_vfs::native_mods_dir())
        .chain(config_file.map(|file| file.with_file_name("mods")))
        .chain(exe_dir.as_deref().map(|dir| dir.join("mods")))
        .chain(checkout.map(|dir| dir.join("mods")))
        .chain(std::iter::once(PathBuf::from("mods")))
        .collect()
}

/// `id` after everything it depends on that is not in `seen`. What is not installed, or a
/// ring of packs, is left for the load order check to report.
fn with_dependencies(found: &ModPackDiscovery, id: &str, seen: &mut BTreeSet<String>, order: &mut Vec<String>) {
    if !seen.insert(id.to_string()) {
        return;
    }
    for dep in found.get(id).iter().flat_map(|pack| &pack.manifest.dependencies) {
        if found.get(&dep.id).is_some() {
            with_dependencies(found, &dep.id, seen, order);
        }
    }
    order.push(id.to_string());
}

/// `<lead>: a (why); b (why).`, or the first sentence of `lead` when nothing was left out.
fn left_out_note(lead: &str, left_out: &[(String, String)]) -> String {
    if left_out.is_empty() {
        return lead.split_once(". ").map_or(String::new(), |(first, _)| format!("{first}."));
    }
    let list: Vec<String> = left_out.iter().map(|(id, why)| format!("{id} ({why})")).collect();
    format!("{lead}: {}", list.join("; "))
}

/// Why the player may not change mods now: a guest plays with the host's.
fn guest_lock(lobby: &LobbyState) -> Option<&'static str> {
    match &lobby.net {
        NetMode::Client { client, assigned_player_id: Some(_), .. } if client.is_connected() => {
            Some("You are in a host's lobby, so the mods are fixed.")
        }
        _ => None,
    }
}

/// Do what a button says.
fn act(lobby: &mut LobbyState, action: &ModAction) {
    match action {
        // From the page on screen: a rescan may have left the list shorter than it was.
        ModAction::PreviousPage => lobby.native_mods.page = panel_view(lobby).page.saturating_sub(1),
        ModAction::NextPage => {
            let view = panel_view(lobby);
            lobby.native_mods.page = (view.page + 1).min(view.pages - 1);
        }
        ModAction::Show(filter) => (lobby.native_mods.filter, lobby.native_mods.page) = (*filter, 0),
        ModAction::Close => lobby.mods_modal_open = false,
        ModAction::HotReload => lobby.native_mods.hot_reload_requested = true,
        ModAction::OpenFolder => {
            let folder = poz2_vfs::native_mods_dir();
            let opened = std::fs::create_dir_all(&folder).and_then(|()| bug_report::launch(bug_report::folder_command(&folder)));
            if let Err(why) = opened {
                lobby.native_mods.notice = format!("Could not open {} ({why}).", folder.display());
            }
        }
        ModAction::Toggle(_)
        | ModAction::ToggleArchive(_)
        | ModAction::Up(_)
        | ModAction::Down(_)
        | ModAction::DisableAll
        | ModAction::Rescan => {
            if let Some(why) = guest_lock(lobby) {
                lobby.native_mods.notice = why.to_string();
                return;
            }
            match action {
                ModAction::ToggleArchive(id) => toggle_archive(lobby, id),
                ModAction::DisableAll => disable_all(lobby),
                _ => edit(lobby, action),
            }
        }
    }
}

fn toggle_archive(lobby: &mut LobbyState, id: &str) {
    let on = lobby.toggle_mod(id);
    let record = lobby.mod_registry.mods.iter().find(|record| record.manifest.id == id);
    let name = record.map_or(id, |record| &record.manifest.name);
    lobby.native_mods.notice = format!("{} is {}.", plain(name, 48), if on { "on" } else { "off" });
}

/// Turn off every mod, packs and archives, whichever tab is on screen.
fn disable_all(lobby: &mut LobbyState) {
    if !installed(lobby).iter().any(Installed::is_on) {
        return;
    }
    if lobby.native_mods.active.is_empty() {
        lobby.native_mods.notice = ALL_OFF.to_string();
    } else {
        edit(lobby, &ModAction::DisableAll);
        // A host's guests were let in with these packs: the notice says so, and nothing changes.
        if !lobby.native_mods.active.is_empty() {
            return;
        }
    }
    for id in lobby.enabled_mod_ids() {
        lobby.toggle_mod(&id);
    }
}

fn edit(lobby: &mut LobbyState, action: &ModAction) {
    let mods = &mut lobby.native_mods;
    let before = mods.active.clone();
    let result = match action {
        ModAction::Toggle(id) => mods.toggle(id),
        ModAction::Up(id) => mods.shift(id, true),
        ModAction::Down(id) => mods.shift(id, false),
        ModAction::DisableAll => {
            mods.active.clear();
            mods.notice = ALL_OFF.to_string();
            Ok(())
        }
        _ => {
            mods.rescan();
            Ok(())
        }
    };
    if let Err(why) = result {
        mods.notice = why;
        return;
    }
    if let NetMode::Host(host) = &lobby.net
        && let Err(why) = host.set_mods(mods.mod_set())
    {
        mods.active = before;
        mods.notice = format!("Mods kept: {why}.");
        return;
    }
    if mods.active != before
        && let Err(e) = mods.save()
    {
        mods.notice.push_str(&format!(" The choice was not saved: {e}."));
    }
}

/// Put the active packs on `stats`, the fresh and tuned stats of the match about to start.
/// Returns whether it may start; when not, the lobby is open again and says why. `session` is
/// a dedicated-server or online match, which is vanilla.
pub fn prepare_launch(lobby: &mut LobbyState, req: &LaunchMatchRequest, session: bool, stats: &mut ArmyStatsDb) -> bool {
    if session {
        if !lobby.native_mods.active.is_empty() {
            println!("Online sessions are vanilla: this match runs without native mods.");
        }
        return true;
    }
    let networked = matches!(lobby.net, NetMode::Client { .. } | NetMode::Host(_));
    let conflict = networked
        .then(|| lobby.native_mods.mod_set().conflict_with_host(&req.lobby.mod_set()))
        .flatten();
    let result = conflict.map_or_else(|| lobby.native_mods.apply(stats), Err);
    if let Err(why) = &result {
        lobby.status_text = format!("Match not started. {why}");
        lobby.loading_visible = false;
        lobby.open = true;
    }
    result.is_ok()
}

/// ` Mods: a@1.0.0 (set 1a2b3c4d).` for the lobby's status line, or nothing in a vanilla
/// lobby.
pub fn lobby_note(lobby: &poz2_net::MatchLobbyConfig) -> String {
    let set = lobby.mod_set();
    if set.is_vanilla() { String::new() } else { format!("Mods: {}\n", set.describe()) }
}

// ---------------------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------------------

/// What a mod changes, the most common first: the list is in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Map,
    Tuning,
    Balance,
    GameMode,
    Assets,
    Faction,
    Mixed,
    /// A folder whose manifest could not be read.
    Broken,
}

impl Kind {
    fn of_pack(pack: &NativeModPack) -> Self {
        match pack.manifest.kind {
            ModPackKind::MapPack => Self::Map,
            ModPackKind::Tuning => Self::Tuning,
            ModPackKind::Balance => Self::Balance,
            ModPackKind::Faction => Self::Faction,
        }
    }

    fn of_archive(record: &ModRecord) -> Self {
        match record.manifest.mod_type {
            ModKind::MapPack => Self::Map,
            ModKind::TuningPack => Self::Tuning,
            ModKind::WinCondition => Self::GameMode,
            ModKind::AssetOverride => Self::Assets,
            ModKind::Mixed => Self::Mixed,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Map => "Map",
            Self::Tuning => "Tuning",
            Self::Balance => "Balance",
            Self::GameMode => "Game mode",
            Self::Assets => "Looks",
            Self::Faction => "Army",
            Self::Mixed => "Mixed",
            Self::Broken => "Unreadable",
        }
    }
}

/// The tabs over the list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ModFilter {
    #[default]
    All,
    Maps,
    Light,
    Packs,
}

impl ModFilter {
    const ALL: [Self; 4] = [Self::All, Self::Maps, Self::Light, Self::Packs];

    fn holds(self, kind: Kind) -> bool {
        self == match kind {
            Kind::Map => Self::Maps,
            Kind::Tuning | Kind::Balance | Kind::GameMode | Kind::Assets => Self::Light,
            Kind::Faction | Kind::Mixed | Kind::Broken => Self::Packs,
        } || self == Self::All
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Maps => "MAPS",
            Self::Light => "TUNING / LIGHT MODS",
            Self::Packs => "MOD PACKS & FACTIONS",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::All => 90.0,
            Self::Maps => 104.0,
            Self::Light => 224.0,
            Self::Packs => 232.0,
        }
    }

    /// What stands in the list when the tab has nothing.
    fn empty_line(self) -> &'static str {
        match self {
            Self::All => "No mods found. Put a pack into your mods folder and rescan.",
            Self::Maps => "No map mods are installed.",
            Self::Light => "No tuning or other light mods are installed.",
            Self::Packs => "No mod packs or custom factions are installed.",
        }
    }
}

/// One installed mod, from whichever of the two systems found it.
enum Installed<'a> {
    /// A `poz2-mod.toml` pack and its place in the load order from 1, when on.
    Pack(&'a NativeModPack, Option<usize>),
    /// A `mod.json` folder or an `.sga` archive.
    Archive(&'a ModRecord),
    Broken(&'a ModManifestError),
}

impl Installed<'_> {
    fn kind(&self) -> Kind {
        match self {
            Self::Pack(pack, _) => Kind::of_pack(pack),
            Self::Archive(record) => Kind::of_archive(record),
            Self::Broken(_) => Kind::Broken,
        }
    }

    fn is_on(&self) -> bool {
        match self {
            Self::Pack(_, place) => place.is_some(),
            Self::Archive(record) => record.manifest.enabled,
            Self::Broken(_) => false,
        }
    }

    fn sort_key(&self) -> (Kind, String, &str) {
        let (name, id) = match self {
            Self::Pack(pack, _) => (pack.manifest.name.trim(), pack.manifest.id.as_str()),
            Self::Archive(record) => (record.manifest.name.trim(), record.manifest.id.as_str()),
            Self::Broken(_) => ("", ""),
        };
        (self.kind(), name.to_lowercase(), id)
    }
}

/// Every installed mod by kind, then name.
fn installed(lobby: &LobbyState) -> Vec<Installed<'_>> {
    let mods = &lobby.native_mods;
    let on = |pack: &NativeModPack| mods.active.iter().any(|a| a.manifest.id == pack.manifest.id);
    let mut all: Vec<Installed> = mods.active.iter().enumerate().map(|(i, pack)| Installed::Pack(pack, Some(i + 1))).collect();
    all.extend(mods.found.packs.iter().filter(|pack| !on(pack)).map(|pack| Installed::Pack(pack, None)));
    all.extend(lobby.mod_registry.mods.iter().map(Installed::Archive));
    all.extend(mods.found.errors.iter().map(Installed::Broken));
    all.sort_by_cached_key(|entry| {
        let (kind, name, id) = entry.sort_key();
        (kind, name, id.to_string())
    });
    all
}

/// Where a `mod.json` or `.sga` mod came from.
fn origin_label(record: &ModRecord) -> &'static str {
    let from_workshop = |path: &Path| {
        path.components().any(|part| {
            let part = part.as_os_str();
            part.eq_ignore_ascii_case("workshop") || part.eq_ignore_ascii_case("subscriptions")
        })
    };
    let workshop = record.manifest.author.eq_ignore_ascii_case("Steam Workshop")
        || record.sga_paths.iter().any(|path| from_workshop(path))
        || from_workshop(&record.root);
    match record.origin {
        ModOrigin::Native => "Your mods folder",
        ModOrigin::RetailSga if workshop => "Steam Workshop",
        ModOrigin::RetailSga => "The game's archives",
    }
}

// ---------------------------------------------------------------------------------------
// Screen
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CardState {
    On,
    Off,
    /// It cannot be turned on; the card says why.
    Error,
}

/// One mod as the panel shows it.
#[derive(Debug, Clone, PartialEq)]
struct CardView {
    kind: Kind,
    state: CardState,
    /// What a click on the card does.
    press: Option<ModAction>,
    /// The id of a pack that is on: it can move in the load order.
    moves: Option<String>,
    /// Place in the load order from 1, when it has one.
    place: Option<usize>,
    name: String,
    author: String,
    /// Version, id and the like, on one line after the kind.
    facts: Vec<String>,
    /// What only somebody looking for a file or a conflict needs, under the pointer.
    more: String,
    detail: String,
    error: Option<String>,
}

/// What [`crate::ui_capture`] shows: the example packs of the checkout, two of them on, and one that
/// cannot be read.
pub(crate) fn stage_mods_demo(lobby: &mut LobbyState, packs_tab: bool, all_off: bool) {
    if lobby.native_mods.found.packs.is_empty() {
        let vanilla = lobby.native_mods.vanilla.take().map_or_else(ArmyStatsDb::defaults, |stats| *stats);
        let examples = mod_roots(None).into_iter().find(|root| root.is_dir());
        lobby.native_mods = ModManager::open(examples.into_iter().collect(), None, vanilla);
        let torn = ModManifestError::Parse { path: "torn-pack/poz2-mod.toml".into(), message: "line 3: expected a value".into() };
        lobby.native_mods.found.errors.push(torn);
        for id in ["fast-frontline", "tournament-skirmish"] {
            act(lobby, &ModAction::Toggle(id.into()));
        }
    }
    act(lobby, &ModAction::Show(if packs_tab { ModFilter::Packs } else if all_off { ModFilter::All } else { ModFilter::Light }));
    if all_off {
        act(lobby, &ModAction::DisableAll);
    }
}

/// Everything the panel shows. The panel is rebuilt when it changes.
#[derive(Debug, Clone, PartialEq)]
struct PanelView {
    /// How many mods are on, of how many.
    on: usize,
    all: usize,
    set: String,
    host: Option<String>,
    notice: String,
    filter: ModFilter,
    /// Mods behind each tab.
    counts: [usize; 4],
    cards: Vec<CardView>,
    page: usize,
    pages: usize,
    folder: String,
}

fn page_count(rows: usize) -> usize {
    rows.div_ceil(ROWS_PER_PAGE).max(1)
}

/// Mod text comes from strangers: one line of it, cut to `max` characters.
pub fn plain(text: &str, max: usize) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = line.chars().filter(|c| !c.is_control());
    if clean.clone().count() <= max {
        return clean.collect();
    }
    clean.take(max.saturating_sub(3)).chain("...".chars()).collect()
}

/// `text` without the folders the packs were looked for in: a player knows where their mods are.
fn without_roots(mods: &ModManager, text: &str) -> String {
    let roots = mods.roots.iter().filter(|root| root.is_absolute());
    roots.fold(text.to_string(), |text, root| text.replace(&format!("{}{}", root.display(), std::path::MAIN_SEPARATOR), ""))
}

fn card(mods: &ModManager, entry: &Installed) -> CardView {
    let kind = entry.kind();
    let on_off = if entry.is_on() { CardState::On } else { CardState::Off };
    match entry {
        Installed::Pack(pack, place) => {
            let m = &pack.manifest;
            let error = mods.problems.get(&m.id).map(|why| plain(&without_roots(mods, why), 260));
            // A pack that is on can always be turned off, even when it stopped working.
            let usable = place.is_some() || error.is_none();
            CardView {
                kind,
                state: if usable { on_off } else { CardState::Error },
                press: usable.then(|| ModAction::Toggle(m.id.clone())),
                moves: place.map(|_| m.id.clone()),
                place: *place,
                name: plain(&m.name, 48),
                author: author_text(&m.author),
                facts: vec![format!("v{}", m.version), plain(&m.id, 32)],
                more: format!("{}\nChecksum {}", pack.root.display(), &pack.content_hash[..12]),
                detail: plain(&m.description, 180),
                error,
            }
        }
        Installed::Archive(record) => {
            let m = &record.manifest;
            CardView {
                kind,
                state: on_off,
                press: Some(ModAction::ToggleArchive(m.id.clone())),
                moves: None,
                place: None,
                name: plain(&m.name, 48),
                author: author_text(&m.author),
                facts: archive_facts(record),
                more: format!("{}, priority {}\nId {}\n{}", origin_label(record), m.priority, plain(&m.id, 80), archive_path(record).display()),
                // An archive without a manifest is described by its path, which stands above.
                detail: if m.description.contains(&*archive_path(record).to_string_lossy()) { String::new() } else { plain(&m.description, 180) },
                error: None,
            }
        }
        Installed::Broken(error) => CardView {
            kind,
            state: CardState::Error,
            press: None,
            moves: None,
            place: None,
            name: "Unreadable mod pack".to_string(),
            author: String::new(),
            facts: Vec::new(),
            more: error.to_string(),
            detail: String::new(),
            error: Some(plain(&without_roots(mods, &error.to_string()), 260)),
        },
    }
}

/// The archive a record stands for, or its folder.
fn archive_path(record: &ModRecord) -> &Path {
    record.sga_paths.first().unwrap_or(&record.root)
}

/// The version, when it is one, and the name of the file.
fn archive_facts(record: &ModRecord) -> Vec<String> {
    let version = plain(&record.manifest.version, 16);
    let file = archive_path(record).file_name().map(|name| plain(&name.to_string_lossy(), 40));
    version.starts_with(|c: char| c.is_ascii_digit()).then(|| format!("v{version}")).into_iter().chain(file).collect()
}

fn author_text(author: &str) -> String {
    match author.trim() {
        "" => "by an unknown author".to_string(),
        "Steam Workshop" => "from the Steam Workshop".to_string(),
        "Retail" => "from the game's own files".to_string(),
        name => format!("by {}", plain(name, 32)),
    }
}

fn panel_view(lobby: &LobbyState) -> PanelView {
    let mods = &lobby.native_mods;
    let all = installed(lobby);
    let counts = ModFilter::ALL.map(|tab| all.iter().filter(|entry| tab.holds(entry.kind())).count());
    let listed: Vec<&Installed> = all.iter().filter(|entry| mods.filter.holds(entry.kind())).collect();
    let pages = page_count(listed.len());
    let page = mods.page.min(pages - 1);
    let set = mods.mod_set();
    let on = all.iter().filter(|entry| entry.is_on()).count();
    let set = if set.is_vanilla() {
        "Mod set: Vanilla".to_string()
    } else {
        let order = plain(&mods.active_ids().join("  >  "), 90);
        // As the lobby and a refusal name it.
        format!("Mod set {}, load order: {order}", &set.mod_set_hash[..8])
    };
    PanelView {
        on,
        all: all.len(),
        set,
        host: guest_lock(lobby).map(|_| format!("The host runs {}", lobby.lobby.mod_set().describe())),
        notice: plain(&without_roots(mods, &mods.notice), 300),
        filter: mods.filter,
        counts,
        cards: listed.iter().skip(page * ROWS_PER_PAGE).take(ROWS_PER_PAGE).map(|entry| card(mods, entry)).collect(),
        page,
        pages,
        folder: poz2_vfs::native_mods_dir().display().to_string(),
    }
}

/// The full-screen wash with the panel on it.
#[derive(Component)]
struct ModScreen;

/// The window. Its size never follows what is in it.
#[derive(Component)]
struct ModWindow;

/// The column in it whose contents follow [`PanelView`].
#[derive(Component)]
struct PanelBody;

/// The cards; scrolls when long texts make them higher than a small window.
#[derive(Component)]
struct CardList;

/// Colours at rest of a control, which [`light_flat_controls`] changes under the pointer.
#[derive(Component, Clone, Copy)]
struct FlatLook {
    fill: Color,
    edge: Color,
}

/// The manager's screen. The packs themselves are in [`LobbyState::native_mods`].
pub struct ModManagerPlugin;

impl Plugin for ModManagerPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<MouseWheel>().add_systems(Startup, spawn_screen).add_systems(
            Update,
            // New controls get their colours in the frame they come in.
            (press_buttons, scroll_cards, announce_mods, show_screen, light_flat_controls)
                .chain()
                .after(lobby::handle_lobby_ui_and_network),
        );
    }
}

fn press_buttons(mut lobby: ResMut<LobbyState>, pressed: Query<(&Interaction, &ModAction), Changed<Interaction>>) {
    if !(lobby.open && lobby.mods_modal_open) {
        return;
    }
    for (interaction, action) in &pressed {
        if *interaction == Interaction::Pressed {
            act(&mut lobby, action);
        }
    }
}

#[allow(clippy::type_complexity)]
fn light_flat_controls(
    mut controls: Query<(&Interaction, &FlatLook, &mut BackgroundColor, &mut BorderColor), Changed<Interaction>>,
) {
    for (interaction, look, mut fill, mut edge) in &mut controls {
        let (body, line) = lobby::button_hover_style(look.fill, look.edge, *interaction);
        (*fill, *edge) = (body.into(), BorderColor::all(line));
    }
}

/// The wheel moves the cards. The layout keeps the offset within them.
fn scroll_cards(
    lobby: Res<LobbyState>,
    mut wheel: MessageReader<MouseWheel>,
    mut lists: Query<&mut ScrollPosition, With<CardList>>,
) {
    let turned: f32 = wheel.read().map(|e| if e.unit == MouseScrollUnit::Line { e.y * NOTCH } else { e.y }).sum();
    if turned == 0.0 || !(lobby.open && lobby.mods_modal_open) {
        return;
    }
    for mut list in &mut lists {
        list.y = (list.y - turned).max(0.0);
    }
}

/// The lobby this machine would host or play announces its own mods, the native ones and the
/// tuning of its mod list; a guest's lobby holds the host's.
fn announce_mods(mut lobby: ResMut<LobbyState>) {
    if matches!(lobby.net, NetMode::Client { assigned_player_id: Some(_), .. }) {
        return;
    }
    let set = lobby.native_mods.mod_set();
    if lobby.lobby.mod_set() != set {
        lobby.lobby.set_mods(set);
    }
    // Putting the patches together is no work for every frame.
    if !lobby.open || !lobby.is_changed() {
        return;
    }
    let tuning = lobby::rules_card::announced_tuning(&lobby);
    if lobby.lobby.tuning_mods != tuning {
        // With guests in, the lobby keeps the mods they were let in for.
        let stays = matches!(&lobby.net, NetMode::Host(host) if host.set_tuning_mods(tuning.clone()).is_err());
        if !stays {
            lobby.lobby.tuning_mods = tuning;
        }
    }
}

fn show_screen(
    mut commands: Commands,
    lobby: Res<LobbyState>,
    mut screens: Query<&mut Node, With<ModScreen>>,
    body: Query<Entity, With<PanelBody>>,
    lists: Query<&ScrollPosition, With<CardList>>,
    mut shown: Local<Option<PanelView>>,
) {
    let open = lobby.open && lobby.mods_modal_open;
    for mut node in &mut screens {
        lobby::set_display(&mut node, open);
    }
    if !open {
        return;
    }
    let view = panel_view(&lobby);
    if shown.as_ref() == Some(&view) {
        return;
    }
    if let Ok(body) = body.single() {
        // A switch or a move leaves the list where the player scrolled it.
        let same_list = shown.as_ref().is_some_and(|old| (old.filter, old.page) == (view.filter, view.page));
        let scroll = lists.single().ok().filter(|_| same_list).cloned().unwrap_or_default();
        commands
            .entity(body)
            .despawn_children()
            .with_children(|parent| spawn_panel(parent, &view, scroll));
        *shown = Some(view);
    }
}

fn spawn_screen(mut commands: Commands) {
    // Over the lobby and its sheets.
    commands.spawn((ModScreen, shade(209))).with_children(|shade| window(shade, LIST_WINDOW, ModWindow, PanelBody, |_| {}));
}

fn text(parent: &mut ChildSpawnerCommands<'_>, value: &str, size: f32, color: Color, face: impl Bundle) {
    if !value.is_empty() {
        parent.spawn((
            Text::new(value),
            TextFont { font_size: FontSize::Px(size), ..default() },
            TextColor(color),
            // Ids and file names come without a space to break at.
            TextLayout::linebreak(LineBreak::WordOrCharacter),
            FocusPolicy::Pass,
            face,
        ));
    }
}

/// Letters that do something; without `able` they are greyed and have nothing to say to the pointer.
fn tool(parent: &mut ChildSpawnerCommands<'_>, action: ModAction, caption: &str, width: f32, able: bool, hint: Hint) {
    let (height, size) = FOOT_BUTTON;
    if able {
        let look = FlatLook { fill: ROW_BG, edge: STEEL_EDGE };
        button(parent, (action, ThemedButton::Tool, look, hint), caption, (), Val::Px(width), height, size, look.fill, look.edge);
    } else {
        button(parent, (action, ThemedButton::Tool, hint), caption, (), Val::Px(width), height, size, OFF_BG, OFF_BG);
    }
}

const HELP: &str = "Click a mod to turn it on or off. Packs apply in their load order, and LAN players need the same ones; \
                    online sessions play without packs.";
/// Room for two lines under the count, whether there is something to say or not.
const NOTICE_H: f32 = 36.0;

fn spawn_panel(panel: &mut ChildSpawnerCommands<'_>, view: &PanelView, scroll: ScrollPosition) {
    panel.spawn(row(4.0)).with_children(|head| {
        text(head, "MODS", 30.0, PAPER, ());
        head.spawn(Node { width: Val::Px(16.0), ..default() });
        for (tab, count) in ModFilter::ALL.into_iter().zip(view.counts) {
            let fill = if tab == view.filter { ROW_ON } else { ROW_BG };
            let look = FlatLook { fill, edge: if tab == view.filter { BRASS } else { STEEL_EDGE } };
            let caption = format!("{}  {count}", tab.label());
            segment(head, (ModAction::Show(tab), look), &caption, Val::Px(tab.width()), TAB_H, 20.0);
        }
    });
    hairline(panel);
    let count = match (view.on, view.all) {
        (_, 0) => "No mods are installed.".to_string(),
        (0, all) => format!("All {all} mods are off."),
        (on, all) => format!("{on} of {all} mods are on."),
    };
    panel.spawn(Node { height: Val::Px(24.0), overflow: Overflow::clip(), ..row(14.0) }).with_children(|line| {
        text(line, &count, 19.0, PAPER, Face::Strong);
        text(line, &view.set, 14.0, MUTED, ());
    });
    let said = Node { height: Val::Px(NOTICE_H), flex_shrink: 0.0, overflow: Overflow::clip(), ..column(2.0) };
    panel.spawn(said).with_children(|said| match &view.host {
        Some(host) => {
            text(said, &plain(host, 150), 14.0, BRASS, ());
            text(said, &plain(&view.notice, 150), 14.0, BRASS, ());
        }
        None if view.notice.is_empty() => text(said, HELP, 14.0, MUTED, ()),
        None => text(said, &view.notice, 14.0, BRASS, ()),
    });
    hairline(panel);
    scroll_list(panel, (CardList, scroll), CARD_GAP, |list| {
        if view.cards.is_empty() {
            list.spawn(Node { padding: UiRect::all(Val::Px(14.0)), ..default() })
                .with_children(|line| text(line, view.filter.empty_line(), 16.0, MUTED, Face::Body));
        }
        for (i, card) in view.cards.iter().enumerate() {
            spawn_card(list, card, i + 1 < view.cards.len());
        }
    });
    hairline(panel);
    panel.spawn(row(10.0)).with_children(|foot| spawn_foot(foot, view));
}

fn spawn_foot(foot: &mut ChildSpawnerCommands<'_>, view: &PanelView) {
    let (caption, hint) = if view.on > 0 {
        (format!("DISABLE ALL ({})", view.on), "Turns off every mod that is on, in all tabs.")
    } else {
        ("DISABLE ALL".to_string(), "Every mod is off already.")
    };
    tool(foot, ModAction::DisableAll, &caption, 132.0, view.on > 0, Hint::line(hint));
    tool(foot, ModAction::Rescan, "RESCAN", 70.0, true, Hint::line("Looks through the mods folders again for new and changed packs."));
    let hint = "Reads the packs that are on from disk again, also for a match that is running.";
    tool(foot, ModAction::HotReload, "HOT-RELOAD", 98.0, true, Hint::line(hint));
    tool(foot, ModAction::OpenFolder, "OPEN MODS FOLDER", 142.0, true, Hint::line(&view.folder));
    grow(foot);
    if view.pages > 1 {
        tool(foot, ModAction::PreviousPage, "PREVIOUS", 82.0, view.page > 0, Hint::default());
        let middle = Node { width: Val::Px(70.0), justify_content: JustifyContent::Center, ..default() };
        foot.spawn(middle).with_children(|at| text(at, &format!("{} / {}", view.page + 1, view.pages), 17.0, PAPER, Face::Strong));
        tool(foot, ModAction::NextPage, "NEXT", 56.0, view.page + 1 < view.pages, Hint::default());
    }
    tool(foot, ModAction::Close, "CLOSE", 62.0, true, Hint::default());
}

/// Between two mods, on top of the line there.
const CARD_GAP: f32 = 2.0;
/// The switch at the left of a mod, the word beside it, and the room of the load order at its right.
const SWITCH: Vec2 = Vec2::new(46.0, 20.0);
const SWITCH_W: f32 = 112.0;
const ORDER_W: f32 = 232.0;

/// A mod: whether it is on, what it is called, and what there is to know about it.
fn spawn_card(list: &mut ChildSpawnerCommands<'_>, view: &CardView, line_under: bool) {
    let on = view.state == CardState::On;
    // Most mods are on, as a rule: the switch says so, and a lit row is the one under the pointer.
    let look = FlatLook { fill: ROW_BG, edge: STEEL_EDGE };
    let mut body = list.spawn((
        Node {
            // A page of ordinary mods fills the list, and a long text makes its own row higher.
            min_height: Val::Percent(100.0 / ROWS_PER_PAGE as f32 - 0.5),
            padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
            border: UiRect::left(Val::Px(3.0)),
            ..row(18.0)
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
    ));
    if let Some(action) = &view.press {
        body.insert((Button, action.clone(), look, ThemedButton::Row, BackgroundColor(look.fill), BorderColor::all(look.edge), FocusPolicy::Block));
    }
    body.with_children(|line| {
        let cell = Node { width: Val::Px(SWITCH_W), flex_shrink: 0.0, ..row(10.0) };
        line.spawn(cell).with_children(|cell| {
            let (word, ink) = match view.state {
                CardState::On => ("ON", BRASS),
                CardState::Off => ("OFF", MUTED),
                CardState::Error => ("ERROR", BAD),
            };
            if view.state != CardState::Error {
                spawn_switch(cell, on);
            }
            text(cell, word, 17.0, ink, Face::Strong);
        });
        let words = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(3.0) };
        line.spawn(words).with_children(|words| {
            let head = Node { flex_wrap: FlexWrap::Wrap, align_items: AlignItems::Baseline, ..row(12.0) };
            words.spawn(head).with_children(|head| {
                text(head, &view.name, 22.0, if view.state == CardState::Off { MUTED } else { PAPER }, ());
                text(head, &view.author, 14.0, MUTED, Face::Body);
            });
            text(words, &view.detail, 15.0, PAPER, Face::Body);
            let more = || (Face::Body, Interaction::default(), Hint::new(&view.name, &view.more));
            if view.kind == Kind::Broken {
                return text(words, view.error.as_deref().unwrap_or_default(), 14.0, BAD, more());
            }
            text(words, view.error.as_deref().unwrap_or_default(), 14.0, BAD, Face::Body);
            let facts = std::iter::once(view.kind.label()).chain(view.facts.iter().map(String::as_str)).collect::<Vec<_>>();
            text(words, &facts.join("  \u{b7}  "), 13.0, MUTED, more());
        });
        let order = Node { width: Val::Px(ORDER_W), flex_shrink: 0.0, justify_content: JustifyContent::FlexEnd, ..row(4.0) };
        line.spawn(order).with_children(|order| {
            if let (Some(id), Some(place)) = (&view.moves, view.place) {
                text(order, &format!("Load order {place}"), 14.0, MUTED, Face::Body);
                tool(order, ModAction::Up(id.clone()), "UP", 40.0, true, Hint::default());
                tool(order, ModAction::Down(id.clone()), "DOWN", 62.0, true, Hint::default());
            }
        });
        if line_under {
            let node = Node {
                position_type: PositionType::Absolute,
                // From the outer edge of the row's brass mark on.
                left: Val::Px(-3.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(1.0),
                ..default()
            };
            line.spawn((Skin::Hairline, node, BackgroundColor(Color::NONE), FocusPolicy::Pass));
        }
    });
}

/// A knob at the one end of its slot or the other.
fn spawn_switch(cell: &mut ChildSpawnerCommands<'_>, on: bool) {
    let slot = Node {
        width: Val::Px(SWITCH.x),
        height: Val::Px(SWITCH.y),
        flex_shrink: 0.0,
        padding: UiRect::all(Val::Px(3.0)),
        justify_content: if on { JustifyContent::FlexEnd } else { JustifyContent::FlexStart },
        ..default()
    };
    cell.spawn((Skin::Track, slot, BackgroundColor(Color::NONE), FocusPolicy::Pass)).with_children(|slot| {
        let knob = Node { width: Val::Percent(50.0), height: Val::Percent(100.0), ..default() };
        slot.spawn((Skin::Bar(if on { Ink::Accent } else { Ink::Soft }), knob, BackgroundColor(Color::NONE), FocusPolicy::Pass));
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use bevy::input::ButtonState;
    use bevy::input::mouse::MouseButtonInput;
    use poz2_net::{NetClient, NetHost};

    use super::*;
    use crate::ui_button::Interaction;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, with};

    /// A mods folder and a config folder of their own, removed afterwards.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("poz2-mod-manager-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// A pack that sets the riflemen's price, after the packs in `needs`.
        fn pack(&self, id: &str, needs: &[&str], overrides: &str) {
            let dir = self.0.join("mods").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            let manifest = format!(
                "format = 1\nid = \"{id}\"\nname = \"Pack {id}\"\nversion = \"1.0.0\"\nauthor = \"Ann\"\n\
                 description = \"About {id}.\"\nkind = \"tuning\"\ndependencies = {needs:?}\noverrides = [\"a.toml\"]\n"
            );
            std::fs::write(dir.join("poz2-mod.toml"), manifest).unwrap();
            std::fs::write(dir.join("a.toml"), overrides).unwrap();
        }

        fn open(&self) -> ModManager {
            let save = self.0.join("config").join(SAVE_FILE);
            ModManager::open(vec![self.0.join("mods")], Some(save), ArmyStatsDb::defaults())
        }

        fn lobby(&self) -> LobbyState {
            let mut lobby = LobbyState::new(Vec::new(), "data/scenarios/mp/x.sgb", true);
            lobby.native_mods = self.open();
            lobby
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PRICIER: &str = "[squads.riflemen]\ncost_mp = \"+10%\"\n";

    fn toggle(lobby: &mut LobbyState, id: &str) {
        act(lobby, &ModAction::Toggle(id.into()));
    }

    fn request(lobby: &LobbyState) -> LaunchMatchRequest {
        LaunchMatchRequest {
            map_path: String::new(),
            lobby: lobby.lobby.clone(),
            local_player_id: 1,
            rejoin_history: Vec::new(),
            rejoined: false,
            local_commanders: lobby.local_commanders,
            local_retail_commanders: lobby.local_retail_commanders,
            local_bulletins: lobby.local_bulletins,
            local_retail_bulletins: lobby.local_retail_bulletins,
            ai_levels: Default::default(),
        }
    }

    /// The stats a launch from this lobby plays with.
    fn launch(lobby: &mut LobbyState, session: bool) -> ArmyStatsDb {
        let mut stats = ArmyStatsDb::defaults();
        stats.apply_tuning_patch(&lobby.mod_registry.merged_tuning_patch());
        let req = request(lobby);
        assert!(prepare_launch(lobby, &req, session, &mut stats), "{}", lobby.status_text);
        stats
    }

    /// Every value of a database, whatever order its hash maps iterate in.
    fn dump(db: &ArmyStatsDb) -> Vec<String> {
        let mut lines: Vec<String> = format!("{db:#?}").lines().map(str::to_string).collect();
        lines.sort();
        lines
    }

    #[test]
    fn vanilla_stats_come_back_exactly_after_a_modded_match() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods");
        let mut lobby = LobbyState::new(Vec::new(), "data/scenarios/mp/x.sgb", true);
        lobby.native_mods = ModManager::open(vec![examples], None, ArmyStatsDb::defaults());
        let vanilla = dump(&ArmyStatsDb::defaults());
        assert_eq!(dump(&launch(&mut lobby, false)), vanilla);

        toggle(&mut lobby, "fast-frontline");
        let modded = launch(&mut lobby, false);
        assert_ne!(dump(&modded), vanilla);
        assert!(modded.squad_blueprint("frontline_raiders_mp").is_some());
        // The same match again does not stack the percentages.
        assert_eq!(dump(&launch(&mut lobby, false)), dump(&modded));

        toggle(&mut lobby, "fast-frontline");
        assert_eq!(dump(&launch(&mut lobby, false)), vanilla);
    }

    #[test]
    fn an_online_session_plays_vanilla() {
        let folder = Folder::new();
        folder.pack("a", &[], PRICIER);
        let mut lobby = folder.lobby();
        toggle(&mut lobby, "a");
        assert_eq!(launch(&mut lobby, true).mods.applied, []);
        assert_eq!(launch(&mut lobby, false).mods.applied.len(), 1);
    }

    #[test]
    fn the_choice_and_its_order_survive_a_restart() {
        let folder = Folder::new();
        for id in ["a", "b", "c"] {
            folder.pack(id, &[], PRICIER);
        }
        let mut lobby = folder.lobby();
        assert!(lobby.native_mods.mod_set().is_vanilla());
        for id in ["a", "b", "c"] {
            toggle(&mut lobby, id);
        }
        act(&mut lobby, &ModAction::Up("c".into()));
        act(&mut lobby, &ModAction::Down("a".into()));
        assert_eq!(lobby.native_mods.active_ids(), ["c", "a", "b"]);
        // The ends of the list stay put.
        act(&mut lobby, &ModAction::Up("c".into()));
        act(&mut lobby, &ModAction::Down("b".into()));

        let again = folder.open();
        assert_eq!(again.active_ids(), ["c", "a", "b"]);
        assert_eq!(again.mod_set(), lobby.native_mods.mod_set());

        // A pack that is gone is named; the others still load.
        std::fs::remove_dir_all(folder.0.join("mods/a")).unwrap();
        let again = folder.open();
        assert_eq!(again.active_ids(), ["c", "b"]);
        assert!(again.notice.contains("a (mod load order: mod 'a' is not installed)"), "{}", again.notice);
    }

    #[test]
    fn packs_a_mod_needs_come_on_before_it_and_cannot_move_behind_it() {
        let folder = Folder::new();
        folder.pack("base", &[], PRICIER);
        folder.pack("addon", &["base"], PRICIER);
        folder.pack("lost", &["nowhere"], PRICIER);
        let mut lobby = folder.lobby();
        toggle(&mut lobby, "addon");
        assert_eq!(lobby.native_mods.active_ids(), ["base", "addon"]);
        assert!(lobby.native_mods.notice.contains("needs: base"), "{}", lobby.native_mods.notice);

        act(&mut lobby, &ModAction::Up("addon".into()));
        assert_eq!(lobby.native_mods.active_ids(), ["base", "addon"]);
        assert!(lobby.native_mods.notice.starts_with("Order kept: "), "{}", lobby.native_mods.notice);

        toggle(&mut lobby, "lost");
        assert_eq!(lobby.native_mods.active_ids(), ["base", "addon"]);
        assert!(lobby.native_mods.notice.contains("needs mod 'nowhere'"), "{}", lobby.native_mods.notice);

        toggle(&mut lobby, "base");
        assert_eq!(lobby.native_mods.active_ids(), [""; 0]);
        assert!(lobby.native_mods.notice.contains("Also turned off: addon"), "{}", lobby.native_mods.notice);
    }

    #[test]
    fn broken_packs_are_error_rows_and_never_stop_a_match() {
        let folder = Folder::new();
        folder.pack("good", &[], PRICIER);
        folder.pack("typo", &[], "[squads.riflmen]\ncost_mp = 1\n");
        folder.pack("garbage", &[], PRICIER);
        std::fs::write(folder.0.join("mods/garbage/poz2-mod.toml"), "format = [").unwrap();
        let mut lobby = folder.lobby();
        let rows = panel_view(&lobby).cards;
        let error = |i: usize| rows[i].error.clone().unwrap_or_default();
        assert_eq!((rows.len(), rows[0].error.clone()), (3, None));
        assert_eq!((rows[0].name.as_str(), rows[0].author.as_str(), rows[0].detail.as_str()), ("Pack good", "by Ann", "About good."));
        assert_eq!(rows[0].facts[..2], ["v1.0.0", "good"]);
        assert_eq!([0, 1, 2].map(|i| rows[i].press.is_some()), [true, false, false]);
        assert!(error(1).contains("squads.riflmen"), "{}", error(1));
        assert!(rows[2].kind == Kind::Broken && error(2).contains("poz2-mod.toml"), "{}", error(2));

        toggle(&mut lobby, "typo");
        assert!(lobby.native_mods.active.is_empty());
        assert!(lobby.native_mods.notice.contains("squads.riflmen"));
        launch(&mut lobby, false);
    }

    #[test]
    fn a_rescan_takes_in_edits_and_drops_what_broke() {
        let folder = Folder::new();
        folder.pack("a", &[], PRICIER);
        let mut lobby = folder.lobby();
        toggle(&mut lobby, "a");
        let first = lobby.native_mods.mod_set();
        folder.pack("a", &[], "[squads.riflemen]\ncost_mp = \"+20%\"\n");
        assert_eq!(lobby.native_mods.mod_set(), first, "nothing changes behind the player's back");
        act(&mut lobby, &ModAction::Rescan);
        assert_eq!(lobby.native_mods.mod_set().active_mods, first.active_mods);
        assert_ne!(lobby.native_mods.mod_set(), first);
        folder.pack("a", &[], "nonsense = 1");
        act(&mut lobby, &ModAction::Rescan);
        assert!(lobby.native_mods.active.is_empty());
        assert!(lobby.native_mods.notice.contains("Turned off: a ("), "{}", lobby.native_mods.notice);
    }

    /// An active pack that stops applying (the older tuning mods changed) keeps the player in
    /// the lobby, and can be turned off there.
    #[test]
    fn a_pack_that_no_longer_applies_stops_the_launch_with_the_reason() {
        let folder = Folder::new();
        folder.pack("a", &[], "[squads.riflemen]\nmodels = \"x2\"\n");
        let mut lobby = folder.lobby();
        toggle(&mut lobby, "a");
        let mut stats = ArmyStatsDb::defaults();
        stats.aef_riflemen.models = 12;
        lobby.open = false;
        let req = request(&lobby);
        assert!(!prepare_launch(&mut lobby, &req, false, &mut stats));
        assert!(lobby.open && lobby.status_text.contains("squads.riflemen.models"), "{}", lobby.status_text);
        assert!(panel_view(&lobby).cards[0].error.is_some());
        toggle(&mut lobby, "a");
        assert!(prepare_launch(&mut lobby, &req, false, &mut stats));
    }

    /// Tuning mods of the list decide the stats just as the native ones do, and guests were told of
    /// the latter only.
    #[test]
    fn a_hosts_tuning_list_reaches_the_lobby_as_well() {
        use bevy::ecs::system::RunSystemOnce;
        let patch = poz2_vfs::ModTuningPatch { popcap_override: Some(150.0), ..Default::default() };
        let record = poz2_vfs::ModRecord {
            manifest: poz2_vfs::ModManifest {
                id: "big".into(),
                name: "Big Pop".into(),
                version: "2.1.0".into(),
                author: String::new(),
                description: String::new(),
                priority: 100,
                enabled: true,
                mod_type: poz2_vfs::ModKind::TuningPack,
            },
            origin: poz2_vfs::ModOrigin::Native,
            root: PathBuf::from("big"),
            tuning: Some(patch.clone()),
            sga_paths: Vec::new(),
            loose_overlay: false,
        };
        let folder = Folder::new();
        let mut lobby = folder.lobby().with_mod_registry(poz2_vfs::ModRegistry { mods: vec![record] });
        lobby.open = true;
        let host = NetHost::bind("127.0.0.1:0", lobby.lobby.clone()).unwrap();
        lobby.net = NetMode::Host(host);
        let mut world = World::new();
        world.insert_resource(lobby);
        world.run_system_once(announce_mods).unwrap();
        let lobby = world.resource::<LobbyState>();
        let NetMode::Host(host) = &lobby.net else { unreachable!() };
        let told = host.lobby().tuning_mods;
        assert_eq!((told.names.as_slice(), &told.patch), (["Big Pop 2.1.0".to_string()].as_slice(), &Some(patch)));
        assert_eq!(lobby.lobby.tuning_mods, told);
    }

    #[test]
    fn a_hosts_mods_reach_the_lobby_and_are_fixed_once_somebody_joins() {
        let folder = Folder::new();
        folder.pack("a", &[], PRICIER);
        folder.pack("b", &[], PRICIER);
        let mut lobby = folder.lobby();
        let host = NetHost::bind("127.0.0.1:0", lobby.lobby.clone()).unwrap();
        host.set_map("m".into(), 4);
        let addr = host.local_addr().unwrap().to_string();
        lobby.net = NetMode::Host(host);
        toggle(&mut lobby, "a");
        let set = lobby.native_mods.mod_set();
        let hosted = |lobby: &LobbyState| match &lobby.net {
            NetMode::Host(host) => host.lobby(),
            _ => unreachable!(),
        };
        assert_eq!(hosted(&lobby).mod_set(), set);

        let guest = NetClient::connect_with_mods(&addr, "Bob", None, set.clone()).unwrap();
        let start = Instant::now();
        while guest.poll_messages().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        toggle(&mut lobby, "b");
        assert_eq!(lobby.native_mods.mod_set(), set);
        assert!(lobby.native_mods.notice.contains("have joined"), "{}", lobby.native_mods.notice);

        // The guest's own lobby: the host's list shows, and the buttons are off.
        let mut theirs = folder.lobby();
        theirs.lobby = hosted(&lobby);
        theirs.net = NetMode::Client { client: guest, assigned_player_id: Some(2), rejoin_token: None };
        toggle(&mut theirs, "b");
        assert!(theirs.native_mods.notice.contains("the mods are fixed"));
        assert!(panel_view(&theirs).host.unwrap().contains("The host runs a@1.0.0 (set "));
        assert!(lobby_note(&theirs.lobby).contains("a@1.0.0"));

        // A match this machine has other mods for does not start.
        theirs.lobby.set_mods(ModSet::default());
        let req = request(&theirs);
        assert!(!prepare_launch(&mut theirs, &req, false, &mut ArmyStatsDb::defaults()));
        assert!(theirs.status_text.contains("mod mismatch"), "{}", theirs.status_text);
    }

    #[test]
    fn the_panel_opens_from_the_mods_button_and_its_buttons_work() {
        let folder = Folder::new();
        for id in ["a", "b", "c", "d", "e", "f", "g"] {
            folder.pack(id, &[], PRICIER);
        }
        let mut app = App::new();
        app.insert_resource(folder.lobby()).add_plugins(ModManagerPlugin);
        let shown = |app: &mut App| {
            app.world_mut().query_filtered::<&Node, With<ModScreen>>().single(app.world()).unwrap().display != Display::None
        };
        let press = |app: &mut App, action: ModAction| {
            let mut q = app.world_mut().query::<(Entity, &ModAction)>();
            let hit = q.iter(app.world()).find(|(_, a)| **a == action).map(|(e, _)| e);
            let entity = hit.unwrap_or_else(|| panic!("no button for {action:?}"));
            app.world_mut().entity_mut(entity).insert(Interaction::Pressed);
            app.update();
        };
        let texts = |app: &mut App| -> String {
            let mut q = app.world_mut().query::<&Text>();
            q.iter(app.world()).map(|t| format!("{}\n", t.0)).collect()
        };
        app.update();
        assert!(!shown(&mut app));

        app.world_mut().resource_mut::<LobbyState>().mods_modal_open = true;
        app.update();
        assert!(shown(&mut app));
        let before = texts(&mut app);
        assert!(before.contains("Mod set: Vanilla") && before.contains("1 / 2"), "{before}");

        press(&mut app, ModAction::Toggle("b".into()));
        app.update();
        let after = texts(&mut app);
        let lobby = app.world().resource::<LobbyState>();
        let set = lobby.native_mods.mod_set();
        assert_eq!(lobby.lobby.mod_set(), set, "the lobby announces it");
        assert!(after.contains(&set.mod_set_hash[..8]) && after.contains("ON"), "{after}");

        press(&mut app, ModAction::NextPage);
        assert!(texts(&mut app).contains("Pack g"));

        press(&mut app, ModAction::Close);
        assert!(!app.world().resource::<LobbyState>().mods_modal_open);
        assert!(!shown(&mut app));
    }

    fn archive(id: &str, name: &str, kind: ModKind, enabled: bool) -> ModRecord {
        ModRecord {
            manifest: poz2_vfs::ModManifest {
                id: id.into(),
                name: name.into(),
                version: "2.1".into(),
                author: "Steam Workshop".into(),
                description: String::new(),
                priority: 100,
                enabled,
                mod_type: kind,
            },
            origin: ModOrigin::RetailSga,
            root: PathBuf::from(id),
            tuning: None,
            sga_paths: Vec::new(),
            loose_overlay: false,
        }
    }

    /// Packs and archives of every kind, eight of them maps.
    fn mixed(folder: &Folder) -> LobbyState {
        for (id, kind) in [("rifles", "tuning"), ("army", "faction"), ("bocage", "map_pack"), ("light", "balance")] {
            folder.pack(id, &[], PRICIER);
            let file = folder.0.join("mods").join(id).join("poz2-mod.toml");
            let manifest = std::fs::read_to_string(&file).unwrap().replace("kind = \"tuning\"", &format!("kind = \"{kind}\""));
            std::fs::write(file, manifest).unwrap();
        }
        std::fs::create_dir_all(folder.0.join("mods/torn")).unwrap();
        std::fs::write(folder.0.join("mods/torn/poz2-mod.toml"), "format = [").unwrap();
        let mut lobby = folder.lobby();
        let maps = (1..=7).map(|n| archive(&format!("m{n}"), &format!("Isle {n}"), ModKind::MapPack, true));
        lobby.mod_registry.mods = [
            archive("all", "Everything", ModKind::Mixed, false),
            archive("rush", "Annihilate", ModKind::WinCondition, false),
            archive("paint", "Winter coats", ModKind::AssetOverride, false),
            archive("cheap", "abc tuning", ModKind::TuningPack, false),
        ]
        .into_iter()
        .chain(maps)
        .collect();
        (lobby.open, lobby.mods_modal_open) = (true, true);
        lobby
    }

    fn names(lobby: &LobbyState) -> Vec<String> {
        panel_view(lobby).cards.into_iter().map(|card| card.name).collect()
    }

    #[test]
    fn the_tabs_hold_every_mod_once_the_most_common_kinds_first() {
        let folder = Folder::new();
        let mut lobby = mixed(&folder);
        assert_eq!(panel_view(&lobby).counts, [16, 8, 5, 3]);
        let isles = |range: std::ops::RangeInclusive<usize>| range.map(|n| format!("Isle {n}")).collect::<Vec<_>>();
        assert_eq!(names(&lobby), isles(1..=6), "maps first, by name");
        let mut all = names(&lobby);
        for _ in 0..2 {
            act(&mut lobby, &ModAction::NextPage);
            all.extend(names(&lobby));
        }
        let rest = [
            "Isle 7", "Pack bocage", "abc tuning", "Pack rifles", "Pack light", "Annihilate", "Winter coats", "Pack army",
            "Everything", "Unreadable mod pack",
        ];
        assert_eq!(all[6..], rest);

        // A tab starts at its first page, and Next stops at its last.
        act(&mut lobby, &ModAction::Show(ModFilter::Maps));
        assert_eq!((panel_view(&lobby).page, names(&lobby)), (0, isles(1..=6)));
        for _ in 0..3 {
            act(&mut lobby, &ModAction::NextPage);
        }
        assert_eq!(names(&lobby), ["Isle 7", "Pack bocage"]);
        // The list got shorter behind the page: Prev still goes one back.
        lobby.mod_registry.mods.retain(|record| record.manifest.id != "all");
        lobby.native_mods.page = 9;
        act(&mut lobby, &ModAction::PreviousPage);
        assert_eq!(panel_view(&lobby).page, 0);
        act(&mut lobby, &ModAction::Show(ModFilter::Light));
        assert_eq!(names(&lobby), rest[2..7]);
        act(&mut lobby, &ModAction::Show(ModFilter::Packs));
        assert_eq!(names(&lobby), ["Pack army", "Unreadable mod pack"]);
    }

    /// A guest's archives change the numbers of the match as much as their packs.
    #[test]
    fn a_guest_cannot_switch_archives_either() {
        let folder = Folder::new();
        let mut lobby = mixed(&folder);
        let host = NetHost::bind("127.0.0.1:0", lobby.lobby.clone()).unwrap();
        let client = NetClient::connect(&host.local_addr().unwrap().to_string(), "Bob", None).unwrap();
        lobby.net = NetMode::Client { client, assigned_player_id: Some(2), rejoin_token: None };
        act(&mut lobby, &ModAction::ToggleArchive("cheap".into()));
        assert!(!lobby.enabled_mod_ids().contains(&"cheap".to_string()));
        assert!(lobby.native_mods.notice.contains("the mods are fixed"));
    }

    fn laid_out(lobby: LobbyState, w: f32, h: f32) -> App {
        let mut app = crate::ui_chrome_tests::ui_app(w, h);
        app.insert_resource(lobby).add_plugins((ModManagerPlugin, crate::ui_theme::UiThemePlugin));
        settle(&mut app);
        app
    }

    fn settle(app: &mut App) {
        for _ in 0..5 {
            app.update();
        }
    }

    fn control(app: &mut App, action: &ModAction) -> Entity {
        let found = with::<ModAction>(app).into_iter().find(|e| app.world().get::<ModAction>(*e) == Some(action));
        found.unwrap_or_else(|| panic!("no control for {action:?}"))
    }

    /// The pointer on `at`, with the left button going to `state`, for a frame.
    fn point(app: &mut App, at: Vec2, state: Option<ButtonState>) {
        let k = app.world().resource::<UiScale>().0;
        let mut windows = app.world_mut().query::<(Entity, &mut Window)>();
        let (window, mut shape) = windows.single_mut(app.world_mut()).unwrap();
        shape.set_cursor_position(Some(at * k));
        // The windowless app has no visibility pass, and the pointer only finds what is seen.
        for mut seen in app.world_mut().query::<&mut InheritedVisibility>().iter_mut(app.world_mut()) {
            *seen = InheritedVisibility::VISIBLE;
        }
        if let Some(state) = state {
            app.world_mut().write_message(MouseButtonInput { button: MouseButton::Left, state, window });
        }
        app.update();
    }

    fn click(app: &mut App, action: &ModAction) {
        let entity = control(app, action);
        let rect = rect_of(app.world(), entity).expect("on screen");
        // The left end: a card has other buttons at its right.
        let at = Vec2::new(rect.min.x + 10.0, rect.center().y);
        point(app, at, Some(ButtonState::Pressed));
        point(app, at, Some(ButtonState::Released));
        settle(app);
    }

    /// With the real pointer: on a tab and its second page a click is about the card under it,
    /// whichever system the mod belongs to, and it is one click however long it is held.
    #[test]
    fn a_click_is_about_the_card_under_the_pointer() {
        let folder = Folder::new();
        let mut app = laid_out(mixed(&folder), 1280.0, 720.0);
        let state = |app: &App| {
            let lobby = app.world().resource::<LobbyState>();
            (lobby.native_mods.active_ids(), lobby.enabled_mod_ids().len())
        };
        assert_eq!(state(&app), (vec![], 7));
        click(&mut app, &ModAction::Show(ModFilter::Maps));
        click(&mut app, &ModAction::NextPage);
        click(&mut app, &ModAction::ToggleArchive("m7".into()));
        let lobby = app.world().resource::<LobbyState>();
        assert!(!lobby.enabled_mod_ids().contains(&"m7".to_string()) && lobby.enabled_mod_ids().len() == 6);
        assert_eq!(lobby.native_mods.notice, "Isle 7 is off.");
        click(&mut app, &ModAction::Toggle("bocage".into()));
        assert_eq!(state(&app), (vec!["bocage".to_string()], 6));
        assert_eq!(names(app.world().resource()), ["Isle 7", "Pack bocage"], "still on that tab and page");

        // The load order moves from another tab as well.
        click(&mut app, &ModAction::Show(ModFilter::Light));
        click(&mut app, &ModAction::Toggle("rifles".into()));
        click(&mut app, &ModAction::Toggle("light".into()));
        click(&mut app, &ModAction::Up("light".into()));
        assert_eq!(state(&app).0, ["bocage", "light", "rifles"]);
        let places: Vec<_> = panel_view(app.world().resource()).cards.iter().map(|card| card.place).collect();
        assert_eq!(places, [None, Some(3), Some(2), None, None]);

        // Under the pointer a card lights up; held down it switches once.
        let action = ModAction::ToggleArchive("cheap".into());
        let card = control(&mut app, &action);
        let at = rect_of(app.world(), card).unwrap().center();
        let lit = |app: &App| app.world().get::<ImageNode>(card).is_some();
        assert!(!lit(&app));
        point(&mut app, at, None);
        assert!(lit(&app));
        point(&mut app, at, Some(ButtonState::Pressed));
        for _ in 0..5 {
            point(&mut app, at, None);
        }
        assert_eq!(state(&app).1, 7, "on, and not off again");
        point(&mut app, at, Some(ButtonState::Released));
    }

    #[test]
    fn an_empty_tab_says_so() {
        let folder = Folder::new();
        folder.pack("rifles", &[], PRICIER);
        let mut lobby = folder.lobby();
        (lobby.open, lobby.mods_modal_open) = (true, true);
        let mut app = laid_out(lobby, 1280.0, 720.0);
        for tab in [ModFilter::Maps, ModFilter::Packs] {
            click(&mut app, &ModAction::Show(tab));
            let said = with::<Text>(&mut app).into_iter().any(|e| app.world().get::<Text>(e).unwrap().0 == tab.empty_line());
            assert!(said && panel_view(app.world().resource()).cards.is_empty(), "{tab:?}");
        }
    }

    /// Everything that can be on the panel at once, with the longest texts: it stays in the
    /// window, every control in the panel or in the part of the list that scrolls, nothing cut
    /// and nothing over anything. The wheel brings the last card up.
    #[test]
    fn the_fullest_panel_fits_every_window() {
        for (w, h) in [(1024.0, 768.0), (1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
            // Ordinary mods have to fit without scrolling in the lowest window.
            for long in if h == 720.0 { vec![false, true] } else { vec![true] } {
                let what = format!("{w}x{h}, long texts: {long}");
                let folder = Folder::new();
                let mut lobby = mixed(&folder);
                for id in ["rifles", "light", "army"] {
                    toggle(&mut lobby, id);
                }
                lobby.native_mods.filter = ModFilter::Light;
                if long {
                    folder.pack("typo", &[], &format!("[squads.{}]\ncost_mp = 1\n", "very_long_name_".repeat(12)));
                    act(&mut lobby, &ModAction::Rescan);
                    for pack in &mut lobby.native_mods.active {
                        pack.manifest.name = "A very long mod name ".repeat(9);
                        pack.manifest.author = "A very long author's name ".repeat(9);
                        pack.manifest.description = "A long description of a mod. ".repeat(20);
                    }
                    for record in &mut lobby.mod_registry.mods {
                        record.manifest.id = "a_very_long_id_without_a_break_".repeat(4) + &record.manifest.id;
                        record.manifest.description = "A long description of a mod. ".repeat(20);
                    }
                    lobby.native_mods.notice = "Something went wrong with a mod. ".repeat(20);
                }
                let mut app = laid_out(lobby, w, h);
                let window = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
                let panel = one::<PanelBody>(&mut app);
                let list = one::<CardList>(&mut app);
                assert!(panel.width() > 300.0 && Rect::from_corners(Vec2::ZERO, window).contains(panel.min), "{what}: {panel:?}");
                assert!(panel.max.y <= window.y && panel.contains(list.min) && panel.contains(list.max), "{what}: {list:?} in {panel:?}");
                assert!(list.height() > 150.0, "{what}: room for the list, {list:?}");

                let controls: Vec<(ModAction, Rect)> = with::<ModAction>(&mut app)
                    .into_iter()
                    .filter_map(|e| Some((app.world().get::<ModAction>(e)?.clone(), rect_of(app.world(), e)?)))
                    .collect();
                assert!(controls.len() >= 4 + 5 + 4 + 3, "{what}: {}", controls.len());
                let is_card = |action: &ModAction| matches!(action, ModAction::Toggle(_) | ModAction::ToggleArchive(_));
                for (i, (action, at)) in controls.iter().enumerate() {
                    assert!(at.min.x >= panel.min.x && at.max.x <= panel.max.x, "{what}: {action:?} {at:?} in {panel:?}");
                    let in_a_card = is_card(action) || matches!(action, ModAction::Up(_) | ModAction::Down(_));
                    assert!(in_a_card || panel.contains(at.min) && panel.contains(at.max), "{what}: {action:?}");
                    assert!(in_a_card || !overlap(*at, list), "{what}: {action:?} over the list");
                    for (other, that) in &controls[i + 1..] {
                        // The load order's buttons lie on their card; what is scrolled away is clipped.
                        let nested = is_card(action) != is_card(other);
                        let clipped = |r: &Rect| r.intersect(list).is_empty();
                        assert!(nested || clipped(at) || clipped(that) || !overlap(*at, *that), "{what}: {action:?} {at:?} and {other:?} {that:?}");
                    }
                }
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
                assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");

                let cards = |app: &mut App| -> Vec<Rect> {
                    let list = with::<CardList>(app)[0];
                    app.world().get::<Children>(list).unwrap().iter().filter_map(|e| rect_of(app.world(), e)).collect()
                };
                let end = |app: &mut App| cards(app).last().unwrap().max.y;
                let last = end(&mut app);
                assert!(long || last <= list.max.y + 1.5, "{what}: a page of ordinary mods ends at {last}, the list at {list:?} in {panel:?}");
                let window = Entity::PLACEHOLDER;
                app.world_mut().write_message(MouseWheel { phase: bevy::input::touch::TouchPhase::Moved, unit: MouseScrollUnit::Line, x: 0.0, y: -40.0, window });
                settle(&mut app);
                assert!(end(&mut app) <= list.max.y + 1.5, "{what}: the last card comes up");
                // Switching a mod down there does not throw the list back to its top.
                let first = cards(&mut app)[0].min.y;
                app.world_mut().resource_mut::<LobbyState>().native_mods.active.pop();
                settle(&mut app);
                assert!((cards(&mut app)[0].min.y - first).abs() < 40.0, "{what}");
            }
        }
    }

    /// Packs with an order and archives of every kind, all of them on.
    fn all_on(folder: &Folder) -> LobbyState {
        let mut lobby = mixed(folder);
        for id in ["rifles", "bocage", "light"] {
            toggle(&mut lobby, id);
        }
        for id in ["all", "rush", "paint", "cheap"] {
            act(&mut lobby, &ModAction::ToggleArchive(id.into()));
        }
        assert_eq!((lobby.native_mods.active.len(), lobby.enabled_mod_ids().len()), (3, 11));
        lobby
    }

    #[test]
    fn one_press_turns_every_mod_off_for_good() {
        let folder = Folder::new();
        let mut lobby = all_on(&folder);
        assert_eq!(folder.open().active_ids().len(), 3);
        // The tab on screen has one of them; the button is about all fourteen.
        act(&mut lobby, &ModAction::Show(ModFilter::Packs));
        assert_eq!(panel_view(&lobby).on, 14);
        act(&mut lobby, &ModAction::DisableAll);
        assert!(!installed(&lobby).iter().any(Installed::is_on));
        assert_eq!((panel_view(&lobby).on, lobby.native_mods.notice.as_str()), (0, ALL_OFF));
        assert!(lobby.native_mods.mod_set().is_vanilla(), "what the lobby announces");
        assert_eq!(panel_view(&lobby).cards.len(), 3, "they are still installed");
        // Read again, as at the next start.
        let saved = folder.0.join("config").join(SAVE_FILE);
        assert_eq!(folder.open().active_ids(), [""; 0]);
        assert_eq!(dump(&launch(&mut lobby, false)), dump(&ArmyStatsDb::defaults()));

        // A second press does nothing, not even write the file again.
        std::fs::remove_file(&saved).unwrap();
        lobby.native_mods.notice = "Read this.".into();
        act(&mut lobby, &ModAction::DisableAll);
        assert_eq!(lobby.native_mods.notice, "Read this.");
        assert!(!saved.exists());

        // Archives alone go off as well.
        act(&mut lobby, &ModAction::ToggleArchive("m3".into()));
        act(&mut lobby, &ModAction::DisableAll);
        assert_eq!(panel_view(&lobby).on, 0);
    }

    /// The guests of a host were let in with these mods, and a guest's are the host's.
    #[test]
    fn nobody_turns_all_mods_off_under_a_lobby_with_guests() {
        let folder = Folder::new();
        let mut lobby = all_on(&folder);
        let host = NetHost::bind("127.0.0.1:0", lobby.lobby.clone()).unwrap();
        host.set_mods(lobby.native_mods.mod_set()).unwrap();
        host.set_map("m".into(), 4);
        let addr = host.local_addr().unwrap().to_string();
        lobby.net = NetMode::Host(host);
        let guest = NetClient::connect_with_mods(&addr, "Bob", None, lobby.native_mods.mod_set()).unwrap();
        let start = Instant::now();
        while guest.poll_messages().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        act(&mut lobby, &ModAction::DisableAll);
        assert_eq!(panel_view(&lobby).on, 14);
        assert!(lobby.native_mods.notice.contains("have joined"), "{}", lobby.native_mods.notice);
        assert_eq!(folder.open().active_ids().len(), 3, "and the file keeps them");

        let mut theirs = mixed(&folder);
        theirs.net = NetMode::Client { client: guest, assigned_player_id: Some(2), rejoin_token: None };
        act(&mut theirs, &ModAction::DisableAll);
        assert_eq!(panel_view(&theirs).on, 10);
        assert!(theirs.native_mods.notice.contains("the mods are fixed"));
    }

    #[test]
    fn the_button_that_turns_all_off_says_how_many_and_is_grey_without_any() {
        let folder = Folder::new();
        let mut app = laid_out(all_on(&folder), 1280.0, 720.0);
        let captions = |app: &mut App| -> Vec<String> {
            with::<Text>(app).into_iter().map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect()
        };
        let ink = |app: &mut App| {
            let button = control(app, &ModAction::DisableAll);
            let caption = app.world().get::<Children>(button).unwrap()[0];
            app.world().get::<TextColor>(caption).unwrap().0.alpha()
        };
        assert!(captions(&mut app).contains(&"DISABLE ALL (14)".to_string()));
        assert_eq!(ink(&mut app), 1.0);
        click(&mut app, &ModAction::DisableAll);
        let said = captions(&mut app);
        assert!(said.contains(&"DISABLE ALL".to_string()) && said.contains(&"All 16 mods are off.".to_string()), "{said:?}");
        assert!(ink(&mut app) < 0.7);
    }

    /// Whatever is listed and said, in every theme: the window, the list and the buttons that are
    /// always there do not move.
    #[test]
    fn the_window_stands_still_whatever_is_in_it() {
        use crate::ui_theme::{UiTheme, UiThemeId};
        let folder = Folder::new();
        let long = "A long word about a mod that goes on. ".repeat(20);
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
            for id in UiThemeId::ALL {
                let mut empty = LobbyState::new(Vec::new(), "data/scenarios/mp/x.sgb", true);
                (empty.open, empty.mods_modal_open) = (true, true);
                let mut app = laid_out(empty, w, h);
                app.insert_resource(UiTheme { id });
                settle(&mut app);
                let places = |app: &mut App| {
                    let kept = [ModAction::Close, ModAction::DisableAll, ModAction::OpenFolder, ModAction::Show(ModFilter::Packs)];
                    let kept = kept.map(|action| {
                        let button = control(app, &action);
                        rect_of(app.world(), button)
                    });
                    (one::<ModWindow>(app), one::<CardList>(app), kept)
                };
                let at_first = places(&mut app);
                let window = at_first.0;
                assert!(window.width() > 1100.0 && window.height() > 750.0, "it uses the screen: {window:?}");
                let same = |app: &mut App, what: &str| {
                    settle(app);
                    assert_eq!(places(app), at_first, "{w}x{h} {id:?}: {what}");
                    assert_eq!(cut_texts(app), Vec::<String>::new(), "{w}x{h} {id:?}: {what}");
                    assert_eq!(flat_boxes(app), Vec::<String>::new(), "{w}x{h} {id:?}: {what}");
                };
                same(&mut app, "no mods");
                app.insert_resource(all_on(&folder));
                for tab in ModFilter::ALL {
                    for page in 0..3 {
                        let mut lobby = app.world_mut().resource_mut::<LobbyState>();
                        (lobby.native_mods.filter, lobby.native_mods.page) = (tab, page);
                        same(&mut app, &format!("{tab:?}, page {page}"));
                    }
                }
                app.world_mut().resource_mut::<LobbyState>().native_mods.notice = long.clone();
                same(&mut app, "a long notice");
                for pack in &mut app.world_mut().resource_mut::<LobbyState>().native_mods.active {
                    (pack.manifest.name, pack.manifest.author, pack.manifest.description) = (long.clone(), long.clone(), long.clone());
                }
                same(&mut app, "long texts");
                act(&mut app.world_mut().resource_mut::<LobbyState>(), &ModAction::DisableAll);
                same(&mut app, "all off");
                let mut lobby = app.world_mut().resource_mut::<LobbyState>();
                lobby.mod_registry.mods.truncate(1);
                lobby.native_mods.found = ModPackDiscovery::default();
                same(&mut app, "a single mod");
            }
        }
    }

    /// Where a file lies is for whoever asks: a row names the file, and the rest is a hint.
    #[test]
    fn a_row_names_the_file_and_its_hint_says_where_it_is() {
        let folder = Folder::new();
        folder.pack("typo", &[], "[squads.riflmen]\ncost_mp = 1\n");
        let mut lobby = folder.lobby();
        let path = Path::new("/games/steam/workshop/content/1/2435.sga");
        let mut record = archive("2435", "Isle", ModKind::MapPack, true);
        record.sga_paths = vec![path.to_path_buf()];
        record.manifest.version = "retail".into();
        record.manifest.description = format!("An archive at {}", path.display());
        lobby.mod_registry.mods = vec![record];
        let cards = panel_view(&lobby).cards;
        let isle = &cards[0];
        assert_eq!((isle.facts.as_slice(), isle.detail.as_str()), (["2435.sga".to_string()].as_slice(), ""));
        assert_eq!(isle.author, "from the Steam Workshop");
        assert!(isle.more.contains(&path.display().to_string()) && isle.more.contains("priority 100"), "{}", isle.more);
        let error = cards[1].error.as_deref().unwrap();
        assert!(!error.contains(&*folder.0.to_string_lossy()), "{error}");
        assert!(cards[1].more.contains(&*folder.0.to_string_lossy()), "{}", cards[1].more);
    }

    fn one<T: Component>(app: &mut App) -> Rect {
        let all = with::<T>(app);
        assert_eq!(all.len(), 1);
        rect_of(app.world(), all[0]).expect("on screen")
    }

    #[test]
    fn mod_text_is_one_short_line() {
        assert_eq!(plain("a\n\tb\u{7}  c", 20), "a b c");
        assert_eq!(plain("abcdefghij", 6), "abc...");
    }
}
