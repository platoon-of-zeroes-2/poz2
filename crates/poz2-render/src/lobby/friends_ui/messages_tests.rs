//! What friends write to each other, over a real matchmaker and in every window.

use super::*;
use crate::lobby::friends_ui::tests::{Player, matchmaker, stage_friends};
use crate::lobby::online::search_tests::still_connecting;
use crate::party_and_ladder::PartyAndLadderPlugin;
use crate::party_and_ladder::tests::{check_layout, settle};
use crate::ui_chrome_tests::{rect_of, ui_app, with};

fn key(i: usize) -> String {
    format!("{i:064x}")
}

fn line(id: u64, outgoing: bool, text: &str) -> DirectMessage {
    DirectMessage { id, outgoing, text: text.into(), sent_unix: 1_000 * id }
}

fn talk(i: usize, unread: u32, messages: Vec<DirectMessage>) -> DirectConversation {
    DirectConversation { friend_pubkey: key(i), friend_name: format!("{i}"), unread, complete: true, messages }
}

/// Friends on a server that knows messages.
fn connected(friends: usize, conversations: Vec<DirectConversation>) -> OnlineState {
    let mut online = OnlineState::default();
    stage_friends(&mut online, friends);
    apply_message(&mut online, DirectoryMsg::DirectMessages { conversations });
    online
}

fn mail(online: &OnlineState) -> &Mail {
    &online.social.friends.mail
}

fn hears(online: &mut OnlineState, i: usize, unread: u32, message: DirectMessage) {
    let msg = DirectoryMsg::DirectMessage { friend_pubkey: key(i), friend_name: format!("{i}"), message, unread, tag: 0 };
    apply_message(online, msg);
}

/// Two friends write to each other with nothing but the buttons, and what is looked at is read.
#[test]
fn friends_write_to_each_other() {
    let mm = matchmaker();
    let (mut anna, mut boris) = (Player::new(&mm, "Anna"), Player::new(&mm, "Boris"));
    assert!(mail(&anna.online).open, "the server says so after the sign-in, with nothing to list");
    anna.online.social.friends.typed = "Boris".into();
    anna.press(FriendsButton::Add);
    boris.until("request", |online| online.social.friends.pending_len() == 1);
    boris.press(FriendsButton::Accept(FriendList::Top, 0));
    for player in [&mut anna, &mut boris] {
        player.until("friend", |online| online.social.friends.online_count() == 1);
    }

    anna.press(FriendsButton::Tab(DrawerTab::Messages));
    anna.press(FriendsButton::Talk(0));
    assert_eq!(anna.online.social.typing, Some(Field::Message));
    anna.online.social.friends.mail.typed = "  Are you there?  ".into();
    anna.press(FriendsButton::Send);
    assert_eq!((mail(&anna.online).typed.as_str(), mail(&anna.online).sending.len()), ("", 1), "on its way");
    assert_eq!(anna.online.social.typing, Some(Field::Message), "the next one can be written");
    anna.until("the server has it", |online| mail(online).sending.is_empty());

    boris.until("a message", |online| mail(online).unread() == 1);
    assert!(boris.online.social.friends.chime);
    assert_eq!(boris.online.social.friends.said(), Some("Anna: Are you there?"));
    boris.press(FriendsButton::Tab(DrawerTab::Messages));
    boris.press(FriendsButton::Talk(0));
    read_along(&mut boris.online, true);
    assert_eq!(mail(&boris.online).unread(), 0);
    let anna_key = mail(&boris.online).with.clone().unwrap();
    boris.until("all there is", |online| mail(online).talk(&anna_key).is_some_and(|talk| talk.complete));
    assert_eq!(mail(&boris.online).unread(), 0, "the server knows that it was read");
    boris.online.social.friends.mail.typed = "Yes".into();
    boris.press(FriendsButton::Send);
    anna.until("the answer", |online| online.social.friends.mail.unread() == 1);

    // Six in a row are one too many: the last comes back with the reason.
    for i in 0..6 {
        boris.online.social.friends.mail.typed = format!("Line {i}");
        boris.press(FriendsButton::Send);
    }
    boris.until("a refusal", |online| mail(online).refused.is_some());
    assert!(mail(&boris.online).typed.starts_with("Line "), "{:?}", mail(&boris.online));

    // Without the friend there is nothing to read or to write.
    anna.online.social.friends.removing = Some((mail(&anna.online).with.clone().unwrap(), Instant::now()));
    anna.press(FriendsButton::Remove(0));
    boris.until("the end of it", |online| online.social.friends.friends.is_empty());
    assert_eq!((mail(&boris.online).with.as_ref(), mail(&boris.online).talks.len()), (None, 0));
}

