//! The scorecard, ping chip and replay bar laid out at 1080p, 1440p and
//! 4K with the retail faces and art, and filled from a live sim.

use bevy::prelude::*;
use poz2_net::SlotController;
use poz2_sim::{Faction, MatchSetup, SimWorld, SquadRole};

use crate::gui::{ReplayControlsBar, ReplayHudButton, UiIconBank, apply_replay_button};
use crate::input::PlayerControlState;
use crate::lobby::{ReplayFowMode, ReplayPlaybackState};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, plate_of, rect_of, spawn_screen, ui_app, with};
use crate::net_status::{NetLink, NetStatus, PingChip, PingChipText, sync_ping_chip};
use crate::postgame::{PostgameState, handle_postgame_ui, spawn_postgame_ui};
use crate::{FogPov, SimResource};

const SIZES: [(f32, f32); 3] = [(1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];

/// A 4v4 in which both teams really fought: squads of every seat set down among the enemy.
fn fought_4v4() -> SimResource {
    let armies = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw];
    let players = (0..8u8).map(|i| (i % 2, armies[i as usize % 4])).collect();
    let map = crate::m20_replay_tests::flat_world(72).map().clone();
    let mut world = SimWorld::from_map_with_setup(map, Default::default(), &MatchSetup { seed: 72, players });
    for pid in 0..8u8 {
        for role in [SquadRole::LineInfantry, SquadRole::MachineGun] {
            let id = world.spawn_squad(pid, role).expect("a squad");
            let squad = world.squads.get_mut(&id).unwrap();
            (squad.x, squad.z) = (f32::from(pid % 2) * 14.0 - 7.0, f32::from(pid / 2) * 9.0 - 14.0);
            squad.target_pos = None;
            squad.waypoints.clear();
        }
    }
    for _ in 0..8 * 40 {
        world.step();
    }
    let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(world);
    sim.slot_controllers = (0..8)
        .map(|i| match i {
            0 => SlotController::Human { name: "Oberfeldwebel Longname-Player".into(), connected: true },
            _ => SlotController::TacticalAi,
        })
        .collect();
    sim
}

fn postgame_app(w: f32, h: f32, sim: SimResource) -> App {
    let mut app = ui_app(w, h);
    app.init_resource::<PlayerControlState>().init_resource::<PostgameState>();
    app.insert_resource(sim);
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
    found.into_iter().filter(|(_, t)| !t.trim().is_empty()).filter_map(|(e, t)| Some((t, rect_of(app.world(), e)?))).collect()
}

/// Every caption is whole, on the window, and clear of every other caption.
fn assert_clean(app: &mut App, what: &str, w: f32, h: f32) {
    assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
    assert_eq!(flat_boxes(app), Vec::<String>::new(), "{what}");
    let k = app.world().resource::<UiScale>().0;
    let shown = texts(app);
    for (i, (a, ra)) in shown.iter().enumerate() {
        assert!(ra.min.x >= -1.0 && ra.min.y >= -1.0 && ra.max.x <= w / k + 1.0 && ra.max.y <= h / k + 1.0, "{what}: {a:?} off screen {ra:?}");
        for (b, rb) in &shown[i + 1..] {
            // The banner's title is drawn twice, the lower copy as its glow.
            assert!(a == b || !overlap(*ra, *rb), "{what}: {a:?} {ra:?} over {b:?} {rb:?}");
        }
    }
}

