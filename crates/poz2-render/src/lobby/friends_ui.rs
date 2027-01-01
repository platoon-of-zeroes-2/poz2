//! Friends, what they are doing right now, and invitations into a party.
//!
//! The matchmaker keeps the friends list of every verified player; [`FriendsState`] is what this
//! client knows of it. It shows as a drawer at the right edge of every menu with its dock
//! ([`drawer`]), whose messages are [`messages`]'s, as the one line for the squad in the War Room
//! ([`spawn_squad_strip`]), and as a notice in the corner ([`FriendToast`]) that lies over every menu: an invitation, a
//! friend request, or how the last click went. While the drawer is out it tells all of that itself.
//!
//! Friends go by their keys: two players may have one name. `Name#1234` says which is meant, and
//! where a bare name does not, the drawer asks ([`namesakes`]).
//!
//! What waits for the player's answer ([`Line::Party`], [`Line::Request`]) always stands above the
//! friends, under a header that counts it.
//!
//! A refusal of the server's (the friend went offline, the name is unknown) is told in the notice
//! and never ends a running search ([`FriendsState::is_answer`]). A server of before the friends
//! lists hangs up when it is asked for one; it is not asked twice.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::{
    DirectoryMsg, FriendEntry, FriendRequestView, FriendStatus, MAX_PARTY, PartyProfile, PartyView, TeamSize, format_tag,
    player_id_from_pubkey, split_tag, tag_is_of,
};
use poz2_version::same_name;

use super::hints::Hint;
use super::online::{OnlineState, connect_quietly, send_mm};
use super::search_bar::SEARCH_BAR_H;
use super::war_room::ByRoom;
use super::widgets::{button, row, set_color, set_text, text};
use super::{
    BRASS, BRASS_DIM, FIELD_BG, GO, GO_EDGE, LobbyState, MUTED, PANEL_BG, PAPER, ROW_BG, STEEL_EDGE, button_hover_style,
    handle_lobby_ui_and_network, set_display,
};
use crate::audio::GameSfx;
use crate::net_status::LobbyChime;
use crate::party_and_ladder::{Field, Sheet, SocialButton, SocialText};
use crate::player_cards::{CARD_Z, PlayerNameLink};
use crate::player_names::{clip_name, is_own_name};
use crate::postgame::clip_chars;
use crate::ui_chrome::{Chrome, NoChrome, Plate};
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{Face, Skin, ThemedButton};

mod drawer;
mod messages;
mod namesakes;

pub(crate) use drawer::press;
pub(super) use namesakes::{namesakes_arrived, refused};
pub(crate) use namesakes::stage_namesakes_demo;
pub(crate) use drawer::{Covers, DOCK_H, DOCK_ROOM, DrawerTab, leave_other_fields, spawn_dock, sync_drawer};
pub(crate) use messages::{send_message, stage_messages_demo};

/// Over the player cards, so an invitation is seen wherever the player is.
const TOAST_Z: i32 = CARD_Z + 1;
const TOAST_W: f32 = 430.0;
/// A notice without a question goes after this long.
const NOTE_FOR: Duration = Duration::from_secs(6);
/// An invitation nobody answers is dropped; the party has usually moved on.
const INVITE_FOR: Duration = Duration::from_secs(120);
/// How long a sent invitation is marked before it can be sent again.
const INVITED_FOR: Duration = Duration::from_secs(10);
/// A refusal that comes this soon after a friends message answers it.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// The second click that removes a friend has to come this soon.
const SURE_FOR: Duration = Duration::from_secs(4);
/// While the menu is up without a connection, one is tried this often.
const RECONNECT_EVERY: Duration = Duration::from_secs(60);

const LINE_H: f32 = 38.0;
/// A button that is suddenly about somebody else answers no click for so long.
const READ_WITHIN: Duration = Duration::from_millis(400);

const ONLINE: Color = Color::srgb(0.36, 0.85, 0.40);
const QUEUED: Color = Color::srgb(0.98, 0.78, 0.30);
const PLAYING: Color = Color::srgb(0.42, 0.68, 0.98);
const AWAY: Color = Color::srgb(0.38, 0.40, 0.43);
const BAD: Color = Color::srgb(0.96, 0.52, 0.42);

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// Something in the corner that waits for a yes or a no.
#[derive(Debug, Clone, PartialEq)]
enum Question {
    Party { code: String, from: String, members: u8, max: u8, at: Instant },
    Friend(FriendRequestView, Instant),
}

/// One line of the friends list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Line<'a> {
    /// An invitation into a party.
    Party { code: &'a str, from: &'a str, members: u8, max: u8 },
    Request(&'a FriendRequestView),
    Friend(&'a FriendEntry),
}

impl<'a> Line<'a> {
    /// What tells it from every other line: a party's code or a player's key.
    fn key(&self) -> &'a str {
        match self {
            Line::Party { code, .. } => code,
            Line::Request(request) => &request.from_pubkey_hex,
            Line::Friend(friend) => &friend.pubkey_hex,
        }
    }

    fn name(&self) -> &str {
        match self {
            Line::Party { from, .. } => from,
            Line::Request(request) => &request.from_name,
            Line::Friend(friend) => &friend.name,
        }
    }

    /// The name to ask about exactly this player with, from a server that knows tags.
    fn full_name(&self) -> String {
        match self {
            Line::Party { from, .. } => (*from).to_string(),
            _ if split_tag(self.name()).is_some_and(|(_, tag)| tag_is_of(&tag, self.key())) => self.name().to_string(),
            _ => format_tag(self.name(), self.key()),
        }
    }

    fn waits(&self) -> bool {
        !matches!(self, Line::Friend(_))
    }
}

fn bare(name: &str) -> &str {
    split_tag(name).map_or(name, |(bare, _)| bare)
}

