use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};
use bevy::input::ButtonState;
use bevy::window::VideoMode;

use super::*;
use crate::input::PlayerControlState;
use crate::lobby::TEST_OPTIONS_PATH;
use crate::minimap::cleanup_closed_second_monitor_tacmap;

fn screen(name: &str, at: (i32, i32), size: (i32, i32), scale: f32, primary: bool) -> Screen {
    Screen { name: Some(name.into()), at: at.into(), size: size.into(), scale, primary }
}

/// The primary monitor on the right of a second one, which so has negative coordinates.
fn two() -> Vec<Screen> {
    vec![screen("A", (0, 0), (1920, 1080), 1.0, true), screen("B", (-2560, -200), (2560, 1440), 1.0, false)]
}

fn windowed(on: (i32, i32)) -> Game {
    Game { on: Some(on.into()), covers: false }
}

fn full(on: (i32, i32)) -> Game {
    Game { on: Some(on.into()), covers: true }
}

fn place(monitor: &str, monitor_at: (i32, i32), corner: (i32, i32)) -> MapWindowPlace {
    MapWindowPlace {
        monitor: Some(monitor.into()),
        monitor_at: Some(monitor_at),
        corner: Some(corner),
        size: (700.0, 740.0),
        maximized: false,
    }
}

/// The whole frame is on the monitor it was opened on.
fn inside(screens: &[Screen], o: &Opening) -> bool {
    let (Some(corner), Some(i)) = (o.corner, o.screen) else { return false };
    let far = corner + ((o.size + FRAME) * screens[i].scale).as_ivec2();
    screens[i].holds(corner) && far.cmple(screens[i].at + screens[i].size).all()
}

#[test]
fn it_opens_on_the_monitor_without_the_game() {
    let screens = two();
    for game in [windowed((900, 500)), full((900, 500)), Game { on: None, covers: true }] {
        let o = opening(&screens, game, None, true);
        assert_eq!(o.screen, Some(1), "{game:?}");
        assert!(inside(&screens, &o) && o.corner.unwrap().x < 0, "{o:?}");
        assert_eq!((o.size, o.maximized), (FIRST_SIZE, false));
    }
    // The game itself stands on the second one.
    let o = opening(&screens, full((-1200, 400)), None, true);
    assert_eq!(o.screen, Some(0));
    assert!(inside(&screens, &o), "{o:?}");
}

#[test]
fn with_one_monitor_it_opens_over_the_game() {
    let screens = &two()[..1];
    for game in [windowed((900, 500)), full((900, 500)), Game { on: None, covers: true }] {
        let o = opening(screens, game, None, true);
        assert_eq!(o.screen, Some(0));
        assert!(inside(screens, &o), "{o:?}");
        assert_eq!(over_the_game(screens, game, Some(IVec2::new(900, 500))), game.covers);
    }
    // Before any monitor is known the system chooses.
    let o = opening(&[], full((0, 0)), None, true);
    assert_eq!((o.corner, o.screen, o.size), (None, None, FIRST_SIZE));
}

#[test]
fn it_fits_a_monitor_with_another_scale() {
    // 4K at 200 % and a small one at 100 %.
    let mut screens = two();
    (screens[1].size, screens[1].scale) = (IVec2::new(3840, 2160), 2.0);
    let o = opening(&screens, full((900, 500)), None, true);
    assert_eq!(o.size, FIRST_SIZE, "the same size to the eye");
    assert!(inside(&screens, &o), "{o:?}");
    // At 200 % there is room for 640 logical pixels.
    screens[1].size = IVec2::new(2560, 1280);
    let o = opening(&screens, full((900, 500)), None, true);
    assert!(inside(&screens, &o) && o.size.y < 640.0, "{o:?}");
}

#[test]
fn it_comes_back_where_it_was_left() {
    let screens = two();
    let saved = place("B", (-2560, -200), (-2000, 100));
    let o = opening(&screens, full((900, 500)), Some(&saved), true);
    assert_eq!((o.corner, o.screen, o.size), (Some(IVec2::new(-2000, 100)), Some(1), Vec2::new(700.0, 740.0)));
    let o = opening(&screens, full((900, 500)), Some(&MapWindowPlace { maximized: true, ..saved.clone() }), true);
    assert!(o.maximized && o.screen == Some(1));
    // Beside the windowed game on its own monitor, if that is where the player had it.
    let beside = place("A", (0, 0), (1000, 20));
    assert_eq!(opening(&screens, windowed((400, 500)), Some(&beside), true).corner, Some(IVec2::new(1000, 20)));
    // A full screen would be hidden under it: the free monitor, in the size it had.
    let o = opening(&screens, full((400, 500)), Some(&beside), true);
    assert_eq!((o.screen, o.size), (Some(1), Vec2::new(700.0, 740.0)));
    // Unless there is no other.
    assert_eq!(opening(&screens[..1], full((400, 500)), Some(&beside), true).corner, Some(IVec2::new(1000, 20)));
}

