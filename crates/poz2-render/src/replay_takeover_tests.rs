use poz2_sim::{Faction, MatchRules};

use super::*;
use crate::lobby::{LobbyOverlayLayer, REPLAY_FORMAT_VERSION, SavedReplay};
use crate::m20_replay_tests::flat_world;
use crate::party_and_ladder::tests::{SIZES, settle};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, with};

const LONG: &str = "Oberstleutnant Wolfgang Longname";

fn replay(per_side: usize, winner: Option<TeamId>, build: &str) -> SavedReplay {
    let armies = [Faction::Soviet, Faction::Wehrmacht, Faction::British, Faction::Okw];
    SavedReplay {
        version: REPLAY_FORMAT_VERSION,
        name: String::new(),
        is_autosave: true,
        timestamp_unix: 1_700_000_000,
        map_path: "data/scenarios/mp/x.sgb".into(),
        map_name: "A Map With Quite A Long Name Indeed In The Snow".into(),
        setup: poz2_replay::oc2rec::ReplaySetup {
            seed: 7,
            players: (0..per_side * 2).map(|i| (i as u8 % 2, armies[i % 4])).collect(),
        },
        build: build.into(),
        player_names: (0..per_side * 2).map(|i| if i == 1 { "CPU".into() } else { format!("{LONG} {i}") }).collect(),
        winner,
        local_player_id: 0,
        total_ticks: 8 * 1_395,
        commands: Vec::new(),
        player_loadouts: Vec::new(),
        rules: MatchRules { allow_unit_transfer: true, ..MatchRules::default() },
        computer_players: vec![1],
    }
}