/// The player's friends as the matchmaker last described them. Part of
/// [`crate::party_and_ladder::SocialState`].
#[derive(Debug, Default)]
pub(crate) struct FriendsState {
    friends: Vec<FriendEntry>,
    requests: Vec<FriendRequestView>,
    /// The server has sent a list on this connection.
    listed: bool,
    /// The name typed in to add, and which of the two fields for it was clicked last.
    pub(crate) typed: String,
    typed_in: Option<FriendList>,
    questions: VecDeque<Question>,
    /// The last thing to tell, whether it is good news, and since when.
    note: Option<(String, bool, Instant)>,
    /// Friends invited a moment ago, by key.
    invited: BTreeMap<String, Instant>,
    /// The friend whose removal has been clicked once.
    removing: Option<(String, Instant)>,
    /// First friend the drawer shows.
    first: usize,
    /// How much of its lists the drawer has room for.
    room: drawer::Room,
    /// The requests and invitations ([`Line::key`]) the player has looked at in the drawer.
    seen: BTreeSet<String>,
    /// When the last friends message went out, until it is answered.
    asked: Option<Instant>,
    /// The list has been asked for and nothing has come back.
    list_due: bool,
    /// The server that knows no friends lists.
    without: Option<String>,
    /// Who was asked to be friends last. Taken back when the server refuses.
    requested: Option<String>,
    /// Several players have the name that was to be added.
    which: Option<namesakes::Which>,
    /// Since when an accepted invitation waits for its party, which lives on this connection.
    joining: Option<Instant>,
    pub(crate) mail: messages::Mail,
    chime: bool,
    /// Whom the buttons on screen are about.
    drawn: Vec<Drawn>,
}

/// Whom a button was last drawn for. The lists move under the pointer when a message comes in.
#[derive(Debug)]
struct Drawn {
    button: FriendsButton,
    key: String,
    /// Since when, if it was somebody else before.
    changed: Option<Instant>,
}

impl FriendsState {
    /// The friends who are not offline.
    pub(crate) fn online_count(&self) -> usize {
        self.friends.iter().filter(|friend| friend.status != FriendStatus::Offline).count()
    }

    /// `msg` is on its way.
    pub(super) fn asked(&mut self, msg: &DirectoryMsg) {
        self.asked = Some(Instant::now());
        self.list_due |= matches!(msg, DirectoryMsg::QueryFriends);
    }

    /// Whether the server's refusal `message` is about friends or an invitation. While the queue
    /// has confirmed a search, whatever is refused right after a friends message is that message.
    /// So it is right after an invitation, unless a search is still `unconfirmed`.
    pub(super) fn is_answer(&self, message: &str, queued: bool, unconfirmed: bool) -> bool {
        const ABOUT: [&str; 11] = [
            "friend",
            "invite",
            "Inviting",
            "is offline.",
            "That is not a player key",
            "Type the name of a player",
            "No verified player is called",
            "in your party already",
            "Your party is full",
            "nobody asked you",
            "Joining a party without a name",
        ];
        let just_asked = self.asked.is_some_and(|at| at.elapsed() < ANSWER_WITHIN);
        let theirs = just_asked && (queued || !self.invited.is_empty() && !unconfirmed);
        ABOUT.iter().any(|part| message.contains(part)) || (theirs && !message.contains("queue again"))
    }

    /// Whether `message` is how a server of before the friends lists refuses the question for
    /// one. It hangs up next ([`Self::hung_up`]), and what was asked meanwhile is asked again.
    pub(super) fn is_list_refusal(&self, message: &str) -> bool {
        self.list_due && !self.listed && message.contains("speaks directory messages only")
    }

    /// An invitation was accepted a moment ago and the party has not arrived yet.
    pub(super) fn is_joining(&self) -> bool {
        self.joining.is_some_and(|at| at.elapsed() < ANSWER_WITHIN)
    }

    /// Whether the player called `name` was the last to be asked, and nothing speaks against it.
    /// They may have been asked by the bare name: it was theirs alone, or the server had refused.
    pub(crate) fn has_asked(&self, name: &str) -> bool {
        self.requested.as_ref().is_some_and(|asked| same_name(asked, name) || same_name(asked, bare(name)))
    }

    fn refused(&mut self, message: String) {
        self.asked = None;
        self.list_due = false;
        self.invited.clear();
        self.which = None;
        (self.requested, self.joining) = (None, None);
        self.say(message, false);
    }

    /// The connection to `server` has ended. `true` when it ended over the question for the
    /// friends list, which that server does not know: it is worth connecting again without it.
    pub(super) fn hung_up(&mut self, server: &str) -> bool {
        let over_it = std::mem::take(&mut self.list_due) && !self.listed;
        if over_it {
            self.without = Some(server.to_string());
        }
        over_it
    }

    /// Without a connection nobody is known to be online, and no invitation can be answered.
    pub(super) fn forget(&mut self) {
        self.listed = false;
        self.list_due = false;
        self.asked = None;
        self.friends.clear();
        self.requests.clear();
        self.questions.clear();
        self.invited.clear();
        self.which = None;
        (self.requested, self.joining) = (None, None);
        self.mail.forget();
    }

    pub(crate) fn say(&mut self, line: impl Into<String>, good: bool) {
        self.note = Some((line.into(), good, Instant::now()));
    }

    #[cfg(test)]
    pub(super) fn said(&self) -> Option<&str> {
        self.note.as_ref().map(|(line, ..)| line.as_str())
    }

    /// Whether the player called `name` is on the list. A tag goes by the friend's key, also where
    /// the list has no need to show it. Without one there is only the name to go by.
    pub(crate) fn is_friend(&self, name: &str) -> bool {
        self.friends.iter().any(|friend| match split_tag(name) {
            Some((called, tag)) if tag_is_of(&tag, &friend.pubkey_hex) => same_name(called, bare(&friend.name)),
            _ => same_name(name, &friend.name),
        })
    }

    /// [`Self::is_friend`] for a player whose public ID may be known, which their name does not
    /// change.
    pub(crate) fn is_friend_id(&self, player_id: Option<&str>, name: &str) -> bool {
        match player_id {
            Some(id) => self.friends.iter().any(|friend| player_id_from_pubkey(&friend.pubkey_hex).as_deref() == Some(id)),
            None => self.is_friend(name),
        }
    }

    /// Whether `friend` is in `party`, whose members have names only: tagged where two of them have
    /// the same one. A bare name that two friends have says nothing about either.
    fn is_in(&self, party: &PartyView, friend: &FriendEntry) -> bool {
        let name = bare(&friend.name);
        let only = || self.friends.iter().filter(|other| same_name(bare(&other.name), name)).count() < 2;
        let others = party.members.iter().enumerate().filter(|(i, _)| *i != party.you).map(|(_, member)| &member.name);
        others.into_iter().any(|member| match split_tag(member) {
            Some((called, tag)) => same_name(called, name) && tag_is_of(&tag, &friend.pubkey_hex) || same_name(member, &friend.name),
            None => same_name(member, name) && only(),
        })
    }

    /// Open requests first, then who is online, then the others, by name.
    fn sort(&mut self) {
        let by = |f: &FriendEntry| (f.status == FriendStatus::Offline, f.name.to_lowercase());
        self.friends.sort_by_key(by);
        self.first = self.first.min(self.friends.len().saturating_sub(1));
    }