#[test]
fn a_stale_place_never_puts_it_out_of_sight() {
    let screens = two();
    let game = full((900, 500));
    // The monitor was moved to the other side: the same spot on it.
    let moved = vec![screens[0].clone(), screen("B", (1920, 0), (2560, 1440), 1.0, false)];
    let o = opening(&moved, game, Some(&place("B", (-2560, -200), (-2000, 100))), true);
    assert_eq!(o.corner, Some(IVec2::new(1920 + 560, 300)));
    // It is gone.
    let gone = opening(&screens, game, Some(&place("C", (1920, 0), (2500, 300))), true);
    assert!(gone.screen == Some(1) && inside(&screens, &gone), "{gone:?}");
    // It has fewer pixels now, or the file was edited by hand.
    for corner in [(-10, 1100), (90_000, 90_000), (-32_000, -32_000), (i32::MIN / 4, i32::MAX / 4)] {
        let o = opening(&screens, game, Some(&place("B", (-2560, -200), corner)), true);
        assert!(inside(&screens, &o), "{corner:?}: {o:?}");
    }
    for size in [(0.0, 0.0), (f32::NAN, 500.0), (-5.0, 9.0e9), (9.0e9, 9.0e9)] {
        let o = opening(&screens, game, Some(&MapWindowPlace { size, ..place("B", (-2560, -200), (-2000, 100)) }), true);
        assert!(inside(&screens, &o), "{size:?}: {o:?}");
    }
}

/// Of two monitors of one name it is the one that stands where it did.
#[test]
fn monitors_of_one_name_are_told_apart_by_their_place() {
    let screens = [
        screen("A", (0, 0), (1920, 1080), 1.0, true),
        screen("X", (1920, 0), (1920, 1080), 1.0, false),
        screen("X", (3840, 0), (1920, 1080), 1.0, false),
    ];
    let o = opening(&screens, full((900, 500)), Some(&place("X", (3840, 0), (4000, 50))), true);
    assert_eq!((o.screen, o.corner), (Some(2), Some(IVec2::new(4000, 50))));
    // Without names at all, by its place alone.
    let nameless: Vec<Screen> = screens.iter().map(|s| Screen { name: None, ..s.clone() }).collect();
    let saved = MapWindowPlace { monitor: None, ..place("", (3840, 0), (4000, 50)) };
    assert_eq!(opening(&nameless, full((900, 500)), Some(&saved), true).screen, Some(2));
}

/// Wayland: neither asked for nor kept, the size is.
#[test]
fn without_positions_only_the_size_is_kept() {
    let screens = two();
    let seen = Seen { corner: None, size: Vec2::new(900.0, 600.0), scale: 1.5, maximized: false };
    let kept = noted(&screens, None, seen).expect("a size");
    assert_eq!(kept, MapWindowPlace { size: (900.0, 600.0), ..default() });
    let big = noted(&screens, Some(&kept), Seen { size: Vec2::new(2000.0, 1100.0), maximized: true, ..seen }).unwrap();
    assert_eq!((big.size, big.maximized, big.corner), ((900.0, 600.0), true, None));
    let o = opening(&screens, full((900, 500)), Some(&big), false);
    assert_eq!((o.corner, o.size, o.maximized), (None, Vec2::new(900.0, 600.0), true));
    // A place that an X11 session left in the file is not asked for either.
    assert_eq!(opening(&screens, full((900, 500)), Some(&place("B", (-2560, -200), (-2000, 100))), false).corner, None);
}

