use std::time::{Duration, Instant};

use super::*;
use crate::party_and_ladder::tests::SIZES;
use crate::player_cards::{CardBody, CardButton, PlayerCardView, PlayerCardsPlugin};
use crate::site_ladder::{poll_site, tests::site};
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};

const LONG: &str = "Oberstleutnant Wolfgang Longname";

/// A career with everything in it: all twenty ratings, forty matches here (4v4, eight long
/// names each), CoH2 boards of every queue, and CoH2 matches in between.
fn full_career() -> &'static str {
    let armies = ["Soviet", "Wehrmacht", "USF", "OKW", "British"];
    let modes = ["1v1", "2v2", "3v3", "4v4"];
    let mut ratings = Vec::new();
    let mut boards = Vec::new();
    for (i, mode) in modes.iter().enumerate() {
        for (k, code) in LADDER_FACTIONS.iter().enumerate() {
            ratings.push(serde_json::json!({
                "position": 1_000 + i, "name": LONG, "faction": code, "army": armies[k], "mode": mode, "elo": 2_145 - 10 * (i * 5 + k),
                "rank": 20, "wins": 1_234, "losses": 1_234, "streak": 12 - 6 * k as i32, "verified": true, "global_elo": 1_900.0
            }));
            boards.push(serde_json::json!({
                "mode": mode, "army": armies[k], "rank": 14, "best_rank": 15, "leaderboard_rank": 12_034,
                "wins": 12_340, "losses": 12_340, "streak": 2, "drops": 17, "disputes": 0
            }));
        }
    }
    let matches: Vec<_> = (0..40)
        .map(|i| {
            let player = |n: usize| {
                let axis = n.is_multiple_of(2);
                serde_json::json!({
                    "name": if n == 0 { LONG.to_string() } else { format!("{} {n}", &LONG[..30]) },
                    "faction": if axis { "german" } else { "british" }, "army": "x", "team": u8::from(!axis),
                    "elo": 1_500, "elo_change": if axis { 12 } else { -12 }, "party": false
                })
            };
            serde_json::json!({
                "mode": if i % 2 == 0 { "4v4" } else { "1v1" }, "map": "A Map With Quite A Long Name Indeed", "duration_secs": 5_999,
                "winning_team": 0, "ended_at": format!("2026-01-{:02}T12:00:00Z", i % 28 + 1), "players": (0..8).map(player).collect::<Vec<_>>()
            })
        })
        .collect();
    let coh2: Vec<_> = (0..10u64)
        .map(|i| {
            serde_json::json!({
                "match_id": i, "finished_epoch_secs": 1_600_000_000 + i, "map_name": "Crossing in the Woods", "mode": "2v2",
                "army": "Wehrmacht", "won": i % 2 == 0, "duration_secs": 1_500, "source": "coh2"
            })
        })
        .collect();
    let career = serde_json::json!({
        "name": LONG,
        "player": { "name": LONG, "verified": true, "country_code": "US", "coh2_imported_rank": 14, "coh2_imported_elo": 1540.0 },
        "ratings": ratings, "matches": matches, "coh2_boards": boards, "coh2_recent_matches": coh2
    });
    career.to_string().leak()
}

fn profile_app(w: f32, h: f32, answer: &'static str) -> App {
    let (origin, _) = site(move |_| answer);
    let mut app = ui_app(w, h);
    let mut online = OnlineState::default();
    online.site.origin = Some(origin);
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.player_name = "Boris".into();
    app.init_resource::<crate::input::PlayerControlState>()
        .insert_resource(online)
        .insert_resource(lobby)
        .add_plugins((PlayerCardsPlugin, crate::lobby::escape_stack::EscapeStackPlugin))
        .add_systems(PreUpdate, |mut online: ResMut<OnlineState>| poll_site(&mut online));
    spawn_screen(&mut app, |_, _| {});
    app
}

fn settle(app: &mut App) {
    (0..5).for_each(|_| app.update());
}

fn press<T: Component + PartialEq + std::fmt::Debug>(app: &mut App, want: T) {
    let on = with::<T>(app).into_iter().find(|e| app.world().get::<T>(*e) == Some(&want));
    let on = on.unwrap_or_else(|| panic!("{want:?} is not there"));
    app.world_mut().entity_mut(on).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    if let Ok(mut e) = app.world_mut().get_entity_mut(on) {
        e.insert(Interaction::None);
    }
    settle(app);
}

fn open(app: &mut App, name: &str) {
    app.world_mut().resource_mut::<PlayerCardRegistry>().show_named(name);
    let start = Instant::now();
    while app.world().resource::<OnlineState>().site.news == 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "the site never answered");
        std::thread::sleep(Duration::from_millis(3));
        app.update();
    }
    settle(app);
}