    /// Whoever waits for an answer: into a party first, whose offer runs out.
    fn pending(&self) -> impl Iterator<Item = Line<'_>> {
        let parties = self.questions.iter().filter_map(|question| match question {
            Question::Party { code, from, members, max, .. } => {
                Some(Line::Party { code, from, members: *members, max: *max })
            }
            Question::Friend(..) => None,
        });
        parties.chain(self.requests.iter().map(Line::Request))
    }

    pub(crate) fn pending_len(&self) -> usize {
        self.pending().count()
    }

    /// How many of them the player has not seen in the drawer yet.
    pub(crate) fn unread(&self) -> usize {
        self.pending().filter(|line| !self.seen.contains(line.key())).count()
    }

    /// Whether [`Self::look`] would change anything.
    fn has_news(&self, first: usize) -> bool {
        self.pending().take(first).any(|line| !self.seen.contains(line.key()))
    }

    /// The first `first` that wait are on screen.
    fn look(&mut self, first: usize) {
        let keys: Vec<String> = self.pending().take(first).map(|line| line.key().to_string()).collect();
        self.seen.extend(keys);
    }

    /// Line `i` of `list`, whether there is room for it or not.
    fn line(&self, list: FriendList, i: u8) -> Option<Line<'_>> {
        let i = usize::from(i);
        match list {
            FriendList::Drawer => self.friends.get(self.first + i).map(Line::Friend),
            FriendList::Top | FriendList::Invites => self.pending().nth(i),
        }
    }

    /// Whom a click on `button` says yes or no to.
    fn asked_by(&self, button: FriendsButton) -> Option<Line<'_>> {
        match button {
            FriendsButton::ToastAccept | FriendsButton::ToastDecline => match self.questions.front()? {
                Question::Party { code, from, members, max, .. } => {
                    Some(Line::Party { code, from, members: *members, max: *max })
                }
                Question::Friend(request, _) => Some(Line::Request(request)),
            },
            FriendsButton::Accept(list, i) | FriendsButton::Decline(list, i) => {
                self.line(list, i).filter(Line::waits)
            }
            _ => None,
        }
    }

    /// Whom `button` is about ([`Line::key`]).
    fn key_of(&self, button: FriendsButton) -> Option<&str> {
        match button {
            FriendsButton::Invite(list, i) => self.line(list, i),
            FriendsButton::Pick(i) => return self.which.as_ref()?.picked(i),
            FriendsButton::Talk(i) => return self.chats().get(usize::from(i)).map(|friend| friend.pubkey_hex.as_str()),
            _ => self.asked_by(button),
        }
        .map(|line| line.key())
    }

    /// Whether a click on `button` is meant for the one it is about now: for the one the player
    /// saw there, and long enough to have been read.
    fn is_meant(&self, button: FriendsButton) -> bool {
        self.drawn.iter().find(|drawn| drawn.button == button).is_none_or(|drawn| {
            self.key_of(button) == Some(drawn.key.as_str()) && drawn.changed.is_none_or(|at| at.elapsed() >= READ_WITHIN)
        })
    }

    fn draws(&self, on_screen: &[FriendsButton]) -> bool {
        self.drawn.len() == on_screen.len()
            && self.drawn.iter().zip(on_screen).all(|(drawn, b)| drawn.button == *b && self.key_of(*b) == Some(&drawn.key))
    }

    /// The buttons `on_screen` have just been drawn.
    fn redraw(&mut self, on_screen: &[FriendsButton]) {
        let mut now = Vec::with_capacity(on_screen.len());
        for button in on_screen {
            let Some(key) = self.key_of(*button) else { continue };
            let changed = match self.drawn.iter().find(|drawn| drawn.button == *button) {
                Some(old) if old.key == key => old.changed,
                Some(_) => Some(Instant::now()),
                None => None,
            };
            now.push(Drawn { button: *button, key: key.to_string(), changed });
        }
        self.drawn = now;
    }

    fn was_invited(&self, key: &str) -> bool {
        self.invited.get(key).is_some_and(|at| at.elapsed() < INVITED_FOR)
    }

    /// Forget what has run out.
    fn tidy(&mut self) {
        self.invited.retain(|_, at| at.elapsed() < INVITED_FOR);
        self.removing.take_if(|(_, at)| at.elapsed() >= SURE_FOR);
        self.note.take_if(|(_, _, at)| at.elapsed() >= NOTE_FOR);
        self.questions.retain(|q| {
            let (Question::Party { at, .. } | Question::Friend(_, at)) = q;
            at.elapsed() < INVITE_FOR
        });
        // Whoever asks again is news again. Without a connection nobody seems to wait.
        if self.listed {
            let waiting: Vec<String> = self.pending().map(|line| line.key().to_string()).collect();
            self.seen.retain(|key| waiting.contains(key));
        }
    }

    fn is_untidy(&self) -> bool {
        !self.invited.is_empty()
            || self.removing.is_some()
            || self.note.is_some()
            || !self.questions.is_empty()
            || (self.listed && self.seen.len() > self.pending_len())
    }
}

/// `Online · In Menu`, as the friends list writes it, and the colour of its light.
fn status_text(status: FriendStatus) -> (&'static str, Color) {
    match status {
        FriendStatus::InMenu => ("Online \u{b7} In Menu", ONLINE),
        FriendStatus::InQueue => ("In Queue", QUEUED),
        FriendStatus::InMatch => ("In Match", PLAYING),
        FriendStatus::Offline => ("Offline", AWAY),
    }
}

// ---------------------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------------------

/// The matchmaker has looked at this player's key: a verified one has a friends list.
pub(super) fn signed_in(online: &mut OnlineState, verified: bool) {
    let known_without = online.social.friends.without.as_deref() == Some(online.matchmaker.as_str());
    if verified && !known_without {
        send_mm(online, DirectoryMsg::QueryFriends);
    }
}

