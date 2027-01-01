//! The friends list and the notice in the corner, against a real
//! matchmaker and on every window.

use std::sync::Arc;

use poz2_net::{MatchmakerConfig, MatchmakerServer, PartyMember, PartyView, PlayerIdentity, SessionConfig};

use super::*;
use crate::lobby::online::{M78Button, apply_mm_message, apply_online_button, poll_automatch};
use crate::party_and_ladder::tests::{SIZES, check_layout, settle};
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{plate_of, rect_of, ui_app, with};

pub(crate) const LONG: &str = "Oberstleutnant Wolfgang Longname";

/// `n` friends and two requests of players with long names.
pub(crate) fn stage_friends(online: &mut OnlineState, n: usize) {
    const DOING: [FriendStatus; 4] = [FriendStatus::InMenu, FriendStatus::InQueue, FriendStatus::InMatch, FriendStatus::Offline];
    let friends = (0..n)
        .map(|i| FriendEntry {
            pubkey_hex: format!("{i:064x}"),
            name: format!("{i} {LONG}"),
            verified: true,
            status: DOING[i % 4],
        })
        .collect();
    let request = |i: usize| FriendRequestView {
        from_pubkey_hex: format!("{:064x}", 900 + i),
        from_name: format!("{i} {LONG}"),
        created_unix: 1,
    };
    apply_message(online, DirectoryMsg::FriendsList { friends, incoming_requests: (0..2.min(n)).map(request).collect() });
}

/// A party of `n` with this player at its head.
pub(crate) fn stage_party(online: &mut OnlineState, n: usize) {
    let member = |i: usize| PartyMember { name: format!("{i} {}", &LONG[..28]), faction: "german".into(), alt_faction: None, pool: Vec::new(), alt_pool: Vec::new(), ready: i > 0 };
    let party = PartyView {
        code: "WMQ8KW".into(),
        mode: TeamSize::FourVFour,
        both_sides: false,
        members: (0..n).map(member).collect(),
        you: 0,
        queued: false,
        blocked: None,
    };
    apply_mm_message(online, &mut LobbyState::new(Vec::new(), "maps/test.sgb", true), DirectoryMsg::PartyState(party));
}

pub(crate) fn invitation(from: &str) -> DirectoryMsg {
    DirectoryMsg::PartyInviteReceived {
        party_code: "WMQ8KW".into(),
        from_name: from.into(),
        from_pubkey: "0a".into(),
        member_count: 2,
        max_members: 4,
    }
}

/// Somebody at a computer of their own.
pub(crate) struct Player {
    pub(crate) online: OnlineState,
    pub(crate) lobby: LobbyState,
}

impl Player {
    pub(crate) fn new(mm: &MatchmakerServer, name: &str) -> Self {
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.player_name = name.into();
        lobby.identity = Some(Arc::new(PlayerIdentity::generate().unwrap()));
        lobby.ranked.server_addr = format!("127.0.0.1:{}", mm.local_addr().port() - 1);
        let mut player = Self { online: OnlineState::default(), lobby };
        connect_quietly(&mut player.online, &mut player.lobby);
        player.until("the friends list", |online| online.social.friends.listed);
        player
    }

