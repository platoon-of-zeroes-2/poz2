//! What friends write to each other: the last tab of the drawer.
//!
//! The matchmaker keeps the messages. After a sign-in it sends the latest few of every friend
//! ([`DirectoryMsg::DirectMessages`]), and only a server that has done so on this connection is
//! asked for more or given a message: one of before v0.97 hangs up on either ([`Mail::open`]).
//!
//! The tab lists the friends, whoever wrote last first, or shows what was said with one of them
//! over the field for the next message. A message stands in grey until the server has it. One it
//! refuses goes back into the field, with the reason under what was said.

use bevy::input::mouse::MouseWheel;
use bevy::text::LineBreak;
use bevy::window::PrimaryWindow;
use poz2_net::{DIRECT_MESSAGES_KEPT, DirectConversation, DirectMessage, MAX_DIRECT_MESSAGE_CHARS};

use super::drawer::press;
use super::*;
use crate::lobby::unix_now;
use crate::party_and_ladder::ago;
use crate::ui_button::Button;
use crate::ui_theme::{Face, hairline};

/// The letters a player may still type are told once there are fewer than this.
const TELL_ROOM: usize = 100;
/// What one friend says within this many seconds stands under one name and time.
const ONE_BREATH: u64 = 300;
/// How far a notch of the wheel goes, px.
const NOTCH: f32 = 60.0;
/// The button of a friend, two lines of letters.
const ROW_H: f32 = 48.0;
const LETTERS: f32 = 15.0;

/// A message that is on its way to the server.
#[derive(Debug, Clone, PartialEq)]
struct Sending {
    /// The server's answer repeats it.
    tag: u64,
    to: String,
    text: String,
}

/// The messages as the matchmaker last told them. Part of [`FriendsState`].
#[derive(Debug, Default)]
pub(crate) struct Mail {
    /// The server on this connection knows messages.
    pub(super) open: bool,
    talks: Vec<DirectConversation>,
    /// The key of the friend whose messages are on screen.
    pub(super) with: Option<String>,
    /// The next message to them.
    pub(crate) typed: String,
    /// What came back from the server stands at its beginning, this many bytes.
    returned: usize,
    /// What was begun to the other friends, the same way.
    drafts: BTreeMap<String, (String, usize)>,
    /// The end of the conversation is on screen in a window the player has in front.
    watched: bool,
    sending: Vec<Sending>,
    tags: u64,
    /// The friends of whom all messages have been asked for.
    asked: BTreeSet<String>,
    /// Why the last message was refused.
    refused: Option<String>,
}

impl Mail {
    pub(super) fn talk(&self, key: &str) -> Option<&DirectConversation> {
        self.talks.iter().find(|talk| talk.friend_pubkey == key)
    }

    /// The conversation with `key`, begun if there is none.
    fn talk_mut(&mut self, key: &str, name: &str) -> &mut DirectConversation {
        let at = self.talks.iter().position(|talk| talk.friend_pubkey == key).unwrap_or_else(|| {
            self.talks.push(DirectConversation {
                friend_pubkey: key.into(),
                friend_name: name.into(),
                unread: 0,
                complete: false,
                messages: Vec::new(),
            });
            self.talks.len() - 1
        });
        &mut self.talks[at]
    }

    /// Messages of all friends the player has not read.
    pub(crate) fn unread(&self) -> u32 {
        self.talks.iter().map(|talk| talk.unread).sum()
    }

    /// Without a connection nothing is known. What was being written stays.
    pub(super) fn forget(&mut self) {
        self.refused = None;
        // Any of them may have arrived: whoever wrote them decides whether they go out again.
        for lost in std::mem::take(&mut self.sending) {
            if self.with.as_ref() == Some(&lost.to) {
                self.refused = Some("The connection was lost before the server confirmed this.".into());
            }
            self.give_back(lost);
        }
        self.open = false;
        self.talks.clear();
        self.asked.clear();
    }