pub(crate) fn apply_message(online: &mut OnlineState, msg: DirectoryMsg) {
    let friends = &mut online.social.friends;
    let now = Instant::now();
    match msg {
        DirectoryMsg::FriendsList { friends: list, incoming_requests } => {
            let new = list.iter().find(|f| friends.listed && !friends.friends.iter().any(|b| b.pubkey_hex == f.pubkey_hex));
            let news = new.map(|f| format!("{} is on your friends list now.", f.name));
            friends.friends = list;
            friends.requests = incoming_requests;
            // Answered in the list, or taken back.
            let open: Vec<String> = friends.requests.iter().map(|r| r.from_pubkey_hex.clone()).collect();
            friends.questions.retain(|q| !matches!(q, Question::Friend(r, _) if !open.contains(&r.from_pubkey_hex)));
            friends.listed = true;
            friends.list_due = false;
            friends.asked = None;
            friends.mail.keep_only(&friends.friends);
            friends.sort();
            if let Some(news) = news {
                friends.say(news, true);
            }
        }
        DirectoryMsg::FriendRequestReceived(request) => {
            friends.requests.retain(|r| r.from_pubkey_hex != request.from_pubkey_hex);
            friends.requests.push(request.clone());
            friends.questions.push_back(Question::Friend(request, now));
            friends.chime = true;
        }
        DirectoryMsg::FriendPresence { pubkey_hex, name, status } => {
            if let Some(friend) = friends.friends.iter_mut().find(|f| f.pubkey_hex == pubkey_hex) {
                friend.name = name;
                friend.status = status;
                friends.sort();
            }
        }
        DirectoryMsg::PartyInviteReceived { party_code, from_name, member_count, max_members, .. } => {
            // Asked twice is asked once.
            friends.questions.retain(|q| !matches!(q, Question::Party { code, .. } if *code == party_code));
            friends.questions.push_front(Question::Party {
                code: party_code,
                from: from_name,
                members: member_count,
                max: max_members,
                at: now,
            });
            friends.chime = true;
        }
        DirectoryMsg::PartyInviteDeclined { from_name } => {
            friends.say(format!("{from_name} cannot join your party right now."), false);
        }
        other => messages::apply(online, other),
    }
}

/// How this player joins a party, or opens one.
fn profile(online: &OnlineState, lobby: &LobbyState) -> PartyProfile {
    PartyProfile {
        name: lobby.player_name.clone(),
        mode: online.social.new_party_mode.max(TeamSize::TwoVTwo),
        faction: online.faction().to_string(),
        client_version: poz2_version::wire_version(),
        stats_hash: lobby.stats_hash.clone(),
    }
}

/// Ask the player called `name` to be friends, a bare name or `Name#1234`. A friend's bare name may
/// also be somebody else's: the server knows, and it asks a friend no second time.
pub(crate) fn add_friend(online: &mut OnlineState, lobby: &mut LobbyState, name: &str) {
    let name = name.trim().to_string();
    let tagged = split_tag(&name).is_some();
    let known = online.social.friends.is_friend(&name);
    let why_not = if name.is_empty() {
        Some("Type your friend's player name first.".to_string())
    } else if is_own_name(&name, lobby) && !tagged {
        Some(format!("That is you. If your friend has the same name, add their tag: {name}#1234."))
    } else if is_own_name(&name, lobby) {
        Some("That is you. Your friends can add you by this name.".into())
    } else if known && tagged {
        Some(format!("{name} is on your friends list already."))
    } else if online.social.friends.without.as_deref() == Some(online.matchmaker.as_str()) {
        Some("This server keeps no friends lists yet. Share a party code instead.".into())
    } else {
        None
    };
    if let Some(why) = why_not {
        online.social.friends.say(why, false);
        return;
    }
    super::online::keep_matchmaker(online, lobby);
    send_mm(online, DirectoryMsg::AddFriend { target_name: name.clone() });
    online.social.friends.typed.clear();
    online.social.friends.which = None;
    online.social.friends.requested = Some(name.clone());
    let line = if known {
        format!("{name} is on your friends list already. Asking for another player of that name...")
    } else {
        format!("Friend request on its way to {name}.")
    };
    online.social.friends.say(line, true);
}

/// Ask a friend into the party. The server opens one if there is none.
fn invite(online: &mut OnlineState, lobby: &LobbyState, key: String, name: &str) {
    if let Some(why) = lobby.stats_hash_pending() {
        online.social.friends.say(why, false);
        return;
    }
    let profile = profile(online, lobby);
    send_mm(online, DirectoryMsg::InviteToParty { target_pubkey: key.clone(), profile });
    online.social.friends.invited.insert(key, Instant::now());
    // The server opens a party for whoever has none, and a party searches together.
    let alone = online.searching() && online.social.party.is_none();
    let and = if alone { " Your own search ends: a party searches together." } else { "" };
    online.social.friends.say(format!("{name} has been invited.{and}"), true);
}

/// The answer to whoever asks behind `button`.
fn answer(online: &mut OnlineState, lobby: &mut LobbyState, button: FriendsButton, accept: bool) {
    let (code, from) = match online.social.friends.asked_by(button) {
        Some(Line::Party { code, from, .. }) => (code.to_string(), from.to_string()),
        Some(Line::Request(request)) => {
            let key = request.from_pubkey_hex.clone();
            return answer_request(online, key, accept);
        }
        _ => return,
    };
    if let Some(why) = lobby.stats_hash_pending().filter(|_| accept) {
        online.social.friends.say(why, false);
        return;
    }
    // One party at a time.
    if accept && online.social.party.as_ref().is_some_and(|p| p.code != code) {
        send_mm(online, DirectoryMsg::PartyLeave);
    }
    let profile = profile(online, lobby);
    send_mm(online, DirectoryMsg::RespondPartyInvite { party_code: code.clone(), accept, profile });
    if accept {
        online.social.friends.joining = Some(Instant::now());
        online.social.party_status = format!("Joining {from}'s party...");
        // A match being set up in a server's room keeps the screen, and an open War Room stays as
        // it is.
        if lobby.session_view.is_none() && !online.automatch_open {
            super::online::apply_online_button(online, lobby, super::online::M78Button::OpenAutomatch);
        }
        online.social.open = None;
    }
    online.social.friends.questions.retain(|q| !matches!(q, Question::Party { code: asked, .. } if *asked == code));
}

fn answer_request(online: &mut OnlineState, key: String, accept: bool) {
    let friends = &mut online.social.friends;
    friends.requests.retain(|r| r.from_pubkey_hex != key);
    friends.questions.retain(|q| !matches!(q, Question::Friend(r, _) if r.from_pubkey_hex == key));
    send_mm(online, DirectoryMsg::RespondFriendRequest { requester_pubkey: key, accept });
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

/// Which list a line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FriendList {
    /// Who waits for an answer, above the friends and on a tab of their own.
    Top,
    Invites,
    /// The friends.
    Drawer,
}

