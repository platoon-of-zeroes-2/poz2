//! Whom the drawer lists for a name that several players have, and that a click asks that one.

use super::*;
use crate::lobby::friends_ui::tests::{LONG, Player, matchmaker, sheet_app};
use crate::lobby::online::apply_mm_message;
use crate::party_and_ladder::tests::{SIZES, check_layout, settle};
use crate::site_ladder::tests::site;
use crate::ui_chrome_tests::{rect_of, with};
use crate::ui_button::Interaction;

const TWO: [&str; 2] = ["Anna#0011", "Anna#0022"];

fn boris() -> LobbyState {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.player_name = "Boris".into();
    lobby
}

fn many(name: &str) -> String {
    format!("2 players are called \"{name}\". Add your friend by name and tag: {name}#0011, {name}#0022.")
}

/// The server has refused `name`. Nobody has been told apart yet.
fn refuse(online: &mut OnlineState, name: &str) {
    online.social.friends.asked = Some(Instant::now());
    apply_mm_message(online, &mut boris(), DirectoryMsg::Error { message: many(name) });
}

fn card(namesakes: &[&str]) -> PlayerCard {
    PlayerCard { name: "Anna".into(), namesakes: namesakes.iter().map(|n| n.to_string()).collect(), ..PlayerCard::default() }
}

fn names(online: &OnlineState) -> Vec<String> {
    online.social.friends.which.as_ref().map_or_else(Vec::new, |which| which.picks.iter().map(|pick| pick.name.clone()).collect())
}

fn note(online: &OnlineState) -> &str {
    online.social.friends.note.as_ref().map_or("", |(line, ..)| line)
}

fn poll_until(online: &mut OnlineState, lobby: &LobbyState, done: impl Fn(&FriendsState) -> bool) {
    let start = Instant::now();
    while !done(&online.social.friends) {
        poll(&mut online.social.friends, lobby);
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", online.social.friends.which);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The whole way, with a server that knows two players of the name.
#[test]
fn a_name_of_two_players_is_asked_about_and_the_one_picked_gets_the_request() {
    let mm = matchmaker();
    let (mut one, mut other, mut boris) = (Player::new(&mm, "Anna"), Player::new(&mm, "Anna"), Player::new(&mm, "Boris"));
    add_friend(&mut boris.online, &mut boris.lobby, "anna");
    boris.until("the two", |online| names(online).len() == 2);
    let friends = &boris.online.social.friends;
    assert!(!friends.has_asked("anna"), "nobody was asked");
    let tag_of = |player: &Player| poz2_net::discriminator_from_pubkey(&player.lobby.pubkey_hex().unwrap()).unwrap();
    let wanted = format!("Anna#{}", tag_of(&other));
    let at = names(&boris.online).iter().position(|name| *name == wanted).expect("by name and tag");
    boris.press(FriendsButton::Pick(at as u8));
    assert!(boris.online.social.friends.which.is_none(), "the question is answered");
    other.until("request", |online| !online.social.friends.questions.is_empty());
    one.until("nothing", |_| true);
    assert!(one.online.social.friends.questions.is_empty(), "the namesake hears nothing of it");

    other.press(FriendsButton::ToastAccept);
    boris.until("friend", |online| online.social.friends.online_count() == 1);
    let friends = &boris.online.social.friends;
    assert_eq!(friends.friends[0].pubkey_hex, other.lobby.pubkey_hex().unwrap());
    assert!(friends.is_friend(&wanted) && !friends.is_friend(&format!("Anna#{}", tag_of(&one))));
    // The other of them can still be added, with the tag.
    add_friend(&mut boris.online, &mut boris.lobby, &format!("Anna#{}", tag_of(&one)));
    one.until("request", |online| !online.social.friends.questions.is_empty());
}

#[test]
fn the_site_says_what_tells_them_apart() {
    const ANSWER: &str = r#"{"name":null,"player":null,"ratings":[],"matches":[],"coh2_boards":[],"coh2_recent_matches":[],"candidates":[
        {"name":"Anna#0022","player_id":"00000000000000aa","discriminator":"0022","verified":true,"country_code":"US","global_elo":1642.0},
        {"name":"Anna#0033","player_id":"00000000000000bb","discriminator":"0033","verified":false,"country_code":null,"global_elo":null}
    ]}"#;
    let (origin, _) = site(|_| ANSWER);
    let mut online = OnlineState::default();
    online.site.origin = Some(origin);
    let lobby = boris();
    refuse(&mut online, "Anna");
    namesakes_arrived(&mut online, &lobby, "Anna", Some(&card(&TWO)));
    assert_eq!(names(&online), TWO, "the server alone is enough for a list");
    poll_until(&mut online, &lobby, |friends| !friends.which.as_ref().unwrap().waits());
    // Each of them once, in the order they had, and whom only the site knows below.
    assert_eq!(names(&online), ["Anna#0011", "Anna#0022", "Anna#0033"]);
    let which = online.social.friends.which.as_ref().unwrap();
    let lines: Vec<String> = which.picks.iter().map(|pick| pick.line(false)).collect();
    assert_eq!(lines, ["Nothing else is known.", "1,642 ELO \u{b7} \u{2605} Verified \u{b7} US", "Unrated \u{b7} Not verified"]);
}

