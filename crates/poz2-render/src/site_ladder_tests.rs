use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::prelude::*;

use super::*;
use crate::lobby::profile_setup::LinkStatus;

/// A linked player who never finished an automatch here, as `/api/ladder/player` tells it.
const CAREER: &str = r#"{
    "name": "Anna",
    "player": {"name": "Anna", "verified": true, "country_code": "US", "coh2_imported_rank": 14, "coh2_imported_elo": 1540.0},
    "ratings": [],
    "matches": [],
    "coh2_boards": [
        {"mode": "1v1", "army": "Wehrmacht", "best_rank": 9, "wins": 3, "losses": 4, "streak": -1, "drops": 0, "disputes": 0},
        {"mode": "1v1", "army": "USF", "rank": 14, "best_rank": 15, "leaderboard_rank": 1203, "wins": 40, "losses": 21, "streak": 2, "drops": 1, "disputes": 0}
    ],
    "coh2_recent_matches": [
        {"match_id": 7, "started_epoch_secs": 1700000000, "finished_epoch_secs": 1700001500, "map_name": "Langreskaya", "mode": "1v1", "army": "USF", "won": true, "duration_secs": 1500, "source": "coh2"},
        {"match_id": 6, "started_epoch_secs": 1690000000, "finished_epoch_secs": 1690001000, "map_name": "Crossing in the Woods", "mode": "1v1", "army": "Wehrmacht", "won": false, "duration_secs": 1000, "source": "coh2"}
    ]
}"#;

const BOARD: &str = r#"{
    "mode": "1v1", "faction": null,
    "rows": [
        {"position": 1, "name": "Boris", "faction": "soviet", "army": "Soviet", "mode": "1v1", "elo": 1612, "rank": 15, "wins": 9, "losses": 3, "streak": 1, "verified": true, "country_code": null, "global_elo": 1612.0, "coh2_imported_rank": null, "coh2_seed": false},
        {"position": 2, "name": "Anna", "faction": "aef", "army": "USF", "mode": "1v1", "elo": 1540, "rank": 14, "wins": 0, "losses": 0, "streak": 0, "verified": true, "country_code": "US", "global_elo": 1540.0, "coh2_imported_rank": 14, "coh2_seed": true},
        {"position": 3, "name": "Cole", "faction": "", "army": "Any", "mode": "1v1", "elo": 1300, "rank": 10, "wins": 0, "losses": 0, "streak": 0, "verified": true, "country_code": null, "global_elo": 1300.0, "coh2_imported_rank": 10, "coh2_seed": true}
    ],
    "newcomers": []
}"#;

pub(crate) fn career() -> Career {
    serde_json::from_str(CAREER).unwrap()
}

fn board() -> Vec<SiteRow> {
    serde_json::from_str::<SiteBoard>(BOARD).unwrap().rows
}