#[test]
fn what_is_kept_is_where_the_player_put_it() {
    let screens = two();
    let (size, scale) = (Vec2::new(700.0, 740.0), 1.0);
    let at = |x: i32, y: i32| Seen { corner: Some(IVec2::new(x, y)), size, scale, maximized: false };
    let left = noted(&screens, None, at(-2000, 100)).unwrap();
    assert_eq!(left, place("B", (-2560, -200), (-2000, 100)));
    // Minimised on Windows, or not laid out yet.
    assert_eq!(noted(&screens, Some(&left), at(-32_000, -32_000)), Some(left.clone()));
    assert_eq!(noted(&screens, Some(&left), Seen { size: Vec2::ZERO, ..at(10, 10) }), Some(left.clone()));
    // Maximised: it goes back to where it was.
    let big = |x: i32, y: i32| Seen { size: Vec2::new(1900.0, 1040.0), maximized: true, ..at(x, y) };
    let max = noted(&screens, Some(&left), big(-2560, -200)).unwrap();
    assert_eq!(max, MapWindowPlace { maximized: true, ..left.clone() });
    // Maximised on the other one: there, in the size it had.
    let other = noted(&screens, Some(&left), big(-8, -8)).unwrap();
    assert_eq!((other.monitor.as_deref(), other.size, other.maximized), (Some("A"), (700.0, 740.0), true));
    assert_eq!(opening(&screens, windowed((-500, 0)), Some(&other), true).screen, Some(0));
}

#[test]
fn it_stays_on_top_only_over_a_full_screen_game() {
    let screens = two();
    let (on_a, on_b) = (Some(IVec2::new(500, 500)), Some(IVec2::new(-500, 500)));
    assert!(over_the_game(&screens, full((900, 500)), on_a));
    assert!(!over_the_game(&screens, full((900, 500)), on_b));
    assert!(!over_the_game(&screens, windowed((900, 500)), on_a));
    assert!(!over_the_game(&screens, full((900, 500)), None), "nobody knows where it is");
}

#[test]
fn an_outing_is_one_from_the_search_to_the_end_of_the_match() {
    let mut o = Outing::default();
    // Search, found with a moment of nothing, loading, match.
    assert!(!o.starts(false, false, 1.0));
    assert!(o.starts(true, false, 1.0));
    assert!(!o.starts(true, false, 60.0));
    assert!(!o.starts(false, false, 1.0) && !o.starts(false, false, 1.0));
    assert!(!o.starts(true, false, 1.0) && !o.starts(true, true, 1.0));
    // The match ends, and at once the next search begins.
    assert!(!o.starts(false, false, 0.1));
    assert!(o.starts(true, false, 0.1), "the next one");
    // Called off, and searched again after a while.
    for _ in 0..6 {
        assert!(!o.starts(false, false, 1.0));
    }
    assert!(o.starts(true, false, 1.0));
    // A match nobody searched for.
    let mut o = Outing::default();
    assert!(o.starts(true, true, 1.0));
}

/// The window's own system with a game window, monitors and a saved-options file.
struct Desktop {
    app: App,
    dir: std::path::PathBuf,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        TEST_OPTIONS_PATH.set(None);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn monitor(s: &Screen) -> Monitor {
    let size = s.size.as_uvec2();
    Monitor {
        name: s.name.clone(),
        physical_width: size.x,
        physical_height: size.y,
        physical_position: s.at,
        refresh_rate_millihertz: None,
        scale_factor: f64::from(s.scale),
        video_modes: vec![VideoMode { physical_size: size, bit_depth: 32, refresh_rate_millihertz: 60_000 }],
    }
}

impl Desktop {
    fn new(tag: &str, screens: &[Screen], mode: WindowMode, auto: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("poz2-second-map-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        TEST_OPTIONS_PATH.set(Some(dir.join("options.json")));
        let mut app = App::new();
        let map = crate::fog::tests::flat_map();
        let mut images = Assets::<Image>::default();
        let mm = crate::minimap::init_minimap_state(&map, None, 256, &mut images);
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<SecondMap>()
            .init_resource::<PlayerControlState>()
            .init_resource::<OnlineState>()
            .insert_resource(images)
            .insert_resource(mm)
            .insert_resource(GameOptions { auto_second_map: auto, ..GameOptions::load_or_default() })
            .insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(250)))
            .add_systems(Update, (run_second_monitor_window, cleanup_closed_second_monitor_tacmap).chain())
            .add_systems(Last, keep_place_on_exit);
        // The options file of a test belongs to its thread.
        for label in [Update.intern(), Last.intern()] {
            app.edit_schedule(label, |schedule| {
                schedule.set_executor(SingleThreadedExecutor::new());
            });
        }
        for s in screens {
            let id = app.world_mut().spawn(monitor(s)).id();
            if s.primary {
                app.world_mut().entity_mut(id).insert(PrimaryMonitor);
            }
        }
        let resolution = WindowResolution::new(1920, 1080);
        let position = WindowPosition::At(IVec2::ZERO);
        app.world_mut().spawn((Window { mode, resolution, position, ..default() }, PrimaryWindow));
        let mut desk = Self { app, dir };
        desk.frames(1);
        desk
    }

