//! `--capture-showcase <dir>`: the pictures of a real match for a release page.
//!
//! Two teams of AIs fight a match on `--map`, which is saved as `match.pz2rec` and used again
//! by the next run. Its best moments are looked up in the recording (tanks trading shots, a
//! barrage coming down, an OKW firefight), and the client then watches the replay: it seeks to
//! each moment, plays into it so that every flash and smoke puff is there, and keeps the frame
//! in which the most is going on. The last picture resumes the match live, for the player's own HUD.
//! `shots.tsv` says what each picture shows; `scripts/capture-showcase.sh` makes the manifest.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use bevy::camera::visibility::VisibilitySystems;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::time::TimeUpdateStrategy;
use poz2_map::ScenarioMap;
use poz2_replay::oc2rec::{OC2REC_VERSION, ReplaySetup};
use poz2_sim::{ArmyStatsDb, BuildingKind, Faction, MatchRules, SimCommand, SimWorld};
use poz2_sim::{PlayerController, TacticalAiController, VictoryMode};
use poz2_vfs::Vfs;

use crate::input::PlayerControlState;
use crate::lobby::{LobbyState, ReplayPlaybackState, SavedReplay};
use crate::observer_hud::ObserverHud;
use crate::postgame::PostgameState;
use crate::{RtsCamera, SimResource, VfsResource};

/// The capture's clock: every frame is this much game time, however long it takes to draw.
const FPS: u32 = 30;
/// Longest match, in ticks (25 minutes).
const MATCH_TICKS: u64 = 25 * 60 * 8;
/// Ticks played before a moment, for smoke and muzzle flashes to build up.
const LEAD_TICKS: u64 = 40;
/// Frames of a battle picture to choose from.
const BURST: u32 = 30;
/// Frames of the clip, which begins a second before its moment.
const CLIP: u32 = 6 * FPS;
/// Frames a new scene stands still while models, textures and shaders arrive.
const SETTLE: u32 = 60;
const FIRST_SETTLE: u32 = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scene {
    Duel,
    Barrage,
    Caster,
    Scorecard,
    Graphs,
    /// Resumed live, as the OKW player.
    Firefight,
}

impl Scene {
    /// Only the battlefield, no interface.
    fn bare(self) -> bool {
        matches!(self, Scene::Duel | Scene::Barrage)
    }

    fn frames(self) -> u32 {
        match self {
            Scene::Duel => CLIP,
            Scene::Barrage => 2 * BURST,
            Scene::Firefight => BURST,
            Scene::Caster | Scene::Scorecard | Scene::Graphs => 1,
        }
    }

    /// Ticks before the moment at which the camera starts.
    fn early(self) -> u64 {
        match self {
            Scene::Duel => 8,
            Scene::Barrage => 10,
            _ => 2,
        }
    }

    fn lead(self) -> u64 {
        match self {
            // Live, the armies soon do something else than in the recording.
            Scene::Firefight => 12,
            _ => LEAD_TICKS + self.early(),
        }
    }

    /// Taken when the match is over.
    fn after_the_match(self) -> bool {
        matches!(self, Scene::Scorecard | Scene::Graphs)
    }
}

#[derive(Debug, Clone)]
struct Shot {
    file: String,
    title: &'static str,
    scene: Scene,
    tick: u64,
    focus: (f32, f32),
    distance: f32,
    yaw: f32,
    pitch: f32,
    /// The state hash of the recording where the playhead starts.
    hash: u64,
}

/// What happened in one tick, as far as a picture cares.
#[derive(Debug, Default)]
struct Notes {
    /// Cannon shots from tank to tank.
    duels: Vec<((f32, f32), (f32, f32))>,
    /// Explosions and their radius.
    blasts: Vec<((f32, f32), f32)>,
    /// Small-arms fire.
    rifles: Vec<((f32, f32), (f32, f32))>,
    tanks: Vec<(f32, f32)>,
    squads: Vec<(f32, f32)>,
    /// Foot squads and finished forward buildings of the OKW player.
    okw_squads: Vec<(f32, f32)>,
    okw_buildings: Vec<(f32, f32)>,
    /// State hash after the tick.
    hash: u64,
}

enum Phase {
    /// The match is being played, or read, on a thread of its own.
    Scouting(Mutex<Receiver<Result<(SavedReplay, Vec<Shot>), String>>>),
    /// The client loads the replay.
    Loading,
    /// The playhead goes to the shot's place.
    Seeking,
    /// The match is handed over to the player.
    Resuming,
    Settling { frames: u32 },
    Rolling,
    /// `asked` screenshots were taken from the moment on.
    Burst { asked: u32 },
}

