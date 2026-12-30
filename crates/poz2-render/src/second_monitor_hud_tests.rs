use super::*;
use crate::minimap::SecondMonitorTacMapRoot;
use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, spawn_screen, ui_app, with};

/// The window's content at a size and UI scale, in a match the player leads 420 to 180.
fn window(w: f32, h: f32, scale: f32) -> App {
    let mut app = ui_app(w, h);
    let mut sim = crate::observer_hud::tests::four_v_four();
    sim.world.rules.victory_mode = poz2_sim::VictoryMode::VictoryPoints(500);
    sim.world.stats.vp_start_override = None;
    let team = usize::from(sim.world.players[usize::from(sim.local_player_id)].team);
    sim.world.team_vp[team] = 420;
    sim.world.team_vp[1 - team] = 180;
    sim.world.tick = 3725 * u64::from(poz2_sim::SIM_TICK_HZ);
    app.insert_resource(sim).insert_resource(UiScale(scale)).add_systems(Update, (sync_second_monitor_hud, fit_second_monitor_map));
    spawn_screen(&mut app, |commands, icons| {
        commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(6.0),
                    padding: UiRect::all(Val::Px(8.0)),
                    ..default()
                },
                SecondMonitorTacMapRoot,
            ))
            .with_children(|root| {
                spawn_second_monitor_hud(root, icons);
                spawn_second_monitor_map(root, Handle::default());
                spawn_second_monitor_hint(root);
            });
    });
    for _ in 0..4 {
        app.update();
    }
    app
}

fn entity(app: &mut App, want: SecondMonitorHud) -> Entity {
    with::<SecondMonitorHud>(app)
        .into_iter()
        .find(|e| app.world().get::<SecondMonitorHud>(*e) == Some(&want))
        .unwrap_or_else(|| panic!("no {want:?}"))
}

fn text(app: &mut App, want: SecondMonitorHud) -> String {
    let e = entity(app, want);
    app.world().get::<Text>(e).expect("a text").0.clone()
}

/// The window says what the main HUD says, on the same bars.
#[test]
fn the_second_monitor_shows_the_ticker_and_the_stock() {
    let mut app = window(820.0, 860.0, 1.0);
    assert_eq!(text(&mut app, SecondMonitorHud::Tickets { own: true }), "420");
    assert_eq!(text(&mut app, SecondMonitorHud::Tickets { own: false }), "180");
    assert_eq!(text(&mut app, SecondMonitorHud::Clock), "01:02:05");
    for (own, percent) in [(true, 84.0), (false, 36.0)] {
        let fill = entity(&mut app, SecondMonitorHud::Fill { own });
        assert_eq!(app.world().get::<Node>(fill).unwrap().width, Val::Percent(percent));
        let paint = app.world().get::<BackgroundColor>(fill).unwrap().0;
        assert_eq!(paint, crate::gui::vp_bar_fill_color(own), "blue for yours, red for theirs");
        let frame = app.world().get::<ChildOf>(fill).unwrap().parent();
        assert_eq!(app.world().get::<Chrome>(frame), Some(&Chrome::Plate(Plate::Ticker)));
    }
    let sim = app.world().resource::<SimResource>();
    let [manpower, munitions, fuel, popcap] = resource_lines(&sim.world, sim.local_player_id);
    assert!(manpower.contains(" +"), "with the income: {manpower}");
    for (part, line) in [
        (SecondMonitorHud::Manpower, manpower),
        (SecondMonitorHud::Munitions, munitions),
        (SecondMonitorHud::Fuel, fuel),
        (SecondMonitorHud::Popcap, popcap),
    ] {
        assert_eq!(text(&mut app, part), line);
    }
    // The enemy's tickets drain the red bar only.
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    let team = usize::from(sim.world.players[usize::from(sim.local_player_id)].team);
    sim.world.team_vp[1 - team] = 0;
    app.update();
    let fill = entity(&mut app, SecondMonitorHud::Fill { own: false });
    assert_eq!(app.world().get::<Node>(fill).unwrap().width, Val::Percent(0.0));
}

/// Nothing is cut or stacked at the window's own size, small, wide, or under the UI scale of
/// a 4K main monitor, and most of the window stays the map's.
#[test]
fn the_second_monitor_hud_fits_the_window() {
    for (w, h, scale) in [(820.0, 860.0, 1.0), (820.0, 860.0, 2.0), (560.0, 640.0, 0.85), (1920.0, 1080.0, 1.0)] {
        let mut app = window(w, h, scale);
        let what = format!("{w}x{h} at {scale}");
        let cut = cut_texts(&mut app);
        assert!(cut.is_empty(), "{what}: {cut:?}");
        // Laid-out boxes are in UI pixels, as the window is under its scale.
        let (w, h) = (w / scale, h / scale);
        let screen = Rect::new(0.0, 0.0, w, h);
        let mut rects = Vec::new();
        for e in with::<SecondMonitorHud>(&mut app) {
            let part = *app.world().get::<SecondMonitorHud>(e).unwrap();
            // A fill lies in its bar; the bar is what has to keep its place.
            let e = if matches!(part, SecondMonitorHud::Fill { .. }) {
                app.world().get::<ChildOf>(e).unwrap().parent()
            } else {
                e
            };
            let rect = rect_of(app.world(), e).unwrap_or_else(|| panic!("{what}: {part:?} is not shown"));
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{what}: {part:?} {rect:?}");
            rects.push((part, rect));
        }
        let map = with::<SecondMonitorTacMapImage>(&mut app)[0];
        let map = rect_of(app.world(), map).expect("the map");
        assert!((map.width() - map.height()).abs() <= 1.0, "{what}: the map is not square: {map:?}");
        assert!(map.height() >= w.min(h) * 0.5 && screen.contains(map.min) && screen.contains(map.max), "{what}: {map:?}");
        let center = |want| rects.iter().find(|(part, _)| *part == want).unwrap().1.center().x;
        for [own, theirs] in [
            [SecondMonitorHud::Tickets { own: true }, SecondMonitorHud::Tickets { own: false }],
            [SecondMonitorHud::Fill { own: true }, SecondMonitorHud::Fill { own: false }],
        ] {
            let middle = (center(own) + center(theirs)) * 0.5;
            assert!((middle - w * 0.5).abs() <= 1.0, "{what}: centred on {middle}");
        }
        for (i, (a, ra)) in rects.iter().enumerate() {
            assert!(!overlap(*ra, map), "{what}: {a:?} lies on the map");
            for (b, rb) in &rects[i + 1..] {
                assert!(!overlap(*ra, *rb), "{what}: {a:?} {ra:?} and {b:?} {rb:?}");
            }
        }
    }
}