/// The scorecard of a real 4v4 at each window size: every tab filled, nothing cut, nothing
/// overlapping, nothing past the sheet.
#[test]
fn m72_scorecard_fits_at_every_resolution() {
    for (w, h) in SIZES {
        let mut sim = fought_4v4();
        // The longest names there are: long ones of people whose army the AI had at the end.
        for (i, connected) in [(0, true), (1, false), (2, false), (3, true)] {
            sim.slot_controllers[i] = SlotController::Human { name: "Oberfeldwebel Longname-Player".into(), connected };
            sim.world.apply_commands(i as u8, &[poz2_sim::SimCommand::SetAiTakeover { enabled: true }]);
        }
        sim.world.winner_team = Some(0);
        let mut app = postgame_app(w, h, sim);
        for _ in 0..5 {
            app.update();
        }
        assert_clean(&mut app, &format!("{w}x{h} banner"), w, h);
        for tab in 0..5u8 {
            let mut state = app.world_mut().resource_mut::<PostgameState>();
            state.stats_open = true;
            state.active_tab = tab;
            for _ in 0..5 {
                app.update();
            }
            assert_clean(&mut app, &format!("{w}x{h} tab {tab}"), w, h);
            if tab == 1 {
                let shown = texts(&mut app);
                let tagged = |tag: &str| shown.iter().filter(|(t, _)| t.starts_with("Oberfeld") && t.ends_with(tag)).count();
                assert!(tagged(" (AI Copilot)") >= 2 && tagged(" (Dropped - AI)") >= 2, "{w}x{h}: {shown:?}");
            }
            // Milestone 77: the Float Score chart and the two-player build order.
            let extra = match tab {
                2 => Some("float score"),
                4 => Some("compare"),
                _ => None,
            };
            if let Some(what) = extra {
                let mut state = app.world_mut().resource_mut::<PostgameState>();
                state.graph_metric = 3;
                state.build_compare = true;
                for _ in 0..5 {
                    app.update();
                }
                assert_clean(&mut app, &format!("{w}x{h} tab {tab} {what}"), w, h);
            }
            let shown = texts(&mut app);
            let footer = shown.iter().find(|(t, _)| t == "Quit Match").expect("footer").1;
            for (text, rect) in &shown {
                let in_footer = rect.min.y >= footer.min.y - 14.0;
                assert!(in_footer || rect.max.y <= footer.min.y, "{w}x{h} tab {tab}: {text:?} {rect:?} runs into the footer");
            }
        }
    }
}

/// BUG-435: the Units tab's portraits and rows sit inside the paper's torn edge, and its
/// Total rows end above the sheet's bottom, at every window size.
#[test]
fn m77_units_tab_stays_on_the_paper() {
    use crate::postgame::{PgPortrait, PgSheet};
    for (w, h) in SIZES {
        let mut app = postgame_app(w, h, fought_4v4());
        let mut state = app.world_mut().resource_mut::<PostgameState>();
        state.stats_open = true;
        state.active_tab = 3;
        for _ in 0..5 {
            app.update();
        }
        let sheet = with::<PgSheet>(&mut app)[0];
        let sheet = rect_of(app.world(), sheet).expect("the sheet");
        let mut portraits: Vec<Entity> = app
            .world_mut()
            .query::<(Entity, &PgPortrait)>()
            .iter(app.world())
            .filter(|(_, p)| matches!(p, PgPortrait::Unit { .. }))
            .map(|(e, _)| e)
            .collect();
        portraits.retain(|e| rect_of(app.world(), *e).is_some());
        assert!(portraits.len() >= 2, "{w}x{h}: units on show");
        for e in portraits {
            let r = rect_of(app.world(), e).unwrap();
            assert!(r.min.x >= sheet.min.x + 40.0 && r.max.x <= sheet.max.x - 40.0, "{w}x{h}: portrait {r:?} in {sheet:?}");
            assert!(r.min.y >= sheet.min.y + 20.0 && r.max.y <= sheet.max.y - 24.0, "{w}x{h}: portrait {r:?} in {sheet:?}");
        }
        let totals: Vec<Rect> = texts(&mut app).into_iter().filter(|(t, _)| t == "Total").map(|(_, r)| r).collect();
        assert_eq!(totals.len(), 2, "{w}x{h}: both Total rows");
        for r in totals {
            assert!(r.max.y <= sheet.max.y - 24.0 && r.min.x >= sheet.min.x + 40.0, "{w}x{h}: Total {r:?} in {sheet:?}");
        }
        for (text, r) in texts(&mut app).into_iter().filter(|(_, r)| r.min.y >= sheet.min.y && r.max.y <= sheet.max.y) {
            assert!(r.max.x <= sheet.max.x - 30.0, "{w}x{h}: {text:?} {r:?} past the paper {sheet:?}");
        }
    }
}