#[test]
fn the_player_and_their_friends_are_not_on_the_list() {
    let mm = matchmaker();
    let mut anna = Player::new(&mm, "Anna");
    let own = poz2_net::format_tag("Anna", &anna.lobby.pubkey_hex().unwrap());
    let friend = FriendEntry { pubkey_hex: format!("{:064x}", 5), name: "Anna".into(), verified: true, status: FriendStatus::InMenu };
    let theirs = poz2_net::format_tag("Anna", &friend.pubkey_hex);
    anna.online.social.friends.friends = vec![friend];
    for (others, left) in [(vec![TWO[0]], 1), (vec![], 0)] {
        refuse(&mut anna.online, "Anna");
        let all: Vec<&str> = [own.as_str(), theirs.as_str()].into_iter().chain(others).collect();
        namesakes_arrived(&mut anna.online, &anna.lobby, "Anna", Some(&card(&all)));
        assert_eq!(names(&anna.online).len(), left);
    }
    assert!(note(&anna.online).contains("on your friends list already"), "{}", note(&anna.online));
}

#[test]
fn an_answer_to_an_older_question_is_dropped() {
    let mut online = OnlineState::default();
    let lobby = boris();
    refuse(&mut online, "Clara");
    refuse(&mut online, "Anna");
    namesakes_arrived(&mut online, &lobby, "Clara", Some(&card(&["Clara#0011", "Clara#0022"])));
    assert!(names(&online).is_empty() && online.social.friends.which.as_ref().is_some_and(Which::waits));
    // Nor does somebody of another name get on the list.
    namesakes_arrived(&mut online, &lobby, "Anna", Some(&card(&["Clara#0011", TWO[0], "Anna"])));
    assert_eq!(names(&online), [TWO[0]]);
    // Another request, or CANCEL, ends the question.
    online.social.friends.refused("No player is called Zed.".into());
    namesakes_arrived(&mut online, &lobby, "Anna", Some(&card(&TWO)));
    assert!(online.social.friends.which.is_none());
}

#[test]
fn without_an_answer_the_player_is_told_what_to_do() {
    let mut online = OnlineState::default();
    let lobby = boris();
    refuse(&mut online, "Anna");
    poll(&mut online.social.friends, &lobby);
    assert!(online.social.friends.which.is_some(), "there is still time");
    online.social.friends.which.as_mut().unwrap().server = Instant::now().checked_sub(ANSWER_FOR);
    poll(&mut online.social.friends, &lobby);
    assert!(online.social.friends.which.is_none());
    assert!(note(&online).contains("add Anna#1234"), "{}", note(&online));
    // An old server has no card for the name.
    refuse(&mut online, "Anna");
    namesakes_arrived(&mut online, &lobby, "Anna", None);
    assert!(online.social.friends.which.is_none() && note(&online).contains("add Anna#1234"));
}

#[test]
fn any_other_refusal_asks_nothing() {
    let mut online = OnlineState::default();
    refused(&mut online, "No player is called \"Zed\".".into());
    assert!(online.social.friends.which.is_none());
    assert_eq!(name_of_many(&many("Fox \"1\". players")), Some("Fox \"1\". players"));
}

/// The list stands in the drawer in every window, however long the name and however many have it.
#[test]
fn the_list_fits_every_window_and_a_click_adds_that_one() {
    for (w, h) in SIZES {
        for (name, n) in [("Anna", 2), (LONG, 8), ("Anna", 0)] {
            let mut app = sheet_app(w, h);
            let mut online = app.world_mut().resource_mut::<OnlineState>();
            online.social.open_drawer(DrawerTab::Friends);
            refuse(&mut online, name);
            let all: Vec<String> = (0..n).map(|i| format!("{name}#{i:04}")).collect();
            let which = online.social.friends.which.as_mut().unwrap();
            all.iter().for_each(|one| which.add(one, None, |_| false));
            settle(&mut app);
            check_layout(&mut app, &format!("{w}x{h}, {n} of {name}"));
            let adds: Vec<Entity> = with::<FriendsButton>(&mut app)
                .into_iter()
                .filter(|e| matches!(app.world().get(*e), Some(FriendsButton::Pick(_))) && rect_of(app.world(), *e).is_some())
                .collect();
            assert!(adds.len() <= n && (n == 0 || !adds.is_empty()), "{w}x{h}: {} of {n}", adds.len());
            let rest = with::<PickText>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&PickText::Rest)).unwrap();
            let line = app.world().get::<Text>(rest).unwrap().0.clone();
            match n - adds.len() {
                _ if n == 0 => assert!(line.starts_with("Asking who"), "{line}"),
                0 => assert_eq!(line, ""),
                more => assert!(line.starts_with(&format!("{more} more.")), "{line}"),
            }
            let Some(add) = adds.first() else { continue };
            app.world_mut().entity_mut(*add).insert(Interaction::Pressed);
            app.world_mut().run_schedule(Update);
            let friends = &app.world().resource::<OnlineState>().social.friends;
            assert!(friends.has_asked(&all[0]) && friends.which.is_none(), "{:?}", friends.requested);
        }
    }
}
