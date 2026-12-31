//! The count before a match, frame by frame.
use super::*;
use crate::lobby::OptionsRow;
use crate::ui_chrome_tests::{rect_of, ui_app, with};
use poz2_sim::{SimCommand, SquadRole};

const FRAME: Duration = Duration::from_millis(50);

#[derive(Resource, Default)]
struct Heard(Vec<&'static str>);

fn listen(mut events: MessageReader<GameSfx>, mut heard: ResMut<Heard>) {
    heard.0.extend(events.read().map(|sfx| match sfx {
        GameSfx::CountdownTick(3) => "three",
        GameSfx::CountdownTick(2) => "two",
        GameSfx::CountdownTick(1) => "one",
        GameSfx::BattleCommences => "start",
        _ => "other",
    }));
}

/// A match on `net` with the client's own `step_simulation`, its opening armed for `clock`.
fn opening_app(net: NetMode, clock: Clock) -> App {
    let world = crate::m20_replay_tests::flat_world(29);
    let mut app = crate::net_status::tests::match_app(world, 0, net);
    // The order lock belongs to the thread: every system runs on this one.
    app.edit_schedule(Update, |schedule| {
        schedule.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
    });
    app.init_resource::<Time<Real>>().init_resource::<Heard>().add_message::<GameSfx>();
    app.add_plugins(MatchOpeningPlugin).add_systems(Update, listen.after(run_opening));
    app.world_mut().resource_mut::<MatchOpening>().arm(clock);
    app
}

fn frame(app: &mut App, took: Duration) {
    app.world_mut().resource_mut::<Time<Real>>().update_with_duration(took);
    app.world_mut().resource_mut::<Time>().advance_by(took);
    app.update();
}

fn run_for(app: &mut App, secs: f32) {
    for _ in 0..(secs / FRAME.as_secs_f32()).round() as u32 {
        frame(app, FRAME);
    }
}

fn tick(app: &App) -> u64 {
    app.world().resource::<SimResource>().world.tick
}

fn line(app: &mut App) -> Option<String> {
    app.world_mut().query_filtered::<&Text, With<OpeningLine>>().iter(app.world()).next().map(|t| t.0.clone())
}

/// Three seconds of 3, 2, 1 with a pip each, a start that is heard, and nothing left after.
/// The world of a match of one's own takes its first step when the count is over.
#[test]
fn a_local_match_counts_down_and_only_then_begins() {
    let mut app = opening_app(NetMode::Offline, Clock::Own);
    frame(&mut app, FRAME);
    let mut lines = Vec::new();
    for _ in 0..58 {
        frame(&mut app, FRAME);
        assert_eq!(tick(&app), 0, "the world waits for the count");
        lines.extend(line(&mut app));
    }
    lines.dedup();
    assert_eq!(lines, ["3", "2", "1"]);
    assert_eq!(app.world().resource::<Heard>().0, ["three", "two", "one"]);
    run_for(&mut app, 0.5);
    assert_eq!(line(&mut app).as_deref(), Some(COMMENCE_LINE));
    assert!(tick(&app) > 0, "the match runs under the last line");
    assert_eq!(app.world().resource::<Heard>().0, ["three", "two", "one", "start"]);
    run_for(&mut app, 2.0);
    assert_eq!(line(&mut app), None);
    assert!(app.world().resource::<MatchOpening>().0.is_none());
    assert!(with::<OpeningRim>(&mut app).is_empty(), "nothing of it stays on the screen");
}

/// Without an opening the world runs from the first frame.
#[test]
fn a_skipped_opening_holds_nothing() {
    let mut app = opening_app(NetMode::Offline, Clock::Own);
    app.world_mut().resource_mut::<MatchOpening>().skip();
    run_for(&mut app, 1.0);
    assert!(tick(&app) > 0 && !orders_are_locked());
    assert_eq!(line(&mut app), None);
    assert!(app.world().resource::<Heard>().0.is_empty());
}

/// The loading screen is still up: the count waits for it, and so does the world.
#[test]
fn the_count_begins_when_the_battlefield_is_first_seen() {
    let mut app = opening_app(NetMode::Offline, Clock::Own);
    app.world_mut().resource_mut::<LobbyState>().loading_visible = true;
    run_for(&mut app, 5.0);
    assert_eq!((tick(&app), line(&mut app)), (0, None));
    assert!(app.world().resource::<Heard>().0.is_empty());
    app.world_mut().resource_mut::<LobbyState>().loading_visible = false;
    run_for(&mut app, 0.2);
    assert_eq!(line(&mut app).as_deref(), Some("3"));
}

/// Orders wait with the world: a click during the count moves nobody, the next one does.
#[test]
fn hand_orders_are_dropped_until_the_match_begins() {
    let mut app = opening_app(NetMode::Offline, Clock::Own);
    let squad = {
        let mut sim = app.world_mut().resource_mut::<SimResource>();
        sim.world.spawn_squad(0, SquadRole::LineInfantry).unwrap()
    };
    let order = |app: &mut App| {
        let mut sim = app.world_mut().resource_mut::<SimResource>();
        sim.issue_player_commands(&[SimCommand::Move { squad_id: squad, x: 12.0, z: -9.0, facing: None }]);
        let squad = &sim.world.squads[&squad];
        squad.target_pos.is_some() || !squad.waypoints.is_empty()
    };
    assert!(!order(&mut app), "from the launch on");
    run_for(&mut app, 2.0);
    assert!(!order(&mut app), "during the count");
    run_for(&mut app, 1.2);
    assert!(order(&mut app), "the match has begun");
}

/// The ticks of an older session server do not wait, so neither the world nor the orders of its
/// players do. A LAN guest's orders wait as long as its host has sent no tick.
#[test]
fn a_world_somebody_else_clocks_is_never_held_here() {
    for (clock, locked) in [(Clock::Own, true), (Clock::LanHost, true), (Clock::HastySession, false)] {
        let mut app = opening_app(NetMode::Offline, clock);
        // No tick has come yet.
        app.world_mut().resource_mut::<SimResource>().paused = true;
        run_for(&mut app, 0.5);
        assert_eq!(orders_are_locked(), locked, "{clock:?}");
        assert_eq!(app.world().resource::<MatchOpening>().holds_the_world(), clock == Clock::Own, "{clock:?}");
        assert_eq!(line(&mut app).as_deref(), Some("3"), "{clock:?} is shown the count");
        app.world_mut().resource_mut::<SimResource>().world.step();
        frame(&mut app, FRAME);
        assert_eq!(orders_are_locked(), clock == Clock::Own, "{clock:?} after a tick");
        run_for(&mut app, 3.0);
        assert!(!orders_are_locked(), "{clock:?}");
    }
    // Far into the match already: this machine took long to read the map.
    for clock in [Clock::HastySession, Clock::Session] {
        let mut app = opening_app(NetMode::Offline, clock);
        app.world_mut().resource_mut::<SimResource>().world.tick = LATE_TICKS + 1;
        run_for(&mut app, 0.5);
        assert_eq!(line(&mut app), None, "{clock:?}");
    }
}

/// A session of a server that waits: what it says of the first tick is in the bridge.
fn session_app() -> App {
    let mut app = opening_app(NetMode::Offline, Clock::Session);
    app.init_resource::<SessionPeerBridge>();
    app.world_mut().resource_mut::<SimResource>().paused = true;
    app
}

/// #29: a session server's players are told whom the match waits for, count together and give no
/// orders until its first tick.
#[test]
fn a_session_counts_when_its_server_says_so() {
    let mut app = session_app();
    run_for(&mut app, 0.3);
    let faint = |app: &mut App| {
        let mut lines = app.world_mut().query_filtered::<&TextColor, With<OpeningLine>>();
        lines.iter(app.world()).next().map(|color| color.0.alpha())
    };
    assert_eq!((line(&mut app).as_deref(), faint(&mut app)), (Some(WAIT_LINE), Some(0.0)), "not at once");
    run_for(&mut app, 9.0);
    assert_eq!((line(&mut app).as_deref(), faint(&mut app)), (Some(WAIT_LINE), Some(1.0)), "however long it takes");
    assert!(orders_are_locked() && app.world().resource::<Heard>().0.is_empty());
    let due = Instant::now() + Duration::from_secs(3);
    app.world_mut().resource_mut::<SessionPeerBridge>().first_tick_due = Some(due);
    frame(&mut app, FRAME);
    frame(&mut app, FRAME);
    assert_eq!(line(&mut app).as_deref(), Some("3"));
    run_for(&mut app, 2.5);
    assert_eq!(line(&mut app).as_deref(), Some("1"));
    assert!(orders_are_locked());
    // The first tick comes a little before this machine has counted to the end.
    app.world_mut().resource_mut::<SimResource>().world.step();
    frame(&mut app, FRAME);
    frame(&mut app, FRAME);
    assert!(!orders_are_locked());
    assert_eq!(line(&mut app).as_deref(), Some(COMMENCE_LINE));
    assert_eq!(app.world().resource::<Heard>().0, ["three", "two", "one", "start"]);
}

/// Who comes late to the count joins it where the others are, and who comes after it sees the
/// match begin. Without a word from the server the wait ends by itself.
#[test]
fn nobody_is_kept_by_a_session_that_has_begun_or_says_nothing() {
    let mut app = session_app();
    let due = Instant::now() + Duration::from_millis(1_500);
    app.world_mut().resource_mut::<SessionPeerBridge>().first_tick_due = Some(due);
    run_for(&mut app, 0.2);
    assert_eq!(line(&mut app).as_deref(), Some("2"));

    let mut app = session_app();
    app.world_mut().resource_mut::<SimResource>().world.step();
    run_for(&mut app, 0.2);
    assert_eq!(line(&mut app).as_deref(), Some(COMMENCE_LINE));
    assert!(!orders_are_locked());

    let mut app = session_app();
    run_for(&mut app, 1.0);
    let long_ago = Instant::now().checked_sub(WAIT_AT_MOST + Duration::from_secs(1)).expect("the machine is up a while");
    app.world_mut().resource_mut::<MatchOpening>().0.as_mut().unwrap().began = Some(long_ago);
    frame(&mut app, FRAME);
    assert!(app.world().resource::<MatchOpening>().0.is_none() && !orders_are_locked());
}

/// A host makes no tick before its count is over, so its guests' worlds wait as well.
#[test]
fn a_lan_host_sends_its_first_tick_after_the_count() {
    let lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true).lobby;
    let host = poz2_net::NetHost::bind("127.0.0.1:0", lobby).unwrap();
    assert_eq!(Clock::of(&NetMode::Offline, None), Clock::Own);
    assert_eq!(Clock::of(&NetMode::Offline, Some(true)), Clock::Session);
    assert_eq!(Clock::of(&NetMode::Offline, Some(false)), Clock::HastySession);
    let net = NetMode::Host(host);
    assert_eq!(Clock::of(&net, None), Clock::Own);
    let mut app = opening_app(net, Clock::Own);
    run_for(&mut app, 2.9);
    assert_eq!(tick(&app), 0);
    run_for(&mut app, 0.6);
    assert!((1..=6).contains(&tick(&app)), "the held time is not made up for: {}", tick(&app));
}