/// One line of a list, by its place on screen.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FriendLine(FriendList, u8);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FriendDot(FriendList, u8);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FriendText {
    Name(FriendList, u8),
    Doing(FriendList, u8),
    InviteLabel(FriendList, u8),
    RemoveLabel(u8),
    /// `PENDING REQUESTS (2)`; gone while nobody waits.
    PendingTitle(FriendList),
    /// How many wait whom the list has no room for.
    PendingRest(FriendList),
    /// `FRIENDS  2 / 5 online`.
    Title,
    Typed(FriendList),
    Tab(DrawerTab),
    /// The drawer's place for what the corner tells elsewhere.
    Note,
    /// Why there is no list to show.
    Empty,
    ToastTitle,
    ToastLine,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FriendsButton {
    Invite(FriendList, u8),
    Accept(FriendList, u8),
    Decline(FriendList, u8),
    Remove(u8),
    /// The field a friend's name is typed in.
    Type(FriendList),
    Add,
    /// The one who is meant, of several players of a name; or none of them.
    Pick(u8),
    PickNobody,
    /// The next friends of the drawer.
    More,
    Tab(DrawerTab),
    CloseDrawer,
    /// What was said with a friend, by their place in the list of messages.
    Talk(u8),
    /// Back to that list.
    Talks,
    /// The field for the next message.
    Write,
    Send,
    /// The dock's way to what waits for an answer.
    DockInvites,
    /// The corner's yes and no.
    ToastAccept,
    ToastDecline,
}

/// The notice in the corner.
#[derive(Component)]
pub(crate) struct FriendToast;

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), min_width: Val::Px(0.0), ..default() }
}

fn friend_line(parent: &mut ChildSpawnerCommands<'_>, list: FriendList, i: u8, width: Val) {
    let node = Node {
        width,
        height: Val::Px(LINE_H),
        display: Display::None,
        ..row(7.0)
    };
    let line = (FriendLine(list, i), node, NoChrome);
    parent.spawn(line).with_children(|line| {
        line.spawn((
            FriendDot(list, i),
            Node { width: Val::Px(10.0), height: Val::Px(10.0), flex_shrink: 0.0, border_radius: BorderRadius::MAX, ..default() },
            NoChrome,
            BackgroundColor(AWAY),
            Pickable::IGNORE,
        ));
        line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), overflow: Overflow::clip(), ..column(1.0) })
            .with_children(|who| {
                let link = (FriendText::Name(list, i), PlayerNameLink::default(), Interaction::default());
                one_line(who, 16.0, PAPER, (link, Face::Strong));
                one_line(who, 12.0, MUTED, FriendText::Doing(list, i));
            });
        let (h, size) = (26.0, 15.0);
        let label = FriendText::InviteLabel(list, i);
        press(line, FriendsButton::Invite(list, i), "INVITE", ThemedButton::Chip, Val::Px(66.0), h, size, label);
        press(line, FriendsButton::Accept(list, i), "ACCEPT", ThemedButton::Chip, Val::Px(66.0), h, size, ());
        press(line, FriendsButton::Decline(list, i), "DECLINE", ThemedButton::Link, Val::Px(70.0), h, size, ());
        if list == FriendList::Drawer {
            let label = FriendText::RemoveLabel(i);
            press(line, FriendsButton::Remove(i), "REMOVE", ThemedButton::Link, Val::Px(70.0), h, size, label);
        }
    });
}

/// A label that never wraps. Its box clips what is too long; names are cut to fit before.
fn one_line(parent: &mut ChildSpawnerCommands<'_>, size: f32, color: Color, role: impl Bundle) {
    parent.spawn((
        Text::new(""),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        TextLayout::linebreak(bevy::text::LineBreak::NoWrap),
        Node { flex_shrink: 0.0, ..default() },
        FocusPolicy::Pass,
        role,
    ));
}

/// The War Room's line for the squad: how many are in it, a place for everybody, and the ways to
/// fill it. The friends, their invitations and their messages are in the drawer, the party's own
/// settings on its sheet.
pub(super) fn spawn_squad_strip(s: &mut ChildSpawnerCommands<'_>) {
    let (high, letters) = ([32.0, 42.0], [17.0, 22.0]);
    s.spawn(row(10.0)).with_children(|r| {
        let count = [20.0, 27.0];
        text(r, "", count[0], PAPER, None, (SocialText::SquadCount, ByRoom::Letters(count)));
        r.spawn(Node { column_gap: Val::Px(4.0), flex_shrink: 0.0, ..default() }).with_children(|pips| {
            let (wide, high) = ([9.0, 12.0], [17.0, 23.0]);
            for i in 0..MAX_PARTY as u8 {
                let node = Node { width: Val::Px(wide[0]), height: Val::Px(high[0]), border: UiRect::all(Val::Px(1.5)), ..default() };
                let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE));
                pips.spawn((SquadPip(i), Skin::Pip(i == 0), ByRoom::Size(wide, high), node, flat));
            }
        });
        let add = (SocialButton::Open(Sheet::Friends), ThemedButton::Chip, Hint::line("Invite a friend into your squad."));
        let plus = [19.0, 25.0];
        button(r, (add, ByRoom::Size(high, high)), "+", ByRoom::Letters(plus), Val::Px(high[0]), high[0], plus[0], ROW_BG, BRASS);
        r.spawn(Node { flex_grow: 1.0, ..default() });
        let (wide, role) = ([92.0, 114.0], (SocialText::ReadyLabel, ByRoom::Letters(letters)));
        let ready = (SocialButton::PartyReady, ByRoom::Size(wide, high));
        button(r, ready, "READY", role, Val::Px(wide[0]), high[0], letters[0], GO, GO_EDGE);
        let (wide, role) = ([100.0, 126.0], (SocialText::SquadDoor, ByRoom::Letters(letters)));
        let door = (SocialButton::Open(Sheet::Party), ThemedButton::Link, ByRoom::Size(wide, high));
        button(r, door, "", role, Val::Px(wide[0]), high[0], letters[0], ROW_BG, STEEL_EDGE);
    });
    let members = [13.0, 16.0];
    // Kept while nobody is in it: the squad stays where it is when somebody joins.
    s.spawn(Node { min_height: Val::Px(20.0), ..row(0.0) })
        .with_children(|line| text(line, "", members[0], MUTED, None, (SocialText::PartyMembers, ByRoom::Letters(members))));
}

/// A place in the squad, by its number.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SquadPip(pub u8);

fn add_field(r: &mut ChildSpawnerCommands<'_>, list: FriendList, width: Val, height: f32) {
    r.spawn((
        Button,
        FriendsButton::Type(list),
        Node {
            width,
            height: Val::Px(height),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(8.0)),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(FIELD_BG),
        BorderColor::all(STEEL_EDGE),
    ))
    .with_children(|field| text(field, "", 13.0, MUTED, None, FriendText::Typed(list)));
}