/// The Overview shows exactly what the sim counted, for every seat.
#[test]
fn m72_scorecard_columns_read_the_live_match() {
    let sim = fought_4v4();
    let world = sim.world.clone();
    let total = |f: &dyn Fn(usize) -> f64| (0..8).map(f).sum::<f64>();
    let stats = &world.match_stats.players;
    assert!(total(&|i| f64::from(stats[i].damage_dealt)) > 100.0, "the squads fought");
    assert!(total(&|i| f64::from(stats[i].units_killed)) > 3.0);
    assert!(total(&|i| f64::from(stats[i].squads_wiped)) > 0.0, "squads were wiped (BUG-399)");
    assert!((0..8).all(|i| stats[i].manpower_gathered > 0.0), "everyone earned manpower");
    assert!(total(&|i| f64::from(stats[i].damage_taken)) > 100.0, "the squads took fire (BUG-434)");
    assert!((0..8).all(|i| stats[i].float_ticks > 0), "the bank was sampled every tick");
    let mut app = postgame_app(1920.0, 1080.0, sim);
    let mut state = app.world_mut().resource_mut::<PostgameState>();
    state.stats_open = true;
    state.active_tab = 1;
    for _ in 0..5 {
        app.update();
    }
    let shown = texts(&mut app);
    // A row is the texts whose middle lies at one height, left to right.
    let mut rows: Vec<Vec<(String, Rect)>> = Vec::new();
    let mut sorted = shown.clone();
    sorted.sort_by(|a, b| a.1.center().y.total_cmp(&b.1.center().y));
    for item in sorted {
        match rows.last_mut().filter(|r| (r[0].1.center().y - item.1.center().y).abs() < 6.0) {
            Some(row) => row.push(item),
            None => rows.push(vec![item]),
        }
    }
    let mut got: Vec<Vec<String>> = rows
        .into_iter()
        .map(|mut r| {
            r.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
            r.into_iter().skip(1).map(|(t, _)| t).collect::<Vec<_>>()
        })
        .filter(|r| r.len() == 10 && r[0].contains(" / ") && r[1].parse::<f32>().is_ok())
        .collect();
    // Milestone 77 (BUG-437): K / D, dealt, taken, wiped, vehicles killed and lost by
    // class, vet stars, gathered / spent, Float Score and territory.
    let classes = |c: &poz2_sim::VehicleClassCounts| {
        let [l, m, h, s] = [
            poz2_sim::VehicleClass::Light,
            poz2_sim::VehicleClass::Medium,
            poz2_sim::VehicleClass::Heavy,
            poz2_sim::VehicleClass::Support,
        ]
        .map(|class| c.get(class));
        format!("{l}/{m}/{h}/{s}")
    };
    let mut want: Vec<Vec<String>> = (0..8usize)
        .map(|i| {
            let s = &stats[i];
            vec![
                format!("{} / {}", s.units_killed, s.units_lost),
                format!("{:.0}", s.damage_dealt.round()),
                format!("{:.0}", s.damage_taken.round()),
                s.squads_wiped.to_string(),
                classes(&s.vehicles_destroyed),
                classes(&s.vehicles_lost),
                s.vet_stars_earned.to_string(),
                format!("{:.0} / {:.0}", s.total_gathered().round(), s.total_spent().round()),
                format!("{:.0}", s.float_score().round()),
                format!("{:.0}%", s.territory_pct().round()),
            ]
        })
        .collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);
    for team in 0..2u8 {
        let wiped: u32 = (0..8).filter(|i| world.players[*i].team == team).map(|i| stats[i].squads_wiped).sum();
        assert!(shown.iter().any(|(t, _)| *t == format!("Squad Wipes {wiped}")), "team {team}");
    }
}

/// The chip sits in the lobby's title bar on a chrome plate, clear of everything, and only
/// while there is a connection.
#[test]
fn m72_ping_chip_fits_the_lobby() {
    for (w, h) in SIZES {
        let mut app = lobby_app(w, h);
        app.init_resource::<NetStatus>();
        app.add_systems(Update, sync_ping_chip);
        app.update();
        let chip = with::<PingChip>(&mut app)[0];
        assert!(rect_of(app.world(), chip).is_none(), "hidden offline");
        for (link, want) in [
            (NetLink::Remote { ping_ms: Some(42), connected: true }, "PING  42 ms"),
            (NetLink::Remote { ping_ms: Some(9999), connected: true }, "PING  9999 ms"),
            (NetLink::Remote { ping_ms: None, connected: false }, "NO CONNECTION"),
            (NetLink::Hosting { guests: 7 }, "HOSTING  7 GUESTS"),
        ] {
            app.insert_resource(NetStatus { link });
            for _ in 0..4 {
                app.update();
            }
            let text = with::<PingChipText>(&mut app)[0];
            assert_eq!(app.world().get::<Text>(text).unwrap().0, want);
            assert_eq!(app.world().get::<TextColor>(text).unwrap().0, link.chip().unwrap().1.color());
            assert!(plate_of(&app, chip).is_some(), "chrome");
            let (outer, inner) = (rect_of(app.world(), chip).unwrap(), rect_of(app.world(), text).unwrap());
            assert!(outer.contains(inner.min) && outer.contains(inner.max), "{want}: {inner:?} in {outer:?}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            for (other, rect) in texts(&mut app) {
                assert!(other == want || !overlap(rect, outer), "{w}x{h}: {other:?} {rect:?} under the chip {outer:?}");
            }
        }
    }
}

