//! Mods in a running offline match: reading them from disk again without a restart, and the
//! scenario scripts that come with them.
//!
//! **Hot reload.** Ctrl+Shift+M, or the Mods panel's button, builds the match's stats again
//! the way a launch does: the archives, the `tuning.json` patches, then the active packs, all
//! read afresh. Only when every file is good do they go into the running [`SimWorld`]. What
//! trains from then on has the new numbers; a squad on the field keeps those it came with.
//!
//! **Offline only.** The peers of a multiplayer match must hold the same stats on every tick,
//! and a replay must hold those it was recorded with, so both refuse. For the same reason a
//! match stops recording its replay once its mods were reloaded, or when a script runs in it:
//! the file has no room for either.
//!
//! **Scripts.** The first active pack with a script for the match's map and players has it
//! attached before the first tick ([`SimWorld::attach_scenario`]). The column under the match
//! clock shows its banner and its objectives, and the result of a hot reload.

use bevy::prelude::*;
use poz2_sim::{ArmyStatsDb, SimWorld};
use poz2_vfs::{ModRegistry, ScenarioFile};

use crate::chat_ping::ChatState;
use crate::keybinds::KeybindConfig;
use crate::lobby::{LobbyState, MODS_HEADER_GOLD, MODS_IVORY, NetMode, ReplayPlaybackState};
use crate::mod_manager::plain;
use crate::{
    ReplayRecorder, SimResource, VfsResource, replay_playback_active, replay_tape, session_peer_active,
    step_simulation, sync_lobby_launch_and_chat, update_game_audio,
};

const TOAST_SECS: f32 = 9.0;
const BANNER_SECS: f32 = 7.0;
const OBJECTIVES_SHOWN: usize = 6;
const ERROR_TEXT: Color = Color::srgb(1.0, 0.56, 0.48);
const DONE_TEXT: Color = Color::srgb(0.55, 0.85, 0.50);

pub struct ModHotReloadPlugin;

impl Plugin for ModHotReloadPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ModToast>().add_systems(Startup, spawn_column).add_systems(
            Update,
            (reload_mods, start_scenario, show_column)
                .chain()
                .after(sync_lobby_launch_and_chat)
                .before(step_simulation)
                .before(update_game_audio),
        );
    }
}

/// The last word on mods, over the match for [`TOAST_SECS`].
#[derive(Resource, Default)]
struct ModToast {
    text: String,
    error: bool,
    left: f32,
}

impl ModToast {
    fn say(&mut self, result: Result<String, String>) {
        self.error = result.is_err();
        self.text = plain(&result.unwrap_or_else(|why| why), 420);
        self.left = TOAST_SECS;
    }
}

/// Ctrl+Shift+M and no other modifier.
fn chord(keys: &ButtonInput<KeyCode>) -> bool {
    keys.just_pressed(KeyCode::KeyM)
        && keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
        && keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
        && !keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight, KeyCode::SuperLeft, KeyCode::SuperRight])
}

/// Whether other machines play in this match or wait in this lobby.
fn multiplayer(lobby: &LobbyState, sim: &SimResource) -> bool {
    session_peer_active() || !matches!((&sim.active_net, &lobby.net), (NetMode::Offline, NetMode::Offline))
}