    #[track_caller]
    pub(crate) fn until(&mut self, what: &str, done: impl Fn(&OnlineState) -> bool) {
        let start = Instant::now();
        while !done(&self.online) {
            poll_automatch(&mut self.online, &mut self.lobby);
            assert!(start.elapsed() < Duration::from_secs(20), "{}: no {what}, {:?}", self.lobby.player_name, self.online.social);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn press(&mut self, button: FriendsButton) {
        apply_button(&mut self.online, &mut self.lobby, button);
    }

    fn friends(&self) -> &FriendsState {
        &self.online.social.friends
    }
}

pub(crate) fn matchmaker() -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, ..SessionConfig::default() },
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

/// Asked, accepted, invited and joined, with nothing but the buttons.
#[test]
fn a_friend_is_added_invited_and_joins_the_party() {
    let mm = matchmaker();
    let (mut anna, mut boris) = (Player::new(&mm, "Anna"), Player::new(&mm, "Boris"));
    for (typed, why) in [("", "Type your friend"), ("anna", "That is you")] {
        anna.online.social.friends.typed = typed.into();
        anna.press(FriendsButton::Add);
        assert!(anna.friends().note.as_ref().is_some_and(|(line, good, _)| line.starts_with(why) && !good), "{typed}");
    }
    anna.online.social.friends.typed = "Boris".into();
    anna.press(FriendsButton::Add);
    boris.until("request", |online| !online.social.friends.questions.is_empty());
    assert!(boris.friends().chime, "it is heard");
    assert!(toast_text(boris.friends()).unwrap().0.contains("Anna wants to be your friend"));
    boris.press(FriendsButton::ToastAccept);
    for player in [&mut anna, &mut boris] {
        player.until("friend", |online| online.social.friends.online_count() == 1);
    }

    // One click opens a party and sends the invitation.
    anna.press(FriendsButton::Invite(FriendList::Drawer, 0));
    anna.until("party", |online| online.social.party.is_some());
    boris.until("invitation", |online| !online.social.friends.questions.is_empty());
    let (title, ..) = toast_text(boris.friends()).unwrap();
    assert_eq!(title, "\u{2605} Anna invited you to their Party (1/4)");
    // From wherever they are, accepting ends in the War Room with the party.
    boris.online.social.open = Some(Sheet::Ladder);
    boris.press(FriendsButton::ToastAccept);
    assert!(boris.online.automatch_open && boris.friends().questions.is_empty());
    for player in [&mut anna, &mut boris] {
        player.until("full party", |online| online.social.party.as_ref().is_some_and(|p| p.members.len() == 2));
    }

    // Leaving and saying no tells whoever asked.
    apply_online_button(&mut boris.online, &mut boris.lobby, M78Button::CloseAutomatch);
    send_mm(&mut boris.online, DirectoryMsg::PartyLeave);
    anna.until("a place", |online| online.social.party.as_ref().is_some_and(|p| p.members.len() == 1));
    anna.online.social.friends.invited.clear();
    boris.until("no party", |online| online.social.party.is_none());
    anna.press(FriendsButton::Invite(FriendList::Drawer, 0));
    boris.until("invitation", |online| !online.social.friends.questions.is_empty());
    boris.press(FriendsButton::ToastDecline);
    assert!(!boris.online.automatch_open);
    anna.until("answer", |online| {
        online.social.friends.note.as_ref().is_some_and(|(line, ..)| line.contains("Boris cannot join"))
    });

    // Removing asks once more.
    anna.press(FriendsButton::Remove(0));
    assert!(anna.friends().is_friend("boris"));
    anna.press(FriendsButton::Remove(0));
    anna.until("empty list", |online| !online.social.friends.is_friend("Boris"));
}

/// What the server refuses about friends is told in the corner. The search goes on.
#[test]
fn a_search_survives_a_refused_friend() {
    let mm = matchmaker();
    let mut anna = Player::new(&mm, "Anna");
    apply_online_button(&mut anna.online, &mut anna.lobby, M78Button::AmFind);
    anna.until("queue", |online| online.queue.is_some());
    anna.online.social.friends.typed = "Nobody At All".into();
    anna.press(FriendsButton::Add);
    anna.until("refusal", |online| online.social.friends.note.as_ref().is_some_and(|(_, good, _)| !good));
    assert!(anna.online.searching() && anna.online.queue.is_some(), "{}", anna.online.am_status);
    // Any other refusal still ends it.
    let refused = DirectoryMsg::Error { message: "Update the game to queue.".into() };
    anna.online.social.friends.asked = None;
    apply_mm_message(&mut anna.online, &mut anna.lobby, refused);
    assert!(!anna.online.searching());
}

pub(crate) fn sheet_app(w: f32, h: f32) -> App {
    let mut app = ui_app(w, h);
    app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true)).init_resource::<OnlineState>();
    app.add_plugins((crate::party_and_ladder::PartyAndLadderPlugin, FriendsPlugin { live: false }));
    app.init_resource::<ButtonInput<KeyCode>>();
    app.add_systems(Update, crate::lobby::fit_lobby_button_labels);
    settle(&mut app);
    app
}

/// The notice in the corner, at every size and with the longest names. ([`super::drawer`]'s tests
/// have the drawer.)
#[test]
fn the_notice_fits_every_window() {
    for (w, h) in SIZES {
        let mut app = sheet_app(w, h);
        let toast = with::<FriendToast>(&mut app)[0];
        settle(&mut app);
        assert!(rect_of(app.world(), toast).is_none(), "nothing to say");
        apply_message(&mut app.world_mut().resource_mut::<OnlineState>(), invitation(LONG));
        check_layout(&mut app, &format!("{w}x{h}, invited"));
        assert_eq!(plate_of(&app, toast), Some(Plate::RivetedFrame));
        assert!(app.world().get::<GlobalZIndex>(toast).unwrap().0 > CARD_Z, "over everything the menus open");
        let accept = with::<FriendsButton>(&mut app)
            .into_iter()
            .find(|e| app.world().get(*e) == Some(&FriendsButton::ToastAccept) && rect_of(app.world(), *e).is_some())
            .expect("a way to accept");
        app.world_mut().entity_mut(accept).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        assert!(app.world().resource::<OnlineState>().automatch_open);
    }
}

