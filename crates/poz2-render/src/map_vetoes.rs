//! Which maps the player's matches can land on: the ranked maps struck from Automatch, and
//! the community maps found on this machine.
//!
//! **Vetoes.** Every match size has up to three of its own. [`MapVetoes`] keeps them in
//! `map_vetoes.json` and in step with the War Room's, and has a panel of its own on the main
//! menu. No queue ever holds more than
//! [`poz2_net::MAX_VETOES_PER_PLAYER`]: the matchmaker refuses a ticket with more.
//!
//! **Community maps.** At the start a background thread looks for map archives
//! ([`poz2_map::scan_community_maps`]). The good ones appear in the lobby's map browser under
//! its *Community* filter, mounted and ready to play.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_map::{CommunityMap, MapCatalogEntry};
use poz2_net::{MAX_VETOES_PER_PLAYER, TeamSize, ranked_map_pool};
use poz2_vfs::{ModKind, ModManifest, ModOrigin, ModRecord, ModRegistry, Vfs};
use serde::{Deserialize, Serialize};

use crate::VfsResource;
use crate::asset_packer_ui::spawn_menu_corner_button;
use crate::lobby::online::{OnlineState, handle_online_buttons, sync_online_ui};
use crate::lobby::widgets::{button, row, text};
use crate::lobby::{
    BRASS, BRASS_DIM, GO_EDGE, GUNMETAL_PANEL, LobbyState, MILITARY_BRASS, MUTED, PAPER, ROW_BG, STEEL_EDGE,
    button_hover_style, set_display,
};

/// Next to `last_lobby.json` in the config folder.
const SAVE_FILE: &str = "map_vetoes.json";
const STRUCK_RED: Color = Color::srgb(0.42, 0.13, 0.11);
const PANEL_W: f32 = 900.0;
const MAP_BUTTON_W: f32 = 280.0;

// ---------------------------------------------------------------------------------------
// The vetoes
// ---------------------------------------------------------------------------------------

/// `map_vetoes.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedVetoes {
    version: u32,
    /// Scenario stems by queue, `"1v1"` to `"4v4"`.
    vetoes: BTreeMap<String, Vec<String>>,
}

/// The maps the player struck, by Automatch queue.
#[derive(Resource, Debug, Default)]
pub(crate) struct MapVetoes {
    /// `None` keeps them in memory (tests, captures).
    path: Option<PathBuf>,
    by_mode: BTreeMap<TeamSize, Vec<String>>,
}

/// `wanted` without repeats, maps the queue does not play and what is over the cap.
fn allowed(mode: TeamSize, wanted: &[String]) -> Vec<String> {
    let pool = ranked_map_pool(mode);
    let mut kept: Vec<String> = Vec::new();
    for map in wanted {
        if kept.len() < MAX_VETOES_PER_PLAYER && pool.contains(map) && !kept.contains(map) {
            kept.push(map.clone());
        }
    }
    kept
}

impl MapVetoes {
    /// The saved vetoes. A missing or damaged file is none, and is only written over once
    /// the player strikes a map.
    fn load(path: Option<PathBuf>) -> Self {
        let read = |p: &Path| serde_json::from_slice::<SavedVetoes>(&std::fs::read(p).ok()?).ok();
        let saved = path.as_deref().and_then(read).unwrap_or_default();
        let by_mode = TeamSize::AUTOMATCH
            .into_iter()
            .filter_map(|mode| Some((mode, allowed(mode, saved.vetoes.get(mode.label())?))))
            .collect();
        Self { path, by_mode }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let vetoes = self.by_mode.iter().map(|(mode, maps)| (mode.label().to_string(), maps.clone())).collect();
        // Renamed into place, so a crash mid-write leaves the old choice.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&SavedVetoes { version: 1, vetoes })?)?;
        std::fs::rename(&tmp, path)
    }

    pub fn of(&self, mode: TeamSize) -> &[String] {
        self.by_mode.get(&mode).map_or(&[], Vec::as_slice)
    }

    /// The maps `mode` can still land on.
    pub fn open_pool(&self, mode: TeamSize) -> Vec<String> {
        let struck = self.of(mode);
        ranked_map_pool(mode).into_iter().filter(|map| !struck.contains(map)).collect()
    }