#[allow(clippy::too_many_arguments)]
fn reload_mods(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    chat: Option<Res<ChatState>>,
    keybinds: Option<Res<KeybindConfig>>,
    replay: Option<Res<ReplayPlaybackState>>,
    game: Res<VfsResource>,
    mut lobby: ResMut<LobbyState>,
    mut sim: ResMut<SimResource>,
    mut recorder: ResMut<ReplayRecorder>,
    mut toast: ResMut<ModToast>,
) {
    let busy = chat.is_some_and(|c| c.typing)
        || keybinds.is_some_and(|k| k.modal_open)
        || (lobby.open && !lobby.mods_modal_open);
    let mut wanted = false;
    if !busy && chord(&keys) {
        // Nothing else this frame takes the M for its own.
        keys.clear_just_pressed(KeyCode::KeyM);
        wanted = true;
    }
    if lobby.native_mods.hot_reload_requested {
        lobby.native_mods.hot_reload_requested = false;
        wanted = true;
    }
    if !wanted {
        return;
    }
    let watching = replay_playback_active() || replay.is_some_and(|r| r.active);
    let mut result = match refusal(watching, multiplayer(&lobby, &sim)) {
        Some(why) => Err(why.to_string()),
        None => hot_reload(&mut lobby, &mut sim.world, || ArmyStatsDb::load_from_vfs(&game.vfs)),
    };
    if let Ok(text) = &mut result
        && stop_recording(&mut recorder)
    {
        text.push_str(" This match is no longer recorded as a replay.");
    }
    match &result {
        Ok(text) => println!("{text}"),
        Err(why) => eprintln!("Warning: mods not reloaded: {why}"),
    }
    lobby.native_mods.set_notice(result.as_ref().unwrap_or_else(|why| why));
    toast.say(result);
}

/// Why this match's mods may not change now.
fn refusal(watching: bool, multiplayer: bool) -> Option<&'static str> {
    if watching {
        Some("Mods cannot be reloaded in a replay: it plays with the stats it was recorded with.")
    } else if multiplayer {
        Some("Mods cannot be reloaded in multiplayer: every player must keep the same stats. Use it in an offline match.")
    } else {
        None
    }
}

/// Put the mods as they are on disk now into `world`. `base` reads the unmodded stats. On an
/// error nothing has changed.
fn hot_reload(
    lobby: &mut LobbyState,
    world: &mut SimWorld,
    base: impl FnOnce() -> ArmyStatsDb,
) -> Result<String, String> {
    let kept = |why: String| format!("Mods not reloaded, the match keeps its stats. {why}");
    let registry = reread_tuning(&lobby.mod_registry).map_err(kept)?;
    let mut stats = base();
    stats.apply_tuning_patch(&registry.merged_tuning_patch());
    let fits = |next: &ArmyStatsDb| still_fits(world, next);
    let next = lobby.native_mods.reload_active(stats, fits).map_err(kept)?;
    world.stats = next;
    lobby.mod_registry = registry;

    let set = lobby.native_mods.mod_set();
    let mut text = if set.is_vanilla() {
        "Stats reloaded; no mod pack is on.".to_string()
    } else {
        format!("Mods reloaded: {}. New squads get the new stats.", set.describe())
    };
    // A script runs as it was when the match started, so a broken one harms nothing yet.
    for error in lobby.native_mods.active_roots().flat_map(|root| ScenarioFile::load_pack(root).1) {
        text.push_str(&format!(" Scenario script refused: {error}."));
    }
    Ok(text)
}

/// `registry` with each `tuning.json` in play read again. The registry itself skips a broken
/// file in silence; here it is an error.
fn reread_tuning(registry: &ModRegistry) -> Result<ModRegistry, String> {
    let mut registry = registry.clone();
    for record in registry.mods.iter_mut().filter(|r| r.manifest.enabled) {
        let path = record.root.join("tuning.json");
        let native = record.origin == poz2_vfs::ModOrigin::Native;
        if !path.is_file() {
            if native {
                record.tuning = None;
            }
            continue;
        }
        // A retail archive in a shared folder has no patch of its own.
        if native || record.tuning.is_some() {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let patch = serde_json::from_str(text.trim_start_matches('\u{feff}'));
            record.tuning = Some(patch.map_err(|e| format!("{}: {e}", path.display()))?);
        }
    }
    Ok(registry)
}