/// The address box may point at another server by the time a friend calls. The party is on the
/// connection the invitation came over, and so are the friends.
#[test]
fn accepting_keeps_the_connection_the_party_is_on() {
    let mm = matchmaker();
    let (mut anna, mut boris) = (Player::new(&mm, "Anna"), Player::new(&mm, "Boris"));
    boris.lobby.ranked.server_addr = "127.0.0.1:1".into();
    add_friend(&mut boris.online, &mut boris.lobby, "Anna");
    assert!(boris.friends().has_asked("anna"));
    anna.until("request", |online| !online.social.friends.questions.is_empty());
    anna.press(FriendsButton::ToastAccept);
    anna.until("friend", |online| online.social.friends.online_count() == 1);
    crate::party_and_ladder::open_sheet(&mut boris.online, &mut boris.lobby, Sheet::Friends);
    anna.press(FriendsButton::Invite(FriendList::Drawer, 0));
    boris.until("invitation", |online| !online.social.friends.questions.is_empty());
    boris.press(FriendsButton::ToastAccept);
    assert!(boris.online.automatch_open);
    for player in [&mut anna, &mut boris] {
        player.until("full party", |online| online.social.party.as_ref().is_some_and(|p| p.members.len() == 2));
    }
}

/// Another server is asked for its own friends lists: nothing of the last one's stays on screen.
#[test]
fn another_server_starts_without_friends() {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.ranked.server_addr = "127.0.0.1:1".into();
    let mut online = OnlineState::default();
    stage_friends(&mut online, 3);
    apply_message(&mut online, invitation("Anna"));
    crate::lobby::online::ensure_matchmaker(&mut online, &mut lobby);
    let friends = &online.social.friends;
    assert!(friends.friends.is_empty() && friends.pending_len() == 0 && !friends.listed);
}

/// What the server refuses is told once, in the corner, and no button claims it was done.
#[test]
fn a_refusal_takes_back_what_was_said() {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let mut online = OnlineState::default();
    let refuse = |online: &mut OnlineState, lobby: &mut LobbyState, message: &str| {
        apply_mm_message(online, lobby, DirectoryMsg::Error { message: message.into() });
    };
    stage_friends(&mut online, 1);
    let friends = &mut online.social.friends;
    friends.asked(&DirectoryMsg::AddFriend { target_name: "Zed".into() });
    friends.requested = Some("Zed".into());
    refuse(&mut online, &mut lobby, "No verified player is called Zed.");
    assert!(!online.social.friends.has_asked("Zed"));

    // Not a word about friends, and yet the answer to the invitation.
    let stats = "Ranked Automatch requires unmodified retail CoH2 stats.";
    let key = online.social.friends.friends[0].pubkey_hex.clone();
    online.social.friends.asked = Some(Instant::now());
    online.social.friends.invited.insert(key.clone(), Instant::now());
    refuse(&mut online, &mut lobby, stats);
    assert!(!online.social.friends.was_invited(&key));
    assert!(online.social.friends.note.as_ref().is_some_and(|(line, good, _)| line == stats && !good));

    // The same words end a search the queue has not confirmed.
    online.social.friends.asked = Some(Instant::now());
    online.social.friends.invited.insert(key, Instant::now());
    online.am_since = Some(Instant::now());
    refuse(&mut online, &mut lobby, stats);
    assert!(!online.searching());
}

/// A server of before the friends lists refuses the question for one and hangs up. The search
/// that went out right behind it is still wanted.
#[test]
fn an_old_servers_refusal_of_the_list_does_not_end_the_search() {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let mut online = OnlineState::default();
    online.am_since = Some(Instant::now());
    online.social.friends.asked(&DirectoryMsg::QueryFriends);
    let message = "this is the POZ2 matchmaker (0.95); it speaks directory messages only".to_string();
    apply_mm_message(&mut online, &mut lobby, DirectoryMsg::Error { message });
    assert!(online.searching());
    assert!(online.social.friends.hung_up("old.example:7001"), "and it is asked again without the list");
}

