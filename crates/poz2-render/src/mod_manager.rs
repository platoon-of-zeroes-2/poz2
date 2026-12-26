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
//! **Screen.** The lobby's Mods button opens this panel. Its "Workshop & tuning packs" button
//! switches to the lobby's older list of `mod.json` and `.sga` mods.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::ModSet;
use poz2_sim::ArmyStatsDb;
use poz2_vfs::{AppliedMod, ModPackDiscovery, NativeModPack};
use serde::{Deserialize, Serialize};

use crate::lobby::{
    self, GUNMETAL_DEEP, GUNMETAL_PANEL, LaunchMatchRequest, LobbyState, MILITARY_BRASS, MODS_HEADER_GOLD, MODS_IVORY,
    NetMode, WEATHERED_STEEL,
};

/// Holds the enabled packs, next to `last_lobby.json` in the config folder.
const SAVE_FILE: &str = "mods_enabled.json";
const ROWS_PER_PAGE: usize = 4;

const ON_GREEN: Color = Color::srgb(0.19, 0.61, 0.07);
const OFF_GREY: Color = Color::srgb(0.42, 0.45, 0.48);
const ERROR_RED: Color = Color::srgb(0.62, 0.16, 0.13);
const ERROR_TEXT: Color = Color::srgb(1.0, 0.56, 0.48);
const DIM_TEXT: Color = Color::srgb(0.68, 0.71, 0.74);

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
    page: usize,
    /// The Mods screen shows the lobby's older `mod.json` / `.sga` list instead.
    pub show_legacy: bool,
    /// The Hot-Reload button was pressed; [`crate::mod_hotreload`] takes it.
    pub hot_reload_requested: bool,
}

/// What a button of the panel does.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub enum ModAction {
    Toggle(String),
    Up(String),
    Down(String),
    Rescan,
    HotReload,
    PreviousPage,
    NextPage,
    ShowLegacy(bool),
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
    fn apply(&mut self, stats: &mut ArmyStatsDb) -> Result<(), String> {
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
    let pages = page_count(lobby.native_mods.rows_len());
    match action {
        ModAction::PreviousPage => lobby.native_mods.page = lobby.native_mods.page.saturating_sub(1),
        ModAction::NextPage => lobby.native_mods.page = (lobby.native_mods.page + 1).min(pages - 1),
        ModAction::ShowLegacy(show) => lobby.native_mods.show_legacy = *show,
        ModAction::Close => lobby.mods_modal_open = false,
        ModAction::HotReload => lobby.native_mods.hot_reload_requested = true,
        ModAction::Toggle(_) | ModAction::Up(_) | ModAction::Down(_) | ModAction::Rescan => {
            if let Some(why) = guest_lock(lobby) {
                lobby.native_mods.notice = why.to_string();
                return;
            }
            edit(lobby, action);
        }
    }
}