// =======================================================================================
// Replay viewer
// =======================================================================================

/// A playing 2v2 recorded from the second seat of team 1.
fn replay_2v2() -> ReplayPlaybackState {
    let setup = MatchSetup {
        seed: 72,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht), (0, Faction::British), (1, Faction::Okw)],
    };
    ReplayPlaybackState {
        active: true,
        replay_name: "Friend night, game 3".into(),
        map_name: "Semois Summer (4 players)".into(),
        total_ticks: 8 * 1800,
        current_tick: 8 * 600,
        setup: Some(setup),
        local_player_id: 2,
        ..default()
    }
}

/// F7 walks every POV once and comes home, Shift+F7 walks back, and the fog, the HUD's player
/// and the badge follow.
#[test]
fn m72_replay_pov_cycles_through_the_teams_and_every_player() {
    use ReplayFowMode::{ObserverAll, Player, Team0, Team1};
    let replay = replay_2v2();
    let map = crate::m20_replay_tests::flat_world(72).map().clone();
    let world = SimWorld::from_map_with_setup(map, Default::default(), replay.setup.as_ref().unwrap());
    let hash = world.state_hash();
    let mut app = App::new();
    app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(world));
    app.insert_resource(replay);
    let mut lobby = crate::lobby::LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.open = false;
    app.insert_resource(lobby);
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<crate::ReplayRecorder>()
        .init_resource::<crate::ReplaySnapshotCache>();
    app.add_systems(Update, (crate::handle_sim_controls, crate::sync_replay_session).chain());
    let press = |app: &mut App, keys: &[KeyCode]| {
        let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        input.reset_all();
        keys.iter().for_each(|key| input.press(*key));
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    };
    let state = |app: &App| {
        let (r, sim) = (app.world().resource::<ReplayPlaybackState>(), app.world().resource::<SimResource>());
        (r.fow_mode, sim.fog_pov, sim.local_player_id)
    };
    app.update();
    assert_eq!(state(&app), (ObserverAll, FogPov::ObserverAll, 2), "opens on everything, as the recorder");
    let walk = [
        (Team0, FogPov::Team0Blue, 2),
        (Team1, FogPov::Team1Red, 2),
        (Player(0), FogPov::Team0Blue, 0),
        (Player(1), FogPov::Team1Red, 1),
        (Player(2), FogPov::Team0Blue, 2),
        (Player(3), FogPov::Team1Red, 3),
        (ObserverAll, FogPov::ObserverAll, 2),
    ];
    for want in walk {
        press(&mut app, &[KeyCode::F7]);
        assert_eq!(state(&app), want);
    }
    press(&mut app, &[KeyCode::ShiftLeft, KeyCode::F7]);
    assert_eq!(state(&app), (Player(3), FogPov::Team1Red, 3));
    assert_eq!(app.world().resource::<SimResource>().world.state_hash(), hash, "watching changes nothing");

    // Leaving hands the recorder's seat back.
    app.world_mut().resource_mut::<ReplayPlaybackState>().request_exit_to_lobby = true;
    app.update();
    assert_eq!(app.world().resource::<SimResource>().local_player_id, 2);
    assert!(app.world().resource::<crate::lobby::LobbyState>().open);
}