/// The best frame so far, and how many have arrived.
#[derive(Default)]
struct Takes {
    arrived: u32,
    /// The camera stands still, so what differs from the first frame is the action.
    first: Vec<u8>,
    best: Option<(u64, Image)>,
}

#[derive(Resource)]
struct Showcase {
    out: PathBuf,
    phase: Phase,
    shots: Vec<Shot>,
    at: usize,
    takes: Arc<Mutex<Takes>>,
    lines: Vec<String>,
    /// How much was going on in each picture.
    action: Vec<u64>,
    map: String,
    /// What the interface's top boxes showed before a bare picture hid them.
    hidden: HashMap<Entity, Visibility>,
}

/// Take the pictures into `out` and exit; nothing to do without it.
pub fn install(app: &mut App, out: Option<PathBuf>) {
    let Some(out) = out else { return };
    let (vfs, stats) = {
        let game = app.world().resource::<VfsResource>();
        let mut stats = ArmyStatsDb::load_from_vfs(&game.vfs);
        stats.apply_tuning_patch(&game.mod_tuning);
        (Arc::clone(&game.vfs), stats)
    };
    let asked = &app.world().resource::<SimResource>().world;
    let (map_path, seed) = (format!("{}.sgb", asked.map().vfs_base), asked.seed);
    let (tell, told) = channel();
    let folder = out.clone();
    std::thread::spawn(move || {
        let _ = tell.send(scout(&vfs, stats, &map_path, seed, &folder));
    });
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(1) / FPS))
        .insert_resource(Showcase {
            out,
            phase: Phase::Scouting(Mutex::new(told)),
            shots: Vec::new(),
            at: 0,
            takes: Arc::default(),
            lines: Vec::new(),
            action: Vec::new(),
            map: String::new(),
            hidden: HashMap::new(),
        })
        .add_systems(Last, direct)
        .add_systems(PostUpdate, clear_the_view.before(VisibilitySystems::VisibilityPropagate));
}

// ---- the match and its moments -------------------------------------------------------------

/// The world the client builds when it opens `replay` (`handle_lobby_ui_and_network`).
fn start_world(replay: &SavedReplay, map: ScenarioMap, stats: ArmyStatsDb, vfs: &Vfs) -> SimWorld {
    let mut world = replay.start_world(map, stats);
    world.enrich_world_buildings_from_vfs(vfs);
    world.set_computer_players(replay.computer_players.iter().copied());
    world
}

fn scout(
    vfs: &Vfs,
    stats: ArmyStatsDb,
    map_path: &str,
    seed: u64,
    out: &Path,
) -> Result<(SavedReplay, Vec<Shot>), String> {
    let map = ScenarioMap::load_from_vfs(vfs, map_path).map_err(|err| err.to_string())?;
    let path = out.join("match.pz2rec");
    let known = SavedReplay::read(&path).ok().filter(|old| {
        old.build == poz2_version::wire_version() && old.map_path == map_path && old.setup.seed == seed
    });
    let replay = match known {
        Some(replay) => replay,
        None => {
            println!("Showcase: playing a match on {map_path} (seed {seed})...");
            let replay = record(vfs, &stats, &map, map_path, seed);
            std::fs::create_dir_all(out).map_err(|err| err.to_string())?;
            replay.write(&path).map_err(|err| err.to_string())?;
            replay
        }
    };
    let notes = watch(&replay, start_world(&replay, map, stats, vfs));
    println!("Showcase: {} ticks, {} orders, looking for moments.", replay.total_ticks, replay.commands.len());
    let shots = choose(&notes, replay.total_ticks);
    Ok((replay, shots))
}