    /// A message that did not go out is there to be written again, before anything typed since.
    fn give_back(&mut self, sent: Sending) {
        let (text, returned) = if self.with.as_ref() == Some(&sent.to) {
            (&mut self.typed, &mut self.returned)
        } else {
            let draft = self.drafts.entry(sent.to).or_default();
            (&mut draft.0, &mut draft.1)
        };
        // Whatever of the last ones has been deleted.
        if !text.is_char_boundary(*returned) {
            *returned = text.len();
        }
        let (before, after) = text.split_at(*returned);
        let gap = |a: &str, b: &str| if a.is_empty() || b.is_empty() || a.ends_with(' ') || b.starts_with(' ') { "" } else { " " };
        let first = format!("{before}{}{}", gap(before, &sent.text), sent.text);
        let whole = format!("{first}{}{after}", gap(&first, after));
        (*text, *returned) = (whole, first.len());
    }

    /// Nothing is kept with somebody who is no friend any more.
    pub(super) fn keep_only(&mut self, friends: &[FriendEntry]) {
        let is_friend = |key: &str| friends.iter().any(|friend| friend.pubkey_hex == key);
        self.talks.retain(|talk| is_friend(&talk.friend_pubkey));
        if self.with.as_deref().is_some_and(|key| !is_friend(key)) {
            self.with = None;
            (self.typed, self.returned) = (String::new(), 0);
        }
        self.drafts.retain(|key, _| is_friend(key));
    }

    pub(super) fn turn_to(&mut self, key: Option<String>) {
        if self.with != key {
            // What was begun waits for its friend, and goes to nobody else.
            let begun = (std::mem::take(&mut self.typed), std::mem::take(&mut self.returned));
            if let Some(friend) = self.with.take().filter(|_| !begun.0.is_empty()) {
                self.drafts.insert(friend, begun);
            }
            (self.typed, self.returned) = key.as_ref().and_then(|key| self.drafts.remove(key)).unwrap_or_default();
            self.refused = None;
            self.with = key;
        }
    }

    /// Away from a conversation nothing is new in, for the list of all of them.
    pub(crate) fn turn_to_news(&mut self) {
        if self.with.as_deref().and_then(|key| self.talk(key)).is_none_or(|talk| talk.unread == 0) {
            self.turn_to(None);
        }
    }

    /// The friend whose messages are looked at and the last of them, when there are some to read.
    pub(super) fn to_mark(&self) -> Option<(String, u64)> {
        let talk = self.talk(self.with.as_deref()?).filter(|talk| talk.unread > 0)?;
        let last = talk.messages.iter().rev().find(|message| !message.outgoing)?;
        Some((talk.friend_pubkey.clone(), last.id))
    }

    /// The friend whose messages are looked at while the server has more of them.
    fn to_ask(&self) -> Option<String> {
        let key = self.with.as_ref().filter(|key| self.open && !self.asked.contains(*key))?;
        self.talk(key).is_some_and(|talk| !talk.complete).then(|| key.clone())
    }
}

impl FriendsState {
    /// The friends as the tab lists them: whoever was written with last first, then the others in
    /// the order of the friends list.
    pub(super) fn chats(&self) -> Vec<&FriendEntry> {
        let last = |friend: &FriendEntry| self.mail.talk(&friend.pubkey_hex).and_then(|talk| talk.messages.last()).map(|m| m.id);
        let mut all: Vec<&FriendEntry> = self.friends.iter().collect();
        all.sort_by_key(|friend| std::cmp::Reverse(last(friend)));
        all
    }
}

