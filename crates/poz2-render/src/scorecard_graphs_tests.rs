//! The match history and the timelines drawn from it.

use poz2_sim::SquadRole;

use super::*;
use crate::observer_hud::tests::four_v_four;

fn ticks(history: &MatchGraphHistory) -> Vec<u64> {
    history.samples().iter().map(|s| s.tick).collect()
}

#[test]
fn it_samples_every_fifteen_seconds_and_at_the_end() {
    let mut sim = four_v_four();
    let mut history = MatchGraphHistory::default();
    history.record(&sim.world);
    for tick in 1..=300 {
        sim.world.tick = tick;
        history.record(&sim.world);
        history.record(&sim.world);
    }
    assert_eq!(ticks(&history), [0, 120, 240]);
    sim.world.winner_team = Some(1);
    for _ in 0..3 {
        history.record(&sim.world);
    }
    assert_eq!(ticks(&history), [0, 120, 240, 300], "the last reading is the result");
    // Continue Playing.
    sim.world.tick = 365;
    history.record(&sim.world);
    assert_eq!(ticks(&history), [0, 120, 240, 300, 365], "and the match may go on");
}

#[test]
fn a_rewind_drops_the_future_and_a_new_match_starts_over() {
    let mut sim = four_v_four();
    let mut history = MatchGraphHistory::default();
    for tick in [0, 120, 240, 360, 480] {
        sim.world.tick = tick;
        history.record(&sim.world);
    }
    sim.world.tick = 250;
    history.record(&sim.world);
    assert_eq!(ticks(&history), [0, 120, 240]);
    sim.world.tick = 360;
    history.record(&sim.world);
    assert_eq!(ticks(&history), [0, 120, 240, 360]);

    let mut other = sim.world.clone();
    other.seed += 1;
    other.tick = 4000;
    history.record(&other);
    assert_eq!(ticks(&history), [4000], "another seed is another match");
    other.players.pop();
    history.record(&other);
    assert_eq!(history.samples()[0].mp_income.len(), 7, "so are other seats");
}

/// The recorder only reads: a match with it and one without stay in lockstep.
#[test]
fn recording_leaves_the_match_alone() {
    let mut watched = four_v_four().world;
    let mut alone = watched.clone();
    let mut history = MatchGraphHistory::default();
    for pid in 0..2 {
        for world in [&mut watched, &mut alone] {
            let id = world.spawn_squad(pid, SquadRole::LineInfantry).unwrap();
            let squad = world.squads.get_mut(&id).unwrap();
            (squad.x, squad.z) = (f32::from(pid) * 12.0, 0.0);
            squad.target_pos = None;
            squad.waypoints.clear();
        }
    }
    for _ in 0..260 {
        watched.step();
        alone.step();
        history.record(&watched);
        assert_eq!(watched.state_hash(), alone.state_hash());
    }
    let last = history.samples().last().unwrap();
    assert!(last.damage_dealt.iter().sum::<f32>() > 0.0, "they fought");
    assert!(last.mp_income.iter().all(|v| *v >= 100.0));
}

#[test]
fn a_timeline_reads_between_its_samples() {
    let line = Timeline { ticks: vec![0, 120, 240, 300], lines: vec![vec![0.0, 60.0, 60.0, 0.0]] };
    assert_eq!(line.value_at(0, 60), Some(30.0));
    assert_eq!(line.value_at(0, 120), Some(60.0));
    assert_eq!(line.value_at(0, 270), Some(30.0));
    assert_eq!(line.value_at(0, 9000), Some(0.0));
    assert_eq!(line.value_at(1, 60), None);
    assert_eq!((line.tick_at(0.0), line.tick_at(0.5), line.tick_at(1.0), line.tick_at(7.0)), (0, 150, 300, 300));

    // Uneven samples: every grid point lies on the line, so the chart's time axis is true.
    let grid = &line.on_even_grid()[0];
    assert_eq!(grid.len(), 11);
    for (i, value) in grid.iter().enumerate() {
        assert_eq!(Some(*value), line.value_at(0, i as u64 * 30), "point {i}");
    }
    let even = Timeline { ticks: vec![0, 120, 240], lines: vec![vec![1.0, 5.0, 2.0]] };
    assert_eq!(even.on_even_grid(), even.lines, "even samples are drawn as they are");

    let empty = Timeline::default();
    assert_eq!((empty.span(), empty.tick_at(0.5)), ((0, 0), 0));
    assert!(empty.on_even_grid().is_empty());
    let one = Timeline { ticks: vec![40], lines: vec![vec![3.0]] };
    assert_eq!((one.on_even_grid(), one.value_at(0, 0)), (vec![vec![3.0]], Some(3.0)));
}