    /// A quarter of a second each.
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.app.update();
            self.app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        }
    }

    fn f9(&mut self) {
        self.app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::F9);
        self.frames(1);
        self.app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::F9);
        self.frames(1);
    }

    fn map(&mut self) -> Option<Mut<'_, Window>> {
        let mut maps = self.app.world_mut().query_filtered::<&mut Window, With<SecondMonitorTacMapWindow>>();
        maps.single_mut(self.app.world_mut()).ok()
    }

    fn close_by_title_bar(&mut self) {
        let mut maps = self.app.world_mut().query_filtered::<Entity, With<SecondMonitorTacMapWindow>>();
        let id = maps.single(self.app.world()).unwrap();
        self.app.world_mut().despawn(id);
        self.frames(1);
    }

    fn lobby(&mut self, open: bool, loading_visible: bool) {
        let mut lobby = self.app.world_mut().resource_mut::<LobbyState>();
        (lobby.open, lobby.loading_visible) = (open, loading_visible);
        self.frames(1);
    }

    fn search(&mut self, on: bool) {
        self.app.world_mut().resource_mut::<OnlineState>().am_since = on.then(std::time::Instant::now);
        self.frames(1);
    }

    fn standby(&mut self) -> Option<String> {
        let world = self.app.world_mut();
        let shown = world.query_filtered::<&Node, With<StandbyPanel>>().single(world).unwrap().display == Display::Flex;
        let line = world.query_filtered::<&Text, With<StandbyLine>>().single(world).unwrap().0.clone();
        shown.then_some(line)
    }

    fn saved(&self) -> Option<MapWindowPlace> {
        GameOptions::load_from(&self.dir.join("options.json")).second_map_place
    }
}

const BORDERLESS: WindowMode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);

#[test]
fn it_opens_with_the_search_and_stays_for_the_next_match() {
    let mut d = Desktop::new("auto", &two(), BORDERLESS, true);
    assert!(d.map().is_none(), "nothing to open for in the menu");
    d.search(true);
    assert!(d.map().is_some(), "with the search");
    d.frames(2);
    assert_eq!(d.standby().as_deref(), Some("Searching for a match"));
    assert!(!d.app.world().resource::<SecondMap>().live);
    assert_eq!(d.map().unwrap().title, STANDBY_TITLE);
    d.search(false);
    d.lobby(true, true);
    d.frames(1);
    assert_eq!(d.standby().as_deref(), Some("Loading the match"));
    d.lobby(false, false);
    d.frames(1);
    assert_eq!(d.standby(), None, "the map");
    assert!(d.app.world().resource::<SecondMap>().live);
    assert_eq!(d.map().unwrap().title, LIVE_TITLE);
    // Back in the menu it waits, however long.
    d.lobby(true, false);
    d.frames(40);
    assert_eq!(d.standby().as_deref(), Some("Waiting for the next match"));
    assert!(!d.app.world().resource::<SecondMap>().live);
}

#[test]
fn closed_by_hand_it_stays_closed_until_the_next_outing() {
    for title_bar in [false, true] {
        let mut d = Desktop::new(&format!("closed{title_bar}"), &two(), BORDERLESS, true);
        d.search(true);
        d.frames(1);
        if title_bar { d.close_by_title_bar() } else { d.f9() }
        assert!(d.map().is_none());
        d.search(false);
        d.lobby(true, true);
        d.lobby(false, false);
        d.frames(10);
        assert!(d.map().is_none(), "not again for the same match");
        let world = d.app.world_mut();
        assert_eq!(world.query_filtered::<(), With<SecondMonitorTacMapRoot>>().iter(world).count(), 0);
        assert_eq!(world.query_filtered::<(), With<SecondMonitorTacMapCamera>>().iter(world).count(), 0);
        d.lobby(true, false);
        d.search(true);
        assert!(d.map().is_some(), "for the next one");
    }
}