/// Whether a message was [`DirectoryMsg`]'s own about messages, and what it says is now known.
pub(super) fn apply(online: &mut OnlineState, msg: DirectoryMsg) {
    let friends = &mut online.social.friends;
    let mail = &mut friends.mail;
    match msg {
        DirectoryMsg::DirectMessages { conversations } => {
            mail.open = true;
            for told in conversations {
                let known = mail.talk(&told.friend_pubkey);
                // A few of the latest are no news of a conversation that is all here.
                if known.is_some_and(|talk| talk.complete && !told.complete) {
                    continue;
                }
                let key = told.friend_pubkey.clone();
                *mail.talk_mut(&key, "") = told;
            }
        }
        DirectoryMsg::DirectMessage { friend_pubkey, friend_name, message, unread, tag } => {
            if message.outgoing && tag != 0 {
                mail.sending.retain(|sent| sent.tag != tag);
            }
            let first = mail.talk(&friend_pubkey).is_none();
            let talk = mail.talk_mut(&friend_pubkey, &friend_name);
            talk.unread = unread;
            talk.friend_name.clone_from(&friend_name);
            // The server's first words about this friend may not be the first there were.
            talk.complete &= !first;
            if talk.messages.iter().any(|known| known.id == message.id) {
                return;
            }
            let news = (!message.outgoing).then(|| format!("{friend_name}: {}", clip_chars(&message.text, 60)));
            talk.messages.push(message);
            talk.messages.sort_by_key(|message| message.id);
            let old = talk.messages.len().saturating_sub(DIRECT_MESSAGES_KEPT);
            talk.messages.drain(..old);
            let seen = mail.watched && mail.with.as_ref() == Some(&friend_pubkey);
            if let Some(news) = news.filter(|_| !seen) {
                friends.chime = true;
                friends.say(news, true);
            }
        }
        DirectoryMsg::DirectMessagesRead { friend_pubkey, unread, .. } => {
            if let Some(talk) = mail.talks.iter_mut().find(|talk| talk.friend_pubkey == friend_pubkey) {
                talk.unread = unread;
            }
        }
        DirectoryMsg::DirectMessageRefused { friend_pubkey, tag, message, .. } => {
            if let Some(at) = mail.sending.iter().position(|sent| tag != 0 && sent.tag == tag) {
                let back = mail.sending.remove(at);
                mail.give_back(back);
            }
            if mail.with.as_ref() == Some(&friend_pubkey) {
                mail.refused = Some(message);
            } else {
                friends.say(message, false);
            }
        }
        _ => {}
    }
}

/// Send what is in the field to the friend whose messages are on screen.
pub(crate) fn send_message(online: &mut OnlineState) {
    let mail = &mut online.social.friends.mail;
    let Some(to) = mail.with.clone() else { return };
    let text = mail.typed.trim().to_string();
    if text.is_empty() {
        mail.typed.clear();
        return;
    }
    // Without a connection the tab says so instead of showing the field.
    if !mail.open {
        return;
    }
    // Two that came back can be longer than one may be.
    let over = text.chars().count().saturating_sub(MAX_DIRECT_MESSAGE_CHARS);
    if over > 0 {
        mail.refused = Some(format!("Too long by {over} characters."));
        return;
    }
    mail.tags += 1;
    let tag = mail.tags;
    (mail.typed, mail.returned, mail.refused) = (String::new(), 0, None);
    mail.sending.push(Sending { tag, to: to.clone(), text: text.clone() });
    send_mm(online, DirectoryMsg::SendDirectMessage { friend_pubkey: to, text, tag });
}

/// The messages on screen have been read if somebody `watched` them, and the older ones are wanted.
pub(super) fn read_along(online: &mut OnlineState, watched: bool) {
    if let Some((friend_pubkey, up_to_id)) = online.social.friends.mail.to_mark().filter(|_| watched) {
        if let Some(talk) = online.social.friends.mail.talks.iter_mut().find(|talk| talk.friend_pubkey == friend_pubkey) {
            talk.unread = 0;
        }
        send_mm(online, DirectoryMsg::MarkDirectMessagesRead { friend_pubkey, up_to_id });
    }
    if let Some(key) = online.social.friends.mail.to_ask() {
        online.social.friends.mail.asked.insert(key.clone());
        send_mm(online, DirectoryMsg::QueryDirectMessages { friend_pubkey: Some(key) });
    }
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

/// The parts of the tab. The lists are filled anew when what is in them changes.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MailPart {
    /// Why there is nothing to list.
    Notice,
    Friends,
    /// Everything about one friend.
    Talk,
    Said,
    Name,
    Doing,
    Light,
    Refused,
    Typed,
}