#[test]
fn the_mouse_counts_only_over_the_open_chart() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    world.init_resource::<GraphHover>();
    let over = RelativeCursorPosition {
        cursor_over: true,
        normalized: Some(Vec2::new(0.25, 0.5) - 0.5),
    };
    let chart = world.spawn((GraphHoverArea, over)).id();
    let at = |world: &mut World, stats_open, active_tab| {
        world.insert_resource(PostgameState { stats_open, active_tab, ..default() });
        world.run_system_once(track_graph_hover).unwrap();
        world.resource::<GraphHover>().0
    };
    assert_eq!(at(&mut world, true, crate::postgame::GRAPHS_TAB), Some(0.25));
    assert_eq!(at(&mut world, true, 0), None, "another tab");
    assert_eq!(at(&mut world, false, crate::postgame::GRAPHS_TAB), None, "closed");
    let below = RelativeCursorPosition { cursor_over: false, normalized: Some(Vec2::new(0.25, 1.4) - 0.5) };
    world.entity_mut(chart).insert(below);
    assert_eq!(at(&mut world, true, crate::postgame::GRAPHS_TAB), None, "below it");
}

#[test]
fn curves_read_their_own_numbers_and_scale_in_round_steps() {
    let mut sim = four_v_four();
    let mut history = MatchGraphHistory::default();
    history.record(&sim.world);
    let world = &mut sim.world;
    world.tick = 120;
    world.team_vp = [430, 510];
    (world.match_stats.players[2].damage_dealt, world.match_stats.players[2].damage_taken) = (900.0, 600.0);
    history.record(world);

    let last = |curve: Curve, line: usize| curve.timeline(world, &history).lines[line].last().copied().unwrap();
    assert_eq!((last(Curve::VictoryPoints, 0), last(Curve::VictoryPoints, 1)), (430.0, 510.0));
    assert_eq!(Curve::VictoryPoints.timeline(world, &history).lines.len(), 2, "a line per team");
    assert_eq!(last(Curve::DamageDealt, 2), 900.0);
    assert_eq!(last(Curve::Efficiency, 2), 150.0);
    let income = player_income_per_min(world, 2);
    assert_eq!((last(Curve::ManpowerIncome, 2), last(Curve::FuelIncome, 2)), (income[0], income[2]));

    for curve in Curve::ALL {
        for max in [0.0, 1.0, 333.0, 4_321.0, f32::NAN] {
            let top = curve.axis_max(max);
            assert!(top > 0.0 && top % 4.0 == 0.0, "{curve:?} {max}: four whole divisions of {top}");
            assert!(curve == Curve::Efficiency || max.is_nan() || top >= max, "{curve:?}: {max} fits under {top}");
        }
    }
    assert_eq!(Curve::VictoryPoints.axis_max(510.0), 600.0);
    assert_eq!(Curve::DamageDealt.axis_max(12_100.0), 13_000.0);
    assert_eq!(Curve::Efficiency.axis_max(5_000.0), EFFICIENCY_AXIS_CAP);
    assert_eq!(Curve::Efficiency.format(149.6), "150%");
    assert_eq!(Curve::FuelIncome.format(16.4), "+16");
}

// ------------------------------------------------------------------------------- the tab