#[test]
fn it_opens_by_itself_only_when_asked_to() {
    let mut d = Desktop::new("off", &two(), BORDERLESS, false);
    d.search(true);
    d.lobby(false, false);
    d.frames(3);
    assert!(d.map().is_none());
    d.f9();
    assert!(d.map().is_some());
    d.f9();
    assert!(d.map().is_none());
}

/// Moved, resized and closed: the next one opens there, and so it does after the game's restart.
#[test]
fn the_place_goes_to_the_options_file_and_back() {
    let mut d = Desktop::new("kept", &two(), BORDERLESS, false);
    d.f9();
    assert!(matches!(d.map().unwrap().position, WindowPosition::At(at) if at.x < 0), "on the free monitor");
    d.frames(12);
    assert_eq!(d.saved(), None, "the player has not touched it");
    let mut map = d.map().unwrap();
    map.position.set(IVec2::new(-1500, 50));
    map.resolution.set(640.0, 700.0);
    d.frames(1);
    assert_eq!(d.saved(), None, "not with every pixel of a drag");
    d.frames(6);
    let there = MapWindowPlace { size: (640.0, 700.0), ..place("B", (-2560, -200), (-1500, 50)) };
    assert_eq!(d.saved(), Some(there.clone()));
    // At once when it closes.
    d.map().unwrap().position.set(IVec2::new(-1600, 60));
    d.frames(1);
    d.close_by_title_bar();
    assert_eq!(d.saved().unwrap().corner, Some((-1600, 60)));
    d.f9();
    let map = d.map().unwrap();
    assert_eq!((map.position, map.size()), (WindowPosition::At(IVec2::new(-1600, 60)), Vec2::new(640.0, 700.0)));
    // And with the game.
    d.frames(6);
    d.map().unwrap().position.set(IVec2::new(-1700, 70));
    d.frames(1);
    d.app.world_mut().write_message(AppExit::Success);
    d.frames(1);
    assert_eq!(d.saved().unwrap().corner, Some((-1700, 70)));
}

/// One monitor and a full-screen game: over the game, and out of exclusive full screen.
#[test]
fn over_a_full_screen_game_it_can_be_seen() {
    let exclusive = WindowMode::Fullscreen(MonitorSelection::Primary, VideoModeSelection::Current);
    let game = |d: &mut Desktop| {
        let world = d.app.world_mut();
        world.query_filtered::<&Window, With<PrimaryWindow>>().single(world).unwrap().mode
    };
    let mut d = Desktop::new("one", &two()[..1], exclusive, false);
    d.f9();
    d.frames(1);
    assert_eq!(d.map().unwrap().window_level, WindowLevel::AlwaysOnTop);
    assert_eq!(game(&mut d), BORDERLESS);
    // With a monitor of its own neither is needed.
    let mut d = Desktop::new("other", &two(), exclusive, false);
    d.f9();
    d.frames(1);
    assert_eq!(d.map().unwrap().window_level, WindowLevel::Normal);
    assert_eq!(game(&mut d), exclusive);
    // Until the player drags it over the game.
    d.map().unwrap().position.set(IVec2::new(300, 100));
    d.frames(1);
    assert_eq!(d.map().unwrap().window_level, WindowLevel::AlwaysOnTop);
    assert_eq!(game(&mut d), BORDERLESS);
}