/// A community site that answers whatever `answer` makes of the path, for as long as the test
/// runs. Its address, and the paths it was asked for.
pub(crate) fn site(answer: impl Fn(&str) -> &'static str + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
    let site = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", site.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let paths = asked.clone();
    std::thread::spawn(move || {
        while let Ok((mut peer, _)) = site.accept() {
            let (mut head, mut byte) = (Vec::new(), [0; 1]);
            while !head.ends_with(b"\r\n\r\n") && peer.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head);
            let path = head.split(' ').nth(1).unwrap_or_default().to_string();
            let body = answer(&path);
            paths.lock().unwrap().push(path);
            let _ = write!(
                peer,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (origin, asked)
}

fn ladder_site() -> (String, Arc<Mutex<Vec<String>>>) {
    site(|path| if path.starts_with("/api/ladder/player?") { CAREER } else { BOARD })
}

fn player(name: &str) -> LobbyState {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.identity = Some(Arc::new(poz2_net::PlayerIdentity::generate().unwrap()));
    lobby.player_name = name.into();
    lobby
}

fn poll_until(online: &mut OnlineState, what: &str, done: impl Fn(&OnlineState) -> bool) {
    let start = Instant::now();
    while !done(online) {
        poll_site(online);
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_sites_answers_are_read_as_it_writes_them() {
    let career = career();
    assert!(career.verified());
    assert_eq!((career.coh2_rank(), career.starting_elo(), career.country_code()), (Some(14), Some(1540.0), Some("US")));
    let usf = career.board(TeamSize::OneVOne, "aef").unwrap();
    assert_eq!(usf.line(), "Rank 14, place 1203  |  40W 21L");
    assert_eq!(career.board(TeamSize::OneVOne, "german").unwrap().line(), "Best rank 9  |  3W 4L");
    assert!(career.board(TeamSize::TwoVTwo, "aef").is_none());
    assert_eq!(career.best_boards()[0].army, "USF");
    assert_eq!(coh2_match_title(&career.coh2_recent_matches[0]), "1v1  |  Langreskaya  |  as USF");
    // A key nobody uses.
    let nobody: Career = serde_json::from_str(
        r#"{"name":null,"player":null,"ratings":[],"matches":[],"coh2_boards":[],"coh2_recent_matches":[]}"#,
    )
    .unwrap();
    assert!(!nobody.verified() && nobody.coh2_rank().is_none());
}

#[test]
fn the_board_lists_the_servers_players_and_then_those_with_a_coh2_rank() {
    let names = |rows: &[LadderStanding]| rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
    // Without a server the site has the whole board.
    let alone = merged(&[], &board(), TeamSize::OneVOne, 10, &Own::default());
    assert_eq!(names(&alone), ["Boris", "Anna", "Cole"]);
    assert_eq!((record_label(&alone[0]).as_str(), record_label(&alone[1]).as_str()), ("9W 3L", "from CoH2"));
    // The server's word counts for whoever it has rated.
    let rated = LadderStanding { name: "anna".into(), wins: 1, elo: 1600.0, ..alone[1].clone() };
    let both = merged(&[rated], &board(), TeamSize::OneVOne, 10, &Own::default());
    assert_eq!(names(&both), ["anna", "Cole"]);
    assert_eq!(merged(&[], &board(), TeamSize::OneVOne, 2, &Own::default()).len(), 2);
}

#[test]
fn a_linked_player_without_a_match_here_finds_their_coh2_record() {
    let (origin, asked) = ladder_site();
    let lobby = player("Anna");
    let mut online = OnlineState::default();
    online.site.origin = Some(origin);
    online.site.ask_own(&lobby);
    poll_until(&mut online, "the own record", |o| o.site.career.is_some());
    let path = asked.lock().unwrap()[0].clone();
    assert!(path.starts_with(&format!("/api/ladder/player?pubkey={}", lobby.pubkey_hex().unwrap())), "{path}");
    assert_eq!(online.site.own_board(TeamSize::OneVOne, "aef").unwrap().rank, Some(14));

    // Somebody else, by name, and only once.
    for _ in 0..3 {
        online.site.want("Cole & Co", &lobby);
    }
    poll_until(&mut online, "the other record", |o| o.site.career_of("cole & co", &lobby).is_some());
    online.site.want("Cole & Co", &lobby);
    online.site.want("Anna", &lobby);
    let paths = asked.lock().unwrap().clone();
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(paths[1].starts_with("/api/ladder/player?name=Cole%20%26%20Co&"), "{paths:?}");
}

/// The key is known to be linked by the site's word, whatever became of the server connection.
#[test]
fn the_verified_star_needs_no_server_connection() {
    let lobby = player("Anna");
    let mut online = OnlineState::default();
    assert!(!online.verified());
    assert!(online.identity_line(&lobby).0.starts_with("Not verified"));
    let linked = LinkStatus { steam_linked: true, coh2_imported_rank: Some(14), ..LinkStatus::default() };
    online.link_status = Some(linked);
    assert!(online.verified());
    assert_eq!(online.identity_line(&lobby).0, "\u{2605} Verified  |  Steam linked  |  CoH2 Rank 14");
    online.link_status = Some(LinkStatus::default());
    assert!(!online.verified());
}

#[test]
fn a_player_card_shows_the_coh2_standings_and_matches() {
    use crate::player_cards::{PlayerCardRegistry, PlayerCardView, PlayerCardsPlugin};
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, spawn_screen, ui_app};
    for (w, h) in crate::party_and_ladder::tests::SIZES {
        let (origin, _) = ladder_site();
        let mut app = ui_app(w, h);
        let mut online = OnlineState::default();
        online.site.origin = Some(origin);
        app.init_resource::<crate::input::PlayerControlState>()
            .insert_resource(online)
            .insert_resource(player("Boris"))
            .add_plugins(PlayerCardsPlugin)
            .add_systems(Update, |mut online: ResMut<OnlineState>| poll_site(&mut online));
        spawn_screen(&mut app, |_, _| {});
        app.world_mut().resource_mut::<PlayerCardRegistry>().show_looked_up(PlayerCardView::new("Anna", "aef", 0));
        let labels = |app: &mut App| {
            let world = app.world_mut();
            world.query::<&Text>().iter(world).map(|t| t.0.clone()).collect::<Vec<_>>()
        };
        let start = Instant::now();
        while !labels(&mut app).iter().any(|t| t == "COH2 STANDINGS") {
            assert!(start.elapsed() < Duration::from_secs(20), "the record never showed");
            std::thread::sleep(Duration::from_millis(5));
            app.update();
        }
        for _ in 0..3 {
            app.update();
        }
        let shown = labels(&mut app);
        for want in ["\u{2605} Verified", "14 (imported)", "1v1 USF", "Rank 14, place 1203  |  40W 21L", "1v1  |  Langreskaya  |  as USF"] {
            assert!(shown.iter().any(|t| t == want), "{want} is missing from {shown:?}");
        }
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
    }
}

/// A site that did not answer is asked again after a while, not every frame and not never.
#[test]
fn an_unanswered_question_rests_and_is_asked_again() {
    let lobby = player("Anna");
    let (origin, asked) = ladder_site();
    let mut online = OnlineState::default();
    online.site.origin = Some(origin);
    online.site.others.insert("boris".into(), None);
    online.site.failed.insert("boris".into(), Instant::now());
    online.site.want("Boris", &lobby);
    assert!(!online.site.is_asking("Boris"), "it has just failed");
    let Some(long_ago) = Instant::now().checked_sub(ASK_AGAIN) else { return };
    online.site.failed.insert("boris".into(), long_ago);
    online.site.want("Boris", &lobby);
    poll_until(&mut online, "an answer", |o| !o.site.is_asking("Boris"));
    assert_eq!(asked.lock().unwrap().len(), 1);
}

// ---- players of one name ----------------------------------------------------------------

/// A row of a site that knows tags: Anna `n` with her key.
fn anna(n: u32, name: &str, seed: bool) -> SiteRow {
    let key = format!("{n:064x}");
    SiteRow {
        position: n,
        name: name.into(),
        display_name: Some("Anna".into()),
        player_id: player_id_from_pubkey(&key),
        discriminator: poz2_net::discriminator_from_pubkey(&key),
        elo: 1500.0,
        coh2_seed: seed,
        ..board()[1].clone()
    }
}

fn tagged(n: u32) -> String {
    poz2_net::format_tag("Anna", &format!("{n:064x}"))
}

fn own(n: u32) -> Own {
    Own { name: "Anna".into(), player_id: player_id_from_pubkey(&format!("{n:064x}")) }
}

/// The names on the board of a server with rows for `server`, and of `site`.
fn names(server: &[&str], site: &[SiteRow], me: &Own) -> Vec<String> {
    let any = merged(&[], &board(), TeamSize::OneVOne, 1, me).remove(0);
    let server: Vec<LadderStanding> = server.iter().map(|name| LadderStanding { name: (*name).into(), ..any.clone() }).collect();
    merged(&server, site, TeamSize::OneVOne, 10, me).into_iter().map(|row| row.name).collect()
}

#[test]
fn the_own_row_is_on_the_merged_board_once() {
    // The server calls the player here by the plain name, and the site by the tag.
    let site = [anna(1, &tagged(1), true), anna(2, &tagged(2), true)];
    assert_eq!(names(&["Anna"], &site, &own(1)), ["Anna".to_string(), tagged(2)]);
    // Only the namesake is on the server's board.
    assert_eq!(names(&[&tagged(2)], &site, &own(1)), [tagged(2), "Anna".into()]);
    assert_eq!(names(&["Anna", &tagged(2)], &site, &own(1)), ["Anna".to_string(), tagged(2)]);
    // The site knows one Anna, and she is not the one here: the plain name would be a lie.
    assert_eq!(names(&["Anna"], &[anna(2, "Anna", true)], &own(1)), ["Anna".to_string(), tagged(2)]);
    assert_eq!(names(&["Anna"], &[anna(1, "Anna", true)], &own(1)), ["Anna"]);
}

#[test]
fn a_namesake_the_server_does_not_know_keeps_their_own_row() {
    let me = Own { name: "Boris".into(), ..own(9) };
    let site = [anna(1, &tagged(1), false), anna(2, &tagged(2), true)];
    // The server knows one Anna, the one with a match; the other is on the site only.
    assert_eq!(names(&["Anna"], &site, &me), ["Anna".to_string(), tagged(2)]);
    assert_eq!(names(&[&tagged(1), &tagged(2)], &site, &me), [tagged(1), tagged(2)]);
    // Her tag on the server and none on the site, which knows her alone.
    assert_eq!(names(&[&tagged(1)], &[anna(1, "Anna", true)], &me), [tagged(1)]);
    assert_eq!(names(&[&tagged(2)], &[anna(1, "Anna", true)], &me), [tagged(2), "Anna".into()]);
}

#[test]
fn boards_from_before_the_tags_are_merged_by_name() {
    let old = |name: &str| SiteRow { name: name.into(), ..board()[1].clone() };
    for me in [own(1), Own { player_id: None, ..own(1) }] {
        assert_eq!(names(&["anna"], &[old("Anna")], &me), ["anna"]);
    }
    let me = Own { name: "Boris".into(), ..own(9) };
    assert_eq!(names(&[&tagged(1)], &[old("Anna")], &me), [tagged(1)], "a new server beside an old site");
    assert_eq!(names(&["Anna"], &[anna(1, "Anna", true)], &me), ["Anna"], "and the other way round");
    // A plain name may look like a tagged one.
    assert_eq!(names(&["C#1999"], &[old("C#1999"), old("C#1998")], &me), ["C#1999", "C#1998"]);
}

#[test]
fn the_players_of_a_match_are_found_by_id_then_by_name() {
    let one = |name: &str, n: Option<u32>| SiteMatchPlayer {
        name: name.into(),
        player_id: n.and_then(|n| player_id_from_pubkey(&format!("{n:064x}"))),
        ..SiteMatchPlayer::default()
    };
    let of = |players: Vec<SiteMatchPlayer>| SiteMatch { players, ..SiteMatch::default() };
    let both = of(vec![one(&tagged(1), Some(1)), one(&tagged(2), Some(2))]);
    let id = |n| player_id_from_pubkey(&format!("{n:064x}"));
    let found = |m: &SiteMatch, name: &str, n: Option<u32>| m.player(name, n.and_then(id).as_deref()).map(|p| p.name.clone());
    assert_eq!(found(&both, "Anna", Some(2)), Some(tagged(2)), "the plain name is no hindrance");
    assert_eq!(found(&both, &tagged(1), None), Some(tagged(1)));
    assert_eq!(found(&both, "Anna", None), None, "it may be either");
    let old = of(vec![one("Anna", None), one("Boris", None)]);
    assert_eq!(found(&old, &tagged(1), Some(1)).as_deref(), Some("Anna"));
    assert_eq!(found(&old, "boris", None).as_deref(), Some("Boris"));
}

/// A site from before the tags has never heard of `Anna#1234`, and says nothing of candidates.
#[test]
fn an_older_site_is_asked_again_without_the_tag() {
    const NOBODY: &str = r#"{"name":null,"player":null,"ratings":[],"matches":[],"coh2_boards":[],"coh2_recent_matches":[]}"#;
    const NOBODY_NOW: &str = r#"{"name":null,"player":null,"ratings":[],"matches":[],"coh2_boards":[],"coh2_recent_matches":[],"candidates":[]}"#;
    let answer = |mut ask: Ask<Career>| loop {
        if let Some(answer) = ask.poll() {
            return answer.unwrap();
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (origin, asked) = site(|path| if path.contains("%23") { NOBODY } else { CAREER });
    assert!(answer(ask_career(&origin, "Anna#1234").unwrap()).verified());
    assert_eq!(asked.lock().unwrap().len(), 2);
    // One that knows tags is believed: Anna is somebody else.
    let (origin, asked) = site(|path| if path.contains("%23") { NOBODY_NOW } else { CAREER });
    assert!(!answer(ask_career(&origin, "Anna#1234").unwrap()).verified());
    assert_eq!(asked.lock().unwrap().len(), 1);
}
