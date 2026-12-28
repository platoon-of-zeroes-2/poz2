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