/// An `options.json` from before this, and one with only half of a place.
#[test]
fn older_option_files_still_load() {
    let o: GameOptions = serde_json::from_str(r#"{"auto_second_map": true}"#).unwrap();
    assert_eq!((o.auto_second_map, o.second_map_place), (true, None));
    let o: GameOptions = serde_json::from_str(r#"{"second_map_place": {"maximized": true}}"#).unwrap();
    let place = o.second_map_place.clone().expect("a place");
    assert!(place.maximized && place.corner.is_none());
    let opened = opening(&two(), full((900, 500)), Some(&place), true);
    assert!(opened.screen == Some(1) && opened.size == FIRST_SIZE && opened.maximized);
    // Resetting the options is no reason to lose it.
    let mut o = o;
    o.reset();
    assert_eq!(o.second_map_place, Some(place));
}

/// `[F9]` as the keyboard sends it, for an app with Bevy's own input.
pub(crate) fn tap_f9(app: &mut App) {
    use bevy::input::keyboard::{Key, KeyboardInput};
    let window = crate::ui_chrome_tests::with::<PrimaryWindow>(app)[0];
    for state in [ButtonState::Pressed, ButtonState::Released] {
        let (key_code, logical_key) = (KeyCode::F9, Key::F9);
        app.world_mut().write_message(KeyboardInput { text: None, key_code, logical_key, state, repeat: false, window });
        app.update();
    }
}

/// The whole window as laid out, small and large: the mouse on its map moves the camera and
/// picks a unit during a match, and does nothing while the standby panel covers it.
#[test]
fn the_mouse_works_on_the_laid_out_map_only_in_a_match() {
    use crate::camera::RtsCamera;
    use crate::input::m44_lane_b_input_tests::squad_at;
    use crate::lobby::loadout_drag::tests::mouse;
    use crate::minimap::{SecondMonitorTacMapImage, handle_second_monitor_tacmap};
    use crate::ui_chrome_tests::{ui_app, with};
    for size in [Vec2::new(420.0, 520.0), FIRST_SIZE, Vec2::new(1900.0, 1000.0)] {
        let mut app = ui_app(1920.0, 1080.0);
        let mut world = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        world.squads.clear();
        world.buildings.clear();
        let own = squad_at(&mut world, 0, poz2_sim::SquadRole::LineInfantry, 40.0, 20.0);
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let mm = crate::minimap::init_minimap_state(world.map(), None, 256, &mut images);
        let sim = crate::m21_render_clarity_tests::sim_with(world, crate::FogPov::Team0Blue);
        app.init_resource::<SecondMap>()
            .init_resource::<PlayerControlState>()
            .add_message::<crate::audio::GameSfx>()
            .insert_resource(mm)
            .insert_resource(sim)
            .insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .add_systems(
                Update,
                (
                    run_second_monitor_window,
                    handle_second_monitor_tacmap,
                    crate::second_monitor_hud::fit_second_monitor_map,
                )
                    .chain(),
            );
        app.world_mut().spawn(RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.0,
            pitch: 1.0,
            bounds_half_x: 128.0,
            bounds_half_z: 128.0,
            base_elevation: 0.0,
        });
        tap_f9(&mut app);
        let window = with::<SecondMonitorTacMapWindow>(&mut app)[0];
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(size.x, size.y);
        app.world_mut().write_message(bevy::window::WindowResized { window, width: size.x, height: size.y });
        (0..4).for_each(|_| app.update());
        // Where 256 m of map lie in the window.
        let map = with::<SecondMonitorTacMapImage>(&mut app)[0];
        let spot = |app: &App, x: f32, z: f32| {
            let node = app.world().get::<ComputedNode>(map).unwrap();
            let at = app.world().get::<UiGlobalTransform>(map).unwrap();
            assert!(node.size().x > 200.0, "{size}: {}", node.size());
            at.translation * node.inverse_scale_factor().recip() + Vec2::new(x, z) / 256.0 * node.size()
        };
        let click = |app: &mut App, x: f32, z: f32| {
            let at = spot(app, x, z);
            app.world_mut().get_mut::<Window>(window).unwrap().set_physical_cursor_position(Some(at.as_dvec2()));
            mouse(app, MouseButton::Left, ButtonState::Pressed);
            mouse(app, MouseButton::Left, ButtonState::Released);
            let focus = app.world_mut().query::<&RtsCamera>().single(app.world()).unwrap().focus;
            let drag = app.world_mut().resource_mut::<PlayerControlState>().map_drag.take();
            (focus, drag.map(|d| d.does))
        };
        let covered = with::<StandbyPanel>(&mut app)[0];
        assert!(app.world().get::<ComputedNode>(covered).unwrap().size().cmpge(size - 1.0).all(), "{size}: all of it");
        assert_eq!(click(&mut app, -60.0, 30.0), (Vec3::ZERO, None), "{size}: nothing to look at yet");
        app.world_mut().resource_mut::<LobbyState>().open = false;
        (0..3).for_each(|_| app.update());
        assert_eq!(app.world().get::<ComputedNode>(covered).unwrap().size(), Vec2::ZERO);
        let (focus, does) = click(&mut app, -60.0, 30.0);
        assert!((focus - Vec3::new(-60.0, focus.y, 30.0)).length() < 1.5, "{size}: {focus}");
        assert_eq!(does, Some(crate::tactical_map_orders::DragDoes::Look));
        let (now, does) = click(&mut app, 40.5, 20.0);
        assert_eq!((now, does), (focus, Some(crate::tactical_map_orders::DragDoes::Pick)), "{size}: squad {own}");
    }
}
