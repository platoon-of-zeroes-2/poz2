use super::*;
use crate::party_and_ladder::tests::{SIZES, settle};
use crate::site_ladder::{poll_site, tests::site};
use crate::ui_chrome_tests::{cut_texts, lobby_app, overlap, rect_of, with};

const LONG: &str = "Oberstleutnant Wolfgang Longname";
/// Ten places on the ladder here, and no Steam account behind the name.
const ANSWER: &str = r#"{"name":"x","player":null,"ratings":[
    {"position":7,"faction":"german","mode":"1v1","elo":1500,"rank":13,"wins":3,"losses":1},
    {"position":2,"faction":"german","mode":"2v2","elo":1400,"rank":11,"wins":3,"losses":1}
]}"#;

/// A match between friends, `people` seats taken by people and the rest by the AI.
fn friends_lobby(w: f32, h: f32, people: usize) -> App {
    let (origin, _) = site(|_| ANSWER);
    let mut app = lobby_app(w, h);
    let mut online = OnlineState::default();
    online.site.origin = Some(origin);
    app.init_resource::<PlayerCardRegistry>().insert_resource(online).add_systems(
        Update,
        (|mut online: ResMut<OnlineState>| poll_site(&mut online), sync_seat_names)
            .chain()
            .after(handle_lobby_ui_and_network)
            .before(fit_lobby_button_labels),
    );
    let mut state = app.world_mut().resource_mut::<LobbyState>();
    state.player_name = LONG.into();
    let seat = state.lobby.slots[0].clone();
    state.lobby.slots.resize(8, seat);
    for (i, slot) in state.lobby.slots.iter_mut().enumerate() {
        (slot.player_id, slot.team) = (i as u8, i as u8 % 2);
        slot.controller = match i {
            0 => SlotController::Human { name: LONG.into(), connected: true },
            i if i < people => SlotController::Human { name: format!("{} {i}", &LONG[..30]), connected: true },
            _ => SlotController::TacticalAi,
        };
    }
    settle(&mut app);
    app
}