/// The match goes on with `next` only while that still has every squad the match uses.
fn still_fits(world: &SimWorld, next: &ArmyStatsDb) -> Result<(), String> {
    let gone = |id: &str| world.stats.mods.added_squads.contains_key(id) && !next.mods.added_squads.contains_key(id);
    if let Some(squad) = world.squads.values().find(|squad| gone(&squad.retail_squad)) {
        return Err(format!(
            "The squad '{}' is on the field and no active mod has it any more. Start a new match instead.",
            squad.retail_squad
        ));
    }
    let script = world.scenario_script.as_ref();
    script
        .map_or(Ok(()), |script| next.resolve_scenario(script.manifest()).map(drop))
        .map_err(|why| format!("The match's scenario script needs a squad that is gone: {why}. Start a new match instead."))
}

/// Drop the replay of the running match. Returns whether one was being recorded.
fn stop_recording(recorder: &mut ReplayRecorder) -> bool {
    let recording = recorder.setup.take().is_some();
    if recording {
        replay_tape().finish();
    }
    recording
}

/// Give a match that has not begun its script.
fn start_scenario(
    lobby: Res<LobbyState>,
    replay: Option<Res<ReplayPlaybackState>>,
    mut sim: ResMut<SimResource>,
    mut recorder: ResMut<ReplayRecorder>,
    mut toast: ResMut<ModToast>,
    // Nothing to attach in this match: do not read the folders again on every frame.
    mut looked: Local<bool>,
) {
    // While a match is read the old world still stands here, maybe at tick 0 as well.
    if lobby.hides_the_battlefield() || sim.world.tick > 0 {
        *looked = false;
        return;
    }
    let watching = replay_playback_active() || replay.is_some_and(|r| r.active);
    if *looked || watching || sim.world.scenario_script.is_some() {
        return;
    }
    let roots: Vec<_> = lobby.native_mods.active_roots().collect();
    let shared = multiplayer(&lobby, &sim);
    let result = attach_first(&roots, &mut sim.bypass_change_detection().world, shared);
    *looked = !matches!(result, Ok(Some(_)));
    match result {
        Ok(None) => {}
        Ok(Some(name)) => {
            stop_recording(&mut recorder);
            toast.say(Ok(format!("Scenario: {name}. A scripted match is not recorded as a replay.")));
        }
        Err(why) => {
            eprintln!("Warning: {why}");
            toast.say(Err(why));
        }
    }
}

/// Attach the first script of the packs in `roots` that is for this match, and return its
/// name. Scripts for other maps or player numbers are no error.
fn attach_first(
    roots: &[&std::path::Path],
    world: &mut SimWorld,
    multiplayer: bool,
) -> Result<Option<String>, String> {
    let mut errors = Vec::new();
    for root in roots {
        let (scripts, broken) = ScenarioFile::load_pack(root);
        errors.extend(broken.iter().map(ToString::to_string));
        for script in scripts {
            if script.manifest.fits(&world.map_name, world.players.len()).is_err() {
                continue;
            }
            if multiplayer {
                return Err("Scenario scripts run in offline matches only: this match plays without its script.".into());
            }
            match world.attach_scenario(&script.manifest) {
                Ok(()) => return Ok(Some(script.manifest.name)),
                Err(why) => errors.push(format!("{}: {why}", script.path.display())),
            }
        }
    }
    if errors.is_empty() { Ok(None) } else { Err(format!("Scenario script not used: {}", errors.join("; "))) }
}

// ---------------------------------------------------------------------------------------
// Screen
// ---------------------------------------------------------------------------------------

/// One line of the column at the top of the match.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum ColumnLine {
    Toast,
    Banner,
    Objective(usize),
}

#[derive(Component)]
struct ModColumn;