/// A server that has not spoken of messages on this connection is sent nothing about them.
#[test]
fn an_older_server_is_asked_nothing_about_messages() {
    let mut online = OnlineState::default();
    stage_friends(&mut online, 3);
    online.social.open_drawer(DrawerTab::Messages);
    online.social.friends.mail.turn_to(Some(key(1)));
    online.social.friends.mail.typed = "Hello".into();
    read_along(&mut online, true);
    send_message(&mut online);
    assert!(online.outbox.is_empty(), "{:?}", online.outbox);
    assert_eq!(mail(&online).typed, "Hello", "and nothing is lost");

    apply_message(&mut online, DirectoryMsg::DirectMessages { conversations: vec![talk(1, 0, Vec::new())] });
    send_message(&mut online);
    assert!(matches!(&online.outbox[..], [DirectoryMsg::SendDirectMessage { text, .. }] if text == "Hello"), "{:?}", online.outbox);
    // The next connection may be to another server. What did not arrive is in the field again.
    online.outbox.clear();
    online.social.friends.forget();
    assert_eq!((mail(&online).open, mail(&online).typed.as_str()), (false, "Hello"));
    send_message(&mut online);
    assert!(online.outbox.is_empty());
}

/// Marked once, up to the last one of theirs; the others of a talk that is not all here are asked
/// for once.
#[test]
fn what_is_on_screen_is_read_and_the_rest_asked_for() {
    let mut short = talk(2, 3, vec![line(4, false, "a"), line(5, false, "b"), line(6, true, "c")]);
    short.complete = false;
    let mut online = connected(4, vec![short, talk(1, 1, vec![line(3, false, "d")])]);
    assert_eq!(mail(&online).unread(), 4);
    read_along(&mut online, true);
    assert!(online.outbox.is_empty(), "nothing is looked at yet");
    online.social.friends.mail.turn_to(Some(key(2)));
    read_along(&mut online, true);
    read_along(&mut online, true);
    let want = [
        DirectoryMsg::MarkDirectMessagesRead { friend_pubkey: key(2), up_to_id: 5 },
        DirectoryMsg::QueryDirectMessages { friend_pubkey: Some(key(2)) },
    ];
    assert_eq!(online.outbox, want);
    assert_eq!(mail(&online).unread(), 1);

    // The same message on a second connection is one message.
    hears(&mut online, 2, 1, line(7, false, "e"));
    hears(&mut online, 2, 1, line(7, false, "e"));
    assert_eq!(mail(&online).talk(&key(2)).unwrap().messages.len(), 4);
    assert_eq!(online.social.friends.chats()[0].pubkey_hex, key(2), "whoever wrote last is first");
    hears(&mut online, 3, 1, line(8, false, "f"));
    assert_eq!(online.social.friends.chats()[0].pubkey_hex, key(3));
    assert!(!mail(&online).talk(&key(3)).unwrap().complete, "there may be more before it");
}

/// The list, an empty talk and the longest one, in every window and theme: nothing is cut or lies
/// over anything, the field stays inside the drawer, and the last thing said is in sight.
#[test]
fn the_messages_fit_every_window() {
    let words = "A long line about the last match, with a_word_that_is_longer_than_the_whole_drawer_is_wide_and_has_no_gap. ".repeat(4);
    let words: String = words.chars().take(MAX_DIRECT_MESSAGE_CHARS).collect();
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
        let mut app = ui_app(w, h);
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.player_name = "Anna".into();
        let long = (1..=30).map(|i| line(i, i % 3 == 0, if i % 4 == 0 { &words } else { "Yes." })).collect();
        let mut online = connected(12, vec![talk(1, 0, long), talk(2, 14, vec![line(40, false, &words)])]);
        still_connecting(&mut online, &mut lobby);
        online.social.open_drawer(DrawerTab::Messages);
        app.insert_resource(lobby).insert_resource(online);
        app.add_plugins((PartyAndLadderPlugin, FriendsPlugin { live: false }, crate::ui_theme::UiThemePlugin));
        app.add_systems(Update, crate::lobby::fit_lobby_button_labels);
        settle(&mut app);
        for (with_whom, typed) in [(None, ""), (Some(3), ""), (Some(1), ""), (Some(1), words.as_str())] {
            let what = format!("{w}x{h}, {with_whom:?}, {} letters", typed.len());
            {
                let mut online = app.world_mut().resource_mut::<OnlineState>();
                online.social.friends.mail.turn_to(with_whom.map(key));
                online.social.friends.mail.typed = typed.into();
                online.social.typing = with_whom.map(|_| Field::Message);
            }
            for _ in 0..3 {
                settle(&mut app);
            }
            check_layout(&mut app, &what);
            let part = |app: &mut App, want: MailPart| {
                let found = with::<MailPart>(app).into_iter().find(|e| app.world().get::<MailPart>(*e) == Some(&want)).unwrap();
                (found, rect_of(app.world(), found))
            };
            let drawer = with::<drawer::FriendsDrawer>(&mut app)[0];
            let drawer = rect_of(app.world(), drawer).expect("the drawer");
            let (_, list) = part(&mut app, MailPart::Friends);
            assert_eq!(list.is_some(), with_whom.is_none(), "{what}");
            let Some(_) = with_whom else { continue };
            let (said, rect) = part(&mut app, MailPart::Said);
            let rect = rect.expect("what was said");
            let (_, field) = part(&mut app, MailPart::Typed);
            let field = field.expect("the field");
            assert!(drawer.contains(field.min) && drawer.contains(field.max) && field.min.y >= rect.max.y, "{what}: {field:?}");
            assert!(rect.height() > 120.0, "{what}: room to read, {rect:?}");
            let last = *app.world().get::<Children>(said).unwrap().last().unwrap();
            let last = crate::ui_chrome_tests::rect_of(app.world(), last).unwrap_or_else(|| panic!("{what}: the last line"));
            assert!(last.max.y <= rect.max.y + 1.5, "{what}: {last:?} in {rect:?}");
        }
    }
}