/// Allies against Axis, as many as the map seats, until one side wins or time is up.
fn record(vfs: &Vfs, stats: &ArmyStatsDb, map: &ScenarioMap, map_path: &str, seed: u64) -> SavedReplay {
    use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
    let per_side = (map.info.max_players as usize / 2).clamp(1, 4);
    let side = |team, armies: [Faction; 4]| armies.into_iter().take(per_side).map(move |army| (team, army));
    let players: Vec<_> =
        side(0, [Soviet, British, UsForces, Soviet]).chain(side(1, [Okw, Wehrmacht, Okw, Wehrmacht])).collect();
    let seats = players.len() as u8;
    let mut replay = SavedReplay {
        version: OC2REC_VERSION,
        name: "Showcase".into(),
        is_autosave: false,
        timestamp_unix: 0,
        map_path: map_path.into(),
        map_name: map.info.scenario_name.clone(),
        setup: ReplaySetup { seed, players },
        // The first OKW seat: whose match the last picture takes over.
        local_player_id: per_side as u8,
        total_ticks: 0,
        build: poz2_version::wire_version(),
        player_names: Vec::new(),
        winner: None,
        player_loadouts: Vec::new(),
        // Short enough for a winner.
        rules: MatchRules { victory_mode: VictoryMode::VictoryPoints(250), ..MatchRules::default() },
        computer_players: (0..seats).collect(),
        commands: Vec::new(),
    };
    let mut world = start_world(&replay, map.clone(), stats.clone(), vfs);
    replay.map_name = map_title(map_path);
    replay.player_loadouts = crate::replay_player_loadouts(&world);
    let mut ais: Vec<TacticalAiController> = (0..seats)
        .map(|seat| {
            TacticalAiController::new_with_level(seat, 16).with_map_cover(
                map.cover.clone(),
                map.info.playable_width,
                map.info.playable_height,
            )
        })
        .collect();
    while world.tick < MATCH_TICKS && world.winner_team.is_none() {
        let orders: Vec<Vec<SimCommand>> =
            ais.iter_mut().zip(0..).map(|(ai, seat)| ai.decide(&world.observe(seat))).collect();
        for (own, seat) in orders.into_iter().zip(0..).filter(|(own, _)| !own.is_empty()) {
            world.apply_commands(seat, &own);
            let tick = world.tick;
            replay.commands.extend(own.into_iter().map(|order| (tick, seat, order)));
        }
        world.step();
    }
    replay.total_ticks = world.tick;
    replay.winner = world.winner_team;
    replay
}

/// Play the replay back and note what each tick has to show.
fn watch(replay: &SavedReplay, mut world: SimWorld) -> Vec<Notes> {
    let okw = replay.local_player_id;
    let mut next = 0;
    let mut notes = Vec::with_capacity(replay.total_ticks as usize);
    while world.tick < replay.total_ticks {
        crate::replay_step_once(&mut world, &replay.commands, &mut next);
        let mut note = Notes::default();
        let armored = |at: (f32, f32), team: u8| {
            world.squads.values().any(|s| {
                s.role.is_heavy_armor() && s.team == team && near((s.x, s.z), at, 6.0)
            })
        };
        for shot in &world.last_shots {
            if shot.is_cannon {
                if armored(shot.from, shot.team) && armored(shot.to, 1 - shot.team.min(1)) {
                    note.duels.push((shot.from, shot.to));
                }
            } else {
                note.rifles.push((shot.from, shot.to));
            }
        }
        note.blasts = world.last_explosions.iter().map(|b| ((b.x, b.z), b.radius)).collect();
        note.tanks = world.squads.values().filter(|s| s.role.is_heavy_armor()).map(|s| (s.x, s.z)).collect();
        note.squads = world.squads.values().map(|s| (s.x, s.z)).collect();
        note.hash = world.state_hash();
        let foot = world.squads.values().filter(|s| s.owner == okw && s.role.is_infantry() && !s.retreating);
        note.okw_squads = foot.map(|s| (s.x, s.z)).collect();
        let forward = world.buildings.iter().filter(|b| {
            b.owner == okw && b.build_progress >= 1.0 && !matches!(b.kind, BuildingKind::Hq | BuildingKind::BaseBunker)
        });
        note.okw_buildings = forward.map(|b| (b.x, b.z)).collect();
        notes.push(note);
    }
    notes
}

fn near(a: (f32, f32), b: (f32, f32), within: f32) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) <= within
}