fn spawn_column(mut commands: Commands) {
    commands
        .spawn((
            ModColumn,
            Node {
                position_type: PositionType::Absolute,
                // Under the pause and surrender banners.
                top: Val::Px(140.0),
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(4.0),
                display: Display::None,
                ..default()
            },
            ZIndex(209),
            GlobalZIndex(209),
            PickingBehavior::IGNORE,
        ))
        .with_children(|column| {
            let lines = [ColumnLine::Toast, ColumnLine::Banner].into_iter();
            for line in lines.chain((0..OBJECTIVES_SHOWN).map(ColumnLine::Objective)) {
                column.spawn((
                    line,
                    Text::new(""),
                    TextFont { font_size: if line == ColumnLine::Banner { 20.0 } else { 14.0 }, ..default() },
                    TextColor(MODS_IVORY),
                    TextLayout::new_with_justify(JustifyText::Center),
                    Node {
                        max_width: Val::Px(620.0),
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(4.0)),
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.07, 0.10, 0.88)),
                    PickingBehavior::IGNORE,
                ));
            }
        });
}

/// The banner on screen: its number, and the seconds it has left.
#[derive(Default)]
struct BannerClock {
    id: u32,
    left: f32,
}

fn show_column(
    time: Res<Time>,
    lobby: Res<LobbyState>,
    sim: Res<SimResource>,
    mut toast: ResMut<ModToast>,
    mut banner: Local<BannerClock>,
    mut column: Query<&mut Node, (With<ModColumn>, Without<ColumnLine>)>,
    mut lines: Query<(&ColumnLine, &mut Node, &mut Text, &mut TextColor), Without<ModColumn>>,
) {
    let display = |on: bool| if on { Display::Flex } else { Display::None };
    for mut node in &mut column {
        node.set_if_neq_display(display(!lobby.open));
    }
    if lobby.open {
        return;
    }
    if toast.left > 0.0 {
        toast.left -= time.delta_secs();
    }
    let script = sim.world.scenario_script.as_deref();
    let newest = script.and_then(|s| s.banners().last());
    let id = newest.map_or(0, |b| b.id);
    if banner.id == id {
        banner.left = (banner.left - time.delta_secs()).max(0.0);
    } else {
        // A new match starts at 0 again.
        *banner = BannerClock { id, left: if id == 0 { 0.0 } else { BANNER_SECS } };
    }
    for (line, mut node, mut text, mut color) in &mut lines {
        let shown = match line {
            ColumnLine::Toast if toast.left > 0.0 => {
                Some((toast.text.clone(), if toast.error { ERROR_TEXT } else { MODS_IVORY }))
            }
            ColumnLine::Banner if banner.left > 0.0 => newest.map(|b| (plain(&b.text, 200), MODS_HEADER_GOLD)),
            ColumnLine::Objective(i) => script.and_then(|s| s.objectives().get(*i)).map(|o| {
                let (mark, color) = if o.completed { ("[x]", DONE_TEXT) } else { ("[ ]", MODS_IVORY) };
                (format!("{mark} {}", plain(&o.text, 120)), color)
            }),
            _ => None,
        };
        node.set_if_neq_display(display(shown.is_some()));
        if let Some((words, tint)) = shown {
            if text.0 != words {
                text.0 = words;
            }
            if color.0 != tint {
                color.0 = tint;
            }
        }
    }
}

/// Write only a change, so a quiet column costs no layout.
trait SetDisplay {
    fn set_if_neq_display(&mut self, display: Display);
}