/// The Replays sheet over a folder with `replays` in it.
fn sheet(w: f32, h: f32, name: &str, replays: &[SavedReplay]) -> App {
    let dir = std::env::temp_dir().join(format!("poz2-takeover-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for replay in replays {
        crate::lobby::save_autosave_replay_in(&dir, replay, "").unwrap();
    }
    let mut app = lobby_app(w, h);
    app.add_systems(
        Update,
        (press_takeover_buttons, show_replay_details)
            .chain()
            .after(crate::lobby::handle_lobby_ui_and_network)
            .before(crate::lobby::fit_lobby_button_labels),
    );
    crate::lobby::open_replays_in(&mut app.world_mut().resource_mut::<LobbyState>(), dir.clone());
    settle(&mut app);
    let _ = std::fs::remove_dir_all(&dir);
    app
}

fn lobby(app: &App) -> &LobbyState {
    app.world().resource::<LobbyState>()
}

fn click(app: &mut App, kind: TakeoverButton) {
    let found = with::<TakeoverButton>(app).into_iter().find(|e| app.world().get::<TakeoverButton>(*e) == Some(&kind));
    let found = found.unwrap_or_else(|| panic!("no {kind:?}"));
    app.world_mut().entity_mut(found).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    if let Ok(mut e) = app.world_mut().get_entity_mut(found) {
        e.insert(Interaction::None);
    }
    settle(app);
}

fn lines(app: &mut App) -> Vec<String> {
    let texts = with::<Text>(app);
    texts.into_iter().filter(|e| rect_of(app.world(), *e).is_some()).map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect()
}

/// Every button of the sheet is on the screen and clear of the others.
fn check_sheet(app: &mut App, what: &str) {
    let size = app.world_mut().query::<&Window>().single(app.world()).unwrap().size();
    let screen = Rect::from_corners(Vec2::ZERO, size / app.world().resource::<UiScale>().0);
    let sheet = |world: &World, mut e: Entity| loop {
        if let Some(layer) = world.get::<LobbyOverlayLayer>(e) {
            break *layer == LobbyOverlayLayer::ReplaysModal;
        }
        let Some(parent) = world.get::<ChildOf>(e) else { break false };
        e = parent.parent();
    };
    let all = with::<Button>(app).into_iter().filter(|e| sheet(app.world(), *e));
    let boxes: Vec<Rect> = all.filter_map(|e| rect_of(app.world(), e)).collect();
    assert!(boxes.len() >= 5, "{what}: {boxes:?}");
    for (i, rect) in boxes.iter().enumerate() {
        assert!(screen.contains(rect.min) && screen.contains(rect.max), "{what}: {rect:?} off screen");
        assert!(boxes[i + 1..].iter().all(|other| !overlap(*rect, *other)), "{what}: {rect:?} over another");
    }
}

#[test]
fn dates_and_moments_read_right() {
    assert_eq!(date(0), "1 Jan 1970");
    assert_eq!(date(951_782_400), "29 Feb 2000");
    assert_eq!(date(1_700_000_000), "14 Nov 2023");
    assert_eq!(date(1_735_689_599), "31 Dec 2024");
    assert_eq!((moment(0).as_str(), moment(8 * 754).as_str(), moment(8 * 3_725).as_str()), ("00:00", "12:34", "1:02:05"));
}

/// Only the build that recorded a replay plays it back for sure; one that says nothing about
/// its build is an old one.
#[test]
fn another_build_is_warned_about() {
    let here = poz2_version::wire_version();
    assert_eq!(build_badge(&here, &here), ("Same build".into(), GOOD));
    let (line, tint) = build_badge("0.60.0+abc1234", &here);
    assert_eq!((line.as_str(), tint), ("Recorded on v0.60.0 (abc1234) \u{2014} older sim may diverge", WARN));
    assert_eq!(build_badge("", &here).1, WARN);
}

/// A replay of another build, or of other numbers under the same build (a mod, a game patch),
/// says so and plays all the same.
#[test]
fn an_older_balance_build_gets_a_banner() {
    use crate::lobby::{OLDER_BALANCE, older_balance_banner};
    let here = poz2_version::wire_version();
    assert_eq!(older_balance_banner(&here, &here, "aa", "aa"), None);
    assert_eq!(older_balance_banner(&here, &here, "aa", "bb"), Some(OLDER_BALANCE));
    assert_eq!(older_balance_banner("0.60.0+abc1234", &here, "", "bb"), Some(OLDER_BALANCE));
    // Files from before either was noted, and a client without the game's files.
    assert_eq!(older_balance_banner("", &here, "", "bb"), None);
    assert_eq!(older_balance_banner(&here, &here, "aa", ""), None);
}

/// A 4v4 of long names fits at every size, both what was played and the way back into it.
#[test]
fn the_card_and_the_takeover_fit() {
    for (w, h) in SIZES {
        let mut app = sheet(w, h, &format!("fit{w}"), &[replay(4, Some(1), "0.60.0+abc1234")]);
        for choosing in [false, true] {
            if choosing {
                click(&mut app, TakeoverButton::Open);
            }
            let what = format!("{w}x{h} choosing {choosing}");
            check_sheet(&mut app, &what);
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
            let pane = with::<ReplayDetails>(&mut app)[0];
            let pane = rect_of(app.world(), pane).unwrap();
            let body = with::<DetailsBody>(&mut app)[0];
            for part in app.world().get::<Children>(body).unwrap().iter().collect::<Vec<_>>() {
                let Some(rect) = rect_of(app.world(), part) else { continue };
                assert!(pane.contains(rect.min) && pane.contains(rect.max), "{what}: {rect:?} outside {pane:?}");
            }
        }
    }
}

#[test]
fn the_card_says_what_was_played() {
    let mut app = sheet(1920.0, 1080.0, "card", &[replay(2, Some(1), &poz2_version::wire_version())]);
    let shown = lines(&mut app).join("\n");
    for want in ["Same build", "Unsaved autosave", "2v2  \u{b7}  23:15", "14 Nov 2023", "Axis won", "Computer", "500 victory points", "1 special rules"] {
        assert!(shown.contains(want), "{want} missing in\n{shown}");
    }
}

/// The moment and the seat are chosen, and the replay is handed over with them. A won match is
/// joined before its end, a match that was left at the very end.
#[test]
fn a_moment_and_a_seat_are_chosen() {
    let mut app = sheet(1920.0, 1080.0, "choose", &[replay(2, Some(1), "")]);
    click(&mut app, TakeoverButton::Open);
    let end = 8 * 1_395;
    assert_eq!(lobby(&app).takeover, Some(Takeover { tick: end - 240, seat: 0, ai_level: 10 }));
    click(&mut app, TakeoverButton::Step(60));
    assert_eq!(lobby(&app).takeover.unwrap().tick, end - 240, "no later than that");
    click(&mut app, TakeoverButton::Step(-60));
    click(&mut app, TakeoverButton::Seat(3));
    click(&mut app, TakeoverButton::AiUp);
    assert_eq!(lobby(&app).takeover, Some(Takeover { tick: end - 720, seat: 3, ai_level: 11 }));
    // Half way along the track.
    let track = with::<TakeoverTrack>(&mut app)[0];
    app.world_mut().entity_mut(track).insert((
        Interaction::Pressed,
        RelativeCursorPosition { normalized: Some(Vec2::new(0.5, 0.5) - 0.5), ..default() },
    ));
    app.world_mut().run_schedule(Update);
    assert_eq!(lobby(&app).takeover.unwrap().tick, (end - 240) / 2 / 8 * 8);

    let mut app = sheet(1920.0, 1080.0, "left", &[replay(1, None, "")]);
    click(&mut app, TakeoverButton::Open);
    assert_eq!(lobby(&app).takeover.unwrap().tick, end);
    click(&mut app, TakeoverButton::Back);
    assert_eq!(lobby(&app).takeover, None);
}

/// The recording plays forward in slices to the tick asked for, exactly as it was.
#[test]
fn it_goes_to_the_exact_tick() {
    let order = |tick| (tick, 0u8, SimCommand::Stop { squad_id: 9_999 });
    let mut seen = flat_world(11);
    while seen.tick < 37 {
        seen.step();
    }
    let plan = Takeover { tick: 37, seat: 9, ai_level: 10 };
    let mut run = TakeoverRun::new(plan, flat_world(11), vec![order(3), order(36), order(37), order(50)], 60).unwrap();
    assert_eq!(run.plan.seat, 1, "a seat that is in the match");
    let mut frames = 0;
    let point = loop {
        frames += 1;
        if let Some(point) = run.advance_for(Duration::ZERO) {
            break point;
        }
    };
    assert_eq!(frames, 10, "four ticks at a time when there is no time at all");
    assert_eq!((point.tick, point.played.len()), (37, 2));
    assert_eq!(point.world.state_hash(), seen.state_hash());
}

/// Taking over at the end of a match that somebody had won goes back to where it was open.
#[test]
fn a_decided_match_is_joined_before_the_end() {
    let give_up = (400, 0u8, SimCommand::VoteSurrender { agree: true });
    let mut start = flat_world(11);
    start.set_computer_players([1]);
    let plan = Takeover { tick: 400, seat: 0, ai_level: 10 };
    let mut run = TakeoverRun::new(plan, start, vec![give_up], 400).unwrap();
    let point = run.advance_for(Duration::from_secs(60)).unwrap();
    assert_eq!((point.tick, point.world.winner_team, point.played.len()), (160, None, 0));
}

/// The army the waves of a co-op match come from is no seat to play on in.
#[test]
fn the_attackers_of_a_coop_match_cannot_be_taken_over() {
    let mut coop = replay(2, None, "");
    coop.computer_players = vec![1, 3];
    coop.local_player_id = 1;
    let mut versus = coop.clone();
    coop.rules.coop_survival = Some(Default::default());
    versus.map_name = "Versus".into();
    for (replay, seats) in [(coop, vec![0, 2]), (versus, vec![0, 1, 2, 3])] {
        let mut app = sheet(1920.0, 1080.0, &format!("coop{}", seats.len()), &[replay]);
        click(&mut app, TakeoverButton::Open);
        let mut offered: Vec<_> = with::<TakeoverButton>(&mut app)
            .into_iter()
            .filter_map(|e| match app.world().get::<TakeoverButton>(e) {
                Some(TakeoverButton::Seat(seat)) => Some(*seat),
                _ => None,
            })
            .collect();
        offered.sort_unstable();
        assert_eq!(offered, seats);
        let plan = lobby(&app).takeover.expect("a plan");
        assert!(seats.contains(&plan.seat), "{plan:?}");
    }
}