fn middle(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

fn count(list: &[(f32, f32)], at: (f32, f32), within: f32) -> f32 {
    list.iter().filter(|p| near(**p, at, within)).count() as f32
}

/// Sum `score` over the notes from `before` ticks before `tick` to `after` ticks after it.
fn around(notes: &[Notes], tick: usize, before: usize, after: usize, score: impl Fn(&Notes) -> f32) -> f32 {
    notes[tick.saturating_sub(before)..(tick + after).min(notes.len())].iter().map(score).sum()
}

/// The `most` places with the highest scores, at least 30 s apart.
fn best<T: Copy>(mut found: Vec<(f32, usize, T)>, most: usize) -> Vec<(usize, T)> {
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<(usize, T)> = Vec::new();
    for (_, tick, what) in found {
        if out.len() < most && out.iter().all(|(t, _)| t.abs_diff(tick) > 240) {
            out.push((tick, what));
        }
    }
    out
}

fn choose(notes: &[Notes], end: u64) -> Vec<Shot> {
    let from = 2 * LEAD_TICKS as usize;
    let ticks = || (from..notes.len().saturating_sub(64)).map(|t| (t, &notes[t]));

    let duels = ticks().flat_map(|(t, note)| {
        note.duels.iter().filter(|(a, b)| !near(*a, *b, 9.0) && near(*a, *b, 34.0)).map(move |&(a, b)| {
            let mid = middle(a, b);
            let shots = around(notes, t, 8, 32, |n| {
                n.duels.iter().filter(|(a, b)| near(*a, mid, 26.0) && near(*b, mid, 26.0)).count() as f32
            });
            (shots + 3.0 * count(&note.tanks, mid, 24.0).min(8.0), t, (a, b))
        })
    });
    let duels = best(duels.collect(), 2);

    let barrages = ticks().flat_map(|(t, note)| {
        note.blasts.iter().filter(|(_, r)| *r >= 2.5).map(move |&(at, _)| {
            let power = around(notes, t, 20, 6, |n| {
                n.blasts.iter().filter(|(p, _)| near(*p, at, 24.0)).map(|(_, r)| r.min(8.0)).sum()
            });
            // Shells on an empty field are no picture: somebody was there before, and still is.
            let there = count(&note.squads, at, 24.0).min(count(&notes[t - 16].squads, at, 24.0));
            (power * there * there, t, at)
        })
    });
    let barrages = best(barrages.collect(), 2);

    let fights = ticks().flat_map(|(t, note)| {
        note.rifles.iter().filter(|(a, _)| count(&note.okw_squads, *a, 5.0) > 0.0).map(move |&(a, b)| {
            // Nearer to the player's own men than to what they fire at.
            let at = (a.0 + (b.0 - a.0) * 0.35, a.1 + (b.1 - a.1) * 0.35);
            let fire = around(notes, t, 4, 10, |n| {
                n.rifles.iter().filter(|(a, b)| near(*a, at, 26.0) && near(*b, at, 34.0)).count() as f32
            });
            let base = if count(&note.okw_buildings, at, 32.0) > 0.0 { 30.0 } else { 0.0 };
            (fire.min(60.0) + base + 5.0 * count(&note.okw_squads, at, 18.0) + 3.0 * count(&note.squads, at, 24.0), t, at)
        })
    });
    let fights = best(fights.collect(), 1);

    // Everything at once, in the later half of the match, when the armies are large.
    let battles = ticks().filter(|(t, _)| *t > notes.len() / 2 && t.is_multiple_of(4)).flat_map(|(t, note)| {
        note.rifles.iter().step_by(3).map(move |&(a, b)| {
            let mid = middle(a, b);
            let heat = around(notes, t, 8, 4, |n| {
                let rifles = n.rifles.iter().filter(|(a, _)| near(*a, mid, 34.0)).count() as f32;
                let duels = n.duels.iter().filter(|(a, _)| near(*a, mid, 34.0)).count() as f32;
                let blasts = n.blasts.iter().filter(|(p, _)| near(*p, mid, 34.0)).count() as f32;
                rifles + 6.0 * duels + 4.0 * blasts
            });
            (heat + 6.0 * count(&note.tanks, mid, 30.0) + 4.0 * count(&note.squads, mid, 30.0), t, mid)
        })
    });
    let battles = best(battles.collect(), 1);

    let hud = crate::retail_default_camera_distance();
    let shot = |file: &str, title, scene: Scene, tick: usize, focus, distance, yaw, pitch| {
        // The notes of tick `t` were taken after its step.
        let tick = (tick as u64 + 1).min(end);
        let hash = notes[(tick - scene.lead()) as usize - 1].hash;
        Shot { file: file.into(), title, scene, tick, focus, distance, yaw, pitch, hash }
    };
    let mut shots = Vec::new();
    for (&(tick, (a, b)), file) in duels.iter().zip(["01_tank_duel.png", "01_tank_duel_alt.png"]) {
        // From the side, so that both hulls are in the picture.
        let yaw = (b.0 - a.0).atan2(b.1 - a.1) + std::f32::consts::FRAC_PI_2;
        shots.push(shot(file, "Armored tank duel", Scene::Duel, tick, middle(a, b), 36.0, yaw, 0.52));
    }
    for (&(tick, at), file) in barrages.iter().zip(["02_artillery_barrage.png", "02_artillery_barrage_alt.png"]) {
        shots.push(shot(file, "Artillery barrage", Scene::Barrage, tick, at, 46.0, 0.6, 0.6));
    }
    for &(tick, at) in &battles {
        shots.push(shot("03_caster_hud.png", "Caster HUD over a replay", Scene::Caster, tick, at, hud * 1.3, 0.0, 0.85));
    }
    let last = notes.len();
    shots.push(shot("05_scorecard.png", "Post-match scorecard", Scene::Scorecard, last, (0.0, 0.0), hud, 0.0, 0.85));
    shots.push(shot("06_timeline_graphs.png", "Timeline graphs", Scene::Graphs, last, (0.0, 0.0), hud, 0.0, 0.85));
    for &(tick, at) in &fights {
        shots.push(shot("04_okw_firefight.png", "OKW firefight, in-game HUD", Scene::Firefight, tick, at, hud, 0.0, 0.85));
    }
    shots
}

// ---- the camera ----------------------------------------------------------------------------

/// Hide the interface for the pictures of the battlefield alone, and bring it back.
fn clear_the_view(
    showcase: Option<ResMut<Showcase>>,
    // A closed panel is parked under a parent (`ui_park`), and must still get its due back.
    mut boxes: Query<(Entity, &mut Visibility, Has<ChildOf>), (With<Node>, Without<crate::render_scale::ScenePicture>)>,
) {
    let Some(mut showcase) = showcase else { return };
    let bare = matches!(showcase.phase, Phase::Settling { .. } | Phase::Rolling | Phase::Burst { .. })
        && showcase.shots.get(showcase.at).is_some_and(|shot| shot.scene.bare());
    if bare {
        for (root, mut shown, has_parent) in &mut boxes {
            if !has_parent && *shown != Visibility::Hidden {
                showcase.hidden.insert(root, *shown);
                *shown = Visibility::Hidden;
            }
        }
    } else {
        for (root, before) in std::mem::take(&mut showcase.hidden) {
            if let Ok((_, mut shown, _)) = boxes.get_mut(root) {
                *shown = before;
            }
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct Stage<'w, 's> {
    lobby: ResMut<'w, LobbyState>,
    replay: ResMut<'w, ReplayPlaybackState>,
    sim: ResMut<'w, SimResource>,
    ctrl: ResMut<'w, PlayerControlState>,
    hud: ResMut<'w, ObserverHud>,
    postgame: ResMut<'w, PostgameState>,
    camera: Query<'w, 's, (&'static mut RtsCamera, &'static mut Transform, &'static Camera, &'static GlobalTransform)>,
    windows: Query<'w, 's, &'static mut Window, With<bevy::window::PrimaryWindow>>,
    texts: Query<'w, 's, (&'static Text, &'static InheritedVisibility, &'static ComputedNode)>,
    exit: MessageWriter<'w, AppExit>,
}

/// One frame of the capture: watch the phase, move on when it is over.
fn direct(mut commands: Commands, showcase: Option<ResMut<Showcase>>, mut stage: Stage) {
    let Some(showcase) = showcase else { return };
    let showcase = showcase.into_inner();
    if let Ok(mut window) = stage.windows.single_mut() {
        let rest = Vec2::new(window.width() * 0.5, window.height() * 0.36);
        window.set_cursor_position(Some(rest));
    }
    if let Phase::Scouting(told) = &showcase.phase {
        let Ok(told) = told.lock().unwrap_or_else(|err| err.into_inner()).try_recv() else { return };
        match told {
            Ok((replay, shots)) => {
                for shot in &shots {
                    println!("Showcase: {} at {} near ({:.0}, {:.0}).", shot.file, clock(shot.tick), shot.focus.0, shot.focus.1);
                }
                showcase.shots = shots;
                showcase.map.clone_from(&replay.map_name);
                stage.lobby.open = false;
                stage.lobby.pending_replay = Some(replay);
                showcase.phase = Phase::Loading;
            }
            Err(why) => {
                eprintln!("Showcase: {why}");
                stage.exit.write(AppExit::error());
            }
        }
        return;
    }
    let Some(shot) = showcase.shots.get(showcase.at).cloned() else { return };
    let ground = stage.sim.world.surface_at(shot.focus.0, shot.focus.1);
    if let Ok((mut cam, mut transform, ..)) = stage.camera.single_mut() {
        cam.focus = Vec3::new(shot.focus.0, ground, shot.focus.1);
        (cam.distance, cam.yaw, cam.pitch) = (shot.distance, shot.yaw, shot.pitch);
        *transform = cam.compute_transform();
    }
    stage.sim.show_gizmos = !shot.scene.bare();
    let start = shot.tick.saturating_sub(shot.scene.lead());
    match &mut showcase.phase {
        Phase::Scouting(_) => {}
        Phase::Loading => {
            if stage.replay.active && !stage.lobby.loading_visible {
                stage.replay.request_seek_to(start);
                stage.replay.paused = true;
                showcase.phase = Phase::Seeking;
            }
        }
        Phase::Seeking => {
            if stage.replay.seek_request.is_some() || stage.sim.world.tick != start {
                return;
            }
            if stage.sim.world.state_hash() != shot.hash {
                eprintln!("Showcase: {} at {}: the client plays another match than was recorded.", shot.file, clock(start));
                stage.exit.write(AppExit::error());
                return;
            }
            set_the_scene(&shot, &mut stage);
            if shot.scene == Scene::Firefight {
                stage.replay.request_resume_live();
                showcase.phase = Phase::Resuming;
            } else {
                showcase.phase = Phase::Settling { frames: 0 };
            }
        }
        Phase::Resuming => {
            if !stage.replay.active {
                showcase.phase = Phase::Settling { frames: 0 };
            }
        }
        Phase::Settling { frames } => {
            *frames += 1;
            pause(&mut stage, true);
            if *frames < if showcase.at == 0 { FIRST_SETTLE } else { SETTLE } {
                return;
            }
            pause(&mut stage, false);
            showcase.phase = Phase::Rolling;
        }
        Phase::Rolling => {
            if shot.scene == Scene::Firefight && stage.ctrl.selected.is_empty() {
                select_the_fighters(&shot, &mut stage);
            }
            // The last tick's orders and the verdict take playback itself to the end.
            let over = stage.replay.current_tick >= stage.replay.total_ticks;
            if shot.scene.after_the_match() && !(over && stage.replay.paused) {
                return;
            }
            if stage.sim.world.tick + shot.scene.early() >= shot.tick {
                *showcase.takes.lock().unwrap_or_else(|err| err.into_inner()) = Takes::default();
                let line = describe(&shot, &showcase.map, &stage);
                println!("Showcase: {line}");
                if !shot.scene.bare() {
                    let shown = stage.texts.iter().filter(|(text, seen, node)| seen.get() && !node.is_empty() && !text.0.is_empty());
                    let shown: Vec<_> = shown.map(|(text, ..)| text.0.replace('\n', " / ")).collect();
                    println!("On screen in {}: {}", shot.file, shown.join(" | "));
                }
                showcase.lines.push(line);
                showcase.phase = Phase::Burst { asked: 0 };
            }
        }
        Phase::Burst { asked } => {
            if *asked < shot.scene.frames() {
                let clip = (shot.file == "01_tank_duel.png")
                    .then(|| showcase.out.join("frames").join(format!("{asked:04}.png")));
                take(&mut commands, Arc::clone(&showcase.takes), clip);
                *asked += 1;
                return;
            }
            let mut takes = showcase.takes.lock().unwrap_or_else(|err| err.into_inner());
            if takes.arrived < *asked {
                return;
            }
            let saved = takes.best.take().ok_or_else(|| "no frame".to_string()).and_then(|(action, image)| {
                println!("Showcase: {}: {action} pixels of action in the best of {asked} frames.", shot.file);
                showcase.action.push(action);
                crate::write_screenshot_png(&image, &showcase.out.join(&shot.file)).map_err(|err| err.to_string())
            });
            drop(takes);
            match saved {
                Ok((w, h)) => println!("Showcase: wrote {} ({w}x{h}).", shot.file),
                Err(why) => {
                    eprintln!("Showcase: {}: {why}", shot.file);
                    stage.exit.write(AppExit::error());
                    return;
                }
            }
            showcase.at += 1;
            let Some(next) = showcase.shots.get(showcase.at) else {
                let done = put_the_livelier_first(showcase)
                    .and_then(|()| std::fs::write(showcase.out.join("shots.tsv"), showcase.lines.join("\n") + "\n"));
                stage.exit.write(if done.is_ok() { AppExit::Success } else { AppExit::error() });
                return;
            };
            stage.replay.paused = true;
            stage.replay.request_seek_to(next.tick.saturating_sub(next.scene.lead()));
            showcase.phase = Phase::Seeking;
        }
    }
}

/// Of two pictures of a barrage the one with more going on is the main one.
fn put_the_livelier_first(showcase: &mut Showcase) -> std::io::Result<()> {
    let mut barrages = (0..showcase.shots.len()).filter(|&i| showcase.shots[i].scene == Scene::Barrage);
    let (Some(main), Some(other)) = (barrages.next(), barrages.next()) else { return Ok(()) };
    if showcase.action[main] >= showcase.action[other] {
        return Ok(());
    }
    let file = |i: usize| showcase.out.join(&showcase.shots[i].file);
    let aside = showcase.out.join("aside.png");
    std::fs::rename(file(main), &aside)?;
    std::fs::rename(file(other), file(main))?;
    std::fs::rename(&aside, file(other))?;
    let rename = |line: &str, to: usize| {
        let rest = line.split_once('\t').map_or("", |(_, rest)| rest);
        format!("{}\t{rest}", showcase.shots[to].file)
    };
    let lines = (rename(&showcase.lines[other], main), rename(&showcase.lines[main], other));
    (showcase.lines[main], showcase.lines[other]) = lines;
    Ok(())
}

fn pause(stage: &mut Stage, paused: bool) {
    stage.sim.paused = paused;
    if stage.replay.active {
        stage.replay.paused = paused;
    }
}

fn set_the_scene(shot: &Shot, stage: &mut Stage) {
    stage.hud.open = shot.scene == Scene::Caster;
    stage.ctrl.selected.clear();
    stage.ctrl.selected_building = None;
    stage.postgame.stats_open = shot.scene.after_the_match();
    stage.postgame.active_tab = if shot.scene == Scene::Graphs { 2 } else { 1 };
    stage.postgame.graph_metric = 0;
    stage.postgame.graph_key = None;
}

/// The player's own squads in the middle of the picture.
fn select_the_fighters(shot: &Shot, stage: &mut Stage) {
    let me = stage.sim.local_player_id;
    let mine = stage.sim.world.squads.values().filter(|s| s.owner == me && s.role.is_infantry());
    let mut close: Vec<(f32, u32)> =
        mine.map(|s| ((s.x - shot.focus.0).hypot(s.z - shot.focus.1), s.id)).filter(|(far, _)| *far < 24.0).collect();
    close.sort_by(|a, b| a.0.total_cmp(&b.0));
    stage.ctrl.selected.extend(close.iter().take(3).map(|(_, id)| *id));
    stage.ctrl.subselection_focus = close.first().map(|(_, id)| *id);
}

/// `.../8p_redball_express.sgb` as a reader writes it: "Redball Express (8p)".
fn map_title(path: &str) -> String {
    let stem = path.rsplit(['/', '\\']).next().unwrap_or(path).trim_end_matches(".sgb");
    let (seats, name) = stem.split_once('_').unwrap_or(("", stem));
    let words = name.split('_').filter(|word| !word.is_empty()).map(|word| {
        let (first, rest) = word.split_at(word.chars().next().map_or(0, char::len_utf8));
        first.to_uppercase() + rest
    });
    format!("{} ({seats})", words.collect::<Vec<_>>().join(" "))
}

fn clock(tick: u64) -> String {
    format!("{}:{:02}", tick / 8 / 60, tick / 8 % 60)
}

/// `file`, title, match time and what is in view, for the manifest.
fn describe(shot: &Shot, map: &str, stage: &Stage) -> String {
    let world = &stage.sim.world;
    let mut seen: Vec<String> = Vec::new();
    let mut squads = 0;
    if let Ok((_, _, camera, eye)) = stage.camera.single() {
        let size = camera.logical_viewport_size().unwrap_or_default();
        for squad in world.squads.values() {
            let at = Vec3::new(squad.x, world.surface_at(squad.x, squad.z) + 1.0, squad.z);
            let inside = camera.world_to_viewport(eye, at).is_ok_and(|p| {
                p.x > 0.0 && p.y > 0.0 && p.x < size.x && p.y < size.y
            });
            if !inside {
                continue;
            }
            if squad.role.is_vehicle() {
                seen.push(squad.display_name.clone());
            } else {
                squads += 1;
            }
        }
    }
    seen.sort();
    seen.dedup();
    let vehicles = if seen.is_empty() { "no vehicles".into() } else { seen.join(", ") };
    let what = match shot.scene {
        Scene::Scorecard | Scene::Graphs => {
            let winner = world.winner_team.map_or("nobody".into(), |team| format!("team {}", team + 1));
            format!("end of the match, won by {winner}, victory points {} : {}", world.team_vp[0], world.team_vp[1])
        }
        _ => format!("{squads} squads on foot; {vehicles}"),
    };
    format!("{}\t{}\t{map}\t{}\t{what}", shot.file, shot.title, clock(shot.tick))
}

/// Photograph this frame. The one with the most fire in it stays; `keep` saves all of them.
fn take(commands: &mut Commands, takes: Arc<Mutex<Takes>>, keep: Option<PathBuf>) {
    commands.spawn(Screenshot::primary_window()).observe(move |shot: On<ScreenshotCaptured>| {
        let image = &shot.image;
        if let Some(path) = &keep
            && let Err(err) = crate::write_screenshot_png(image, path)
        {
            eprintln!("Showcase: could not write {}: {err}", path.display());
        }
        let mut takes = takes.lock().unwrap_or_else(|err| err.into_inner());
        if takes.arrived == 0 {
            takes.first = crate::engine_helpers::pixels(image).to_vec();
        }
        takes.arrived += 1;
        let action = action_in(crate::engine_helpers::pixels(image), &takes.first);
        if takes.best.as_ref().is_none_or(|(most, _)| action > *most) {
            takes.best = Some((action, image.clone()));
        }
    });
}

/// How many pixels changed clearly since `first`; those that glow like a flash or a flame
/// count four times. Red and blue may be either way round, so the warm side is whichever is
/// brighter: nothing on these maps glows blue.
fn action_in(pixels: &[u8], first: &[u8]) -> u64 {
    let score = |(p, q): (&[u8; 4], &[u8; 4])| {
        let (hot, cold) = (p[0].max(p[2]), p[0].min(p[2]));
        let glows = hot > 225 && p[1] > 110 && hot - cold > 70;
        let changed = p.iter().zip(q).any(|(a, b)| a.abs_diff(*b) > 40);
        if glows { 4 } else { u64::from(changed) }
    };
    pixels.as_chunks::<4>().0.iter().zip(first.as_chunks::<4>().0).map(score).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moments_are_found_where_the_fighting_is() {
        let mut notes: Vec<Notes> = (0..2_400).map(|_| Notes::default()).collect();
        for note in &mut notes[400..430] {
            note.duels.push(((10.0, 0.0), (30.0, 0.0)));
            note.tanks = vec![(10.0, 0.0), (30.0, 0.0)];
        }
        for note in &mut notes[880..910] {
            note.squads = vec![(-50.0, 25.0)];
            note.blasts.push(((-50.0, 20.0), 6.0));
        }
        for note in &mut notes[1_500..1_520] {
            note.okw_squads = vec![(0.0, 60.0)];
            note.okw_buildings = vec![(5.0, 70.0)];
            note.rifles.push(((0.0, 60.0), (20.0, 60.0)));
        }
        let shots = choose(&notes, 2_400);
        assert!(shots.iter().all(|s| s.tick > s.scene.lead()));
        let find = |scene| shots.iter().find(|s| s.scene == scene).unwrap();
        let duel = find(Scene::Duel);
        assert!((400..432).contains(&duel.tick) && duel.focus == (20.0, 0.0), "{duel:?}");
        // The camera looks across the line of fire, not along it.
        assert!(duel.yaw.sin().abs() < 0.01, "{duel:?}");
        assert!((896..911).contains(&find(Scene::Barrage).tick));
        assert_eq!(find(Scene::Firefight).focus, (7.0, 60.0));
        assert_eq!((find(Scene::Graphs).tick, shots.last().unwrap().scene), (2_400, Scene::Firefight));
    }

    #[test]
    fn a_map_file_reads_as_a_title() {
        assert_eq!(map_title("data/scenarios/mp/x/8p_redball_express.sgb"), "Redball Express (8p)");
    }

    #[test]
    fn a_flash_outshines_mud_snow_and_sky() {
        let flash = [250, 180, 90, 255];
        let calm = [[90, 80, 60, 255], [245, 245, 250, 255], [120, 160, 220, 255]].concat();
        assert_eq!(action_in(&calm, &calm), 0);
        assert_eq!(action_in(&[calm.clone(), flash.to_vec()].concat(), &[calm.clone(), flash.to_vec()].concat()), 4);
        // Smoke does not glow, but it moves.
        let smoke = [[30, 30, 30, 255], [245, 245, 250, 255], [60, 60, 60, 255]].concat();
        assert_eq!(action_in(&smoke, &calm), 2);
    }
}