/// The speed keys and buttons walk 0.5x to 8x and stop at the ends; Pause keeps the speed.
#[test]
fn m72_replay_speed_and_pause_states() {
    let mut r = replay_2v2();
    assert_eq!((r.speed_multiplier(), r.paused), (1.0, false));
    for speed in [0.5, 1.0, 2.0, 4.0] {
        let button = if speed < 1.0 { ReplayHudButton::HalfSpeed } else { ReplayHudButton::Speed(speed as u8) };
        apply_replay_button(&mut r, button);
        assert_eq!(r.speed_multiplier(), speed);
        apply_replay_button(&mut r, ReplayHudButton::PlayPause);
        assert_eq!((r.speed_multiplier(), r.paused), (speed, true));
        apply_replay_button(&mut r, ReplayHudButton::PlayPause);
        assert_eq!((r.speed_multiplier(), r.paused), (speed, false));
    }
    for want in [8.0, 8.0] {
        r.set_speed_multiplier(r.speed_multiplier() * 2.0);
        assert_eq!(r.speed_multiplier(), want);
    }
    for want in [4.0, 2.0, 1.0, 0.5, 0.5] {
        r.set_speed_multiplier(r.speed_multiplier() * 0.5);
        assert_eq!(r.speed_multiplier(), want);
    }
    apply_replay_button(&mut r, ReplayHudButton::Fow(ReplayFowMode::Player(3)));
    assert_eq!((r.pov_label(r.fow_mode), r.pov_team(r.fow_mode)), ("P4 OKW".to_string(), Some(1)));
    assert_eq!(r.speed_multiplier(), 0.5, "the POV leaves the speed alone");
}

/// The bar over the match HUD at each window size, with 2 and with 8 players: on chrome,
/// nothing cut, no caption under another, and only the seats the match had.
#[test]
fn m72_replay_bar_fits_the_match_hud() {
    for (w, h) in SIZES {
        for seats in [2usize, 8] {
            let mut replay = replay_2v2();
            let four = replay.setup.as_ref().unwrap().players.clone();
            replay.setup.as_mut().unwrap().players = four.iter().copied().cycle().take(seats).collect();
            replay.fow_mode = ReplayFowMode::Player(1);
            if seats == 8 {
                replay.replay_name = "2026-12-17 Friday friend night with everyone, game 12".into();
                replay.map_name = "City 17 - Winter Assault Edition (8 players)".into();
                replay.total_ticks = 8 * 5999;
            }
            let mut app = ui_app(w, h);
            app.init_resource::<PlayerControlState>();
            app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(crate::m20_replay_tests::flat_world(72)));
            app.insert_resource(replay);
            app.add_systems(Update, crate::gui::sync_battlefield_event_feed);
            spawn_screen(&mut app, |commands, icons| {
                crate::spawn_hud(commands, icons);
                crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
            });
            let name = format!("{w}x{h} {seats} players");
            let bar = with::<ReplayControlsBar>(&mut app)[0];
            let frame = rect_of(app.world(), bar).expect("the bar shows");
            assert!(plate_of(&app, bar).is_some(), "{name}: chrome");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{name}");
            let k = app.world().resource::<UiScale>().0;
            assert!((frame.center().x - w / k * 0.5).abs() < 1.0, "{name}: centred");

            let buttons = with::<ReplayHudButton>(&mut app);
            let shown: Vec<(ReplayHudButton, Rect)> = buttons
                .into_iter()
                .filter_map(|e| Some((*app.world().get::<ReplayHudButton>(e)?, rect_of(app.world(), e)?)))
                .collect();
            let players = shown.iter().filter(|(b, _)| matches!(b, ReplayHudButton::Fow(ReplayFowMode::Player(_)))).count();
            assert_eq!(players, seats, "{name}");
            for (i, (a, ra)) in shown.iter().enumerate() {
                assert!(frame.contains(ra.min) && frame.contains(ra.max), "{name}: {a:?} leaves the bar");
                for (b, rb) in &shown[i + 1..] {
                    assert!(!overlap(*ra, *rb), "{name}: {a:?} on {b:?}");
                }
            }
            let all = texts(&mut app);
            assert!(all.iter().any(|(t, _)| t == "POV: P2 GER (TEAM 2)"), "{name}: badge in {all:?}");
            for (i, (a, ra)) in all.iter().enumerate() {
                for (b, rb) in &all[i + 1..] {
                    let bar_text = frame.contains(ra.center()) || frame.contains(rb.center());
                    assert!(!bar_text || !overlap(*ra, *rb), "{name}: {a:?} {ra:?} on {b:?} {rb:?}");
                }
            }
        }
    }
}

