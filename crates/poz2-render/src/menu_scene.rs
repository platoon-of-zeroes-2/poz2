//! The battlefield behind the main menu and the lobby: leaving a match stops it, clears what
//! it left in the air and switches the 3D camera off, so a menu costs the graphics card a
//! menu and nothing else. A launch, or Resume Match, brings it all back.

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::ui::IsDefaultUiCamera;
use std::sync::atomic::Ordering;

use crate::lobby::{self, LobbyState};
use crate::render_scale::SceneScale;
use crate::{
    BattlefieldCorpse, BuildingVisual, CombatVfxParticle, CorpseTracker, CrushingProp, DebrisChunk,
    FieldDefenseVisual, NetMode, OverheadHealthBarUi, PlacementMode, PlayerControlState, RtsCamera,
    SimResource, SmokeVisual, SquadVisual, TickerUi, VolumetricPuff, battle_fx::ExplosionFxSprite,
};

/// Draws the interface while the battlefield's camera is off.
#[derive(Component)]
pub(crate) struct MenuCamera;

/// The menu's own camera, asleep until a menu opens, or until the battlefield is drawn smaller
/// than the window ([`crate::render_scale`]): then it draws the interface in a match too, after
/// the battlefield's own. It sees nothing of the battlefield itself.
pub(crate) fn menu_camera() -> impl Bundle {
    (
        Camera2d,
        Camera {
            is_active: false,
            order: 1,
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        RenderLayers::none(),
        Msaa::Off,
        MenuCamera,
    )
}

/// What the menu did to the match behind it.
#[derive(Resource, Default)]
pub(crate) struct MenuScene {
    /// Whether a menu was over the battlefield last frame; `None` before the first.
    shown: Option<bool>,
    /// The menu stopped the clock, so Resume Match starts it again.
    stopped_the_clock: bool,
    /// What the menu opened over was a replay.
    was_replay: bool,
}

/// True while the battlefield is on screen: its models, effects and bars have work to do.
pub(crate) fn battlefield_is_shown(lobby: Option<Res<LobbyState>>) -> bool {
    lobby.is_none_or(|l| !l.hides_the_battlefield())
}

/// The pause menu's Quit Match and the scorecard's exit both end here:
/// save the replay, stop the match and open the lobby.
#[allow(clippy::too_many_arguments)]
pub(crate) fn return_to_menu(
    mut pause_menu: ResMut<crate::PauseMenuState>,
    mut postgame: ResMut<crate::PostgameState>,
    mut lobby: ResMut<LobbyState>,
    mut sim: ResMut<SimResource>,
    mut playback: ResMut<lobby::ReplayPlaybackState>,
    mut recorder: ResMut<crate::ReplayRecorder>,
    mut snapshots: ResMut<crate::ReplaySnapshotCache>,
    mut scene: ResMut<MenuScene>,
    online: Option<ResMut<lobby::online::OnlineState>>,
) {
    if !(pause_menu.quit_to_lobby_requested || postgame.quit_to_lobby) {
        return;
    }
    if std::mem::take(&mut pause_menu.quit_to_lobby_requested) {
        // Quit Match leaves a LAN or room-code match for good: the others are told at once, and
        // no copy of it plays on behind the menu. (A session is left in `drive_session_peer`.)
        sim.active_net = NetMode::Offline;
        sim.pending_net_cmds.clear();
        if let Some(mut online) = online {
            online.close_rooms();
        }
    }
    postgame.quit_to_lobby = false;
    postgame.reset();
    scene.was_replay = playback.active;
    if playback.active {
        playback.stop();
        snapshots.clear();
        crate::REPLAY_PLAYBACK_ACTIVE.store(false, Ordering::Relaxed);
    } else {
        crate::flush_replay_recording(&mut recorder, &sim.world, false);
    }
    stop_the_clock(&mut sim, &mut scene);
    lobby.open = true;
}

/// Pause the match behind the menu. A LAN match belongs to everyone in it and has no pause,
/// so its clock runs on for the others.
fn stop_the_clock(sim: &mut SimResource, scene: &mut MenuScene) {
    if matches!(sim.active_net, NetMode::Offline) && !sim.paused {
        sim.paused = true;
        scene.stopped_the_clock = true;
    }
}

/// Everything on the battlefield that is drawn from the running match and comes back from it.
type MatchVisual = Or<(
    With<SquadVisual>,
    With<BuildingVisual>,
    With<FieldDefenseVisual>,
    With<SmokeVisual>,
    With<OverheadHealthBarUi>,
    With<TickerUi>,
    With<BattlefieldCorpse>,
    Or<(With<CrushingProp>, With<crate::falling_trees::FallingTree>)>,
    With<DebrisChunk>,
    With<CombatVfxParticle>,
    With<VolumetricPuff>,
    Or<(With<ExplosionFxSprite>, With<crate::armor_strike_fx::ArmorFx>)>,
)>;

/// Follow the lobby: when it opens over a match, stop the match and take its visuals off the
/// field; while it is open, only the menu's camera draws. Settles the [`SceneScale`] too. Runs after a launch had its chance
/// to close the lobby, so a new match's first frame is already in 3D.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_menu_scene(
    mut commands: Commands,
    mut lobby: ResMut<LobbyState>,
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    mut corpses: ResMut<CorpseTracker>,
    mut scene: ResMut<MenuScene>,
    visuals: Query<Entity, MatchVisual>,
    (options, scale): (Option<Res<lobby::GameOptions>>, Option<ResMut<SceneScale>>),
    mut cameras: Query<
        (Entity, &mut Camera, Has<MenuCamera>, Has<IsDefaultUiCamera>),
        Or<(With<RtsCamera>, With<MenuCamera>)>,
    >,
) {
    let menu = lobby.hides_the_battlefield();
    let before = scene.shown.replace(menu);
    if menu && before == Some(false) {
        stop_the_clock(&mut sim, &mut scene);
        // Resume Match goes back to a match of one's own that nobody has won yet.
        let replay = std::mem::take(&mut scene.was_replay);
        lobby.match_behind = !replay && matches!(sim.active_net, NetMode::Offline) && sim.world.winner_team.is_none();
        for visual in &visuals {
            if let Ok(mut entity) = commands.get_entity(visual) {
                entity.despawn();
            }
        }
        corpses.prev_squads.clear();
        corpses.spawned_corpses.clear();
        ctrl.selected.clear();
        ctrl.selected_building = None;
        ctrl.selected_defense = None;
        ctrl.mode = PlacementMode::Normal;
        ctrl.show_tactical_map = false;
    } else if !menu && std::mem::take(&mut scene.stopped_the_clock) {
        sim.paused = false;
    }
    // Without a menu camera (a tool's bare scene) the battlefield's keeps the interface.
    if !cameras.iter().any(|(_, _, menu_camera, _)| menu_camera) {
        return;
    }
    let apart = scale.is_some_and(|mut scale| {
        scale.set_if_neq(SceneScale(options.map_or(1.0, |o| crate::render_scale::nearest(o.render_scale))));
        scale.apart()
    });
    for (entity, mut camera, menu_camera, has_ui) in &mut cameras {
        let awake = menu_camera == menu || (menu_camera && apart);
        let holds_ui = menu_camera == (menu || apart);
        if camera.is_active != awake {
            camera.is_active = awake;
        }
        if holds_ui && !has_ui {
            commands.entity(entity).insert(IsDefaultUiCamera);
        } else if !holds_ui && has_ui {
            commands.entity(entity).remove::<IsDefaultUiCamera>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::m31_lane_c_hud_tests::sim_resource;

    struct Stage {
        world: World,
        frame: Schedule,
        field_camera: Entity,
        menu_camera: Entity,
    }

    impl Stage {
        fn new(lobby_open: bool) -> Self {
            let mut world = World::new();
            let mut lobby = LobbyState::new(Vec::new(), "menu_scene_test", false);
            lobby.open = lobby_open;
            world.insert_resource(lobby);
            world.insert_resource(sim_resource(crate::attack_stance::tests::world()));
            world.init_resource::<crate::PauseMenuState>();
            world.init_resource::<crate::PostgameState>();
            world.init_resource::<lobby::ReplayPlaybackState>();
            world.init_resource::<crate::ReplayRecorder>();
            world.init_resource::<crate::ReplaySnapshotCache>();
            world.init_resource::<PlayerControlState>();
            world.init_resource::<CorpseTracker>();
            world.init_resource::<MenuScene>();
            let eye = RtsCamera {
                focus: Vec3::ZERO,
                distance: 40.0,
                yaw: 0.0,
                pitch: 0.9,
                bounds_half_x: 100.0,
                bounds_half_z: 100.0,
                base_elevation: 0.0,
            };
            let field_camera = world.spawn((Camera3d::default(), IsDefaultUiCamera, eye)).id();
            let menu_camera = world.spawn(menu_camera()).id();
            let mut frame = Schedule::default();
            frame.add_systems((return_to_menu, sync_menu_scene).chain());
            Self { world, frame, field_camera, menu_camera }
        }

        fn run(&mut self) {
            self.frame.run(&mut self.world);
        }

        fn sim(&mut self) -> Mut<'_, SimResource> {
            self.world.resource_mut::<SimResource>()
        }

        /// (3D camera draws, menu camera draws), and the interface is always on the one awake.
        fn cameras(&mut self) -> (bool, bool) {
            let awake = |e: Entity, w: &World| w.get::<Camera>(e).unwrap().is_active;
            let (field, menu) = (awake(self.field_camera, &self.world), awake(self.menu_camera, &self.world));
            let mut ui = self.world.query_filtered::<(Entity, &Camera), With<IsDefaultUiCamera>>();
            let (holder, camera) = ui.single(&self.world).unwrap();
            assert!(camera.is_active, "the interface is on a camera that draws");
            assert_eq!(holder, if field { self.field_camera } else { self.menu_camera });
            (field, menu)
        }
    }

    /// Below full render scale the menus' camera stays awake in a match, holding the interface
    /// over the battlefield's picture. A menu still puts the battlefield's to sleep.
    #[test]
    fn the_interface_is_on_the_window_while_the_battlefield_is_drawn_small() {
        let mut stage = Stage::new(false);
        stage.world.init_resource::<SceneScale>();
        let holder = |stage: &mut Stage| {
            let mut ui = stage.world.query_filtered::<Entity, With<IsDefaultUiCamera>>();
            ui.single(&stage.world).unwrap()
        };
        let awake = |stage: &Stage| [stage.field_camera, stage.menu_camera].map(|e| stage.world.get::<Camera>(e).unwrap().is_active);
        for (scale, menu_open, want) in [
            (1.0, false, [true, false]),
            (0.7, false, [true, true]),
            (0.7, true, [false, true]),
            (0.7, false, [true, true]),
            (1.0, false, [true, false]),
        ] {
            stage.world.insert_resource(lobby::GameOptions { render_scale: scale, ..default() });
            stage.world.resource_mut::<LobbyState>().open = menu_open;
            stage.run();
            assert_eq!(awake(&stage), want, "{scale} {menu_open}");
            let on_window = if want[1] { stage.menu_camera } else { stage.field_camera };
            assert_eq!(holder(&mut stage), on_window, "{scale} {menu_open}");
            assert_eq!(stage.world.resource::<SceneScale>().0, scale);
        }
        let order = |e: Entity| stage.world.get::<Camera>(e).unwrap().order;
        assert!(order(stage.menu_camera) > order(stage.field_camera), "the picture is drawn before it is shown");
    }

    #[test]
    fn quitting_to_the_lobby_stops_the_match_and_the_3d_camera_until_the_next_launch() {
        type Quit = fn(&mut World);
        let ways: [Quit; 2] = [
            |w| w.resource_mut::<crate::PauseMenuState>().quit_to_lobby_requested = true,
            |w| w.resource_mut::<crate::PostgameState>().quit_to_lobby = true,
        ];
        for quit in ways {
            let mut stage = Stage::new(false);
            stage.run();
            assert_eq!(stage.cameras(), (true, false));
            assert!(!stage.sim().paused);
            let spark = stage
                .world
                .spawn(CombatVfxParticle {
                    vel: Vec3::Y,
                    age: 0.0,
                    max_age: 9.0,
                    start_scale: 1.0,
                    end_scale: 1.0,
                    gravity: 0.0,
                    spin: 0.0,
                })
                .id();
            let sign = stage.world.spawn(crate::MapScopedEntity).id();

            quit(&mut stage.world);
            stage.run();
            assert!(stage.sim().paused, "the match stands still behind the menu");
            assert!(stage.world.resource::<LobbyState>().open);
            assert_eq!(stage.cameras(), (false, true));
            assert!(stage.world.get_entity(spark).is_err(), "nothing is left in the air");
            assert!(stage.world.get_entity(sign).is_ok(), "the map waits for the next launch");
            // The request is spent: the menu stays as it is.
            stage.run();
            assert_eq!(stage.cameras(), (false, true));

            // A launch closes the lobby with a running world.
            stage.sim().paused = false;
            stage.world.resource_mut::<LobbyState>().open = false;
            stage.run();
            assert_eq!(stage.cameras(), (true, false));
            assert!(!stage.sim().paused);
        }
    }

    #[test]
    fn resume_match_starts_the_clock_the_menu_stopped_and_no_other() {
        let mut stage = Stage::new(false);
        stage.run();
        stage.world.resource_mut::<LobbyState>().open = true;
        stage.run();
        assert!(stage.sim().paused, "however the lobby came to open");
        stage.world.resource_mut::<LobbyState>().open = false;
        stage.run();
        assert!(!stage.sim().paused);
        // A match the player had paused comes back paused.
        stage.sim().paused = true;
        stage.world.resource_mut::<LobbyState>().open = true;
        stage.run();
        stage.world.resource_mut::<LobbyState>().open = false;
        stage.run();
        assert!(stage.sim().paused);
    }

    #[test]
    fn the_program_opens_on_a_menu_without_drawing_the_battlefield() {
        let mut stage = Stage::new(true);
        stage.run();
        assert_eq!(stage.cameras(), (false, true));
    }
}