pub(super) fn spawn_messages(page: &mut ChildSpawnerCommands<'_>) {
    let fills = || Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), ..column(0.0) };
    let scrolls = |gap: f32| (Node { row_gap: Val::Px(gap), overflow: Overflow::scroll_y(), ..fills() }, ScrollPosition::default());
    text(page, "", LETTERS, MUTED, None, (MailPart::Notice, Face::Body));
    page.spawn((MailPart::Friends, scrolls(2.0)));
    page.spawn((MailPart::Talk, Node { row_gap: Val::Px(8.0), display: Display::None, ..fills() })).with_children(|talk| {
        talk.spawn(row(8.0)).with_children(|head| {
            head.spawn((
                MailPart::Light,
                Node { width: Val::Px(10.0), height: Val::Px(10.0), flex_shrink: 0.0, border_radius: BorderRadius::MAX, ..default() },
                NoChrome,
                BackgroundColor(AWAY),
            ));
            text(head, "", 21.0, PAPER, None, (MailPart::Name, Face::Display));
            text(head, "", 13.0, MUTED, None, (MailPart::Doing, Face::Body));
            head.spawn(Node { flex_grow: 1.0, ..default() });
            press(head, FriendsButton::Talks, "ALL FRIENDS", ThemedButton::Link, Val::Auto, 28.0, 16.0, ());
        });
        hairline(talk);
        talk.spawn((MailPart::Said, scrolls(3.0)));
        text(talk, "", 14.0, BAD, None, (MailPart::Refused, Face::Body));
        talk.spawn(Node { align_items: AlignItems::FlexEnd, ..row(8.0) }).with_children(|r| {
            let node = Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                min_height: Val::Px(36.0),
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
                border: UiRect::bottom(Val::Px(2.0)),
                ..default()
            };
            r.spawn((Button, FriendsButton::Write, NoChrome, node, BackgroundColor(FIELD_BG), BorderColor::all(STEEL_EDGE)))
                .with_children(|field| words(field, "", LETTERS, MUTED, (MailPart::Typed, crate::typography::BodyText)));
            press(r, FriendsButton::Send, "SEND", ThemedButton::Chip, Val::Px(72.0), 36.0, 18.0, ());
        });
    });
}

/// Running text that breaks anywhere rather than leave its box.
fn words(p: &mut ChildSpawnerCommands<'_>, line: &str, size: f32, color: Color, role: impl Bundle) {
    p.spawn((
        Text::new(line),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        TextLayout::linebreak(LineBreak::WordOrCharacter),
        Node { max_width: Val::Percent(100.0), flex_shrink: 0.0, ..default() },
        Face::Body,
        FocusPolicy::Pass,
        Pickable::IGNORE,
        role,
    ));
}

/// A friend in the list, and what was said last.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FriendRow {
    name: String,
    status: FriendStatus,
    last: String,
    when: String,
    unread: u32,
}

/// One message, under the name and time of whoever says it unless they were speaking already.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Said {
    head: Option<(String, String)>,
    mine: bool,
    text: String,
    /// The server has it.
    there: bool,
}

/// What the tab shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Page {
    Nothing(&'static str),
    Friends(Vec<FriendRow>),
    Talk(String, Vec<Said>),
}

impl Page {
    fn of(online: &OnlineState, lobby: &LobbyState, now: u64) -> Self {
        let friends = &online.social.friends;
        let mail = &friends.mail;
        if !mail.open {
            return Page::Nothing(match () {
                () if lobby.has_default_name() => "Pick a player name of your own in Options, Profile, to write to friends.",
                () if online.am_client.is_none() && !online.dialing() => {
                    "Not connected to the server. Your messages show once it answers."
                }
                () if friends.listed || friends.without.is_some() => {
                    "This server cannot pass messages between friends yet. Invitations work as before."
                }
                () => "Asking for your messages...",
            });
        }
        let Some(key) = &mail.with else {
            let chats = friends.chats();
            if chats.is_empty() {
                return Page::Nothing("Nobody to write to yet. Add a friend under FRIENDS.");
            }
            let row = |friend: &&FriendEntry| {
                let talk = mail.talk(&friend.pubkey_hex);
                let last = talk.and_then(|talk| talk.messages.last());
                FriendRow {
                    name: friend.name.clone(),
                    status: friend.status,
                    last: last.map_or_else(String::new, |m| format!("{}{}", if m.outgoing { "You: " } else { "" }, m.text)),
                    when: last.map_or_else(String::new, |m| ago(m.sent_unix, now)),
                    unread: talk.map_or(0, |talk| talk.unread),
                }
            };
            return Page::Friends(chats.iter().take(usize::from(u8::MAX)).map(row).collect());
        };
        let name = friends.friends.iter().find(|friend| friend.pubkey_hex == *key).map_or("", |friend| friend.name.as_str());
        let messages = mail.talk(key).map_or(&[][..], |talk| &talk.messages);
        let mut said: Vec<Said> = Vec::with_capacity(messages.len());
        let mut before: Option<&DirectMessage> = None;
        for message in messages {
            let goes_on = before.is_some_and(|last| {
                last.outgoing == message.outgoing && message.sent_unix.saturating_sub(last.sent_unix) < ONE_BREATH
            });
            let who = if message.outgoing { "You" } else { name };
            let head = (!goes_on).then(|| (who.to_string(), ago(message.sent_unix, now)));
            said.push(Said { head, mine: message.outgoing, text: message.text.clone(), there: true });
            before = Some(message);
        }
        for sent in mail.sending.iter().filter(|sent| sent.to == *key) {
            said.push(Said { head: None, mine: true, text: sent.text.clone(), there: false });
        }
        Page::Talk(key.clone(), said)
    }