/// A hitch swallows no number, and slow frames cannot stretch the opening for ever.
#[test]
fn slow_frames_neither_skip_nor_wedge_the_count() {
    let mut app = opening_app(NetMode::Offline, Clock::Own);
    frame(&mut app, FRAME);
    frame(&mut app, Duration::from_secs(30));
    assert_eq!(line(&mut app).as_deref(), Some("3"));
    let long_ago = Instant::now().checked_sub(AT_MOST + Duration::from_secs(1)).expect("the machine is up a while");
    app.world_mut().resource_mut::<MatchOpening>().0.as_mut().unwrap().began = Some(long_ago);
    frame(&mut app, FRAME);
    assert!(app.world().resource::<MatchOpening>().0.is_none() && !orders_are_locked());
}

/// Leaving for the menu during the count ends it.
#[test]
fn the_menu_ends_the_opening() {
    let mut app = opening_app(NetMode::Offline, Clock::Own);
    run_for(&mut app, 1.0);
    app.world_mut().resource_mut::<LobbyState>().open = true;
    frame(&mut app, FRAME);
    frame(&mut app, FRAME);
    assert!(!orders_are_locked() && line(&mut app).is_none());
}

/// The battlefield is grey during the count and wears afterwards the very grade it had, or the
/// one a picture slider asked for in between.
#[test]
fn the_colours_go_and_come_back_exactly() {
    let sky = MapSkyIbl(crate::sky_ibl::SkyIblConfig::langres_default());
    for moved in [false, true] {
        let mut app = opening_app(NetMode::Offline, Clock::Own);
        app.insert_resource(MapSkyIbl(sky.0.clone())).init_resource::<GameOptions>();
        let own = battlefield_grade(&sky, None, Some(app.world().resource::<GameOptions>()));
        let eye = RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.0,
            pitch: 1.0,
            bounds_half_x: 100.0,
            bounds_half_z: 100.0,
            base_elevation: 0.0,
        };
        let camera = app.world_mut().spawn((Camera3d::default(), own.clone(), eye)).id();
        let shown = |app: &App| app.world().get::<ColorGrading>(camera).unwrap().clone();
        run_for(&mut app, 2.0);
        assert_eq!(shown(&app).global.post_saturation, 0.0, "no colour is left");
        assert_eq!(shown(&app).global.exposure, own.global.exposure, "and nothing else changes");
        if moved {
            app.world_mut().resource_mut::<GameOptions>().nudge(OptionsRow::Saturation, 1);
        }
        run_for(&mut app, 1.6);
        let half = shown(&app).global.post_saturation;
        assert!(half > 0.0 && half < own.global.post_saturation, "it fades in: {half}");
        run_for(&mut app, 2.0);
        let want = battlefield_grade(&sky, None, Some(app.world().resource::<GameOptions>()));
        assert_eq!(format!("{:?}", shown(&app)), format!("{want:?}"));
        assert_eq!(format!("{want:?}") == format!("{own:?}"), !moved);
    }
}