/// Whatever happens to a message or to the conversation it belongs to, what was written is there
/// again: in its order, before what was typed since, and only for the friend it was meant for.
#[test]
fn nothing_written_is_lost() {
    let sent = |tag, to: usize, text: &str| Sending { tag, to: key(to), text: text.into() };
    let mut online = connected(3, vec![talk(1, 0, Vec::new()), talk(2, 0, Vec::new())]);
    let mail = &mut online.social.friends.mail;
    mail.turn_to(Some(key(1)));
    mail.sending = vec![sent(1, 1, "One."), sent(2, 2, "For the other."), sent(3, 1, "Two.")];
    mail.typed = "Three".into();
    for (tag, to) in [(1, 1), (2, 2), (3, 1)] {
        let (reason, message) = (poz2_net::DirectMessageRefusal::Other, "Not so fast.".into());
        apply(&mut online, DirectoryMsg::DirectMessageRefused { friend_pubkey: key(to), tag, reason, message });
    }
    let mail = &mut online.social.friends.mail;
    assert_eq!(mail.typed, "One. Two. Three");
    mail.turn_to(None);
    assert_eq!(mail.typed, "", "the list has no field");
    mail.turn_to(Some(key(2)));
    assert_eq!(mail.typed, "For the other.");
    // The link breaks with two on their way.
    mail.sending = vec![sent(4, 1, "Four."), sent(5, 2, "Five.")];
    mail.forget();
    assert_eq!((mail.typed.as_str(), mail.refused.is_some()), ("For the other. Five.", true));
    mail.turn_to(Some(key(1)));
    assert_eq!(mail.typed, "One. Two. Four. Three");
    // Letters deleted out of what came back.
    mail.typed = "On\u{e9}".into();
    mail.returned = 3;
    mail.give_back(sent(6, 1, "Six."));
    assert_eq!(mail.typed, "On\u{e9} Six.");
    // Too long for one message: nothing is cut off, and nothing goes out.
    mail.open = true;
    mail.typed = "a".repeat(MAX_DIRECT_MESSAGE_CHARS + 7);
    send_message(&mut online);
    let mail = &online.social.friends.mail;
    assert_eq!((mail.typed.len(), mail.sending.len()), (MAX_DIRECT_MESSAGE_CHARS + 7, 0));
    assert!(mail.refused.as_ref().is_some_and(|why| why.contains("by 7")), "{:?}", mail.refused);
}

/// A message is read when somebody looked at it: not under another window, not behind another
/// program, not while the player reads further up.
#[test]
fn a_message_nobody_saw_stays_new() {
    let mut app = ui_app(1280.0, 720.0);
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.player_name = "Anna".into();
    let mut online = connected(3, vec![talk(1, 0, (1..=40).map(|i| line(i, false, "Yes.")).collect())]);
    still_connecting(&mut online, &mut lobby);
    online.social.open_drawer(DrawerTab::Messages);
    online.social.friends.mail.turn_to(Some(key(1)));
    app.insert_resource(lobby).insert_resource(online);
    app.add_plugins((PartyAndLadderPlugin, FriendsPlugin { live: false }));
    let step = |app: &mut App| (0..8).for_each(|_| app.update());
    let watched = |app: &App| app.world().resource::<OnlineState>().social.friends.mail.watched;
    let window = |app: &mut App, focused: bool| {
        app.world_mut().query::<&mut Window>().iter_mut(app.world_mut()).for_each(|mut window| window.focused = focused);
    };
    window(&mut app, true);
    step(&mut app);
    assert!(watched(&app));
    window(&mut app, false);
    step(&mut app);
    assert!(!watched(&app), "behind another program");
    window(&mut app, true);
    step(&mut app);
    assert!(watched(&app));
    app.world_mut().resource_mut::<LobbyState>().loadout_open = true;
    step(&mut app);
    assert!(!watched(&app), "under another window");
    app.world_mut().resource_mut::<LobbyState>().loadout_open = false;
    let said = with::<MailPart>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&MailPart::Said)).unwrap();
    app.world_mut().get_mut::<ScrollPosition>(said).unwrap().offset_y = 10.0;
    step(&mut app);
    assert!(!watched(&app), "further up");
    // What arrives then is told.
    let message = line(99, false, "Are you there?");
    let news = DirectoryMsg::DirectMessage { friend_pubkey: key(1), friend_name: "Boris".into(), message, unread: 1, tag: 0 };
    let mut online = app.world_mut().resource_mut::<OnlineState>();
    online.social.friends.chime = false;
    apply(&mut online, news);
    assert!(online.social.friends.chime && online.social.friends.mail.unread() == 1);
}