fn spawn_toast(mut commands: Commands) {
    commands
        .spawn((
            FriendToast,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(18.0),
                top: Val::Px(SEARCH_BAR_H + 14.0),
                width: Val::Px(TOAST_W),
                display: Display::None,
                padding: UiRect::axes(Val::Px(20.0), Val::Px(18.0)),
                ..column(8.0)
            },
            Chrome::Plate(Plate::RivetedFrame),
            BackgroundColor(PANEL_BG),
            BorderColor::all(STEEL_EDGE),
            FocusPolicy::Block,
            Interaction::default(),
            GlobalZIndex(TOAST_Z),
        ))
        .with_children(|toast| {
            text(toast, "", 16.0, PAPER, None, FriendText::ToastTitle);
            text(toast, "", 13.0, MUTED, None, FriendText::ToastLine);
            toast.spawn(row(10.0)).with_children(|r| {
                button(r, FriendsButton::ToastAccept, "Accept", (), Val::Px(186.0), 38.0, 16.0, GO, GO_EDGE);
                button(r, FriendsButton::ToastDecline, "Decline", (), Val::Px(186.0), 38.0, 16.0, ROW_BG, STEEL_EDGE);
            });
        });
}

// ---------------------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------------------

fn apply_button(online: &mut OnlineState, lobby: &mut LobbyState, button: FriendsButton) {
    online.social.typing = None;
    let friends = &online.social.friends;
    match button {
        FriendsButton::Type(list) => {
            leave_other_fields(online, lobby);
            online.social.friends.typed_in = Some(list);
            online.social.typing = Some(Field::FriendName);
        }
        FriendsButton::Add => {
            let name = online.social.friends.typed.clone();
            add_friend(online, lobby, &name);
        }
        FriendsButton::Pick(i) => {
            if let Some(name) = friends.which.as_ref().and_then(|which| which.picked(i)).map(str::to_string) {
                add_friend(online, lobby, &name);
            }
        }
        FriendsButton::PickNobody => online.social.friends.which = None,
        FriendsButton::Invite(list, i) => {
            if let Some(Line::Friend(friend)) = friends.line(list, i) {
                let (key, name) = (friend.pubkey_hex.clone(), friend.name.clone());
                if !friends.was_invited(&key) {
                    invite(online, lobby, key, &name);
                }
            }
        }
        FriendsButton::Accept(..) | FriendsButton::ToastAccept => answer(online, lobby, button, true),
        FriendsButton::Decline(..) | FriendsButton::ToastDecline => answer(online, lobby, button, false),
        FriendsButton::Remove(i) => {
            let Some(Line::Friend(friend)) = friends.line(FriendList::Drawer, i) else { return };
            let key = friend.pubkey_hex.clone();
            if friends.removing.as_ref().is_some_and(|(sure, _)| *sure == key) {
                online.social.friends.removing = None;
                send_mm(online, DirectoryMsg::RemoveFriend { pubkey_hex: key });
            } else {
                online.social.friends.removing = Some((key, Instant::now()));
            }
        }
        FriendsButton::More => {
            let next = friends.first + friends.room.friends.max(1);
            online.social.friends.first = if next < friends.friends.len() { next } else { 0 };
        }
        FriendsButton::Tab(tab) => drawer::press_tab(online, lobby, tab, false),
        FriendsButton::DockInvites => drawer::press_tab(online, lobby, DrawerTab::Invites, true),
        FriendsButton::Talk(i) => {
            let key = friends.chats().get(usize::from(i)).map(|friend| friend.pubkey_hex.clone());
            leave_other_fields(online, lobby);
            online.social.typing = key.is_some().then_some(Field::Message);
            online.social.friends.mail.turn_to(key);
        }
        FriendsButton::Talks => online.social.friends.mail.turn_to(None),
        FriendsButton::Write | FriendsButton::Send => {
            leave_other_fields(online, lobby);
            online.social.typing = Some(Field::Message);
            if button == FriendsButton::Send {
                send_message(online);
            }
        }
        FriendsButton::CloseDrawer => online.social.close_drawer(),
    }
}

pub(crate) fn handle_friend_buttons(
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
    clicks: Query<(&FriendsButton, &Interaction), Changed<Interaction>>,
    mut sheets: super::search_bar::OpenSheets,
) {
    if !lobby.open {
        return;
    }
    for (button, _) in clicks.iter().filter(|(_, i)| **i == Interaction::Pressed) {
        if !online.social.friends.is_meant(*button) {
            continue;
        }
        // Whatever lies over the War Room makes way for it.
        let yes = matches!(button, FriendsButton::ToastAccept | FriendsButton::Accept(..));
        let to_a_party = matches!(online.social.friends.asked_by(*button), Some(Line::Party { .. }));
        if yes && to_a_party && lobby.stats_hash_pending().is_none() && lobby.session_view.is_none() {
            let war_room = online.automatch_open;
            sheets.close(&mut lobby, &mut online);
            online.automatch_open = war_room;
        }
        apply_button(&mut online, &mut lobby, *button);
    }
}

/// Keep a connection to the matchmaker while the menu is up, so friends see this player and can
/// invite them. Only for a player with a name of their own: nobody else has a friends list.
fn stay_reachable(
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
    mut tried: Local<Option<Instant>>,
) {
    let due = tried.is_none_or(|at| at.elapsed() >= RECONNECT_EVERY);
    if due && lobby.open && online.am_client.is_none() && !lobby.has_default_name() && lobby.pubkey_hex().is_some() {
        *tried = Some(Instant::now());
        connect_quietly(&mut online, &mut lobby);
    }
}

/// Sample friends for the tour.
pub(super) fn stage_friends_demo(online: &mut OnlineState) {
    let friend = |(i, (name, status)): (usize, (&str, FriendStatus))| FriendEntry {
        pubkey_hex: format!("{i:064x}"),
        name: name.into(),
        verified: true,
        status,
    };
    let friends = [
        ("Kowalski", FriendStatus::InMenu),
        ("Baker", FriendStatus::InQueue),
        ("Ivanova", FriendStatus::InMatch),
        ("Reyes", FriendStatus::Offline),
    ];
    let friends = friends.into_iter().enumerate().map(friend).collect();
    apply_message(online, DirectoryMsg::FriendsList { friends, incoming_requests: Vec::new() });
}

/// A sample squad of three with `leader` at its head.
pub(crate) fn stage_squad_demo(online: &mut OnlineState, leader: &str) {
    let member = |(i, name): (usize, &str)| poz2_net::PartyMember {
        name: name.into(),
        faction: "soviet".into(),
        alt_faction: None,
        pool: Vec::new(),
        alt_pool: Vec::new(),
        ready: i > 0,
    };
    online.social.party = Some(poz2_net::PartyView {
        code: "WMQ8KW".into(),
        mode: poz2_net::TeamSize::TwoVTwo,
        both_sides: true,
        members: [leader, "Kowalski", "Baker"].into_iter().enumerate().map(member).collect(),
        you: 0,
        queued: false,
        blocked: None,
    });
}