mod tab {
    use super::super::*;
    use crate::gui::UiIconBank;
    use crate::input::PlayerControlState;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, ui_app};
    use crate::observer_hud::tests::four_v_four;
    use crate::postgame::{GRAPHS_TAB, spawn_postgame_ui};

    fn scorecard(w: f32, h: f32) -> App {
        let mut sim = four_v_four();
        let mut history = MatchGraphHistory::default();
        for step in 0..=20u64 {
            let world = &mut sim.world;
            world.tick = step * 120;
            for (i, player) in world.match_stats.players.iter_mut().enumerate() {
                player.damage_dealt = (step * 500 * (i as u64 + 1)) as f32;
                player.damage_taken = (step * 700) as f32;
            }
            history.record(world);
        }
        sim.world.winner_team = Some(0);
        let mut app = ui_app(w, h);
        app.init_resource::<PlayerControlState>().init_resource::<GraphHover>();
        app.insert_resource(PostgameState { stats_open: true, active_tab: GRAPHS_TAB, ..default() });
        app.insert_resource(sim);
        app.insert_resource(history);
        app.add_systems(Update, handle_postgame_ui);
        let bank = app.world_mut().remove_resource::<UiIconBank>().expect("icon bank");
        app.world_mut().resource_scope(|world, mut images: Mut<Assets<Image>>| {
            world.resource_scope(|world, mut state: Mut<PostgameState>| {
                spawn_postgame_ui(&mut world.commands(), &mut images, &mut state, &bank);
            });
        });
        app.world_mut().flush();
        app.insert_resource(bank);
        app
    }

    fn texts(app: &mut App) -> Vec<(String, Rect)> {
        let found: Vec<(Entity, String)> =
            app.world_mut().query::<(Entity, &Text)>().iter(app.world()).map(|(e, t)| (e, t.0.clone())).collect();
        let found = found.into_iter().filter(|(_, t)| !t.trim().is_empty());
        found.filter_map(|(e, t)| Some((t, rect_of(app.world(), e)?))).collect()
    }

    /// Every chart of a 4v4: labels whole and apart, a big chart, and a line per player.
    #[test]
    fn every_chart_fits_and_draws() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
            let mut app = scorecard(w, h);
            let mut drawn = std::collections::HashSet::new();
            for metric in 0..9u8 {
                app.world_mut().resource_mut::<PostgameState>().graph_metric = metric;
                for _ in 0..4 {
                    app.update();
                }
                let what = format!("{w}x{h} metric {metric}");
                assert_eq!(app.world().resource::<PostgameState>().graph_metric, metric, "{what}");
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
                assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
                let shown = texts(&mut app);
                for (i, (a, ra)) in shown.iter().enumerate() {
                    for (b, rb) in &shown[i + 1..] {
                        assert!(!overlap(*ra, *rb), "{what}: {a:?} {ra:?} over {b:?} {rb:?}");
                    }
                }
                let area = app.world_mut().query_filtered::<Entity, With<GraphHoverArea>>().single(app.world()).unwrap();
                let area = rect_of(app.world(), area).expect("the chart");
                assert!(area.width() > 600.0 && area.height() > 180.0, "{what}: {area:?}");
                let handle = app.world().resource::<PostgameState>().graph_image.clone().unwrap();
                let image = app.world().resource::<Assets<Image>>().get(&handle).unwrap();
                drawn.insert(image.data.clone());
            }
            assert!(drawn.len() >= 8, "{w}x{h}: {} different charts of 9", drawn.len());
        }
    }

    /// Pointing at the chart reads that moment for every player; leaving it, the result.
    #[test]
    fn the_legend_reads_the_moment_under_the_mouse() {
        let mut app = scorecard(1920.0, 1080.0);
        app.world_mut().resource_mut::<PostgameState>().graph_metric = 5;
        for _ in 0..3 {
            app.update();
        }
        let has = |app: &mut App, want: &str| texts(app).iter().any(|(t, _)| t.contains(want));
        assert!(has(&mut app, "Final values") && has(&mut app, "  10000"), "player 1 dealt 20 x 500");
        app.world_mut().resource_mut::<GraphHover>().0 = Some(0.5);
        for _ in 0..3 {
            app.update();
        }
        assert!(has(&mut app, "Values at 02:30") && has(&mut app, "  5000"), "{:?}", texts(&mut app));
        app.world_mut().resource_mut::<PostgameState>().graph_metric = 4;
        app.update();
        assert!(has(&mut app, "Your Team") && has(&mut app, "Enemy Team"));
    }
}