    fn spawn(&self, p: &mut ChildSpawnerCommands<'_>) {
        match self {
            Page::Nothing(_) => {}
            Page::Friends(rows) => {
                for (i, row) in rows.iter().enumerate() {
                    row.spawn(p, u8::try_from(i).unwrap_or(u8::MAX));
                }
            }
            Page::Talk(_, said) if said.is_empty() => {
                text(p, "Nothing said yet.", LETTERS, MUTED, None, Face::Body);
            }
            Page::Talk(_, said) => {
                // A short talk stands over the field.
                p.spawn(Node { flex_grow: 1.0, ..default() });
                for (i, one) in said.iter().enumerate() {
                    if let Some((who, when)) = &one.head {
                        let node = Node { padding: UiRect::top(Val::Px(if i == 0 { 0.0 } else { 12.0 })), flex_shrink: 0.0, ..row(8.0) };
                        p.spawn(node).with_children(|head| {
                            text(head, &clip_chars(who, 28), 15.0, if one.mine { PAPER } else { BRASS }, None, Face::Strong);
                            text(head, when, 12.0, MUTED, None, Face::Body);
                        });
                    }
                    words(p, &one.text, LETTERS, if one.there { PAPER } else { MUTED }, ());
                }
            }
        }
    }
}

impl FriendRow {
    fn spawn(&self, p: &mut ChildSpawnerCommands<'_>, i: u8) {
        let node = Node {
            width: Val::Percent(100.0),
            height: Val::Px(ROW_H),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            padding: UiRect::horizontal(Val::Px(9.0)),
            border: UiRect::left(Val::Px(3.0)),
            ..default()
        };
        let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
        p.spawn((Button, FriendsButton::Talk(i), ThemedButton::Entry, node, flat)).with_children(|line| {
            line.spawn((
                Node { width: Val::Px(10.0), height: Val::Px(10.0), flex_shrink: 0.0, border_radius: BorderRadius::MAX, ..default() },
                NoChrome,
                BackgroundColor(status_text(self.status).1),
                Pickable::IGNORE,
            ));
            let who = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), overflow: Overflow::clip(), ..column(2.0) };
            line.spawn((who, FocusPolicy::Pass)).with_children(|who| {
                who.spawn((row(8.0), FocusPolicy::Pass)).with_children(|top| {
                    text(top, &clip_chars(&self.name, 24), 17.0, PAPER, None, Face::Strong);
                    top.spawn(Node { flex_grow: 1.0, ..default() });
                    text(top, &self.when, 12.0, MUTED, None, Face::Body);
                });
                let (last, color) = match self.last.as_str() {
                    "" => (status_text(self.status).0, MUTED),
                    last => (last, if self.unread > 0 { PAPER } else { MUTED }),
                };
                text(who, &clip_chars(last, 38), 13.0, color, None, Face::Body);
            });
            if self.unread > 0 {
                let node = Node { min_width: Val::Px(22.0), height: Val::Px(20.0), padding: UiRect::horizontal(Val::Px(5.0)), ..new_badge() };
                line.spawn((node, Skin::Pip(true), BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), Pickable::IGNORE))
                    .with_children(|badge| text(badge, &self.unread.to_string(), 14.0, INK, None, Face::Display));
            }
        });
    }
}

/// Letters on brass.
pub(super) const INK: Color = Color::srgb(0.07, 0.055, 0.03);

/// A small brass plate for a number.
pub(super) fn new_badge() -> Node {
    Node { flex_shrink: 0.0, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() }
}