/// The War Room lies under the books and cards an invitation can be accepted over.
#[test]
fn accepting_clears_the_way_to_the_war_room() {
    let mut app = App::new();
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.ranked.server_addr = "127.0.0.1:1".into();
    let mut online = OnlineState::default();
    apply_message(&mut online, invitation("Anna"));
    let mut cards = crate::player_cards::PlayerCardRegistry::default();
    cards.show_named("Anna");
    app.insert_resource(lobby)
        .insert_resource(online)
        .insert_resource(cards)
        .insert_resource(crate::gui::OptionsModalState { open: true, ..default() })
        .add_systems(Update, handle_friend_buttons);
    app.world_mut().spawn((FriendsButton::ToastAccept, Interaction::Pressed));
    app.update();
    assert!(!app.world().resource::<crate::gui::OptionsModalState>().open);
    assert_eq!(app.world().resource::<crate::player_cards::PlayerCardRegistry>().inspected_player, None);
    assert!(app.world().resource::<OnlineState>().automatch_open);
}

fn friend(n: usize, name: &str) -> FriendEntry {
    FriendEntry { pubkey_hex: format!("{n:064x}"), name: name.into(), verified: true, status: FriendStatus::InMenu }
}

/// A name may be typed with its tag, the player's own name too: a namesake is somebody else.
#[test]
fn a_friend_can_be_added_by_name_and_tag() {
    let mm = matchmaker();
    let (mut anna, mut other) = (Player::new(&mm, "Anna"), Player::new(&mm, "Anna"));
    let full = |player: &Player| format_tag("Anna", &player.lobby.pubkey_hex().unwrap());
    let own = full(&anna);
    add_friend(&mut anna.online, &mut anna.lobby, &own);
    let note = |player: &Player| player.friends().note.clone().map(|(line, good, _)| (line, good)).unwrap();
    assert!(note(&anna).0.starts_with("That is you") && !note(&anna).1);
    add_friend(&mut anna.online, &mut anna.lobby, " anna ");
    assert!(note(&anna).0.contains("add their tag: anna#1234"), "{:?}", note(&anna));
    assert!(anna.friends().requested.is_none(), "neither is sent");

    let theirs = full(&other);
    add_friend(&mut anna.online, &mut anna.lobby, &theirs);
    assert_eq!(note(&anna), (format!("Friend request on its way to {theirs}."), true));
    other.until("request", |online| !online.social.friends.questions.is_empty());
    other.press(FriendsButton::ToastAccept);
    anna.until("friend", |online| online.social.friends.online_count() == 1);
    add_friend(&mut anna.online, &mut anna.lobby, &theirs);
    assert!(note(&anna).0.contains("already"), "{:?}", note(&anna));
}

#[test]
fn friends_are_told_apart_by_their_keys() {
    let mut online = OnlineState::default();
    online.social.friends.friends = vec![friend(1, "Anna")];
    let friends = &online.social.friends;
    let [one, other] = [1, 2].map(|n| format_tag("Anna", &format!("{n:064x}")));
    assert!(friends.is_friend("anna") && friends.is_friend(&one) && !friends.is_friend(&other));
    // Their ID says more than any name.
    let id = |n: usize| player_id_from_pubkey(&format!("{n:064x}"));
    assert!(friends.is_friend_id(id(1).as_deref(), "Renamed") && !friends.is_friend_id(id(2).as_deref(), "Anna"));
    assert!(friends.is_friend_id(None, "Anna"));
    // A list with both calls each by the tag, and a request to one is none to the other.
    online.social.friends.friends = vec![friend(1, &one), friend(2, &other)];
    assert!(online.social.friends.is_friend(&one) && online.social.friends.is_friend(&other));
    online.social.friends.requested = Some(one.clone());
    assert!(online.social.friends.has_asked(&one) && !online.social.friends.has_asked(&other));
}

/// A member of the party has a name and no key.
#[test]
fn a_namesake_in_the_party_is_not_the_friend() {
    let mut online = OnlineState::default();
    stage_party(&mut online, 2);
    let mut party = online.social.party.clone().unwrap();
    let mut friends = FriendsState { friends: vec![friend(1, "Anna")], ..FriendsState::default() };
    let mut seated = |friends: &FriendsState, name: &str| {
        party.members[1].name = name.into();
        friends.friends.iter().map(|friend| friends.is_in(&party, friend)).collect::<Vec<_>>()
    };
    let [one, other] = [1, 2].map(|n| format_tag("Anna", &format!("{n:064x}")));
    assert_eq!(seated(&friends, "Anna"), [true]);
    assert_eq!(seated(&friends, &one), [true]);
    assert_eq!(seated(&friends, &other), [false]);
    friends.friends = vec![friend(1, &one), friend(2, &other)];
    assert_eq!(seated(&friends, &other), [false, true]);
    assert_eq!(seated(&friends, "Anna"), [false, false], "either of them");
}
