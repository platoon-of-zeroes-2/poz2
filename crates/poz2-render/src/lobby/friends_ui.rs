//! Friends, what they are doing right now, and invitations into a party.
//!
//! The matchmaker keeps the friends list of every verified player; [`FriendsState`] is what this
//! client knows of it. It shows as the Party & Friends strip of the War Room
//! ([`spawn_party_strip`]), as a panel of its own ([`Sheet::Friends`]), and as a notice in the
//! corner ([`FriendToast`]) that lies over every menu: an invitation, a friend request, or how the
//! last click went.
//!
//! A refusal of the server's (the friend went offline, the name is unknown) is told in the notice
//! and never ends a running search ([`FriendsState::is_answer`]). A server of before the friends
//! lists hangs up when it is asked for one; it is not asked twice.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::{DirectoryMsg, FriendEntry, FriendRequestView, FriendStatus, MAX_PARTY, PartyProfile, TeamSize};

use super::online::{OnlineState, connect_quietly, send_mm};
use super::search_bar::SEARCH_BAR_H;
use super::widgets::{button, row, set_color, set_text, text};
use super::{
    BRASS, BRASS_DIM, FIELD_BG, GO, GO_EDGE, LobbyState, MUTED, PANEL_BG, PAPER, ROW_BG, STEEL_EDGE, button_hover_style,
    handle_lobby_ui_and_network, set_display,
};
use crate::audio::GameSfx;
use crate::net_status::LobbyChime;
use crate::party_and_ladder::{Field, Sheet, SocialButton, SocialText, text_field};
use crate::player_cards::{CARD_Z, PlayerNameLink};
use crate::postgame::clip_chars;
use crate::ui_chrome::{Chrome, NoChrome, Plate};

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