fn edit(lobby: &mut LobbyState, action: &ModAction) {
    let mods = &mut lobby.native_mods;
    let before = mods.active.clone();
    let result = match action {
        ModAction::Toggle(id) => mods.toggle(id),
        ModAction::Up(id) => mods.shift(id, true),
        ModAction::Down(id) => mods.shift(id, false),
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
// Screen
// ---------------------------------------------------------------------------------------

/// One pack as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowView {
    /// `None`: a folder whose manifest could not be read.
    id: Option<String>,
    /// Place in the load order from 1, when on.
    place: Option<usize>,
    title: String,
    detail: String,
    hash: String,
    error: Option<String>,
}

/// Everything the panel shows. The panel is rebuilt when it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PanelView {
    set: String,
    host: Option<String>,
    notice: String,
    rows: Vec<RowView>,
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

impl ModManager {
    fn rows_len(&self) -> usize {
        self.found.packs.len() + self.found.errors.len()
    }

    /// Active packs in load order, then the others, then what could not be read.
    fn rows(&self) -> Vec<RowView> {
        let on = |pack: &NativeModPack| self.active.iter().any(|a| a.manifest.id == pack.manifest.id);
        let row = |pack: &NativeModPack, place: Option<usize>| {
            let m = &pack.manifest;
            let author = if m.author.trim().is_empty() { "unknown author" } else { &m.author };
            RowView {
                id: Some(m.id.clone()),
                place,
                title: format!("{}  v{}  by {}", plain(&m.name, 48), m.version, plain(author, 32)),
                detail: plain(&m.description, 180),
                hash: format!("{}  |  {}  |  {}", m.id, m.kind.as_str(), &pack.content_hash[..12]),
                error: self.problems.get(&m.id).map(|why| plain(why, 260)),
            }
        };
        let active = self.active.iter().enumerate().map(|(i, pack)| row(pack, Some(i + 1)));
        let off = self.found.packs.iter().filter(|pack| !on(pack)).map(|pack| row(pack, None));
        let broken = self.found.errors.iter().map(|error| RowView {
            id: None,
            place: None,
            title: "Unreadable mod pack".to_string(),
            detail: String::new(),
            hash: String::new(),
            error: Some(plain(&error.to_string(), 260)),
        });
        active.chain(off).chain(broken).collect()
    }
}

fn panel_view(lobby: &LobbyState) -> PanelView {
    let mods = &lobby.native_mods;
    let rows = mods.rows();
    let pages = page_count(rows.len());
    let page = mods.page.min(pages - 1);
    let set = mods.mod_set();
    PanelView {
        set: if set.is_vanilla() {
            "Mod set: Vanilla".to_string()
        } else {
            format!("Mod set: {} mod(s), {}", set.active_mods.len(), set.mod_set_hash)
        },
        host: guest_lock(lobby).map(|_| format!("The host runs {}", lobby.lobby.mod_set().describe())),
        notice: plain(&mods.notice, 320),
        rows: rows.into_iter().skip(page * ROWS_PER_PAGE).take(ROWS_PER_PAGE).collect(),
        page,
        pages,
        folder: poz2_vfs::native_mods_dir().display().to_string(),
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum ModScreen {
    /// The full-screen wash with the panel on it.
    Panel,
    /// The way back from the older list.
    BackButton,
}

/// The box whose contents follow [`PanelView`].
#[derive(Component)]
struct PanelBody;

/// The manager's screen. The packs themselves are in [`LobbyState::native_mods`].
pub struct ModManagerPlugin;

impl Plugin for ModManagerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_screen).add_systems(
            Update,
            (press_buttons, announce_mods, show_screen)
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

/// The lobby this machine would host or play announces its own mods; a guest's lobby holds
/// the host's.
fn announce_mods(mut lobby: ResMut<LobbyState>) {
    if matches!(lobby.net, NetMode::Client { assigned_player_id: Some(_), .. }) {
        return;
    }
    let set = lobby.native_mods.mod_set();
    if lobby.lobby.mod_set() != set {
        lobby.lobby.set_mods(set);
    }
}

fn show_screen(
    mut commands: Commands,
    mut lobby: ResMut<LobbyState>,
    mut screens: Query<(&ModScreen, &mut Node)>,
    body: Query<Entity, With<PanelBody>>,
    mut shown: Local<Option<PanelView>>,
) {
    let open = lobby.open && lobby.mods_modal_open;
    if !open && lobby.native_mods.show_legacy {
        lobby.native_mods.show_legacy = false;
    }
    let legacy = lobby.native_mods.show_legacy;
    for (screen, mut node) in &mut screens {
        let visible = open && (legacy == (*screen == ModScreen::BackButton));
        let display = if visible { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    if !open || legacy {
        return;
    }
    let view = panel_view(&lobby);
    if shown.as_ref() == Some(&view) {
        return;
    }
    if let Ok(body) = body.get_single() {
        commands
            .entity(body)
            .despawn_descendants()
            .with_children(|parent| spawn_panel(parent, &view));
        *shown = Some(view);
    }
}

fn spawn_screen(mut commands: Commands) {
    let layer = |z: i32| (ZIndex(z), GlobalZIndex(z), FocusPolicy::Block);
    commands
        .spawn((
            ModScreen::Panel,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.025, 0.72)),
            // Over the lobby and its sheets.
            layer(209),
        ))
        .with_children(|screen| {
            screen.spawn((
                PanelBody,
                Node {
                    width: Val::Px(960.0),
                    max_width: Val::Percent(94.0),
                    max_height: Val::Percent(94.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(12.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    row_gap: Val::Px(6.0),
                    ..default()
                },
                BackgroundColor(GUNMETAL_PANEL),
                BorderColor(WEATHERED_STEEL),
            ));
        });
    commands
        .spawn((
            ModScreen::BackButton,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(8.0),
                width: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                ..default()
            },
            ZIndex(210),
            GlobalZIndex(210),
        ))
        .with_children(|bar| button(bar, ModAction::ShowLegacy(false), "< POZ2 mod packs", 220.0));
}

fn row_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        column_gap: Val::Px(8.0),
        ..default()
    }
}

fn text(parent: &mut ChildBuilder<'_>, value: &str, size: f32, color: Color) {
    if !value.is_empty() {
        parent.spawn((
            Text::new(value),
            TextFont { font_size: size, ..default() },
            TextColor(color),
            FocusPolicy::Pass,
        ));
    }
}

fn button(parent: &mut ChildBuilder<'_>, action: ModAction, caption: &str, width: f32) {
    let color = match (&action, caption) {
        (ModAction::Toggle(_), "ON") => ON_GREEN,
        (ModAction::Toggle(_), _) => OFF_GREY,
        _ => GUNMETAL_DEEP,
    };
    parent
        .spawn((
            Button,
            action,
            Node {
                width: Val::Px(width),
                height: Val::Px(30.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(color),
            BorderColor(MILITARY_BRASS),
            FocusPolicy::Block,
        ))
        .with_children(|inner| text(inner, caption, 13.0, MODS_IVORY));
}

fn spawn_panel(panel: &mut ChildBuilder<'_>, view: &PanelView) {
    text(panel, "MOD PACKS", 18.0, MODS_HEADER_GOLD);
    text(panel, &view.set, 12.0, MODS_IVORY);
    if let Some(host) = &view.host {
        text(panel, host, 13.0, MODS_HEADER_GOLD);
    }
    text(
        panel,
        "Packs apply from top to bottom. LAN players need the same set; online sessions are always vanilla.",
        12.0,
        DIM_TEXT,
    );
    text(panel, &view.notice, 13.0, MODS_HEADER_GOLD);
    if view.rows.is_empty() {
        text(panel, "No mod packs found.", 14.0, MODS_IVORY);
    }
    // Long error texts are cut off here before they push the buttons off a small screen.
    let list = Node {
        flex_direction: FlexDirection::Column,
        flex_shrink: 1.0,
        min_height: Val::Px(0.0),
        row_gap: Val::Px(6.0),
        overflow: Overflow::clip(),
        ..default()
    };
    panel.spawn(list).with_children(|list| {
        for row in &view.rows {
            spawn_row(list, row);
        }
    });
    panel.spawn(row_node()).with_children(|bar| {
        if view.pages > 1 {
            button(bar, ModAction::PreviousPage, "< Prev", 80.0);
            text(bar, &format!("{} / {}", view.page + 1, view.pages), 13.0, MODS_IVORY);
            button(bar, ModAction::NextPage, "Next >", 80.0);
        }
        button(bar, ModAction::Rescan, "Rescan folders", 130.0);
        button(bar, ModAction::HotReload, "Hot-Reload Mods", 140.0);
        button(bar, ModAction::ShowLegacy(true), "Workshop & tuning packs", 200.0);
        bar.spawn(Node { flex_grow: 1.0, ..default() });
        button(bar, ModAction::Close, "Close", 130.0);
    });
    text(panel, &format!("Your mods folder: {}", view.folder), 11.0, DIM_TEXT);
}

fn spawn_row(panel: &mut ChildBuilder<'_>, row: &RowView) {
    let edge = if row.error.is_some() { ERROR_RED } else { WEATHERED_STEEL };
    let node = Node {
        padding: UiRect::all(Val::Px(6.0)),
        border: UiRect::all(Val::Px(1.0)),
        ..row_node()
    };
    panel
        .spawn((node, BackgroundColor(GUNMETAL_DEEP), BorderColor(edge)))
        .with_children(|line| {
            match (&row.id, row.place, &row.error) {
                // An active pack can always be turned off, even when it stopped working.
                (Some(id), Some(_), _) => button(line, ModAction::Toggle(id.clone()), "ON", 56.0),
                (Some(id), None, None) => button(line, ModAction::Toggle(id.clone()), "OFF", 56.0),
                _ => text(line, "ERROR", 13.0, ERROR_TEXT),
            }
            if let Some(place) = row.place {
                text(line, &format!("{place}."), 15.0, MODS_HEADER_GOLD);
            }
            line.spawn(Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                row_gap: Val::Px(2.0),
                ..default()
            })
            .with_children(|words| {
                text(words, &row.title, 14.0, MODS_IVORY);
                text(words, &row.detail, 12.0, DIM_TEXT);
                text(words, &row.hash, 11.0, DIM_TEXT);
                text(words, row.error.as_deref().unwrap_or_default(), 12.0, ERROR_TEXT);
            });
            if let (Some(id), Some(_)) = (&row.id, row.place) {
                button(line, ModAction::Up(id.clone()), "Up", 48.0);
                button(line, ModAction::Down(id.clone()), "Down", 56.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use poz2_net::{NetClient, NetHost};

    use super::*;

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
        let rows = lobby.native_mods.rows();
        let error = |i: usize| rows[i].error.clone().unwrap_or_default();
        assert_eq!((rows.len(), rows[0].error.clone()), (3, None));
        assert!(rows[0].title.contains("Pack good  v1.0.0  by Ann") && rows[0].detail == "About good.");
        assert!(error(1).contains("squads.riflmen"), "{}", error(1));
        assert!(rows[2].id.is_none() && error(2).contains("poz2-mod.toml"), "{}", error(2));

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
        assert!(lobby.native_mods.rows()[0].error.is_some());
        toggle(&mut lobby, "a");
        assert!(prepare_launch(&mut lobby, &req, false, &mut stats));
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
        for id in ["a", "b", "c", "d", "e"] {
            folder.pack(id, &[], PRICIER);
        }
        let mut app = App::new();
        app.insert_resource(folder.lobby()).add_plugins(ModManagerPlugin);
        let shown = |app: &mut App, which: ModScreen| {
            let mut q = app.world_mut().query::<(&ModScreen, &Node)>();
            q.iter(app.world()).find(|(s, _)| **s == which).unwrap().1.display != Display::None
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
        assert!(!shown(&mut app, ModScreen::Panel));

        app.world_mut().resource_mut::<LobbyState>().mods_modal_open = true;
        app.update();
        assert!(shown(&mut app, ModScreen::Panel) && !shown(&mut app, ModScreen::BackButton));
        let before = texts(&mut app);
        assert!(before.contains("Mod set: Vanilla") && before.contains("1 / 2"), "{before}");

        press(&mut app, ModAction::Toggle("b".into()));
        app.update();
        let after = texts(&mut app);
        let lobby = app.world().resource::<LobbyState>();
        let set = lobby.native_mods.mod_set();
        assert_eq!(lobby.lobby.mod_set(), set, "the lobby announces it");
        assert!(after.contains(&set.mod_set_hash) && after.contains("ON"), "{after}");

        press(&mut app, ModAction::NextPage);
        assert!(texts(&mut app).contains("Pack e"));

        press(&mut app, ModAction::ShowLegacy(true));
        assert!(!shown(&mut app, ModScreen::Panel) && shown(&mut app, ModScreen::BackButton));
        press(&mut app, ModAction::ShowLegacy(false));
        assert!(shown(&mut app, ModScreen::Panel));
        press(&mut app, ModAction::Close);
        assert!(!app.world().resource::<LobbyState>().mods_modal_open);
        assert!(!shown(&mut app, ModScreen::Panel));
    }

    /// In Bevy's own layout, with long names and errors in every row: each button is on the
    /// panel, the panel is in the window, and no two parts of a row overlap.
    #[test]
    fn the_fullest_panel_fits_every_window() {
        let folder = Folder::new();
        for id in ["a", "b"] {
            folder.pack(id, &[], PRICIER);
        }
        folder.pack("typo", &[], &format!("[squads.{}]\ncost_mp = 1\n", "very_long_name_".repeat(12)));
        for id in ["x", "y"] {
            folder.pack(id, &[], PRICIER);
            std::fs::write(folder.0.join("mods").join(id).join("poz2-mod.toml"), "nonsense ".repeat(60)).unwrap();
        }
        for (w, h) in [(1920.0, 1080.0), (1280.0, 720.0), (1024.0, 768.0), (3840.0, 2160.0)] {
            let mut lobby = folder.lobby();
            for id in ["a", "b"] {
                if !lobby.native_mods.active_ids().contains(&id.to_string()) {
                    toggle(&mut lobby, id);
                }
            }
            for pack in &mut lobby.native_mods.active {
                pack.manifest.name = "A very long mod name ".repeat(9);
                pack.manifest.description = "A long description of a mod. ".repeat(20);
            }
            lobby.native_mods.notice = "Something went wrong with a mod. ".repeat(20);
            lobby.mods_modal_open = true;
            let mut app = App::new();
            app.add_plugins((
                MinimalPlugins,
                AssetPlugin::default(),
                bevy::window::WindowPlugin {
                    primary_window: Some(Window {
                        resolution: bevy::window::WindowResolution::new(w, h).with_scale_factor_override(1.0),
                        ..default()
                    }),
                    ..default()
                },
                TransformPlugin,
                bevy::input::InputPlugin,
                bevy::render::camera::CameraPlugin,
                ImagePlugin::default(),
                bevy::text::TextPlugin,
                bevy::ui::UiPlugin { enable_rendering: false, add_picking: false },
            ));
            app.init_asset::<TextureAtlasLayout>();
            let scale = crate::hud_scale::ui_scale_for(Vec2::new(w, h), crate::hud_scale::HudScale::Auto, false);
            app.insert_resource(UiScale(scale)).insert_resource(lobby).add_plugins(ModManagerPlugin);
            app.world_mut().spawn(Camera2d);
            for _ in 0..4 {
                app.update();
            }
            let rect = |app: &App, e: Entity| {
                let at = app.world().get::<GlobalTransform>(e).unwrap().translation().truncate();
                Rect::from_center_size(at, app.world().get::<ComputedNode>(e).unwrap().size())
            };
            let inside = |a: Rect, b: Rect| {
                a.min.x >= b.min.x - 1.0 && a.max.x <= b.max.x + 1.0 && a.min.y >= b.min.y - 1.0 && a.max.y <= b.max.y + 1.0
            };
            let body = app.world_mut().query_filtered::<Entity, With<PanelBody>>().single(app.world());
            let panel = rect(&app, body);
            assert!(panel.width() > 300.0 && inside(panel, Rect::new(0.0, 0.0, w, h)), "{w}x{h}: panel {panel:?}");
            let mut buttons = 0;
            let all: Vec<(Entity, ModAction)> =
                app.world_mut().query::<(Entity, &ModAction)>().iter(app.world()).map(|(e, a)| (e, a.clone())).collect();
            for (button, action) in all {
                if action == ModAction::ShowLegacy(false) {
                    continue; // on the other screen
                }
                let at = rect(&app, button);
                assert!(at.height() > 10.0 && inside(at, panel), "{w}x{h}: {action:?} at {at:?}, panel {panel:?}");
                let label = app.world().get::<Children>(button).unwrap()[0];
                assert!(inside(rect(&app, label), at), "{w}x{h}: the label of {action:?} leaves its button");
                // Neighbours on the same line keep apart.
                let line = app.world().get::<Parent>(button).unwrap().get();
                let parts: Vec<Rect> =
                    app.world().get::<Children>(line).unwrap().iter().map(|kid| rect(&app, *kid)).collect();
                for pair in parts.windows(2) {
                    assert!(pair[0].max.x <= pair[1].min.x + 1.0, "{w}x{h}: {pair:?} overlap beside {action:?}");
                }
                buttons += 1;
            }
            assert!(buttons >= 12, "{w}x{h}: {buttons} buttons");
        }
    }

    #[test]
    fn mod_text_is_one_short_line() {
        assert_eq!(plain("a\n\tb\u{7}  c", 20), "a b c");
        assert_eq!(plain("abcdefghij", 6), "abc...");
    }
}