fn ranks(app: &mut App) -> Vec<(u8, String)> {
    let mut out: Vec<(u8, String)> = with::<SeatRank>(app)
        .into_iter()
        .filter(|e| rect_of(app.world(), *e).is_some())
        .filter_map(|e| match app.world().get(e) {
            Some(SeatRank::Rank(slot)) => Some((*slot, app.world().get::<Text>(e).unwrap().0.clone())),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// Everybody on a seat has their rank beside the name once the site has answered, the local
/// player by what their own key brings, and nobody gets the star of a verified player for a
/// name alone.
#[test]
fn people_have_a_rank_beside_their_name_and_a_card_behind_it() {
    for (w, h) in SIZES {
        let mut app = friends_lobby(w, h, 8);
        let start = std::time::Instant::now();
        while ranks(&mut app).len() < 7 {
            assert!(start.elapsed() < std::time::Duration::from_secs(20), "{:?}", ranks(&mut app));
            std::thread::sleep(std::time::Duration::from_millis(3));
            app.update();
        }
        assert!(ranks(&mut app).iter().all(|(slot, line)| *slot > 0 && line == "#2 \u{b7} Lv 13"), "{:?}", ranks(&mut app));
        let mut online = app.world_mut().resource_mut::<OnlineState>();
        online.my_card = Some(poz2_net::PlayerCard { verified: true, rank: 15, position: Some(1), ..Default::default() });
        settle(&mut app);
        assert_eq!(ranks(&mut app)[0], (0, "#1 \u{b7} Lv 15".into()));
        let stars: Vec<_> = with::<SeatRank>(&mut app)
            .into_iter()
            .filter(|e| rect_of(app.world(), *e).is_some())
            .filter_map(|e| app.world().get::<SeatRank>(e).copied())
            .filter(|part| matches!(part, SeatRank::Star(_)))
            .collect();
        assert_eq!(stars, [SeatRank::Star(0)], "{w}x{h}");

        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        let cards: Vec<Rect> =
            with::<LobbySlotRow>(&mut app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
        for (i, card) in cards.iter().enumerate() {
            assert!(cards[i + 1..].iter().all(|other| !overlap(*card, *other)), "{w}x{h}: {card:?}");
        }
        for e in with::<PlayerNameLink>(&mut app) {
            let Some(rect) = rect_of(app.world(), e) else { continue };
            assert!(!app.world().get::<PlayerNameLink>(e).unwrap().0.is_empty(), "{w}x{h}: {rect:?} opens nothing");
            assert!(cards.iter().any(|c| c.contains(rect.min) && c.contains(rect.max)), "{w}x{h}: {rect:?} off its card");
        }
    }
}

/// The texts of a seat, from its star to what the seat is doing, and where they are.
fn seat_texts(app: &mut App, slot: u8) -> Vec<(String, Rect)> {
    let mut texts: Vec<Entity> = with::<SeatRank>(app)
        .into_iter()
        .filter(|e| matches!(app.world().get(*e), Some(SeatRank::Star(s) | SeatRank::Rank(s) | SeatRank::Dot(s)) if *s == slot))
        .collect();
    texts.extend(with::<LobbyTextRole>(app).into_iter().filter(|e| {
        let role = app.world().get::<LobbyTextRole>(*e);
        role == Some(&LobbyTextRole::PlayerName(slot)) || role == Some(&LobbyTextRole::SeatLine(slot))
    }));
    let said = |e: &Entity| app.world().get::<Text>(*e).unwrap().0.clone();
    let shown = texts.iter().filter(|e| !said(e).is_empty());
    shown.filter_map(|e| rect_of(app.world(), *e).map(|rect| (said(e), rect))).collect()
}

/// Every text of every seat has a place of its own on the seat's card.
#[track_caller]
fn check_seats(app: &mut App, at: &str) {
    assert_eq!(cut_texts(app), Vec::<String>::new(), "{at}");
    for card in with::<LobbySlotRow>(app) {
        let slot = app.world().get::<LobbySlotRow>(card).unwrap().0;
        let Some(card) = rect_of(app.world(), card) else { continue };
        let texts = seat_texts(app, slot);
        assert!(!texts.is_empty(), "{at}: seat {slot} says nothing");
        for (i, (text, rect)) in texts.iter().enumerate() {
            assert!(card.contains(rect.min) && card.contains(rect.max), "{at}: {text:?} at {rect:?} leaves {card:?}");
            for (other, its) in &texts[i + 1..] {
                assert!(!overlap(*rect, *its), "{at}, seat {slot}: {text:?} at {rect:?} lies on {other:?} at {its:?}");
            }
        }
    }
}

/// The place, the level and what the seat is doing stand beside each other or under each other,
/// never in each other's place: in every state a seat of a hosted match or of a server's room
/// can be in, with long and short names.
#[test]
fn rank_and_state_of_a_seat_never_lie_on_each_other() {
    let names = [LONG, "Anna", "Boris Longername", "Cleo"];
    let rank_of = |i: usize| [(Some(1234), 17), (None, 5), (None, 0), (Some(1), 20)][i % 4];
    for (w, h) in SIZES {
        let mut app = friends_lobby(w, h, 8);
        for turn in 0..4 {
            let mut cards = PlayerCardRegistry::default();
            let mut state = app.world_mut().resource_mut::<LobbyState>();
            for (i, slot) in state.lobby.slots.iter_mut().enumerate() {
                let name = format!("{} {i}", names[(i / 2 + turn) % 4]);
                let (position, rank) = rank_of(i / 2 + i % 2);
                cards.set_card(i as u8, PlayerCardView { position, rank, verified: i % 3 == 0, ..PlayerCardView::new(&name, "", 0) });
                (slot.player_id, slot.team) = (i as u8, i as u8 % 2);
                slot.controller = SlotController::Human { name, connected: (i + turn) % 3 != 0 };
                slot.ready = (i + turn) % 3 == 1;
            }
            // The host's own list is what the cards show.
            state.net = NetMode::Host(NetHost::bind("127.0.0.1:0", state.lobby.clone()).unwrap());
            app.insert_resource(cards);
            settle(&mut app);
            check_seats(&mut app, &format!("{w}x{h}, hosted {turn}"));
            let line = |slot| seat_texts(&mut app, slot).into_iter().map(|(text, _)| text).collect::<Vec<_>>();
            let all: Vec<String> = (0..8).flat_map(line).collect();
            for word in ["READY", "ONLINE", "OFFLINE", "#1 \u{b7} Lv 20", "Lv 5"] {
                assert!(all.iter().any(|text| text == word), "{word} in {all:?}");
            }
        }

        let people: Vec<String> = (0..8).map(|i| format!("{} {i}", names[i / 2])).collect();
        let people: Vec<&str> = people.iter().map(String::as_str).collect();
        let mut session = session_room::tests::automatch(poz2_net::TeamSize::FourVFour, &people).lobby();
        for turn in 0..4 {
            for (i, seat) in session.seats.iter_mut().enumerate() {
                use poz2_net::SeatStatus::{Connected, Disconnected, Open};
                (seat.status, seat.ready) =
                    [(Connected, true), (Connected, false), (Open, false), (Disconnected, false)][(i / 2 + turn) % 4];
                let (position, rank) = rank_of(i / 2 + i % 2);
                let card = seat.card.as_mut().unwrap();
                (card.position, card.rank) = (position, rank);
            }
            let world = app.world_mut();
            session_view::project(&mut world.resource_mut::<LobbyState>(), &session, Some(session.seats[0].player_id));
            let mut cards = PlayerCardRegistry::default();
            cards.show_session(&session);
            app.insert_resource(cards);
            settle(&mut app);
            check_seats(&mut app, &format!("{w}x{h}, room {turn}"));
        }
    }
}

/// A computer has neither a rank nor a card.
#[test]
fn a_computer_has_no_rank() {
    let mut app = friends_lobby(1920.0, 1080.0, 1);
    settle(&mut app);
    assert!(ranks(&mut app).iter().all(|(slot, _)| *slot == 0));
    let links = with::<PlayerNameLink>(&mut app);
    let named = links.into_iter().filter(|e| !app.world().get::<PlayerNameLink>(*e).unwrap().0.is_empty()).count();
    assert_eq!(named, 1);
}