// ---------------------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------------------

/// Fill the tab in, and turn it with the wheel.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn show_messages(
    mut commands: Commands,
    mut online: ResMut<OnlineState>,
    lobby: Res<LobbyState>,
    covers: drawer::Covers,
    (windows, every_window): (Query<&Window, With<PrimaryWindow>>, Query<&Window>),
    mut wheel: MessageReader<MouseWheel>,
    mut parts: Query<(Entity, &MailPart, &mut Node, Option<&mut Text>, Option<&mut TextColor>, Option<&mut BackgroundColor>)>,
    mut rolls: Query<(&MailPart, &ComputedNode, &UiGlobalTransform, &InheritedVisibility, &mut ScrollPosition)>,
    mut drawn: Local<Option<Page>>,
    (mut to_the_end, mut end, mut height, mut tags): (Local<u8>, Local<f32>, Local<f32>, Local<u64>),
) {
    let turned: f32 = wheel.read().map(|e| e.y).sum();
    if !online.social.drawer_open() || online.social.drawer_tab != DrawerTab::Messages {
        *drawn = None;
        if online.social.friends.mail.watched {
            online.social.friends.mail.watched = false;
        }
        return;
    }
    let covered = covers.any(&lobby);
    if !covered {
        let watched = online.social.friends.mail.watched;
        read_along(&mut online, watched);
    }
    let page = Page::of(&online, &lobby, unix_now());
    // Nobody writes into a field that is not there.
    if online.social.typing == Some(Field::Message) && !matches!(page, Page::Talk(..)) {
        online.social.typing = None;
    }
    let in_front = !covered && every_window.iter().any(|window| window.focused);
    let mut watched = false;
    let changed = drawn.as_ref() != Some(&page);
    let friends = &online.social.friends;
    let mail = &friends.mail;
    let friend = mail.with.as_ref().and_then(|key| friends.friends.iter().find(|friend| friend.pubkey_hex == *key));
    let writes = online.social.typing == Some(Field::Message);
    let letters = mail.typed.chars().count();
    let (left, over) = (MAX_DIRECT_MESSAGE_CHARS.saturating_sub(letters), letters.saturating_sub(MAX_DIRECT_MESSAGE_CHARS));
    for (entity, part, mut node, label, color, fill) in &mut parts {
        let (shown, line, tint) = match part {
            MailPart::Notice => match &page {
                Page::Nothing(why) => (true, (*why).to_string(), MUTED),
                _ => (false, String::new(), MUTED),
            },
            MailPart::Friends => (matches!(page, Page::Friends(_)), String::new(), MUTED),
            MailPart::Talk => (matches!(page, Page::Talk(..)), String::new(), MUTED),
            MailPart::Said => (true, String::new(), MUTED),
            MailPart::Name => (true, friend.map_or_else(String::new, |friend| clip_chars(&friend.name, 18)), PAPER),
            MailPart::Doing => (true, friend.map_or_else(String::new, |friend| status_text(friend.status).0.into()), MUTED),
            MailPart::Light => {
                if let Some(mut fill) = fill {
                    fill.set_if_neq(BackgroundColor(friend.map_or(AWAY, |friend| status_text(friend.status).1)));
                }
                continue;
            }
            MailPart::Refused => match &mail.refused {
                Some(why) => (true, why.clone(), BAD),
                None if over > 0 => (true, format!("Too long by {over} characters."), BAD),
                None if left == 0 => (true, format!("That is all: {MAX_DIRECT_MESSAGE_CHARS} characters."), MUTED),
                None if left < TELL_ROOM => (true, format!("{left} characters left."), MUTED),
                None => (false, String::new(), MUTED),
            },
            MailPart::Typed => match (writes, mail.typed.is_empty()) {
                (true, _) => (true, format!("{}_", mail.typed), PAPER),
                (false, false) => (true, mail.typed.clone(), PAPER),
                (false, true) => (true, "Write a message...".into(), MUTED),
            },
        };
        set_display(&mut node, shown);
        if let Some(mut label) = label {
            set_text(&mut label, line);
        }
        if let Some(mut color) = color {
            set_color(&mut color, tint);
        }
        let fills = matches!((part, &page), (MailPart::Friends, Page::Friends(_)) | (MailPart::Said, Page::Talk(..)));
        if changed && fills {
            commands.entity(entity).despawn_children().with_children(|p| page.spawn(p));
        }
    }
    let cursor = windows.single().ok().and_then(Window::physical_cursor_position).filter(|_| !covered && turned != 0.0);
    for (part, node, place, visible, mut roll) in &mut rolls {
        let under = Rect::from_center_size(place.translation, node.size());
        if visible.get() && !node.is_empty() && cursor.is_some_and(|at| under.contains(at)) {
            // The layout stops it at the last line.
            roll.y = (roll.y - turned.signum() * NOTCH).max(0.0);
            *to_the_end = 0;
        }
        // The field grows with what is typed in it, and leaves less of the list.
        let resized = *part == MailPart::Said && std::mem::replace(&mut *height, node.size().y) != node.size().y;
        if *part == MailPart::Said && (changed || resized) {
            // Whoever has turned back to read is left there.
            let was_at_the_end = roll.y + NOTCH > *end;
            let same = matches!((&*drawn, &page), (Some(Page::Talk(a, _)), Page::Talk(b, _)) if a == b);
            // What the player has just sent is worth seeing.
            if !same || was_at_the_end || *tags != mail.tags {
                *to_the_end = 4;
            }
        }
        // Letters are measured a frame after they are there.
        if *part == MailPart::Said && *to_the_end > 0 {
            *to_the_end -= 1;
            // The layout has stopped it there.
            *end = roll.y;
            if *to_the_end > 0 {
                roll.y = f32::from(u16::MAX);
            }
        }
        if *part == MailPart::Said {
            let at_the_end = *to_the_end > 0 || roll.y + NOTCH > *end;
            watched = in_front && at_the_end && matches!(page, Page::Talk(..));
        }
    }
    *tags = mail.tags;
    if changed {
        *drawn = Some(page);
    }
    if online.social.friends.mail.watched != watched {
        online.social.friends.mail.watched = watched;
    }
}