/// Both lines stand whole in the middle of the smallest and the largest window.
#[test]
fn the_lines_stand_in_the_middle_of_the_screen() {
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
        for (secs, waited) in [(1.5, None), (COUNT_SECS + 0.5, None), (0.0, Some(2.0))] {
            let mut app = ui_app(w, h);
            app.insert_resource(MatchOpening(Some(Run {
                clock: Clock::Session,
                began: Some(Instant::now()),
                waited,
                secs,
                heard: 4,
            })));
            app.add_systems(Update, draw_opening);
            for _ in 0..4 {
                app.update();
            }
            let line = with::<OpeningLine>(&mut app)[0];
            let rect = rect_of(app.world(), line).expect("the line is laid out");
            let scale = app.world().resource::<UiScale>().0;
            let screen = Rect::new(0.0, 0.0, w / scale, h / scale);
            assert!((rect.center() - screen.center()).length() < 2.0, "{w}x{h}: {rect:?}");
            assert!(rect.width() * 1.3 < screen.width() && rect.height() < screen.height(), "{w}x{h}: {rect:?}");
            let info = app.world().get::<bevy::text::TextLayoutInfo>(line).unwrap();
            assert!(info.size.y < line_px_of(secs, waited) * scale * 2.0, "on one line: {:?}", info.size);
        }
    }
}