    /// Replace the vetoes of `mode`, within the rules, and save them.
    fn set(&mut self, mode: TeamSize, maps: &[String]) {
        self.by_mode.insert(mode, allowed(mode, maps));
        if let Err(e) = self.save() {
            eprintln!("Warning: map vetoes not saved: {e}");
        }
    }

    /// Strike `map` from `mode`, or take it back. Refused, with the reason, when the queue
    /// does not play it or no veto is left.
    fn toggle(&mut self, mode: TeamSize, map: &str) -> Result<(), String> {
        let mut maps = self.of(mode).to_vec();
        if let Some(at) = maps.iter().position(|m| m == map) {
            maps.remove(at);
        } else if !ranked_map_pool(mode).iter().any(|m| m == map) {
            return Err(format!("The {} queue does not play that map.", mode.label()));
        } else if maps.len() >= MAX_VETOES_PER_PLAYER {
            return Err(format!("At most {MAX_VETOES_PER_PLAYER} vetoes: take one back first."));
        } else {
            maps.push(map.to_string());
        }
        self.set(mode, &maps);
        Ok(())
    }
}

/// Fill the War Room with the saved vetoes once, and keep what the player strikes there.
fn sync_with_automatch(mut vetoes: ResMut<MapVetoes>, mut online: ResMut<OnlineState>, mut filled: Local<bool>) {
    if !*filled {
        *filled = true;
        if !vetoes.by_mode.is_empty() {
            online.am_vetoes = vetoes.by_mode.clone();
        }
        return;
    }
    let changed: Vec<TeamSize> =
        TeamSize::AUTOMATCH.into_iter().filter(|mode| vetoes.of(*mode) != online.vetoes_of(*mode)).collect();
    for mode in changed {
        vetoes.set(mode, online.vetoes_of(mode));
        // Without what no queue takes.
        let kept = vetoes.of(mode).to_vec();
        online.am_vetoes.insert(mode, kept);
    }
}

// ---------------------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------------------

#[derive(Resource)]
pub(crate) struct VetoPanel {
    pub(crate) open: bool,
    mode: TeamSize,
    notice: String,
}

#[derive(Component, Debug, Clone, PartialEq, Eq)]
enum VetoButton {
    Open,
    Mode(TeamSize),
    Map(String),
    Clear,
    Close,
}

#[derive(Component)]
struct VetoScreen;

#[derive(Component)]
struct VetoBody;

/// Everything the panel shows. It is rebuilt when this changes.
#[derive(Clone, PartialEq)]
struct VetoView {
    mode: TeamSize,
    notice: String,
    /// Stem, title, struck.
    maps: Vec<(String, String, bool)>,
}

pub(crate) struct MapVetoesPlugin {
    /// Read and write the player's files. Off in capture and bench runs.
    pub live: bool,
}

impl Plugin for MapVetoesPlugin {
    fn build(&self, app: &mut App) {
        let path = crate::lobby::default_last_lobby_path().map(|p| p.with_file_name(SAVE_FILE));
        app.insert_resource(MapVetoes::load(path.filter(|_| self.live)))
            .insert_resource(VetoPanel { open: false, mode: TeamSize::OneVOne, notice: String::new() })
            .init_resource::<CommunityScan>()
            .add_systems(Startup, spawn_veto_screen)
            .add_systems(
                Update,
                (sync_with_automatch, press_veto_buttons, show_veto_screen)
                    .chain()
                    .after(handle_online_buttons)
                    .before(sync_online_ui),
            )
            .add_systems(
                Update,
                add_community_maps
                    .after(crate::lobby::handle_lobby_ui_and_network)
                    .before(crate::sync_lobby_launch_and_chat),
            );
        if self.live {
            app.add_systems(Startup, start_community_scan);
        }
    }
}