/// A figure stands under the heading of its column, right edge under right edge, and a nought is
/// quieter than a number.
#[test]
fn the_figures_of_the_report_line_up_under_their_headings() {
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
        for (tab, heading, headings) in [(1u8, "Dealt", 2), (3, "Built", 2)] {
            let mut app = postgame_app(w, h, fought_4v4());
            let mut state = app.world_mut().resource_mut::<PostgameState>();
            (state.stats_open, state.active_tab) = (true, tab);
            (0..5).for_each(|_| app.update());
            let mut query = app.world_mut().query::<(Entity, &Text, &TextColor)>();
            let shown: Vec<(String, Color, Rect)> = query
                .iter(app.world())
                .filter_map(|(e, t, color)| Some((t.0.clone(), color.0, rect_of(app.world(), e)?)))
                .collect();
            let heads: Vec<Rect> = shown.iter().filter(|(t, ..)| t == heading).map(|(.., r)| *r).collect();
            assert_eq!(heads.len(), headings, "{w}x{h} tab {tab}");
            let under: Vec<_> = shown
                .iter()
                .filter(|(t, ..)| t == heading || t == "—" || t.parse::<f32>().is_ok())
                .filter(|(.., r)| heads.iter().any(|head| r.min.y > head.max.y && r.min.x < head.max.x && r.max.x > head.min.x))
                .collect();
            assert!(under.len() >= 6, "{w}x{h} tab {tab}: {} figures", under.len());
            for (text, color, rect) in under {
                assert!(rect.width() > 1.0 && rect.width() < 60.0, "as wide as what is written: {text:?} {rect:?}");
                assert!(heads.iter().any(|head| (head.max.x - rect.max.x).abs() < 0.6), "{text:?} {rect:?}");
                let quiet = !text.contains(|c: char| ('1'..='9').contains(&c));
                let ink = if quiet { crate::postgame::LABEL_INK } else { crate::postgame::INK };
                assert_eq!(*color, ink, "{text:?}");
            }
        }
    }
}

/// The tab that is open is lit in every theme, and no other is.
#[test]
fn the_open_tab_of_the_report_is_lit_in_every_theme() {
    use crate::postgame::TAB_NAMES;
    for id in crate::ui_theme::UiThemeId::ALL {
        let mut app = postgame_app(1920.0, 1080.0, fought_4v4());
        app.insert_resource(crate::lobby::GameOptions { ui_theme: id, ..default() }).add_plugins(crate::ui_theme::UiThemePlugin);
        let mut state = app.world_mut().resource_mut::<PostgameState>();
        (state.stats_open, state.active_tab) = (true, 3);
        (0..6).for_each(|_| app.update());
        let mut query = app.world_mut().query::<(&Text, &TextColor, &ChildOf)>();
        let inks: Vec<(String, Color)> = query
            .iter(app.world())
            .filter(|(text, _, on)| TAB_NAMES.contains(&text.0.as_str()) && app.world().get::<crate::ui_button::Button>(on.parent()).is_some())
            .map(|(text, ink, _)| (text.0.clone(), ink.0))
            .collect();
        let open = inks.iter().find(|(name, _)| name == TAB_NAMES[3]).expect("the open tab").1;
        assert_eq!(inks.len(), TAB_NAMES.len(), "{id:?}: {inks:?}");
        assert!(inks.iter().all(|(name, ink)| (name == TAB_NAMES[3]) == (*ink == open)), "{id:?}: {inks:?}");
    }
}

/// The longest name there is makes a row of the event feed longer, never two lines high.
#[test]
fn a_long_name_stays_on_one_line_of_the_event_feed() {
    for (w, h) in SIZES {
        let mut app = ui_app(w, h);
        app.init_resource::<PlayerControlState>();
        let mut world = crate::m20_replay_tests::flat_world(72);
        let label = "M1910 Maxim Heavy Machine Gun READY";
        let (id, tick, kind) = (1, world.tick, poz2_sim::SimEventKind::SquadReady);
        world.events.push(poz2_sim::SimEvent { id, tick, team: 0, kind, label: label.into(), x: 0.0, z: 0.0 });
        app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(world));
        app.add_systems(Update, crate::gui::sync_battlefield_event_feed);
        spawn_screen(&mut app, |commands, icons| {
            crate::spawn_hud(commands, icons);
            crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
        });
        (0..4).for_each(|_| app.update());
        let shown = texts(&mut app);
        let (_, line) = shown.iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("{w}x{h}: {shown:?}"));
        assert!(line.height() < 26.0, "{w}x{h}: {line:?}");
        let mut rows = app.world_mut().query_filtered::<Entity, With<crate::gui::EventFeedEntryUi>>();
        let row = rows.iter(app.world()).next().and_then(|e| rect_of(app.world(), e)).expect("its row");
        assert!(row.min.x <= line.min.x && line.max.x <= row.max.x, "{w}x{h}: {line:?} in {row:?}");
    }
}