/// A conversation with one friend and news of another, for the tour.
pub(crate) fn stage_messages_demo(online: &mut OnlineState) {
    stage_friends_demo(online);
    let keys: Vec<(String, String)> = ["Baker", "Kowalski", "Ivanova"]
        .into_iter()
        .filter_map(|name| online.social.friends.friends.iter().find(|friend| friend.name == name))
        .map(|friend| (friend.pubkey_hex.clone(), friend.name.clone()))
        .collect();
    let now = unix_now();
    let said: [&[(bool, &str, u64)]; 3] = [
        &[
            (false, "Good game last night. That flank through the woods won it for us.", 47_000),
            (true, "Your mortar did the hard part.", 46_800),
            (false, "Up for a few 2v2s?", 1_500),
            (false, "I can play the Wehrmacht if you want to stay with the Americans.", 1_440),
            (true, "Yes. Struck two maps already, have a look at the list before we search.", 900),
            (false, "Looks right to me. I leave the queue as soon as you invite me.", 240),
        ],
        &[(true, "Are you on tonight?", 9_000), (false, "From eight on.", 700), (false, "Keep a place for me.", 660)],
        &[(false, "Thanks for the replay, I learned a lot from it.", 200_000)],
    ];
    let mut id = 0;
    let conversations = keys.into_iter().zip(said).enumerate().map(|(at, ((friend_pubkey, friend_name), lines))| DirectConversation {
        friend_pubkey,
        friend_name,
        unread: if at == 1 { 2 } else { 0 },
        complete: true,
        messages: lines
            .iter()
            .map(|(outgoing, line, past)| {
                id += 1;
                DirectMessage { id, outgoing: *outgoing, text: (*line).into(), sent_unix: now.saturating_sub(*past) }
            })
            .collect(),
    });
    let conversations: Vec<_> = conversations.collect();
    let with = conversations.first().map(|talk| talk.friend_pubkey.clone());
    apply(online, DirectoryMsg::DirectMessages { conversations });
    online.social.friends.mail.turn_to(with);
    online.social.friends.mail.typed = "Sending it now".into();
    online.social.open_drawer(DrawerTab::Messages);
    online.social.typing = Some(Field::Message);
}

#[cfg(test)]
#[path = "messages_tests.rs"]
mod tests;