/// Lines of the strip, in two columns, and of the panel.
const STRIP_LINES: usize = 12;
const SHEET_LINES: usize = 10;
const LINE_H: f32 = 34.0;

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
    Request(&'a FriendRequestView),
    Friend(&'a FriendEntry),
}

/// The player's friends as the matchmaker last described them. Part of
/// [`crate::party_and_ladder::SocialState`].
#[derive(Debug, Default)]
pub(crate) struct FriendsState {
    friends: Vec<FriendEntry>,
    requests: Vec<FriendRequestView>,
    /// The server has sent a list on this connection.
    listed: bool,
    /// The name typed in to add.
    pub(crate) typed: String,
    questions: VecDeque<Question>,
    /// The last thing to tell, whether it is good news, and since when.
    note: Option<(String, bool, Instant)>,
    /// Friends invited a moment ago, by key.
    invited: BTreeMap<String, Instant>,
    /// The friend whose removal has been clicked once.
    removing: Option<(String, Instant)>,
    /// First line the panel shows.
    first: usize,
    /// When the last friends message went out, until it is answered.
    asked: Option<Instant>,
    /// The list has been asked for and nothing has come back.
    list_due: bool,
    /// The server that knows no friends lists.
    without: Option<String>,
    /// Who was asked to be friends last. Taken back when the server refuses.
    requested: Option<String>,
    /// Since when an accepted invitation waits for its party, which lives on this connection.
    joining: Option<Instant>,
    chime: bool,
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
    pub(crate) fn has_asked(&self, name: &str) -> bool {
        self.requested.as_ref().is_some_and(|asked| asked.eq_ignore_ascii_case(name.trim()))
    }

    pub(super) fn refused(&mut self, message: String) {
        self.asked = None;
        self.list_due = false;
        self.invited.clear();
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
        (self.requested, self.joining) = (None, None);
    }

    pub(crate) fn say(&mut self, line: impl Into<String>, good: bool) {
        self.note = Some((line.into(), good, Instant::now()));
    }

    fn online(&self) -> usize {
        self.friends.iter().filter(|f| f.status != FriendStatus::Offline).count()
    }

    pub(crate) fn is_friend(&self, name: &str) -> bool {
        self.friends.iter().any(|f| f.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Open requests first, then who is online, then the others, by name.
    fn sort(&mut self) {
        let by = |f: &FriendEntry| (f.status == FriendStatus::Offline, f.name.to_lowercase());
        self.friends.sort_by_key(by);
        self.first = self.first.min(self.lines_len().saturating_sub(1));
    }

    fn lines_len(&self) -> usize {
        self.requests.len() + self.friends.len()
    }

    fn line(&self, i: usize) -> Option<Line<'_>> {
        match self.requests.get(i) {
            Some(request) => Some(Line::Request(request)),
            None => self.friends.get(i - self.requests.len()).map(Line::Friend),
        }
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
    }

    fn is_untidy(&self) -> bool {
        !self.invited.is_empty() || self.removing.is_some() || self.note.is_some() || !self.questions.is_empty()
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
        _ => {}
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

/// Ask the player called `name` to be friends.
pub(crate) fn add_friend(online: &mut OnlineState, lobby: &mut LobbyState, name: &str) {
    let name = name.trim().to_string();
    let why_not = if name.is_empty() {
        Some("Type your friend's player name first.".to_string())
    } else if name.eq_ignore_ascii_case(lobby.player_name.trim()) {
        Some("That is you.".into())
    } else if online.social.friends.is_friend(&name) {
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
    online.social.friends.requested = Some(name.clone());
    online.social.friends.say(format!("Friend request on its way to {name}."), true);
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
    online.social.friends.say(format!("{name} has been invited."), true);
}

/// The answer to what the corner asks.
fn answer(online: &mut OnlineState, lobby: &mut LobbyState, accept: bool) {
    let Some(question) = online.social.friends.questions.front().cloned() else { return };
    match question {
        Question::Friend(request, _) => answer_request(online, request.from_pubkey_hex, accept),
        Question::Party { code, from, .. } => {
            if let Some(why) = lobby.stats_hash_pending().filter(|_| accept) {
                online.social.friends.say(why, false);
                return;
            }
            // One party at a time.
            if accept && online.social.party.as_ref().is_some_and(|p| p.code != code) {
                send_mm(online, DirectoryMsg::PartyLeave);
            }
            let profile = profile(online, lobby);
            send_mm(online, DirectoryMsg::RespondPartyInvite { party_code: code, accept, profile });
            if accept {
                online.social.friends.joining = Some(Instant::now());
                online.social.party_status = format!("Joining {from}'s party...");
                // A match being set up in a server's room keeps the screen.
                if lobby.session_view.is_none() {
                    super::online::apply_online_button(online, lobby, super::online::M78Button::OpenAutomatch);
                }
            }
        }
    }
    online.social.friends.questions.pop_front();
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
    Strip,
    Sheet,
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
    /// `FRIENDS  2 / 5 online`.
    Title,
    Typed,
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
    Type,
    Add,
    /// The next lines of the panel.
    More,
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

fn friend_line(parent: &mut ChildBuilder<'_>, list: FriendList, i: u8, width: Val) {
    let node = Node {
        width,
        height: Val::Px(LINE_H),
        padding: UiRect { left: Val::Px(9.0), right: Val::Px(5.0), ..default() },
        border: UiRect::all(Val::Px(1.0)),
        display: Display::None,
        ..row(7.0)
    };
    parent.spawn((FriendLine(list, i), node, BackgroundColor(ROW_BG), BorderColor(STEEL_EDGE))).with_children(|line| {
        line.spawn((
            FriendDot(list, i),
            Node { width: Val::Px(10.0), height: Val::Px(10.0), flex_shrink: 0.0, ..default() },
            NoChrome,
            BorderRadius::MAX,
            BackgroundColor(AWAY),
            PickingBehavior::IGNORE,
        ));
        line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), overflow: Overflow::clip(), ..column(0.0) })
            .with_children(|who| {
                let link = (FriendText::Name(list, i), PlayerNameLink::default(), Interaction::default());
                one_line(who, 14.0, PAPER, link);
                one_line(who, 11.0, MUTED, FriendText::Doing(list, i));
            });
        let (h, size) = (26.0, 12.0);
        let label = FriendText::InviteLabel(list, i);
        button(line, FriendsButton::Invite(list, i), "Invite", label, Val::Px(62.0), h, size, GO, GO_EDGE);
        button(line, FriendsButton::Accept(list, i), "Accept", (), Val::Px(60.0), h, size, GO, GO_EDGE);
        button(line, FriendsButton::Decline(list, i), "Decline", (), Val::Px(60.0), h, size, ROW_BG, STEEL_EDGE);
        if list == FriendList::Sheet {
            let label = FriendText::RemoveLabel(i);
            button(line, FriendsButton::Remove(i), "Remove", label, Val::Px(76.0), h, size, ROW_BG, STEEL_EDGE);
        }
    });
}

/// A label that never wraps. Its box clips what is too long; names are cut to fit before.
fn one_line(parent: &mut ChildBuilder<'_>, size: f32, color: Color, role: impl Bundle) {
    parent.spawn((
        Text::new(""),
        TextFont { font_size: size, ..default() },
        TextColor(color),
        TextLayout::new_with_linebreak(bevy::text::LineBreak::NoWrap),
        Node { flex_shrink: 0.0, ..default() },
        FocusPolicy::Pass,
        role,
    ));
}

/// The War Room's strip: who is in the party, the ways into one, and the friends to ask.
pub(super) fn spawn_party_strip(s: &mut ChildBuilder<'_>) {
    let (h, size) = (28.0, 13.0);
    s.spawn(row(6.0)).with_children(|r| {
        text(r, "", 15.0, BRASS, Some(82.0), SocialText::PartyCount);
        text(r, "", 19.0, GO_EDGE, None, SocialText::PartyCode);
        button(r, SocialButton::PartyCopy, "Copy Party Code", (), Val::Px(130.0), h, size, ROW_BG, BRASS);
        text_field(r, SocialButton::PartyType, SocialText::TypedCode, 118.0, h);
        button(r, SocialButton::PartyJoin, "Join by Code", (), Val::Px(106.0), h, size, ROW_BG, BRASS);
        button(r, SocialButton::PartyCreate, "Create Party", (), Val::Px(106.0), h, size, ROW_BG, STEEL_EDGE);
        r.spawn(Node { flex_grow: 1.0, ..default() });
        button(r, SocialButton::PartyReady, "READY", SocialText::ReadyLabel, Val::Px(94.0), h, size, GO, GO_EDGE);
        button(r, SocialButton::PartyLeave, "Leave", (), Val::Px(64.0), h, size, ROW_BG, STEEL_EDGE);
    });
    text(s, "", 13.0, PAPER, None, SocialText::PartyMembers);
    s.spawn(row(6.0)).with_children(|r| {
        text(r, "", 14.0, BRASS, Some(148.0), FriendText::Title);
        r.spawn(Node { flex_grow: 1.0, ..default() });
        add_field(r, 142.0, h);
        button(r, FriendsButton::Add, "+ Add Friend", (), Val::Px(104.0), h, size, ROW_BG, GO_EDGE);
        button(r, SocialButton::Open(Sheet::Friends), "All Friends", (), Val::Px(92.0), h, size, ROW_BG, STEEL_EDGE);
    });
    text(s, "", 12.0, MUTED, None, FriendText::Empty);
    let grid = Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(4.0), justify_content: JustifyContent::SpaceBetween, ..row(4.0) };
    s.spawn(grid).with_children(|grid| {
        for i in 0..STRIP_LINES as u8 {
            friend_line(grid, FriendList::Strip, i, Val::Percent(49.4));
        }
    });
}

fn add_field(r: &mut ChildBuilder<'_>, width: f32, height: f32) {
    r.spawn((
        Button,
        FriendsButton::Type,
        Node {
            width: Val::Px(width),
            height: Val::Px(height),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(8.0)),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(FIELD_BG),
        BorderColor(STEEL_EDGE),
    ))
    .with_children(|field| text(field, "", 13.0, MUTED, None, FriendText::Typed));
}

/// The panel with everybody on the list.
pub(crate) fn spawn_friends_sheet(m: &mut ChildBuilder<'_>) {
    m.spawn(row(8.0)).with_children(|r| {
        text(r, "", 15.0, BRASS, Some(190.0), FriendText::Title);
        r.spawn(Node { flex_grow: 1.0, ..default() });
        add_field(r, 210.0, 34.0);
        button(r, FriendsButton::Add, "+ Add Friend", (), Val::Px(130.0), 34.0, 14.0, GO, GO_EDGE);
    });
    text(m, "", 14.0, MUTED, None, FriendText::Empty);
    m.spawn(column(4.0)).with_children(|list| {
        for i in 0..SHEET_LINES as u8 {
            friend_line(list, FriendList::Sheet, i, Val::Percent(100.0));
        }
    });
    text(m, "Invite asks a friend into your party and opens one if you have none.", 12.0, MUTED, None, ());
    m.spawn(row(8.0)).with_children(|r| {
        button(r, FriendsButton::More, "More", (), Val::Px(110.0), 36.0, 14.0, ROW_BG, STEEL_EDGE);
        r.spawn(Node { flex_grow: 1.0, ..default() });
        button(r, SocialButton::Open(Sheet::Party), "Party", (), Val::Px(120.0), 36.0, 14.0, ROW_BG, BRASS);
        button(r, SocialButton::Close, "Close", (), Val::Px(120.0), 36.0, 14.0, ROW_BG, STEEL_EDGE);
    });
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
            BorderColor(STEEL_EDGE),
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
    let place = |list: FriendList, i: u8| if list == FriendList::Sheet { friends.first } else { 0 } + usize::from(i);
    match button {
        FriendsButton::Type => online.social.typing = Some(Field::FriendName),
        FriendsButton::Add => {
            let name = online.social.friends.typed.clone();
            add_friend(online, lobby, &name);
        }
        FriendsButton::Invite(list, i) => {
            if let Some(Line::Friend(friend)) = friends.line(place(list, i)) {
                let (key, name) = (friend.pubkey_hex.clone(), friend.name.clone());
                if !friends.was_invited(&key) {
                    invite(online, lobby, key, &name);
                }
            }
        }
        FriendsButton::Accept(list, i) | FriendsButton::Decline(list, i) => {
            if let Some(Line::Request(request)) = friends.line(place(list, i)) {
                let key = request.from_pubkey_hex.clone();
                answer_request(online, key, matches!(button, FriendsButton::Accept(..)));
            }
        }
        FriendsButton::Remove(i) => {
            let Some(Line::Friend(friend)) = friends.line(place(FriendList::Sheet, i)) else { return };
            let key = friend.pubkey_hex.clone();
            if friends.removing.as_ref().is_some_and(|(sure, _)| *sure == key) {
                online.social.friends.removing = None;
                send_mm(online, DirectoryMsg::RemoveFriend { pubkey_hex: key });
            } else {
                online.social.friends.removing = Some((key, Instant::now()));
            }
        }
        FriendsButton::More => {
            let next = friends.first + SHEET_LINES;
            online.social.friends.first = if next < friends.lines_len() { next } else { 0 };
        }
        FriendsButton::ToastAccept => answer(online, lobby, true),
        FriendsButton::ToastDecline => answer(online, lobby, false),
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
        // Whatever lies over the War Room makes way for it.
        let to_a_party = matches!(online.social.friends.questions.front(), Some(Question::Party { .. }));
        let joins = *button == FriendsButton::ToastAccept && to_a_party && lobby.stats_hash_pending().is_none();
        if joins && lobby.session_view.is_none() {
            sheets.close(&mut lobby, &mut online);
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

/// How many lines of the strip there is room for: two in the smallest window, more in a taller
/// one, less what the search bar takes.
fn strip_lines(height: f32, searching: bool) -> usize {
    let spare = height - 800.0 - if searching { SEARCH_BAR_H } else { 0.0 };
    let rows = 1 + (spare.max(0.0) / (LINE_H + 4.0)) as usize;
    (rows * 2).min(STRIP_LINES)
}

fn toast_text(friends: &FriendsState) -> Option<(String, String, Color)> {
    match friends.questions.front() {
        Some(Question::Party { from, members, max, .. }) => Some((
            format!("\u{2605} {} invited you to their Party ({members}/{max})", clip_chars(from, 24)),
            "Accept to join them in the Automatch War Room.".into(),
            BRASS,
        )),
        Some(Question::Friend(request, _)) => Some((
            format!("\u{2605} {} wants to be your friend", clip_chars(&request.from_name, 24)),
            "Friends see when you are online and can invite you into a party.".into(),
            BRASS,
        )),
        None => friends.note.as_ref().map(|(line, good, _)| (line.clone(), String::new(), if *good { PAPER } else { BAD })),
    }
}

fn empty_text(online: &OnlineState, lobby: &LobbyState) -> String {
    let friends = &online.social.friends;
    if friends.lines_len() > 0 {
        return String::new();
    }
    match () {
        () if friends.without.as_deref() == Some(online.matchmaker.as_str()) && online.am_client.is_some() => {
            "This server keeps no friends lists yet. A party code works everywhere."
        }
        () if friends.listed => "Nobody here yet. Add a friend by their player name, or from their player card.",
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
    windows: Query<&Window>,
    scale: Option<Res<UiScale>>,
    mut sfx: Option<ResMut<Events<GameSfx>>>,
    mut toasts: Query<&mut Node, With<FriendToast>>,
    mut lines: Query<(&FriendLine, &mut Node), Without<FriendToast>>,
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
            sfx.send(GameSfx::Lobby(LobbyChime::Joined));
        }
    }
    let friends = &online.social.friends;
    let toast = toast_text(friends).filter(|_| lobby.open);
    let asks = !friends.questions.is_empty();
    for mut node in &mut toasts {
        set_display(&mut node, toast.is_some());
    }
    let listing = online.automatch_open || online.social.open == Some(Sheet::Friends);
    if toast.is_none() && !listing {
        return;
    }
    let height = windows.iter().next().map_or(1080.0, Window::height) / scale.map_or(1.0, |s| s.0);
    let strip = strip_lines(height, online.searching());
    let line = |list: FriendList, i: u8| match list {
        FriendList::Strip if usize::from(i) >= strip => None,
        FriendList::Strip => friends.line(usize::from(i)),
        FriendList::Sheet => friends.line(friends.first + usize::from(i)),
    };
    for (FriendLine(list, i), mut node) in &mut lines {
        set_display(&mut node, line(*list, *i).is_some());
    }
    for (FriendDot(list, i), mut light) in &mut dots {
        light.set_if_neq(BackgroundColor(match line(*list, *i) {
            Some(Line::Friend(friend)) => status_text(friend.status).1,
            _ => BRASS,
        }));
    }
    let in_party = |name: &str| {
        online.social.party.as_ref().is_some_and(|p| p.members.iter().any(|m| m.name.eq_ignore_ascii_case(name)))
    };
    let full = online.social.party.as_ref().is_some_and(|p| p.members.len() >= MAX_PARTY || p.queued);
    for (kind, interaction, mut node, mut bg, mut edge) in &mut buttons {
        let (fill, border, shown) = match *kind {
            FriendsButton::Invite(list, i) => match line(list, i) {
                Some(Line::Friend(friend)) => {
                    let sent = friends.was_invited(&friend.pubkey_hex);
                    let shown = friend.status != FriendStatus::Offline && !in_party(&friend.name) && !full;
                    if sent { (BRASS_DIM, BRASS, shown) } else { (GO, GO_EDGE, shown) }
                }
                _ => (GO, GO_EDGE, false),
            },
            FriendsButton::Accept(list, i) => (GO, GO_EDGE, matches!(line(list, i), Some(Line::Request(_)))),
            FriendsButton::Decline(list, i) => (ROW_BG, STEEL_EDGE, matches!(line(list, i), Some(Line::Request(_)))),
            FriendsButton::Remove(i) => (ROW_BG, STEEL_EDGE, matches!(line(FriendList::Sheet, i), Some(Line::Friend(_)))),
            FriendsButton::Type => {
                (FIELD_BG, if online.social.typing == Some(Field::FriendName) { BRASS } else { STEEL_EDGE }, true)
            }
            FriendsButton::Add => (ROW_BG, GO_EDGE, true),
            FriendsButton::More => (ROW_BG, STEEL_EDGE, friends.lines_len() > SHEET_LINES),
            FriendsButton::ToastAccept => (GO, GO_EDGE, asks),
            FriendsButton::ToastDecline => (ROW_BG, STEEL_EDGE, asks),
        };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
        set_display(&mut node, shown);
    }
    for (role, mut label, mut color, mut node, link) in &mut texts {
        let (value, tint) = match *role {
            FriendText::Name(list, i) => {
                let name = match line(list, i) {
                    Some(Line::Friend(friend)) => friend.name.clone(),
                    Some(Line::Request(request)) => request.from_name.clone(),
                    None => String::new(),
                };
                if let Some(mut link) = link.filter(|link| link.0 != name) {
                    link.0.clone_from(&name);
                }
                let most = match (list, line(list, i)) {
                    (FriendList::Sheet, _) => 32,
                    (_, Some(Line::Request(_))) => 11,
                    _ => 15,
                };
                (clip_chars(&name, most), PAPER)
            }
            FriendText::Doing(list, i) => match line(list, i) {
                Some(Line::Friend(friend)) if in_party(&friend.name) => ("In your party".into(), GO_EDGE),
                Some(Line::Friend(friend)) => {
                    let (doing, tint) = status_text(friend.status);
                    (doing.into(), if friend.status == FriendStatus::Offline { MUTED } else { tint })
                }
                Some(Line::Request(_)) => ("Friend request".into(), BRASS),
                None => (String::new(), MUTED),
            },
            FriendText::InviteLabel(list, i) => {
                let sent = matches!(line(list, i), Some(Line::Friend(f)) if friends.was_invited(&f.pubkey_hex));
                (if sent { "Invited" } else { "Invite" }.into(), super::BUTTON_TEXT)
            }
            FriendText::RemoveLabel(i) => {
                let sure = friends.removing.as_ref().is_some_and(|(key, _)| {
                    matches!(line(FriendList::Sheet, i), Some(Line::Friend(f)) if f.pubkey_hex == *key)
                });
                (if sure { "Sure?" } else { "Remove" }.into(), super::BUTTON_TEXT)
            }
            FriendText::Title => match friends.friends.len() {
                0 => ("FRIENDS".into(), BRASS),
                all => (format!("FRIENDS  {}/{all} online", friends.online()), BRASS),
            },
            FriendText::Typed => match (online.social.typing == Some(Field::FriendName), friends.typed.is_empty()) {
                (true, _) => (format!("{}_", friends.typed), BRASS),
                (false, true) => ("Player name...".into(), MUTED),
                (false, false) => (friends.typed.clone(), PAPER),
            },
            FriendText::Empty => (empty_text(&online, &lobby), MUTED),
            FriendText::ToastTitle => toast.as_ref().map_or_else(Default::default, |(title, _, tint)| (title.clone(), *tint)),
            FriendText::ToastLine => toast.as_ref().map_or_else(Default::default, |(_, line, _)| (line.clone(), MUTED)),
        };
        // An empty line takes no room.
        if matches!(role, FriendText::Empty | FriendText::ToastLine) {
            set_display(&mut node, !value.is_empty());
        }
        set_text(&mut label, value);
        set_color(&mut color, tint);
    }
}

/// `live` keeps the player reachable for friends; off in captures and benchmarks.
pub(crate) struct FriendsPlugin {
    pub live: bool,
}

impl Plugin for FriendsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_toast).add_systems(
            Update,
            (handle_friend_buttons, sync_friends)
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