fn toast_text(friends: &FriendsState) -> Option<(String, String, Color)> {
    match friends.questions.front() {
        Some(Question::Party { from, members, max, .. }) => Some((
            format!("\u{2605} {} invited you to their Party ({members}/{max})", clip_name(from, 24)),
            "Accept to join them in the Automatch War Room.".into(),
            BRASS,
        )),
        Some(Question::Friend(request, _)) => Some((
            format!("\u{2605} {} wants to be your friend", clip_name(&request.from_name, 24)),
            "Friends see when you are online and can invite you into a party.".into(),
            BRASS,
        )),
        None => friends.note.as_ref().map(|(line, good, _)| (line.clone(), String::new(), if *good { PAPER } else { BAD })),
    }
}

fn empty_text(online: &OnlineState, lobby: &LobbyState) -> String {
    let friends = &online.social.friends;
    if !friends.friends.is_empty() || friends.which.is_some() {
        return String::new();
    }
    match () {
        () if friends.without.as_deref() == Some(online.matchmaker.as_str()) && online.am_client.is_some() => {
            "This server keeps no friends lists yet. A party code works everywhere."
        }
        () if friends.listed => "Nobody here yet. Add a friend by their player name, Name#1234 if several have it, or from their player card.",
        () if lobby.has_default_name() => "Pick a player name of your own in Options, Profile, to have a friends list.",
        () if online.dialing() || online.am_client.is_some() => "Asking for your friends...",
        () => "Not connected to the server. Your friends show once it answers.",
    }
    .into()
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_friends(
    mut online: ResMut<OnlineState>,
    lobby: Res<LobbyState>,
    covers: drawer::Covers,
    mut sfx: Option<ResMut<Messages<GameSfx>>>,
    mut toasts: Query<&mut Node, With<FriendToast>>,
    mut lines: Query<(&FriendLine, &mut Node), Without<FriendToast>>,
    mut pips: Query<(&SquadPip, &mut Skin)>,
    mut dots: Query<(&FriendDot, &mut BackgroundColor), Without<FriendsButton>>,
    mut buttons: Query<
        (&FriendsButton, &Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor),
        (Without<FriendToast>, Without<FriendLine>),
    >,
    mut texts: Query<
        (&FriendText, &mut Text, &mut TextColor, &mut Node, Option<&mut PlayerNameLink>),
        (Without<FriendToast>, Without<FriendLine>, Without<FriendsButton>),
    >,
) {
    if online.social.friends.is_untidy() {
        online.social.friends.tidy();
    }
    if online.social.friends.chime && lobby.open {
        online.social.friends.chime = false;
        if let Some(sfx) = sfx.as_deref_mut() {
            sfx.write(GameSfx::Lobby(LobbyChime::Joined));
        }
    }
    let friends = &online.social.friends;
    // The drawer has a place for all of it.
    let drawn = online.social.drawer_open() && !covers.any(&lobby);
    let toast = toast_text(friends).filter(|_| lobby.open && !drawn);
    let asks = !friends.questions.is_empty();
    for mut node in &mut toasts {
        set_display(&mut node, toast.is_some());
    }
    let listing = online.automatch_open || online.social.drawer_open();
    if toast.is_none() && !listing {
        return;
    }
    let squad = online.social.party.as_ref().map_or(1, |party| party.members.len());
    for (SquadPip(i), mut skin) in &mut pips {
        skin.set_if_neq(Skin::Pip(usize::from(*i) < squad));
    }
    let room = |list: FriendList| match list {
        FriendList::Drawer if friends.which.is_some() => 0,
        FriendList::Drawer => friends.room.friends,
        FriendList::Top | FriendList::Invites => drawer::cards_shown(friends, list),
    };
    let line = |list: FriendList, i: u8| friends.line(list, i).filter(|_| usize::from(i) < room(list));
    for (FriendLine(list, i), mut node) in &mut lines {
        set_display(&mut node, line(*list, *i).is_some());
    }
    for (FriendDot(list, i), mut light) in &mut dots {
        light.set_if_neq(BackgroundColor(match line(*list, *i) {
            Some(Line::Friend(friend)) => status_text(friend.status).1,
            _ => BRASS,
        }));
    }
    let in_party = |friend: &FriendEntry| online.social.party.as_ref().is_some_and(|party| friends.is_in(party, friend));
    // An older server knows its players by the bare name only.
    let knows_tags = online.my_card.as_ref().is_some_and(|card| card.player_id.is_some());
    let typing_in =
        |list: FriendList| online.social.typing == Some(Field::FriendName) && friends.typed_in == Some(list);
    let full = online.social.party.as_ref().is_some_and(|p| p.members.len() >= MAX_PARTY || p.queued);
    let mut on_screen = Vec::new();
    let pick = |on: bool| if on { BRASS_DIM } else { ROW_BG };
    for (kind, interaction, mut node, mut bg, mut edge) in &mut buttons {
        let (fill, border, shown) = match *kind {
            FriendsButton::Invite(list, i) => match line(list, i) {
                Some(Line::Friend(friend)) => {
                    let sent = friends.was_invited(&friend.pubkey_hex);
                    let shown = friend.status != FriendStatus::Offline && !in_party(friend) && !full;
                    if sent { (BRASS_DIM, BRASS, shown) } else { (GO, GO_EDGE, shown) }
                }
                _ => (GO, GO_EDGE, false),
            },
            FriendsButton::Accept(list, i) => (GO, GO_EDGE, line(list, i).is_some_and(|line| line.waits())),
            FriendsButton::Decline(list, i) => (ROW_BG, STEEL_EDGE, line(list, i).is_some_and(|line| line.waits())),
            FriendsButton::Remove(i) => (ROW_BG, STEEL_EDGE, line(FriendList::Drawer, i).is_some()),
            FriendsButton::Type(list) => (FIELD_BG, if typing_in(list) { BRASS } else { STEEL_EDGE }, true),
            FriendsButton::Add => (ROW_BG, GO_EDGE, true),
            FriendsButton::Pick(i) => (GO, GO_EDGE, namesakes::on_screen(friends, i)),
            FriendsButton::PickNobody => (ROW_BG, STEEL_EDGE, true),
            FriendsButton::More => {
                let more = friends.friends.len() > friends.room.friends && friends.which.is_none();
                (ROW_BG, STEEL_EDGE, more && online.social.drawer_tab == DrawerTab::Friends)
            }
            FriendsButton::Tab(tab) => (pick(tab == online.social.drawer_tab), STEEL_EDGE, true),
            FriendsButton::CloseDrawer | FriendsButton::Talks | FriendsButton::Send => (ROW_BG, STEEL_EDGE, true),
            FriendsButton::Talk(i) => (ROW_BG, STEEL_EDGE, usize::from(i) < friends.friends.len()),
            FriendsButton::Write => {
                (FIELD_BG, if online.social.typing == Some(Field::Message) { BRASS } else { STEEL_EDGE }, true)
            }
            // The dock's comes and goes with the dock ([`sync_drawer`]).
            FriendsButton::DockInvites => {
                let (fill, border) = button_hover_style(pick(friends.unread() > 0), STEEL_EDGE, *interaction);
                bg.set_if_neq(BackgroundColor(fill));
                edge.set_if_neq(BorderColor::all(border));
                continue;
            }
            FriendsButton::ToastAccept => (GO, GO_EDGE, asks),
            FriendsButton::ToastDecline => (ROW_BG, STEEL_EDGE, asks),
        };
        set_display(&mut node, shown);
        let about_somebody = matches!(
            kind,
            FriendsButton::Invite(..)
                | FriendsButton::Pick(_)
                | FriendsButton::Talk(_)
                | FriendsButton::Accept(..)
                | FriendsButton::Decline(..)
                | FriendsButton::ToastAccept
                | FriendsButton::ToastDecline
        );
        if shown && about_somebody {
            on_screen.push(*kind);
        }
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    for (role, mut label, mut color, mut node, link) in &mut texts {
        let (value, tint) = match *role {
            FriendText::Name(list, i) => {
                let line = line(list, i);
                let name = line.map_or_else(String::new, |line| line.name().to_string());
                let whose = line.filter(|_| knows_tags).map_or_else(|| name.clone(), |line| line.full_name());
                if let Some(mut link) = link.filter(|link| link.0 != whose) {
                    link.0 = whose;
                }
                let most = match list {
                    FriendList::Drawer => 18,
                    FriendList::Top | FriendList::Invites => 30,
                };
                (clip_name(&name, most), PAPER)
            }
            FriendText::Doing(list, i) => match line(list, i) {
                Some(Line::Friend(friend)) if in_party(friend) => ("In your party".into(), GO_EDGE),
                Some(Line::Friend(friend)) => {
                    let (doing, tint) = status_text(friend.status);
                    (doing.into(), if friend.status == FriendStatus::Offline { MUTED } else { tint })
                }
                Some(Line::Party { members, max, .. }) => (format!("asks you into their party ({members}/{max})"), BRASS),
                Some(Line::Request(_)) => ("wants to be your friend".into(), BRASS),
                None => (String::new(), MUTED),
            },
            FriendText::InviteLabel(list, i) => {
                let sent = matches!(line(list, i), Some(Line::Friend(f)) if friends.was_invited(&f.pubkey_hex));
                (if sent { "INVITED" } else { "INVITE" }.into(), super::BUTTON_TEXT)
            }
            FriendText::RemoveLabel(i) => {
                let sure = friends.removing.as_ref().is_some_and(|(key, _)| {
                    matches!(line(FriendList::Drawer, i), Some(Line::Friend(f)) if f.pubkey_hex == *key)
                });
                (if sure { "SURE?" } else { "REMOVE" }.into(), super::BUTTON_TEXT)
            }
            FriendText::PendingTitle(_) => match friends.pending_len() {
                0 if *role == FriendText::PendingTitle(FriendList::Invites) => ("NOTHING WAITS FOR YOUR ANSWER".into(), MUTED),
                0 => (String::new(), BRASS),
                all => (format!("PENDING REQUESTS ({all})"), BRASS),
            },
            FriendText::PendingRest(list) => match friends.pending_len().saturating_sub(room(list)) {
                0 => (String::new(), MUTED),
                rest if list == FriendList::Top => (format!("{rest} more under INVITES."), MUTED),
                rest => (format!("{rest} more after these."), MUTED),
            },
            FriendText::Tab(tab) => (drawer::tab_label(friends, tab), PAPER),
            FriendText::Note => match &friends.note {
                Some((line, good, _)) => (line.clone(), if *good { PAPER } else { BAD }),
                None => (String::new(), PAPER),
            },
            FriendText::Title => match friends.friends.len() {
                0 => ("FRIENDS".into(), BRASS),
                all => (format!("FRIENDS  {}/{all} online", friends.online_count()), BRASS),
            },
            FriendText::Typed(list) => match (typing_in(list), friends.typed_in == Some(list) && !friends.typed.is_empty()) {
                (true, _) => (format!("{}_", friends.typed), BRASS),
                (false, true) => (friends.typed.clone(), PAPER),
                (false, false) => ("Name or Name#1234...".into(), MUTED),
            },
            FriendText::Empty => (empty_text(&online, &lobby), MUTED),
            FriendText::ToastTitle => toast.as_ref().map_or_else(Default::default, |(title, _, tint)| (title.clone(), *tint)),
            FriendText::ToastLine => toast.as_ref().map_or_else(Default::default, |(_, line, _)| (line.clone(), MUTED)),
        };
        // An empty line takes no room.
        let may_go = matches!(role, FriendText::Empty | FriendText::ToastLine | FriendText::Note);
        if may_go || matches!(role, FriendText::PendingTitle(_) | FriendText::PendingRest(_)) {
            set_display(&mut node, !value.is_empty());
        }
        set_text(&mut label, value);
        set_color(&mut color, tint);
    }
    if !online.social.friends.draws(&on_screen) {
        online.social.friends.redraw(&on_screen);
    }
}

/// `live` keeps the player reachable for friends; off in captures and benchmarks.
pub(crate) struct FriendsPlugin {
    pub live: bool,
}

impl Plugin for FriendsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, (spawn_toast, drawer::spawn_drawer, spawn_dock)).add_systems(
            Update,
            (
                handle_friend_buttons,
                sync_drawer,
                messages::show_messages,
                namesakes::sync_namesakes,
                sync_friends,
                super::own_tag::sync_own_tag,
            )
                .chain()
                .after(handle_lobby_ui_and_network)
                .before(crate::open_lobby_server_session),
        );
        if self.live {
            app.add_systems(Update, stay_reachable.after(handle_lobby_ui_and_network));
        }
    }
}

#[cfg(test)]
#[path = "friends_ui_tests.rs"]
pub(crate) mod tests;