impl SetDisplay for Mut<'_, Node> {
    fn set_if_neq_display(&mut self, display: Display) {
        if self.display != display {
            self.display = display;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::mod_manager::ModManager;

    /// A mods folder with one active pack, `m`. Removed afterwards.
    struct Folder(PathBuf);

    const SQUADS: &str = "[squads.riflemen]\ncost_mp = 300\n[squads.my_guard]\nbase = \"conscripts\"\n";
    const SCRIPT: &str = "format = 1\nid = \"s\"\nname = \"Night drop\"\nplayers = 2\n[[rules]]\nid = \"r\"\n\
                          when = { on_tick = { tick = 2 } }\n\
                          then = [{ spawn_squad = { player = 0, blueprint = \"my_guard\", x = 0, z = 0 } }, \
                          { show_banner = { text = \"Hold on\" } }, { set_objective = { id = \"a\", text = \"Win\" } }]\n";

    impl Folder {
        fn new() -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let folder = Self(std::env::temp_dir().join(format!("poz2-hot-reload-{}-{n}", std::process::id())));
            folder.write(
                "mods/m/poz2-mod.toml",
                "format = 1\nid = \"m\"\nname = \"M\"\nversion = \"1.0.0\"\nkind = \"tuning\"\noverrides = [\"a.toml\"]\n",
            );
            folder.write("mods/m/a.toml", SQUADS);
            folder.write("on.json", r#"{"version": 1, "enabled": ["m"]}"#);
            folder
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.0.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        /// The lobby and the match a launch gives with the pack on.
        fn launch(&self) -> (LobbyState, SimWorld) {
            let mut lobby = LobbyState::new(Vec::new(), "data/scenarios/mp/x.sgb", true);
            let order = Some(self.0.join("on.json"));
            lobby.native_mods = ModManager::open(vec![self.0.join("mods")], order, ArmyStatsDb::defaults());
            lobby.open = false;
            let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
            world.stats = lobby.native_mods.reload_active(ArmyStatsDb::defaults(), |_| Ok(())).unwrap();
            (lobby, world)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sim_resource(world: SimWorld) -> SimResource {
        SimResource {
            world,
            ais: Vec::new(),
            ai1_model_bridge: None,
            paused: false,
            speed_mult: 1.0,
            accumulator: 0.0,
            fog_pov: crate::FogPov::Team0Blue,
            show_gizmos: false,
            use_splat_ground: false,
            active_net: NetMode::Offline,
            local_player_id: 0,
            slot_controllers: Vec::new(),
            pending_net_cmds: Vec::new(),
        }
    }

    fn cost(world: &SimWorld) -> f32 {
        world.stats.squad_blueprint("riflemen_squad_mp").unwrap().cost_mp
    }

    #[test]
    fn an_edit_reaches_the_running_match_and_a_mistake_changes_nothing() {
        let folder = Folder::new();
        let (mut lobby, mut world) = folder.launch();
        assert_eq!(cost(&world), 300.0);
        world.step();
        let tick = world.tick;

        folder.write("mods/m/a.toml", &SQUADS.replace("300", "333"));
        let text = hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap();
        assert!(text.contains("Mods reloaded: m@1.0.0"), "{text}");
        assert_eq!((cost(&world), world.tick), (333.0, tick));
        let set = lobby.native_mods.mod_set();

        for (file, text, want) in [
            ("mods/m/a.toml", SQUADS.replace("300", "\"300\""), "300"),
            ("mods/m/a.toml", SQUADS.replace("riflemen", "riflmen"), "a.toml: squads.riflmen: unknown squad"),
            ("mods/m/poz2-mod.toml", "format = [".to_string(), "poz2-mod.toml"),
        ] {
            let path = folder.0.join(file);
            let good = std::fs::read_to_string(&path).unwrap();
            folder.write(file, &text);
            let why = hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap_err();
            assert!(why.contains("keeps its stats") && why.contains(want), "{why}");
            assert_eq!((cost(&world), lobby.native_mods.mod_set()), (333.0, set.clone()));
            folder.write(file, &good);
        }
        hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap();
        world.step();
    }

    #[test]
    fn a_reloaded_match_equals_one_that_started_with_the_edit() {
        let folder = Folder::new();
        let (mut lobby, mut world) = folder.launch();
        folder.write("mods/m/a.toml", &SQUADS.replace("300", "250"));
        hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap();
        let (_, mut fresh) = folder.launch();
        for _ in 0..40 {
            world.step();
            fresh.step();
        }
        assert_eq!((cost(&world), world.state_hash()), (cost(&fresh), fresh.state_hash()));
        assert_eq!(world.stats.mods.set_hash(), fresh.stats.mods.set_hash());
    }

    #[test]
    fn a_squad_in_play_cannot_be_taken_out_of_its_mod() {
        let folder = Folder::new();
        let (mut lobby, mut world) = folder.launch();
        let without = "[squads.riflemen]\ncost_mp = 310\n";
        world.spawn_squad_by_id(0, "my_guard").unwrap();
        folder.write("mods/m/a.toml", without);
        let why = hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap_err();
        assert!(why.contains("'my_guard' is on the field") && cost(&world) == 300.0, "{why}");
        world.squads.clear();
        hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap();
        assert_eq!(cost(&world), 310.0);
        // A script that waits to send one in counts too.
        folder.write("mods/m/a.toml", SQUADS);
        folder.write("mods/m/scenarios/s.toml", SCRIPT);
        let (mut lobby, mut world) = folder.launch();
        attach_first(&[&folder.0.join("mods/m")], &mut world, false).unwrap().unwrap();
        folder.write("mods/m/a.toml", without);
        let why = hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap_err();
        assert!(why.contains("scenario script needs") && why.contains("my_guard"), "{why}");
    }

    #[test]
    fn a_broken_tuning_patch_is_an_error_here() {
        let folder = Folder::new();
        let (mut lobby, mut world) = folder.launch();
        let record = |enabled| {
            let manifest = serde_json::json!({ "id": "old", "name": "Old", "mod_type": "tuning_pack", "enabled": enabled });
            poz2_vfs::ModRecord {
                manifest: serde_json::from_value(manifest).unwrap(),
                origin: poz2_vfs::ModOrigin::Native,
                root: folder.0.join("old"),
                tuning: None,
                sga_paths: Vec::new(),
                loose_overlay: true,
            }
        };
        lobby.mod_registry.mods = vec![record(true)];
        folder.write("old/tuning.json", r#"{"manpower_income_mult": 2.0}"#);
        hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap();
        assert_eq!(world.stats.manpower_income_mult, 2.0);
        folder.write("old/tuning.json", "{");
        let why = hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap_err();
        assert!(why.contains("tuning.json"), "{why}");
        assert_eq!(world.stats.manpower_income_mult, 2.0);
        lobby.mod_registry.mods = vec![record(false)];
        hot_reload(&mut lobby, &mut world, ArmyStatsDb::defaults).unwrap();
        assert_eq!(world.stats.manpower_income_mult, 1.0);
    }

    #[test]
    fn replays_and_multiplayer_refuse() {
        assert_eq!(refusal(false, false), None);
        assert!(refusal(true, false).unwrap().contains("replay"));
        assert!(refusal(false, true).unwrap().contains("multiplayer"));
        let folder = Folder::new();
        let (mut lobby, world) = folder.launch();
        let sim = sim_resource(world);
        let host = poz2_net::NetHost::bind("127.0.0.1:0", lobby.lobby.clone()).unwrap();
        lobby.net = NetMode::Host(host);
        assert!(multiplayer(&lobby, &sim));
    }

    #[test]
    fn a_match_gets_the_script_made_for_it() {
        let folder = Folder::new();
        let root = folder.0.join("mods/m");
        let roots: [&Path; 1] = [&root];
        let (_, mut world) = folder.launch();
        assert_eq!(attach_first(&roots, &mut world, false), Ok(None));
        folder.write("mods/m/scenarios/a.toml", &SCRIPT.replace("players = 2", "players = 4"));
        assert_eq!(attach_first(&roots, &mut world, false), Ok(None));
        folder.write("mods/m/scenarios/a.toml", &SCRIPT.replace("on_tick", "on_tock"));
        assert!(attach_first(&roots, &mut world, false).unwrap_err().contains("a.toml"));
        folder.write("mods/m/scenarios/b.toml", SCRIPT);
        assert!(attach_first(&roots, &mut world, true).unwrap_err().contains("offline matches only"));
        assert!(world.scenario_script.is_none());
        assert_eq!(attach_first(&roots, &mut world, false), Ok(Some("Night drop".to_string())));
        let before = world.squads.len();
        world.step();
        world.step();
        assert_eq!(world.squads.len(), before + 1);
    }

    /// The world the program starts with stands at tick 0 while the first match is read. Its
    /// script is not for that world, and still has to be found when the match is there.
    #[test]
    fn the_first_match_of_a_run_gets_its_script_after_the_loading_screen() {
        let folder = Folder::new();
        folder.write("mods/m/scenarios/s.toml", SCRIPT);
        let (mut lobby, new) = folder.launch();
        lobby.loading_held = Some(crate::match_loading::LoadStep::Ground);
        let old = crate::observer_hud::tests::four_v_four();
        assert_eq!((old.world.tick, old.world.players.len()), (0, 8), "the script is for 2");
        let mut app = App::new();
        app.insert_resource(lobby)
            .insert_resource(old)
            .init_resource::<ReplayRecorder>()
            .init_resource::<ModToast>()
            .add_systems(Update, start_scenario);
        app.update();
        app.update();
        app.insert_resource(sim_resource(new));
        app.world_mut().resource_mut::<LobbyState>().loading_held = None;
        // A replay that another test plays at this moment holds every script back.
        for _ in 0..400 {
            app.update();
            if app.world().resource::<SimResource>().world.scenario_script.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let script = app.world().resource::<SimResource>().world.scenario_script.as_ref();
        assert_eq!(script.map(|s| s.manifest().name.as_str()), Some("Night drop"));
        assert!(app.world().resource::<ModToast>().text.contains("Night drop"));
    }

    #[test]
    fn only_the_whole_chord_counts() {
        let pressed = |held: &[KeyCode]| {
            let mut keys = ButtonInput::<KeyCode>::default();
            held.iter().for_each(|key| keys.press(*key));
            chord(&keys)
        };
        use KeyCode::*;
        assert!(pressed(&[ControlLeft, ShiftRight, KeyM]) && pressed(&[ControlRight, ShiftLeft, KeyM]));
        for held in [&[KeyM][..], &[ControlLeft, KeyM], &[ShiftLeft, KeyM], &[ControlLeft, ShiftLeft, AltLeft, KeyM]] {
            assert!(!pressed(held), "{held:?}");
        }
    }

    #[test]
    fn the_column_shows_the_toast_the_banner_and_the_objectives() {
        let folder = Folder::new();
        folder.write("mods/m/scenarios/s.toml", SCRIPT);
        let (lobby, mut world) = folder.launch();
        attach_first(&[&folder.0.join("mods/m")], &mut world, false).unwrap().unwrap();
        let mut app = App::new();
        app.insert_resource(lobby)
            .insert_resource(sim_resource(world))
            .init_resource::<Time>()
            .init_resource::<ModToast>()
            .add_systems(Startup, spawn_column)
            .add_systems(Update, show_column);
        let seen = |app: &mut App, secs: f32| -> Vec<String> {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(secs));
            app.update();
            let mut q = app.world_mut().query::<(&ColumnLine, &Node, &Text)>();
            q.iter(app.world()).filter(|(_, n, _)| n.display == Display::Flex).map(|(_, _, t)| t.0.clone()).collect()
        };
        assert!(seen(&mut app, 0.1).is_empty());
        app.world_mut().resource_mut::<ModToast>().say(Err("a.toml: no".into()));
        for _ in 0..2 {
            app.world_mut().resource_mut::<SimResource>().world.step();
        }
        assert_eq!(seen(&mut app, 0.1), ["a.toml: no", "Hold on", "[ ] Win"]);
        assert_eq!(seen(&mut app, TOAST_SECS), ["[ ] Win"]);
        app.world_mut().resource_mut::<LobbyState>().open = true;
        app.update();
        let mut column = app.world_mut().query_filtered::<&Node, With<ModColumn>>();
        assert_eq!(column.single(app.world()).display, Display::None);
    }
}