fn line_px_of(secs: f32, waited: Option<f32>) -> f32 {
    if secs < COUNT_SECS && waited.is_none() { NUMBER_PX } else { COMMENCE_PX }
}

/// Drawn by the real renderer: a red and a green patch of ground are plain greys during the
/// count.
#[test]
fn the_battlefield_is_drawn_without_colour() {
    let Some(mut stage) = crate::test_pictures::Stage::new(64, 32, |_| {}) else { return };
    for (x, color) in [(-0.5, Color::srgb(0.7, 0.2, 0.1)), (0.5, Color::srgb(0.2, 0.5, 0.1))] {
        let world = stage.app.world_mut();
        let card = world.resource_mut::<Assets<Mesh>>().add(Rectangle::new(1.0, 1.0));
        let paint = StandardMaterial { base_color: color, unlit: true, ..default() };
        let paint = world.resource_mut::<Assets<StandardMaterial>>().add(paint);
        world.spawn((Mesh3d(card), MeshMaterial3d(paint), Transform::from_xyz(x, 0.0, 0.0)));
    }
    let camera = stage.look(Transform::from_xyz(0.0, 0.0, 5.0), 2.0, 1.0);
    stage.app.world_mut().entity_mut(camera).insert(bevy::camera::Hdr);
    let sky = MapSkyIbl(crate::sky_ibl::SkyIblConfig::langres_default());
    let spread = |[r, g, b]: [i32; 3]| r.max(g).max(b) - r.min(g).min(b);
    for (secs, grey) in [(1.0, true), (END_SECS, false)] {
        let run = Run { clock: Clock::Own, began: None, waited: None, secs, heard: 0 };
        let mut grade = battlefield_grade(&sky, None, None);
        grade.global.post_saturation *= 1.0 - run.grey();
        stage.app.world_mut().entity_mut(camera).insert((crate::sky_ibl::TONE_CURVE, grade));
        let picture = stage.shoot();
        let (red, green) = (picture.at(16, 16), picture.at(48, 16));
        assert_eq!(spread(red) <= 3 && spread(green) <= 3, grey, "after {secs} s: {red:?} {green:?}");
        assert!(red[0] > 20 && green[1] > 20, "the ground is still seen: {red:?} {green:?}");
    }
}