fn spawn_veto_screen(mut commands: Commands) {
    spawn_menu_corner_button(&mut commands, 0, VetoButton::Open, "MAP VETOES");
    commands
        .spawn((
            VetoScreen,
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
            FocusPolicy::Block,
            GlobalZIndex(209),
        ))
        .with_children(|screen| {
            screen.spawn((
                VetoBody,
                Node {
                    width: Val::Px(PANEL_W),
                    max_width: Val::Percent(96.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    padding: UiRect::all(Val::Px(16.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(GUNMETAL_PANEL),
                BorderColor(STEEL_EDGE),
            ));
        });
}

/// The map's name in the lobby, or its file name made readable.
fn map_title(stem: &str, catalog: &[MapCatalogEntry]) -> String {
    let file = format!("/{stem}.sgb");
    if let Some(entry) = catalog.iter().find(|e| e.scenario_path.ends_with(&file)) {
        return entry.display_name.clone();
    }
    let words = stem.split('_').filter(|w| !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit()));
    let capital = |w: &str| w[..1].to_uppercase() + &w[1..];
    words.map(capital).collect::<Vec<_>>().join(" ")
}

fn press_veto_buttons(
    pressed: Query<(&Interaction, &VetoButton), Changed<Interaction>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut panel: ResMut<VetoPanel>,
    mut vetoes: ResMut<MapVetoes>,
    mut online: ResMut<OnlineState>,
) {
    if panel.open && keys.just_pressed(KeyCode::Escape) {
        panel.open = false;
    }
    for (interaction, kind) in &pressed {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let mode = panel.mode;
        let edit = matches!(kind, VetoButton::Map(_) | VetoButton::Clear);
        if edit && online.modes().contains(&mode) && online.searching() {
            panel.notice = "Cancel the running search to change its vetoes.".into();
            continue;
        }
        panel.notice.clear();
        match kind {
            VetoButton::Open => {
                panel.open = true;
                panel.mode = online.am_mode;
            }
            VetoButton::Close => panel.open = false,
            VetoButton::Mode(mode) => panel.mode = *mode,
            VetoButton::Map(map) => {
                if let Err(why) = vetoes.toggle(mode, map) {
                    panel.notice = why;
                }
            }
            VetoButton::Clear => vetoes.set(mode, &[]),
        }
        if edit {
            online.am_vetoes.insert(mode, vetoes.of(mode).to_vec());
        }
    }
}

fn show_veto_screen(
    mut commands: Commands,
    panel: Res<VetoPanel>,
    vetoes: Res<MapVetoes>,
    lobby: Res<LobbyState>,
    mut screens: Query<&mut Node, With<VetoScreen>>,
    bodies: Query<Entity, With<VetoBody>>,
    mut buttons: Query<(&VetoButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut shown: Local<Option<VetoView>>,
) {
    let open = panel.open && lobby.open;
    for mut node in &mut screens {
        set_display(&mut node, open);
    }
    for (kind, interaction, mut bg, mut edge) in &mut buttons {
        let (fill, border) = match kind {
            VetoButton::Mode(mode) if *mode == panel.mode => (BRASS_DIM, GO_EDGE),
            VetoButton::Map(map) if vetoes.of(panel.mode).contains(map) => (STRUCK_RED, GO_EDGE),
            VetoButton::Open | VetoButton::Mode(_) | VetoButton::Close => (ROW_BG, BRASS),
            VetoButton::Map(_) | VetoButton::Clear => (ROW_BG, STEEL_EDGE),
        };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
    }
    if !open {
        return;
    }
    let struck = vetoes.of(panel.mode);
    let line = |map: String| (map_title(&map, &lobby.catalog), struck.contains(&map), map);
    let maps = ranked_map_pool(panel.mode).into_iter().map(line).map(|(title, on, map)| (map, title, on)).collect();
    let view = VetoView { mode: panel.mode, notice: panel.notice.clone(), maps };
    if shown.as_ref() == Some(&view) {
        return;
    }
    let left = vetoes.open_pool(panel.mode).len();
    if let Ok(body) = bodies.get_single() {
        commands.entity(body).despawn_descendants().with_children(|p| spawn_veto_panel(p, &view, left));
        *shown = Some(view);
    }
}

fn spawn_veto_panel(p: &mut ChildBuilder<'_>, view: &VetoView, left: usize) {
    text(p, "AUTOMATCH MAP VETOES", 20.0, MILITARY_BRASS, None, ());
    text(
        p,
        "Strike up to three maps of each match size. Vetoes are wishes: they never keep you from a match.",
        13.0,
        PAPER,
        None,
        (),
    );
    p.spawn(row(8.0)).with_children(|r| {
        for mode in TeamSize::AUTOMATCH {
            button(r, VetoButton::Mode(mode), mode.label(), (), Val::Px(110.0), 36.0, 16.0, ROW_BG, BRASS);
        }
    });
    p.spawn(Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(6.0), ..row(8.0) }).with_children(|grid| {
        for (map, title, struck) in &view.maps {
            let label = if *struck { format!("X  {title}") } else { title.clone() };
            let fill = if *struck { STRUCK_RED } else { ROW_BG };
            let kind = VetoButton::Map(map.clone());
            button(grid, kind, &label, (), Val::Px(MAP_BUTTON_W), 34.0, 14.0, fill, STEEL_EDGE);
        }
    });
    let used = view.maps.len() - left;
    let count = format!("{used} of {MAX_VETOES_PER_PLAYER} vetoes used, {left} maps left in the {} pool", view.mode.label());
    text(p, &count, 14.0, MUTED, None, ());
    text(p, if view.notice.is_empty() { " " } else { &view.notice }, 14.0, GO_EDGE, None, ());
    p.spawn(row(8.0)).with_children(|r| {
        button(r, VetoButton::Clear, "CLEAR", (), Val::Px(130.0), 36.0, 14.0, ROW_BG, STEEL_EDGE);
        button(r, VetoButton::Close, "CLOSE", (), Val::Px(130.0), 36.0, 14.0, ROW_BG, BRASS);
    });
}

// ---------------------------------------------------------------------------------------
// Community maps
// ---------------------------------------------------------------------------------------

/// What the scan thread hands over: the maps, and the game's files with them mounted.
struct FoundMaps {
    maps: Vec<CommunityMap>,
    vfs: Option<Vfs>,
    mod_ids: Vec<String>,
}

#[derive(Resource, Default)]
struct CommunityScan(Option<JoinHandle<FoundMaps>>);

fn enabled_ids(registry: &ModRegistry) -> Vec<String> {
    registry.enabled().map(|m| m.manifest.id.clone()).collect()
}

/// The archive may be mounted for everyone and is told apart from the official maps in the
/// lobby's list.
fn listable(map: &CommunityMap) -> bool {
    map.is_playable() && map.only_adds_a_map() && !crate::lobby::is_official_rotation_map(&map.entry)
}

/// Turn the archives of `maps` on in `registry`, which already knows some of them.
fn mount_map_packs(registry: &mut ModRegistry, maps: &[CommunityMap]) {
    for map in maps {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let file = real(&map.file);
        if let Some(known) = registry.mods.iter_mut().find(|m| m.sga_paths.iter().any(|p| real(p) == file)) {
            // An archive of its own; a folder mod keeps the switch its maker gave it.
            if known.sga_paths.len() == 1 && !known.loose_overlay && known.tuning.is_none() {
                known.manifest.enabled = true;
                known.manifest.mod_type = ModKind::MapPack;
            }
            continue;
        }
        registry.mods.push(ModRecord {
            manifest: ModManifest {
                id: format!("map:{}", &map.sha256[..12]),
                name: map.entry.display_name.clone(),
                version: "community".into(),
                author: "Community".into(),
                description: format!("Community map {}", map.file.display()),
                priority: 100,
                enabled: true,
                mod_type: ModKind::MapPack,
            },
            origin: ModOrigin::RetailSga,
            root: map.file.parent().unwrap_or(&map.file).to_path_buf(),
            tuning: None,
            sga_paths: vec![map.file.clone()],
            loose_overlay: false,
        });
    }
}

fn start_community_scan(files: Option<Res<VfsResource>>, lobby: Res<LobbyState>, mut scan: ResMut<CommunityScan>) {
    let Some(files) = files else { return };
    let (install, locale) = (files.install_dir.clone(), files.locale.clone());
    let mut registry = lobby.mod_registry.clone();
    scan.0 = Some(std::thread::spawn(move || {
        let found = poz2_map::scan_community_maps(&poz2_map::community_map_roots(Some(&install)));
        for skipped in &found.skipped {
            eprintln!("Warning: community map {} left out: {}", skipped.file.display(), skipped.why);
        }
        let maps: Vec<CommunityMap> = found.maps.into_iter().filter(listable).collect();
        let before = enabled_ids(&registry);
        mount_map_packs(&mut registry, &maps);
        let mod_ids = enabled_ids(&registry);
        let vfs = (mod_ids != before).then(|| Vfs::mount(&install, &locale).ok()).flatten().map(|mut vfs| {
            vfs.mount_mod_overlay(&registry);
            vfs
        });
        FoundMaps { maps, vfs, mod_ids }
    }));
}

/// Take over what the scan found, once the lobby is up: a running match keeps its files.
fn add_community_maps(
    mut scan: ResMut<CommunityScan>,
    mut lobby: ResMut<LobbyState>,
    files: Option<ResMut<VfsResource>>,
) {
    if !lobby.open || !scan.0.as_ref().is_some_and(JoinHandle::is_finished) {
        return;
    }
    let Some(Ok(found)) = scan.0.take().map(JoinHandle::join) else { return };
    let count = found.maps.len();
    mount_map_packs(&mut lobby.mod_registry, &found.maps);
    for map in found.maps {
        if !lobby.catalog.iter().any(|e| e.scenario_path == map.entry.scenario_path) {
            lobby.catalog.push(map.entry);
        }
    }
    // Without this the next launch mounts them; with it their pictures show at once.
    if let (Some(mut files), Some(vfs)) = (files, found.vfs)
        && lobby.enabled_mod_ids() == found.mod_ids
    {
        files.vfs = Arc::new(vfs);
        files.mounted_mod_ids = found.mod_ids;
    }
    if count > 0 {
        println!("Found {count} community map(s): see Community in the map browser.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset_packer_ui::AssetPackerPlugin;
    use crate::main_menu::{MainMenu, spawn_main_menu};
    use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, ui_app, with};

    const ONE: TeamSize = TeamSize::OneVOne;
    const FOUR: TeamSize = TeamSize::FourVFour;

    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!("poz2-vetoes-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn app(w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .insert_resource(MainMenu { shown: true })
            .init_resource::<OnlineState>()
            .add_plugins((MapVetoesPlugin { live: false }, AssetPackerPlugin { remember: false }))
            .add_systems(Startup, spawn_main_menu)
            .add_systems(Update, crate::lobby::fit_lobby_button_labels.after(show_veto_screen));
        settle(&mut app);
        app
    }

    fn settle(app: &mut App) {
        for _ in 0..6 {
            app.update();
        }
    }

    fn click(app: &mut App, kind: &VetoButton) {
        let found = with::<VetoButton>(app).into_iter().find(|e| app.world().get::<VetoButton>(*e) == Some(kind));
        let found = found.expect("the button");
        assert!(rect_of(app.world(), found).is_some(), "{kind:?} is on screen");
        app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        if let Ok(mut e) = app.world_mut().get_entity_mut(found) {
            e.insert(Interaction::None);
        }
        settle(app);
    }

    #[test]
    fn no_queue_holds_more_vetoes_than_the_matchmaker_takes() {
        let mut vetoes = MapVetoes::default();
        let pool = ranked_map_pool(ONE);
        for map in &pool[..MAX_VETOES_PER_PLAYER] {
            vetoes.toggle(ONE, map).unwrap();
        }
        assert!(vetoes.toggle(ONE, &pool[MAX_VETOES_PER_PLAYER]).unwrap_err().contains("At most"));
        assert_eq!(vetoes.of(ONE), &pool[..MAX_VETOES_PER_PLAYER]);
        assert!(vetoes.of(FOUR).is_empty(), "each queue has its own");
        vetoes.toggle(ONE, &pool[0]).unwrap();
        vetoes.toggle(ONE, &pool[MAX_VETOES_PER_PLAYER]).unwrap();
        assert!(vetoes.toggle(ONE, "no_such_map").is_err());
    }

    #[test]
    fn the_open_pool_is_the_ranked_pool_without_the_struck_maps() {
        let mut vetoes = MapVetoes::default();
        let pool = ranked_map_pool(ONE);
        assert_eq!(vetoes.open_pool(ONE), pool);
        vetoes.toggle(ONE, &pool[1]).unwrap();
        let open = vetoes.open_pool(ONE);
        assert_eq!(open.len(), pool.len() - 1);
        assert!(!open.contains(&pool[1]) && open.iter().all(|m| pool.contains(m)));
        for mode in TeamSize::AUTOMATCH {
            assert!(ranked_map_pool(mode).len() > MAX_VETOES_PER_PLAYER, "{mode:?} always keeps a map");
        }
    }

    #[test]
    fn vetoes_outlive_the_program_and_a_bad_file_is_no_trouble() {
        let dir = Folder::new("file");
        let path = dir.0.join("config").join(SAVE_FILE);
        let pool = ranked_map_pool(FOUR);
        let mut vetoes = MapVetoes::load(Some(path.clone()));
        vetoes.toggle(FOUR, &pool[2]).unwrap();
        assert_eq!(MapVetoes::load(Some(path.clone())).of(FOUR), [pool[2].clone()]);

        std::fs::write(&path, b"{ not json").unwrap();
        assert!(MapVetoes::load(Some(path.clone())).of(FOUR).is_empty());
        // Edited by hand: repeats, maps of no queue, and too many.
        let mut wild = vec![pool[0].clone(), pool[0].clone(), "gone".to_string()];
        wild.extend(pool.iter().cloned());
        let text = serde_json::json!({ "vetoes": { "4v4": wild, "9v9": ["x"] } }).to_string();
        std::fs::write(&path, text).unwrap();
        assert_eq!(MapVetoes::load(Some(path)).of(FOUR), &pool[..MAX_VETOES_PER_PLAYER]);
    }

    #[test]
    fn the_war_room_keeps_three_vetoes_of_each_size() {
        let mut app = app(1920.0, 1080.0);
        let (one, four) = (ranked_map_pool(ONE), ranked_map_pool(FOUR));
        let online = |app: &mut App, f: &dyn Fn(&mut OnlineState)| {
            f(&mut app.world_mut().resource_mut::<OnlineState>());
            app.update();
            app.world().resource::<OnlineState>().am_vetoes.clone()
        };
        // Struck in the War Room itself, in two sizes.
        online(&mut app, &|o| drop(o.am_vetoes.insert(ONE, one[..3].to_vec())));
        online(&mut app, &|o| drop(o.am_vetoes.insert(FOUR, four[1..4].to_vec())));
        assert_eq!(app.world().resource::<MapVetoes>().of(ONE), &one[..3]);
        assert_eq!(app.world().resource::<MapVetoes>().of(FOUR), &four[1..4]);
        // Another queue changes nothing, and what no queue takes is dropped in both places.
        let kept = online(&mut app, &|o| o.am_mode = FOUR);
        assert_eq!((kept[&ONE].len(), kept[&FOUR].len()), (3, 3));
        let kept = online(&mut app, &|o| drop(o.am_vetoes.insert(ONE, vec!["gone".into(), one[0].clone()])));
        assert_eq!(kept[&ONE], [one[0].clone()]);
        assert_eq!(app.world().resource::<MapVetoes>().of(ONE), [one[0].clone()]);
    }

    #[test]
    fn the_veto_panel_strikes_maps_up_to_the_cap() {
        let mut app = app(1920.0, 1080.0);
        let pool = ranked_map_pool(ONE);
        click(&mut app, &VetoButton::Open);
        for map in &pool[..=MAX_VETOES_PER_PLAYER] {
            click(&mut app, &VetoButton::Map(map.clone()));
        }
        assert_eq!(app.world().resource::<MapVetoes>().of(ONE), &pool[..MAX_VETOES_PER_PLAYER]);
        assert_eq!(app.world().resource::<OnlineState>().vetoes_of(ONE), &pool[..MAX_VETOES_PER_PLAYER]);
        assert!(app.world().resource::<VetoPanel>().notice.contains("At most"));

        app.world_mut().resource_mut::<OnlineState>().am_since = Some(std::time::Instant::now());
        click(&mut app, &VetoButton::Clear);
        assert_eq!(app.world().resource::<MapVetoes>().of(ONE).len(), MAX_VETOES_PER_PLAYER, "a search is on");
        app.world_mut().resource_mut::<OnlineState>().am_since = None;
        click(&mut app, &VetoButton::Clear);
        assert!(app.world().resource::<OnlineState>().vetoes_of(ONE).is_empty());
        click(&mut app, &VetoButton::Mode(FOUR));
        click(&mut app, &VetoButton::Map(ranked_map_pool(FOUR)[0].clone()));
        assert_eq!(app.world().resource::<MapVetoes>().of(FOUR).len(), 1);
        assert!(app.world().resource::<OnlineState>().vetoes_of(ONE).is_empty(), "another queue's");
        assert_eq!(app.world().resource::<OnlineState>().vetoes_of(FOUR).len(), 1);
        click(&mut app, &VetoButton::Close);
        let screen = with::<VetoScreen>(&mut app)[0];
        assert!(rect_of(app.world(), screen).is_none());
    }

    #[test]
    fn the_veto_panel_fits_every_window() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
            let mut app = app(w, h);
            click(&mut app, &VetoButton::Open);
            for mode in TeamSize::AUTOMATCH {
                click(&mut app, &VetoButton::Mode(mode));
                let k = 1.0 / app.world().resource::<UiScale>().0;
                let screen = Rect::new(0.0, 0.0, w * k, h * k);
                let mut boxes: Vec<Rect> = Vec::new();
                for e in with::<VetoButton>(&mut app) {
                    if app.world().get::<VetoButton>(e) == Some(&VetoButton::Open) {
                        continue;
                    }
                    let rect = rect_of(app.world(), e).expect("shown");
                    assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {rect:?}");
                    assert!(boxes.iter().all(|b| !overlap(rect, *b)), "{w}x{h}: {rect:?}");
                    boxes.push(rect);
                }
                assert_eq!(boxes.len(), 4 + ranked_map_pool(mode).len() + 2);
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            }
        }
    }

    fn found(path: &str, file: &str) -> CommunityMap {
        CommunityMap {
            file: file.into(),
            sha256: "ab".repeat(32),
            entry: MapCatalogEntry {
                scenario_path: path.into(),
                display_name: "Somewhere".into(),
                max_players: 2,
                is_winter: false,
                lobby_visible: true,
                vp_count: 3,
                fuel_count: 2,
                mun_count: 2,
                minimap_path: None,
            },
            width_m: 256.0,
            height_m: 256.0,
            spawns: Vec::new(),
            capture_points: 7,
            foreign_files: 0,
            among_official: false,
            terrain: None,
            issues: Vec::new(),
        }
    }

    #[test]
    fn only_archives_that_just_add_a_map_are_offered() {
        let good = found("data/scenarios/mp/community/2p_x/2p_x.sgb", "/m/x.sga");
        assert!(listable(&good));
        assert!(!listable(&CommunityMap { foreign_files: 1, ..good.clone() }));
        assert!(!listable(&CommunityMap { among_official: true, ..good.clone() }));

        let mut registry = ModRegistry::default();
        mount_map_packs(&mut registry, std::slice::from_ref(&good));
        mount_map_packs(&mut registry, std::slice::from_ref(&good));
        assert_eq!(enabled_ids(&registry), ["map:abababababab"]);
        registry.mods[0].manifest.enabled = false;
        mount_map_packs(&mut registry, &[good]);
        assert_eq!(enabled_ids(&registry).len(), 1, "one the registry had turned off");
    }

    #[test]
    fn found_maps_join_the_lobby_once_it_is_open() {
        let mut app = app(1280.0, 720.0);
        let map = found("data/scenarios/mp/community/2p_x/2p_x.sgb", "/m/x.sga");
        let handle = std::thread::spawn(move || FoundMaps { maps: vec![map], vfs: None, mod_ids: Vec::new() });
        while !handle.is_finished() {
            std::thread::yield_now();
        }
        app.world_mut().resource_mut::<CommunityScan>().0 = Some(handle);
        app.world_mut().resource_mut::<LobbyState>().open = false;
        app.update();
        assert!(app.world().resource::<LobbyState>().catalog.is_empty());
        app.world_mut().resource_mut::<LobbyState>().open = true;
        app.update();
        let lobby = app.world().resource::<LobbyState>();
        assert_eq!((lobby.catalog.len(), lobby.enabled_mod_ids().len()), (1, 1));
    }
}