fn on_screen<T: Component>(app: &mut App) -> usize {
    with::<T>(app).into_iter().filter(|e| rect_of(app.world(), *e).is_some()).count()
}

fn labels(app: &mut App) -> Vec<String> {
    let all = with::<Text>(app).into_iter().filter(|e| rect_of(app.world(), *e).is_some());
    all.map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect()
}

#[test]
fn the_time_of_a_match_is_read() {
    let of = |at: &str| serde_json::from_value::<SiteMatch>(serde_json::json!({ "ended_at": at })).unwrap().ended_unix;
    assert_eq!(of("1970-01-01T00:00:00Z"), 0);
    assert_eq!(of("2000-02-29T00:00:00Z"), 951_782_400);
    assert_eq!(of("2026-12-31T23:59:59Z"), 1_798_761_599);
    assert_eq!((of(""), of("yesterday"), of("1969-12-31T00:00:00Z")), (0, 0, 0));
}

/// Both pages with everything in them, in every window: inside the frame, columns apart, and
/// the last line can be scrolled to and no further.
#[test]
fn the_sheet_fits_every_window() {
    let career = full_career();
    for (w, h) in SIZES {
        let mut app = profile_app(w, h, career);
        open(&mut app, LONG);
        press(&mut app, CardButton::Stats);
        assert_eq!((on_screen::<ProfileSheet>(&mut app), on_screen::<CardBody>(&mut app)), (1, 0), "in the card's place");
        for tab in [Tab::Standings, Tab::Matches] {
            press(&mut app, ProfileButton::Tab(tab));
            if tab == Tab::Matches {
                let newest = with::<ProfileButton>(&mut app).into_iter().find_map(|e| match app.world().get(e) {
                    Some(ProfileButton::Match(ended)) => Some(*ended),
                    _ => None,
                });
                press(&mut app, ProfileButton::Match(newest.unwrap()));
                assert_eq!(on_screen::<MatchPlayerName>(&mut app), 8);
            }
            let what = format!("{w}x{h} {tab:?}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0);
            let place = |app: &mut App, e: Entity| rect_of(app.world(), e).unwrap();
            let sheet = with::<ProfileSheet>(&mut app)[0];
            let sheet = place(&mut app, sheet);
            assert!(screen.contains(sheet.min) && screen.contains(sheet.max), "{what}: {sheet:?}");
            let page = with::<ProfilePage>(&mut app)[0];
            let texts: Vec<Rect> = with::<Text>(&mut app)
                .into_iter()
                .filter(|e| !app.world().get::<Text>(*e).unwrap().0.is_empty())
                .filter_map(|e| rect_of(app.world(), e))
                .collect();
            for (i, a) in texts.iter().enumerate() {
                assert!(a.min.x > sheet.min.x + FRAME_PX && a.max.x < sheet.max.x - FRAME_PX, "{what}: {a:?} on the rivets");
                assert!(texts[i + 1..].iter().all(|b| !overlap(*a, *b)), "{what}: {a:?} under another");
            }
            let pane = with::<ProfilePane>(&mut app)[0];
            for _ in 0..60 {
                let window = Entity::PLACEHOLDER;
                app.world_mut().write_message(MouseWheel { phase: bevy::input::touch::TouchPhase::Moved, unit: MouseScrollUnit::Line, x: 0.0, y: -1.0, window });
                app.update();
            }
            settle(&mut app);
            let (pane, page) = (place(&mut app, pane), place(&mut app, page));
            assert!((page.max.y - pane.max.y).abs() < 2.0 || page.max.y < pane.max.y, "{what}: {page:?} in {pane:?}");
            assert!(page.max.y > pane.min.y + 60.0, "{what}: scrolled past the end");
        }
    }
}

/// The filters, the teams of a match, and a click on a name in it.
#[test]
fn matches_are_filtered_and_open_into_teams() {
    let mut app = profile_app(1920.0, 1080.0, full_career());
    open(&mut app, LONG);
    press(&mut app, CardButton::Stats);
    let shown = labels(&mut app);
    for want in ["POZ2 AUTOMATCH", "COH2 CAREER", "2,145", "#1000", "1234-1234", "50%", "12 won", "12 lost"] {
        assert!(shown.iter().any(|t| t == want), "{want} is missing from {shown:?}");
    }
    press(&mut app, ProfileButton::Tab(Tab::Matches));
    let count = |app: &mut App, badge: &str| labels(app).iter().filter(|t| *t == badge).count();
    // One of each is the caption of a filter.
    assert_eq!((count(&mut app, "POZ2") - 1, count(&mut app, "CoH2") - 1), (40, 10), "newest first, both games");
    press(&mut app, ProfileButton::Game(Some(Game::Coh2)));
    assert_eq!((count(&mut app, "POZ2") - 1, count(&mut app, "CoH2") - 1), (0, 10));
    press(&mut app, ProfileButton::Mode(Some(TeamSize::OneVOne)));
    assert!(labels(&mut app).iter().any(|t| t == "No match of theirs is known here."));
    press(&mut app, ProfileButton::Game(None));
    assert_eq!((count(&mut app, "POZ2") - 1, count(&mut app, "CoH2") - 1), (20, 0));
    press(&mut app, ProfileButton::Mode(Some(TeamSize::FourVFour)));

    let newest = with::<ProfileButton>(&mut app).into_iter().find_map(|e| match app.world().get(e) {
        Some(ProfileButton::Match(ended)) => Some(*ended),
        _ => None,
    });
    let newest = newest.unwrap();
    press(&mut app, ProfileButton::Match(newest));
    let teams = labels(&mut app);
    let at = |line: &str| teams.iter().position(|t| t == line).unwrap_or_else(|| panic!("{line}: {teams:?}"));
    assert!(at("ALLIES  \u{b7}  lost") < at("AXIS  \u{b7}  won"), "the Allies first, whichever team they were");
    press(&mut app, ProfileButton::Match(newest));
    assert_eq!(on_screen::<MatchPlayerName>(&mut app), 0, "folded up again");
    press(&mut app, ProfileButton::Match(newest));
    let other = format!("{} 3", &LONG[..30]);
    press(&mut app, PlayerNameLink(other.clone()));
    assert_eq!(app.world().resource::<PlayerCardRegistry>().inspected_player.as_deref(), Some(other.as_str()));
    assert_eq!((on_screen::<ProfileSheet>(&mut app), on_screen::<CardBody>(&mut app)), (0, 1), "their card");
}

/// Escape goes back to the card and then closes it; a click outside closes both.
#[test]
fn escape_steps_back_and_a_click_outside_closes() {
    let mut app = profile_app(1920.0, 1080.0, r#"{"name":null}"#);
    open(&mut app, "Nobody");
    press(&mut app, CardButton::Stats);
    let is_open = |app: &mut App| (on_screen::<ProfileSheet>(app), on_screen::<CardBody>(app));
    assert_eq!(is_open(&mut app), (1, 0));
    for want in [(0, 1), (0, 0)] {
        crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
        settle(&mut app);
        assert_eq!(is_open(&mut app), want);
    }
    open(&mut app, "Nobody");
    press(&mut app, CardButton::Stats);
    press(&mut app, ProfileButton::Close);
    assert_eq!(is_open(&mut app), (0, 0));
}

/// While the site is asked the card is up already, and its answer changes neither the size of
/// the card nor the place of its buttons.
#[test]
fn an_answer_changes_the_card_in_place() {
    let mut app = profile_app(1920.0, 1080.0, full_career());
    app.world_mut().resource_mut::<PlayerCardRegistry>().show_looked_up(PlayerCardView {
        mode_elo: 1500.0,
        best_position: Some(3),
        best_position_mode: "1v1".into(),
        ..PlayerCardView::new(LONG, "german", 0)
    });
    app.update();
    app.update();
    assert_eq!(on_screen::<CardBody>(&mut app), 1, "at once");
    let place = |app: &mut App| {
        let buttons = with::<CardButton>(app);
        let rects: Vec<_> = buttons.iter().map(|e| rect_of(app.world(), *e)).collect();
        (buttons, rects, with::<CardBody>(app))
    };
    let before = place(&mut app);
    let start = Instant::now();
    while !labels(&mut app).iter().any(|t| t == "COH2 STANDINGS") {
        assert!(start.elapsed() < Duration::from_secs(20), "the site never answered");
        assert_eq!(on_screen::<CardBody>(&mut app), 1, "never gone");
        app.update();
    }
    settle(&mut app);
    let after = place(&mut app);
    assert_eq!((&before.0, &before.2), (&after.0, &after.2), "the same buttons on the same card");
    let grown = after.1[0].unwrap().min.y - before.1[0].unwrap().min.y;
    // One more line: the imported rank.
    assert!(grown.abs() < 14.0, "{before:?} {after:?}");
    // Asking again keeps what is there.
    app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
        online.site.refresh(LONG, world.resource::<LobbyState>());
    });
    app.update();
    assert!(labels(&mut app).iter().any(|t| t == "COH2 STANDINGS"));
}
