//! Playing as a party, the leaderboards, and watching live matches.
//!
//! Three panels and a drawer open from the main menu, the War Room and the lobby, all over the
//! matchmaker connection and server list of [`crate::lobby::online`]. Whatever they open over
//! stays, and is there again once they close:
//!
//! - **Party.** Two to four friends share a six-character code, pick their armies, say they
//!   are ready, and the leader queues them for 2v2, 3v3 or 4v4. The server keeps them on one
//!   team. The party stays together after the match. The War Room has a line with the same
//!   party on it ([`crate::lobby::friends_ui`]).
//! - **Friends.** Who waits for an answer, everybody on the friends list, what they are doing,
//!   and an invitation a click away, in a drawer at the right edge.
//! - **Leaderboards.** The best players of a queue, a search by name, and the latest matches,
//!   everyone's or one player's. Without a server the panel says so and the rest of the game
//!   goes on.
//! - **Watch Live.** The running matches of every known server. Watching one joins it as a
//!   spectator, who sees it the server's delay late with the caster overlay
//!   ([`crate::observer_hud`]) open.

use std::time::{Duration, Instant};

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_map::MapCatalogEntry;
use poz2_net::{
    AI_BRACKETS, DirectoryMsg, LADDER_FACTIONS, LadderStanding, LiveMatch, MAX_DIRECT_MESSAGE_CHARS, MAX_PARTY, MatchKind, MatchListing, MatchPlayer,
    MatchRecord, MatchStatus, PARTY_CODE_LEN, PartyMember, PartyView, SearchOptions, TeamSize, faction_label, normalize_party_code,
    position_label, session_addr_on, split_tag,
};
use poz2_version::{MAX_TAG_CHARS, same_name};

use crate::lobby::online::{
    AiLevelRow, BAD, BrowserRow, GOOD, M78Button, M78Text, OFF_BG, OnlineState, STOP_BG, VETO_BUTTONS, ask_own_card, chosen,
    ensure_matchmaker, keep_matchmaker, look_up_card, map_title, other_side, refresh_browser, request_session, search_begins, send_mm,
};
use crate::lobby::war_room::{bracket_label, segment};
use crate::lobby::friends_ui::{self, Covers, DrawerTab, FriendsState, leave_other_fields};
use crate::lobby::widgets::{button, row, set_color, set_text, text};
use crate::lobby::{
    BRASS, BRASS_DIM, FIELD_BG, GO, GO_EDGE, LobbyState, MUTED, PAPER, ROW_BG, ROW_ON, STEEL_EDGE, apply_icon_symbol, button_hover_style,
    faction_crest_symbol, handle_lobby_ui_and_network, set_display, unix_now,
};
use crate::gui::UiIconBank;
use crate::player_names::{clip_name, is_own_name};
use crate::postgame::clip_chars;
use crate::site_ladder::{Coh2Match, merged, record_label};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::Side;
use crate::ui_theme::{Face, Skin, ThemeRoot, ThemedButton, hairline};

/// Players the leaderboard shows.
const BOARD_ROWS: usize = 10;
/// Matches the history shows.
const MATCH_ROWS: usize = 5;
/// Matches the Watch Live list shows.
const WATCH_ROWS: usize = 8;
/// Over the main menu and the lobby, with the other online panels.
const SHEET_Z: i32 = 209;
/// Among those, over the War Room and the match browser it can be opened from.
const SHEET_OVER: i32 = SHEET_Z + 1;
/// A search goes out once the player stops typing.
const SEARCH_PAUSE: Duration = Duration::from_millis(300);
/// The party queues.
const PARTY_MODES: [TeamSize; 3] = [TeamSize::TwoVTwo, TeamSize::ThreeVThree, TeamSize::FourVFour];

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    Party,
    Friends,
    Ladder,
    Watch,
}

/// The text field being typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    PartyCode,
    PlayerName,
    FriendName,
    /// The next message to a friend.
    Message,
}

/// What the three panels know. Part of [`OnlineState`].
#[derive(Debug)]
pub struct SocialState {
    pub open: Option<Sheet>,
    pub typing: Option<Field>,
    /// The friends drawer is out, unless [`Self::drawer_under`] lies over it.
    drawer: bool,
    /// The panel that was opened over the drawer.
    drawer_under: Option<Sheet>,
    pub(crate) drawer_tab: DrawerTab,

    /// The party as the server last described it.
    pub party: Option<PartyView>,
    pub party_status: String,
    /// The queue a new party is opened for.
    pub new_party_mode: TeamSize,
    /// A party code typed by hand.
    pub code: String,
    pub(crate) friends: FriendsState,

    pub board_mode: TeamSize,
    pub search: String,
    /// When the search was last typed in; `None` once it is on its way.
    search_typed: Option<Instant>,
    /// What the panel lists: the server's players and those the community site adds.
    pub board: Vec<LadderStanding>,
    /// The server's answer.
    server_board: Vec<LadderStanding>,
    /// The latest matches here, everyone's.
    pub matches: Vec<MatchRecord>,
    /// The server has not answered these yet.
    board_asked: bool,
    matches_asked: bool,
    /// Why there is no leaderboard to show.
    pub offline: Option<String>,

    pub watch_status: String,
}

impl Default for SocialState {
    fn default() -> Self {
        Self {
            open: None,
            typing: None,
            drawer: false,
            drawer_under: None,
            drawer_tab: DrawerTab::Friends,
            party: None,
            party_status: String::new(),
            new_party_mode: TeamSize::TwoVTwo,
            code: String::new(),
            friends: FriendsState::default(),
            board_mode: TeamSize::OneVOne,
            search: String::new(),
            search_typed: None,
            board: Vec::new(),
            server_board: Vec::new(),
            matches: Vec::new(),
            board_asked: false,
            matches_asked: false,
            offline: None,
            watch_status: String::new(),
        }
    }
}

impl SocialState {
    fn me(&self) -> Option<&PartyMember> {
        self.party.as_ref().and_then(|p| p.members.get(p.you))
    }

    fn leads(&self) -> bool {
        self.party.as_ref().is_some_and(PartyView::is_leader)
    }

    fn queued(&self) -> bool {
        self.party.as_ref().is_some_and(|p| p.queued)
    }

    /// The friends drawer can be seen. Under a panel that was opened from it, it waits.
    pub(crate) fn drawer_open(&self) -> bool {
        self.drawer && (self.drawer_under.is_none() || self.drawer_under != self.open)
    }

    pub(crate) fn open_drawer(&mut self, tab: DrawerTab) {
        (self.drawer, self.drawer_under, self.drawer_tab) = (true, None, tab);
    }

    pub(crate) fn close_drawer(&mut self) {
        (self.drawer, self.drawer_under) = (false, None);
        self.typing = self.typing.filter(|field| !matches!(field, Field::FriendName | Field::Message));
    }
}

/// Open a panel over what is on screen, which stays: the War Room and the match browser are there
/// again once it closes, and so is the drawer. The friends are in the drawer.
pub(crate) fn open_sheet(online: &mut OnlineState, lobby: &mut LobbyState, sheet: Sheet) {
    leave_other_fields(online, lobby);
    online.social.typing = None;
    if sheet == Sheet::Friends {
        // Straight to what a friend has written.
        let news = online.social.friends.mail.unread() > 0;
        if news {
            online.social.friends.mail.turn_to_news();
        }
        online.social.open_drawer(if news { DrawerTab::Messages } else { DrawerTab::Friends });
    } else {
        online.social.open = Some(sheet);
        online.social.drawer_under = Some(sheet);
    }
    match sheet {
        Sheet::Party => ensure_matchmaker(online, lobby),
        Sheet::Friends => keep_matchmaker(online, lobby),
        Sheet::Ladder => request_board(online, lobby),
        Sheet::Watch => refresh_browser(online, lobby),
    }
}

// ---------------------------------------------------------------------------------------
// Party
// ---------------------------------------------------------------------------------------

fn create_party(online: &mut OnlineState, lobby: &mut LobbyState) {
    if let Some(why) = lobby.stats_hash_pending() {
        online.social.party_status = why.into();
        return;
    }
    ensure_matchmaker(online, lobby);
    let msg = DirectoryMsg::PartyCreate {
        name: lobby.player_name.clone(),
        mode: online.social.new_party_mode,
        faction: online.faction().to_string(),
        client_version: poz2_version::wire_version(),
        stats_hash: lobby.stats_hash.clone(),
    };
    send_mm(online, msg);
    online.social.party_status = format!("Opening a party on {}...", online.matchmaker);
}

/// Join the party whose code is `text`.
fn join_party(online: &mut OnlineState, lobby: &mut LobbyState, text: Option<&str>) {
    let Some(code) = text.and_then(normalize_party_code) else {
        online.social.party_status =
            format!("That is no party code. Copy the {PARTY_CODE_LEN} characters your friend sent you first.");
        return;
    };
    if let Some(why) = lobby.stats_hash_pending() {
        online.social.party_status = why.into();
        return;
    }
    ensure_matchmaker(online, lobby);
    let msg = DirectoryMsg::PartyJoin {
        code: code.clone(),
        name: lobby.player_name.clone(),
        faction: online.faction().to_string(),
        client_version: poz2_version::wire_version(),
        stats_hash: lobby.stats_hash.clone(),
    };
    send_mm(online, msg);
    online.social.party_status = format!("Joining party {code}...");
    online.social.code = code;
    online.social.typing = None;
}

/// Somebody in `of` who is not in `from`. A member gets a tag when a namesake joins and loses it when
/// they leave: that is still the same member. The second value says that the name had to be
/// matched in that way, so it may be the namesake's.
fn missing(from: &PartyView, of: &PartyView) -> Option<(String, bool)> {
    fn bare(name: &str) -> &str {
        split_tag(name).map_or(name, |(bare, _)| bare)
    }
    let mut known: Vec<&str> = from.members.iter().map(|m| m.name.as_str()).collect();
    let mut take = |fits: &dyn Fn(&str) -> bool| known.iter().position(|name| fits(name)).map(|at| known.remove(at)).is_some();
    let mut open: Vec<&str> = of.members.iter().map(|m| m.name.as_str()).collect();
    open.retain(|name| !take(&|other| other == *name));
    let mut renamed = Vec::new();
    open.retain(|name| {
        let one_has_none = |other: &str| split_tag(name).is_none() || split_tag(other).is_none();
        let same = take(&|other| same_name(bare(other), bare(name)) && one_has_none(other));
        if same {
            renamed.push(bare(name).to_lowercase());
        }
        !same
    });
    open.first().map(|name| (name.to_string(), renamed.contains(&bare(name).to_lowercase())))
}

/// Who came and who went between two looks at the party.
fn party_news(before: Option<&PartyView>, now: &PartyView) -> Option<String> {
    let Some(before) = before.filter(|b| b.code == now.code) else {
        return Some(match now.is_leader() {
            true => "Party open. Copy the code and send it to your friends.".into(),
            false => format!("You are in {}'s party.", now.members.first()?.name),
        });
    };
    if let Some((name, _)) = missing(before, now) {
        return Some(format!("{name} joined."));
    }
    let (name, unsure) = missing(now, before)?;
    // Of two who had the name one is left, and nothing says which.
    let name = split_tag(&name).filter(|_| unsure).map_or(name.as_str(), |(bare, _)| bare);
    Some(if now.is_leader() && !before.is_leader() {
        format!("{name} left. You lead the party now.")
    } else {
        format!("{name} left.")
    })
}

fn party_changed(online: &mut OnlineState, view: PartyView) {
    if let Some(news) = party_news(online.social.party.as_ref(), &view) {
        online.social.party_status = news;
    }
    // The automatch panel's queue and army follow: they name the search and the loadout.
    if online.am_mode != view.mode {
        online.am_mode = view.mode;
        online.veto_tab = view.mode;
    }
    // Only queues the whole party fits into on one team, and larger than its own.
    online.am_extra_modes.retain(|m| *m != view.mode && m.per_team() >= view.members.len());
    if let Some(me) = view.members.get(view.you) {
        let known = online.social.party.as_ref().filter(|party| party.code == view.code);
        let before = known.and_then(|party| party.members.get(party.you)).cloned();
        let side = Side::of(&me.faction);
        let (own, other) = (online.pool_codes(side), online.pool_codes(other_side(side)));
        online.follow_party(me, before.as_ref(), view.both_sides);
        // Who opens or joins a party names one army. The others ticked for its side come after
        // (issue #113); a server that does not know pools has nothing to say to them.
        if before.is_none() && !view.queued && me.pool.is_empty() && own.contains(&me.faction) {
            send_mm(online, DirectoryMsg::PartyFaction { faction: me.faction.clone(), pool: own });
        }
        // The search now needs an army for the other side as well: the one kept for it, until
        // the player picks another.
        let asked = online.social.party.as_ref().is_some_and(|p| p.code == view.code && p.both_sides);
        if view.both_sides && !asked && me.alt_faction.is_none() {
            let faction = LADDER_FACTIONS[online.army_of(other_side(side))].to_string();
            send_mm(online, DirectoryMsg::PartyAltFaction { faction: Some(faction), pool: other });
        }
    }
    if !view.queued {
        online.stop_search();
    } else if !online.searching() {
        online.am_since = Some(Instant::now());
        // Only the leader knows what the party searches for: the server does not say.
        online.searching_vs_ai &= view.is_leader();
        if !view.is_leader() {
            online.searching_for.active_factions = online.ticked_codes();
        }
        online.am_status = format!("Searching for a {} match...", view.mode.label());
    }
    online.social.new_party_mode = view.mode;
    online.social.party = Some(view);
}

/// Tick army `i` in the party, or take the tick back; one always stays. In a search for both sides
/// every member has armies for each, else an army of the other side is a move over to it.
pub(crate) fn choose_party_army(online: &mut OnlineState, i: usize) {
    let Some(code) = LADDER_FACTIONS.get(i) else { return };
    let Some((party, me)) = online.social.party.as_ref().zip(online.social.me()) else { return };
    let (side, both_sides) = (Side::of(code), party.both_sides);
    let own = side == Side::of(&me.faction);
    // What the server has for the side: its first army, and all of them.
    let (first, pool) = match (own, &me.alt_faction) {
        (true, _) => (me.faction.clone(), me.pool.clone()),
        (false, Some(alt)) if both_sides => (alt.clone(), me.alt_pool.clone()),
        _ => (code.to_string(), Vec::new()),
    };
    let mut pool = if pool.is_empty() { vec![first.clone()] } else { pool };
    let mut faction = first;
    if !pool.iter().any(|army| army == code) {
        // A server that knows no pools takes this one in place of the other.
        pool.push(code.to_string());
        faction = code.to_string();
    } else if pool.len() > 1 {
        pool.retain(|army| army != code);
        if faction == *code {
            faction.clone_from(&pool[0]);
        }
    }
    if pool.len() < 2 {
        pool.clear();
    }
    if both_sides {
        online.look_at_side(side);
    }
    send_mm(online, match own || !both_sides {
        true => DirectoryMsg::PartyFaction { faction, pool },
        false => DirectoryMsg::PartyAltFaction { faction: Some(faction), pool },
    });
}

/// *Search as Allies* or *Search as Axis* in the party. Its leader has it search for `side` too,
/// or no longer; one side always stays. A member of a party on one side moves over to `side`.
pub(crate) fn toggle_party_side(online: &mut OnlineState, side: Side) {
    let Some((party, me)) = online.social.party.as_ref().zip(online.social.me()) else { return };
    let (leads, both, mine) = (party.is_leader(), party.both_sides, Side::of(&me.faction));
    let army = |side: Side| (LADDER_FACTIONS[online.army_of(side)].to_string(), online.pool_codes(side));
    match (leads, both) {
        (true, false) if side != mine => {
            let (faction, pool) = army(side);
            send_mm(online, DirectoryMsg::PartyAltFaction { faction: Some(faction), pool });
            send_mm(online, DirectoryMsg::PartyBothSides { both_sides: true });
        }
        (true, true) => {
            // The leader stays on the side that is left.
            if side == mine {
                let (faction, pool) = army(other_side(side));
                send_mm(online, DirectoryMsg::PartyFaction { faction, pool });
            }
            send_mm(online, DirectoryMsg::PartyBothSides { both_sides: false });
        }
        (false, false) if side != mine => {
            let (faction, pool) = army(side);
            send_mm(online, DirectoryMsg::PartyFaction { faction, pool });
        }
        (false, true) => online.tell("Your party's leader decides which sides it searches for.".into()),
        _ => {}
    }
}

/// The matchmaker connection could not be made or has ended, and any party with it.
pub(crate) fn link_lost(online: &mut OnlineState, why: &str) {
    let had_party = online.social.party.take().is_some();
    online.social.party_status = if had_party {
        format!("{why} The party is gone; open a new one.")
    } else {
        format!("{why} Parties need a poz2-server at {}.", online.matchmaker)
    };
    online.social.offline = Some(format!(
        "{why} Leaderboards and match history come from a poz2-server; none is at {}. Set its address in the \
         Custom Matches window, under Direct Server. Everything else works without one.",
        online.matchmaker
    ));
    online.social.server_board.clear();
    merge_board(online);
    online.social.matches.clear();
    online.social.board_asked = false;
    online.social.matches_asked = false;
}

// ---------------------------------------------------------------------------------------
// Leaderboards
// ---------------------------------------------------------------------------------------

/// Ask for the board and the matches the panel is set to.
fn request_board(online: &mut OnlineState, lobby: &mut LobbyState) {
    online.social.offline = None;
    ensure_matchmaker(online, lobby);
    ask_board(online);
    ask_matches(online);
    ask_own_card(online, lobby);
    online.site.ask_own(lobby);
}

fn ask_board(online: &mut OnlineState) {
    let (mode, limit) = (online.social.board_mode, BOARD_ROWS as u32);
    let name = online.social.search.trim().to_string();
    online.social.search_typed = None;
    online.social.board_asked = true;
    online.social.server_board.clear();
    let origin = online.site.origin();
    online.site.board.ask(origin.as_deref(), mode, None, &name, BOARD_ROWS);
    let msg = if name.is_empty() {
        DirectoryMsg::Leaderboard { mode, faction: None, limit }
    } else {
        DirectoryMsg::LadderSearch { mode, name, limit }
    };
    send_mm(online, msg);
}

/// List what the server and the community site have answered so far.
pub(crate) fn merge_board(online: &mut OnlineState) {
    let social = &mut online.social;
    social.board = merged(&social.server_board, &online.site.board.rows, social.board_mode, BOARD_ROWS, &online.site.me);
}

/// This player's own CoH2 matches, listed while there are no others.
fn coh2_matches(online: &OnlineState) -> &[Coh2Match] {
    let career = online.site.career.as_ref().filter(|_| online.social.matches.is_empty());
    career.map_or(&[], |c| &c.coh2_recent_matches)
}

fn ask_matches(online: &mut OnlineState) {
    online.social.matches_asked = true;
    send_mm(online, DirectoryMsg::MatchHistory { name: None, mode: None, limit: MATCH_ROWS as u32 });
}

/// A match this player was in has been rated.
pub(crate) fn results_changed(online: &mut OnlineState) {
    if online.social.open == Some(Sheet::Ladder) {
        ask_board(online);
        ask_matches(online);
    }
}

/// The matchmaker messages the panels ask for. An answer to an older question is dropped.
pub(crate) fn apply_message(online: &mut OnlineState, catalog: &[MapCatalogEntry], msg: DirectoryMsg) {
    match msg {
        DirectoryMsg::PartyState(view) => party_changed(online, view),
        DirectoryMsg::PartyClosed { reason } => {
            online.social.party = None;
            online.social.party_status = reason;
            online.stop_search();
        }
        DirectoryMsg::LeaderboardRows { mode, faction: None, rows }
            if mode == online.social.board_mode && online.social.search.trim().is_empty() =>
        {
            online.social.server_board = rows;
            online.social.board_asked = false;
            merge_board(online);
        }
        DirectoryMsg::LadderSearchRows { mode, name, rows }
            if mode == online.social.board_mode && name == online.social.search.trim() =>
        {
            online.social.server_board = rows;
            online.social.board_asked = false;
            merge_board(online);
        }
        DirectoryMsg::MatchHistoryRows { name: None, rows, .. } => {
            online.social.matches = rows;
            online.social.matches_asked = false;
        }
        // For the card of that player.
        DirectoryMsg::MatchHistoryRows { name: Some(name), rows, .. } => online.site.server_listed(&name, &rows, catalog),
        other => friends_ui::apply_message(online, other),
    }
}

// ---------------------------------------------------------------------------------------
// Watch Live
// ---------------------------------------------------------------------------------------

/// The matches being played: those that can be watched first, then by audience.
fn live_rows(rows: &[BrowserRow]) -> Vec<(&BrowserRow, &LiveMatch)> {
    let mut live: Vec<_> = rows.iter().filter_map(|r| Some((r, r.listing.live.as_ref()?))).collect();
    live.sort_by_key(|(r, _)| (!can_watch(r), std::cmp::Reverse(r.listing.spectators), r.ping_ms));
    live
}

fn can_watch(row: &BrowserRow) -> bool {
    row.compatible() && row.listing.watchable()
}

/// Join the `index`th live match as a spectator.
fn watch(online: &mut OnlineState, lobby: &mut LobbyState, index: usize) {
    let Some(row) = live_rows(&online.rows).get(index).map(|(row, _)| (*row).clone()) else { return };
    let Some(live) = &row.listing.live else { return };
    if !row.compatible() {
        online.social.watch_status = format!(
            "That match runs {}; you run {}. Only the same build can show it.",
            poz2_version::display_wire(&row.listing.version),
            poz2_version::display_wire(&poz2_version::wire_version())
        );
        return;
    }
    if !live.open {
        online.social.watch_status = "No more spectators fit into that match.".into();
        return;
    }
    let addr = session_addr_on(&row.matchmaker, row.listing.port);
    request_session(lobby, addr, row.listing.team_size(), true, Some(row.listing.room_id.clone()));
    online.social.open = None;
    online.automatch_open = false;
    online.veto_modal_open = false;
    online.browser_open = false;
    online.host_status = match live.starts_in_secs() {
        0 => format!("Watching {} on {}...", map_title(&lobby.catalog, &row.listing.map), row.server_name),
        wait => format!(
            "Watching {} on {}. It begins for spectators in {}.",
            map_title(&lobby.catalog, &row.listing.map),
            row.server_name,
            min_sec(u64::from(wait))
        ),
    };
}

// ---------------------------------------------------------------------------------------
// Texts
// ---------------------------------------------------------------------------------------

/// `2m 05s`.
pub(crate) fn min_sec(secs: u64) -> String {
    format!("{}m {:02}s", secs / 60, secs % 60)
}

pub(crate) fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// `3 h ago`.
pub(crate) fn ago(then: u64, now: u64) -> String {
    match now.saturating_sub(then) {
        s if s < 60 => "just now".into(),
        s if s < 3_600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3_600),
        s => format!("{} d ago", s / 86_400),
    }
}

/// One side of a finished match: `Ann (USF) +12, Ben (British) +9`.
fn match_side(record: &MatchRecord, team: u8) -> String {
    let side = record.players.iter().filter(|p| p.team == team);
    let names = side.map(|p| {
        format!("{} ({}) {:+.0}", clip_name(&p.name, 14), faction_label(&p.faction), p.new_elo - p.old_elo)
    });
    names.collect::<Vec<_>>().join(", ")
}

/// Two players a line: `Ann (USF), Ben (British)`.
fn live_side(live: &LiveMatch, team: usize) -> String {
    let names: Vec<String> = live.teams[team]
        .iter()
        .map(|(name, faction)| match name.as_str() {
            "" => "Open seat".into(),
            name => format!("{} ({})", clip_name(name, 10), faction_label(faction)),
        })
        .collect();
    names.chunks(2).map(|pair| pair.join(", ")).collect::<Vec<_>>().join("\n")
}

/// Texts the panels fill in.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SocialText {
    /// `SQUAD \u{b7} 2/4`.
    SquadCount,
    /// The way into a party by its code, or to the one there is.
    SquadDoor,
    /// The party's code and everybody in it on one line, or how the last try to get into one went.
    PartyMembers,
    PartyCode,
    TypedCode,
    MemberName(u8),
    MemberArmy(u8),
    MemberReady(u8),
    PartyStatus,
    /// What a member may do about the search, or the leader while one runs.
    SearchNote,
    ReadyLabel,
    Search,
    BoardCell(u8, u8),
    BoardStatus,
    MatchesTitle,
    MatchHead(u8),
    MatchWinners(u8),
    MatchLosers(u8),
    MatchesStatus,
    WatchCell(u8, u8),
    WatchStatus,
}

fn field_text(value: &str, typing: bool, hint: &str) -> (String, Color) {
    match (typing, value.is_empty()) {
        (true, _) => (format!("{value}_"), BRASS),
        (false, true) => (hint.into(), MUTED),
        (false, false) => (value.into(), PAPER),
    }
}

/// `Code WMQ8KW \u{b7} Ann leads \u{b7} Ben, Cid ready \u{b7} Dan not ready`.
fn members_line(online: &OnlineState) -> (String, Color) {
    let social = &online.social;
    let Some(party) = &social.party else { return (social.party_status.clone(), PAPER) };
    // On one line of the rail, however many they are and however long their names.
    let most = [20, 20, 20, 12, 8][party.members.len().min(4)];
    let names = |of: &[&PartyMember]| of.iter().map(|m| clip_name(&m.name, most)).collect::<Vec<_>>().join(", ");
    let (leader, others) = party.members.split_at(party.members.len().min(1));
    let (ready, waited_for): (Vec<_>, Vec<_>) = others.iter().partition(|m| m.ready);
    let groups = [(leader.iter().collect(), "leads"), (ready, "ready"), (waited_for, "not ready")];
    let said = groups.iter().filter(|(of, _)| !of.is_empty()).map(|(of, what)| format!("{} {what}", names(of)));
    (std::iter::once(format!("Code {}", party.code)).chain(said).collect::<Vec<_>>().join(" \u{b7} "), PAPER)
}

pub(crate) fn party_line(online: &OnlineState) -> (String, Color) {
    let social = &online.social;
    let Some(party) = &social.party else { return (social.party_status.clone(), PAPER) };
    if party.queued {
        return (online.am_status.clone(), BRASS);
    }
    let next = match (&party.blocked, party.is_leader()) {
        (Some(why), _) => why.clone(),
        (None, true) => "Everybody is ready: find a match.".into(),
        (None, false) => format!("Everybody is ready. {} starts the search.", party.members[0].name),
    };
    (format!("{} {next}", social.party_status).trim().to_string(), PAPER)
}

fn board_cell(row: &LadderStanding, col: u8) -> String {
    match col {
        0 => position_label(row.position),
        1 => clip_name(&row.name, 22),
        2 => format!("{:.0}", row.elo),
        3 => row.rank.to_string(),
        4 => record_label(row),
        _ if row.streak == 0 => "-".into(),
        _ => format!("{:+}", row.streak),
    }
}

fn watch_cell(row: &BrowserRow, catalog: &[MapCatalogEntry], live: &LiveMatch, col: u8) -> (String, Color) {
    match col {
        0 => (format!("{}\n{} ms", clip_chars(&row.server_name, 16), row.ping_ms), PAPER),
        1 => (format!("{}\n{}", row.listing.mode, clip_chars(&map_title(catalog, &row.listing.map), 24)), BRASS),
        2 => (live_side(live, 0), PAPER),
        3 => (live_side(live, 1), PAPER),
        4 => match live.starts_in_secs() {
            0 => (format!("{}\n-{}", clock(live.elapsed_secs), min_sec(u64::from(live.delay_secs))), BAD),
            wait => (format!("{}\nin {}", clock(live.elapsed_secs), min_sec(u64::from(wait))), MUTED),
        },
        _ => {
            let full = row.listing.spectators >= live.max_spectators;
            (format!("{}/{}", row.listing.spectators, live.max_spectators), if full { MUTED } else { GOOD })
        }
    }
}

fn social_text(online: &OnlineState, lobby: &LobbyState, live: &[(&BrowserRow, &LiveMatch)], role: SocialText) -> (String, Color) {
    let social = &online.social;
    let nothing = || (String::new(), PAPER);
    let member = |i: u8| social.party.as_ref().and_then(|p| Some((p, p.members.get(usize::from(i))?)));
    let record = |i: u8| social.matches.get(usize::from(i));
    let coh2 = |i: u8| coh2_matches(online).get(usize::from(i).checked_sub(social.matches.len())?);
    match role {
        SocialText::SquadCount => {
            (format!("SQUAD \u{b7} {}/{MAX_PARTY}", social.party.as_ref().map_or(1, |p| p.members.len())), PAPER)
        }
        SocialText::SquadDoor => {
            (if social.party.is_some() { "PARTY" } else { "JOIN CODE" }.into(), PAPER)
        }
        SocialText::PartyMembers => members_line(online),
        SocialText::PartyCode => (social.party.as_ref().map(|p| p.code.clone()).unwrap_or_default(), GO_EDGE),
        SocialText::TypedCode => {
            field_text(&social.code, social.typing == Some(Field::PartyCode), "Type a code...")
        }
        SocialText::MemberName(i) => member(i).map_or_else(nothing, |(party, m)| {
            let mut name = clip_name(&m.name, 24);
            if i == 0 {
                name.push_str("  [Leader]");
            }
            if usize::from(i) == party.you {
                name.push_str("  (you)");
            }
            (name, if usize::from(i) == party.you { BRASS } else { PAPER })
        }),
        SocialText::MemberArmy(i) => member(i).map_or_else(nothing, |(party, m)| {
            let alt = m.alt_faction.as_deref().filter(|_| party.both_sides);
            let side = |army: &str, pool: &[String]| match pool.len() {
                0 | 1 => faction_label(army).to_string(),
                _ => pool.iter().map(|army| faction_label(army)).collect::<Vec<_>>().join(" or "),
            };
            let armies = std::iter::once(side(&m.faction, &m.pool)).chain(alt.map(|alt| side(alt, &m.alt_pool)));
            (armies.collect::<Vec<_>>().join(" / "), PAPER)
        }),
        // The leader is ready by starting the search.
        SocialText::MemberReady(0) if member(0).is_some() => ("LEADS".into(), GOOD),
        SocialText::MemberReady(i) => {
            member(i).map_or_else(nothing, |(_, m)| if m.ready { ("READY".into(), GOOD) } else { ("NOT READY".into(), MUTED) })
        }
        SocialText::PartyStatus => party_line(online),
        SocialText::SearchNote => {
            let note = match (social.leads(), social.queued()) {
                (true, _) => "What is searched for can be changed once the search is cancelled.",
                (false, true) => "The leader started the search. All of you are sent to the match together.",
                (false, false) => "The leader picks the queue, the sides and the maps, and starts the search when everybody is ready.",
            };
            (note.into(), MUTED)
        }
        SocialText::ReadyLabel => {
            (if social.me().is_some_and(|m| m.ready) { "NOT READY" } else { "READY" }.into(), PAPER)
        }
        SocialText::Search => field_text(&social.search, social.typing == Some(Field::PlayerName), "Find a player..."),
        SocialText::BoardCell(i, col) => social.board.get(usize::from(i)).map_or_else(nothing, |row| {
            let me = is_own_name(&row.name, lobby);
            (board_cell(row, col), if me { BRASS } else { PAPER })
        }),
        SocialText::BoardStatus => {
            let line = match &social.offline {
                Some(_) if !social.board.is_empty() => {
                    format!("No poz2-server at {}: this is the community site's board.", online.matchmaker)
                }
                Some(why) => why.clone(),
                None if online.dialing() && social.board.is_empty() => format!("Connecting to {}...", online.matchmaker),
                None if !social.board.is_empty() => String::new(),
                None if social.board_asked || online.site.board.waiting() => "Asking for the leaderboard...".into(),
                None if social.search.trim().is_empty() => {
                    format!("Nobody has finished a {} automatch here yet.", social.board_mode.label())
                }
                None => format!("No {} player by that name.", social.board_mode.label()),
            };
            (line, MUTED)
        }
        SocialText::MatchesTitle if !coh2_matches(online).is_empty() => {
            ("YOUR LATEST COH2 MATCHES".into(), BRASS)
        }
        SocialText::MatchesTitle => ("RECENT MATCHES".into(), BRASS),
        SocialText::MatchHead(i) if record(i).is_none() => coh2(i).map_or_else(nothing, |m| {
            let line = [
                format!("CoH2 {}", m.mode),
                clip_chars(&m.map_name, 28),
                clock(m.duration_secs),
                ago(m.finished_epoch_secs, unix_now()),
            ];
            (line.join("  |  "), BRASS)
        }),
        SocialText::MatchWinners(i) if record(i).is_none() => coh2(i).map_or_else(nothing, |m| match m.won {
            true => (format!("Won as {}", m.army), GOOD),
            false => (format!("Lost as {}", m.army), MUTED),
        }),
        SocialText::MatchHead(i) => record(i).map_or_else(nothing, |m| {
            let line = [
                m.mode.label().to_string(),
                clip_chars(&map_title(&lobby.catalog, &m.map), 28),
                clock(m.duration_secs),
                ago(m.ended_unix, unix_now()),
            ];
            (line.join("  |  "), BRASS)
        }),
        SocialText::MatchWinners(i) => {
            record(i).map_or_else(nothing, |m| (format!("Won: {}", match_side(m, m.winning_team)), GOOD))
        }
        SocialText::MatchLosers(i) => {
            record(i).map_or_else(nothing, |m| (format!("Lost: {}", match_side(m, 1 - m.winning_team.min(1))), MUTED))
        }
        SocialText::MatchesStatus => {
            let line = match () {
                () if social.offline.is_some() || !social.matches.is_empty() => "",
                () if !coh2_matches(online).is_empty() => "",
                () if social.matches_asked => "Asking for matches...",
                () => "No matches yet.",
            };
            (line.into(), MUTED)
        }
        SocialText::WatchCell(i, col) => {
            live.get(usize::from(i)).map_or_else(nothing, |(row, live)| watch_cell(row, &lobby.catalog, live, col))
        }
        SocialText::WatchStatus if !social.watch_status.is_empty() => (social.watch_status.clone(), PAPER),
        SocialText::WatchStatus if live.is_empty() => (nothing_to_watch(online), MUTED),
        SocialText::WatchStatus => (online.browser_status.clone(), MUTED),
    }
}

/// Why the list of running matches is empty. The browser's own line counts every match, those
/// still in their lobby too, so the two together said that nobody plays and that somebody does.
fn nothing_to_watch(online: &OnlineState) -> String {
    match online.rows.len() {
        0 if online.browser_status.is_empty() => "Nobody is playing right now.".into(),
        0 => format!("Nobody is playing right now. {}", online.browser_status),
        1 => "No match to watch right now. One is listed: still in its lobby, or closed to spectators.".into(),
        n => format!("No match to watch right now. {n} are listed: still in their lobbies, or closed to spectators."),
    }
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SocialButton {
    Open(Sheet),
    Close,
    /// Index into [`PARTY_MODES`].
    PartyMode(u8),
    /// Index into [`LADDER_FACTIONS`].
    PartyArmy(u8),
    PartyCreate,
    PartyPaste,
    PartyType,
    /// Join by the code typed in, or else by the one on the clipboard.
    PartyJoin,
    PartyCopy,
    PartyKick(u8),
    PartyReady,
    PartyFind,
    PartyCancel,
    PartyLeave,
    PartyDisband,
    /// Index into [`TeamSize::AUTOMATCH`].
    BoardMode(u8),
    BoardSearch,
    BoardRefresh,
    BoardRow(u8),
    WatchRefresh,
    Watch(u8),
}

/// Parts of a panel that come and go.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SocialBlock {
    NoParty,
    InParty,
    Member(u8),
    Vetoes,
    /// In the place of the vetoes, for who cannot set them now.
    NoVetoes,
    Match(u8),
    Watch(u8),
}

const BOARD_COLS: [(&str, f32); 6] =
    [("Pos", 54.0), ("Player", 190.0), ("Elo", 54.0), ("Level", 46.0), ("W-L", 96.0), ("Streak", 50.0)];
const WATCH_COLS: [(&str, f32); 6] = [
    ("Server", 112.0),
    ("Match", 150.0),
    ("Team 1", 288.0),
    ("Team 2", 288.0),
    ("Live", 80.0),
    ("Watching", 60.0),
];
/// Between two columns of a list.
const COL_GAP: f32 = 8.0;

/// The three panels are one window with other things in it: they have the same frame, whatever
/// is in it.
const SHEET_SIZE: Vec2 = Vec2::new(1200.0, 748.0);
const BODY_GAP: f32 = 48.0;

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), ..default() }
}

fn grow() -> Node {
    Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() }
}

/// Letters that do something, on a small plate where there is steel.
fn quiet(p: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str, width: f32) {
    button(p, (kind, ThemedButton::Tool), label, (), Val::Px(width), 36.0, 17.0, ROW_BG, STEEL_EDGE);
}

fn heading(p: &mut ChildSpawnerCommands<'_>, words: &str) {
    text(p, words, 15.0, BRASS, None, Face::Display);
}

type Part = fn(&mut ChildSpawnerCommands<'_>);

/// A panel: its title with what belongs beside it, what it is about, and the ways out of it.
fn sheet(commands: &mut Commands, which: Sheet, title: &str, [head, body, foot]: [Part; 3]) {
    commands
        .spawn((
            which,
            ThemeRoot,
            Skin::Shade,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::NONE),
            GlobalZIndex(SHEET_Z),
            ZIndex(SHEET_OVER),
            FocusPolicy::Block,
        ))
        .with_children(|shade| {
            let node = Node {
                width: Val::Px(SHEET_SIZE.x),
                height: Val::Px(SHEET_SIZE.y),
                max_width: Val::Percent(97.0),
                max_height: Val::Percent(96.0),
                padding: UiRect::axes(Val::Px(28.0), Val::Px(18.0)),
                ..column(10.0)
            };
            crate::ui_theme::sheet(shade, Skin::Window, node, (), |panel| {
                panel.spawn(Node { height: Val::Px(44.0), ..row(8.0) }).with_children(|r| {
                    text(r, title, 30.0, PAPER, None, ());
                    r.spawn(Node { width: Val::Px(14.0), ..default() });
                    head(r);
                });
                hairline(panel);
                let node = Node { flex_direction: FlexDirection::Column, min_height: Val::Px(0.0), overflow: Overflow::clip(), ..grow() };
                panel.spawn(node).with_children(body);
                hairline(panel);
                panel.spawn(Node { height: Val::Px(44.0), ..row(10.0) }).with_children(foot);
            });
        });
}

/// A field to click and type in.
fn text_field(p: &mut ChildSpawnerCommands<'_>, kind: SocialButton, role: SocialText, width: f32, height: f32) {
    p.spawn((
        Button,
        kind,
        Node {
            width: Val::Px(width),
            height: Val::Px(height),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(10.0)),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(FIELD_BG),
        BorderColor::all(STEEL_EDGE),
    ))
    .with_children(|field| text(field, "", 16.0, MUTED, None, (role, Face::Body)));
}

/// A line of a list, `height` high.
fn list_row(height: f32) -> Node {
    Node { height: Val::Px(height), padding: UiRect::horizontal(Val::Px(6.0)), ..row(COL_GAP) }
}

/// Column names over a list whose lines are [`list_row`]s.
fn list_head(p: &mut ChildSpawnerCommands<'_>, cols: &[(&str, f32)]) {
    p.spawn(list_row(24.0)).with_children(|head| {
        for (label, width) in cols {
            text(head, label, 13.0, MUTED, Some(*width), ());
        }
    });
    hairline(p);
}

/// The crest over the name of army `0`, an index into [`LADDER_FACTIONS`]. Without the game's
/// pictures it takes no room.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PartyCrest(u8);

fn army_buttons(p: &mut ChildSpawnerCommands<'_>) {
    p.spawn(row(4.0)).with_children(|r| {
        for (i, code) in LADDER_FACTIONS.into_iter().enumerate() {
            let node = Node {
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                min_height: Val::Px(40.0),
                padding: UiRect::vertical(Val::Px(5.0)),
                border: UiRect::bottom(Val::Px(3.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..grow()
            };
            let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
            r.spawn((Button, SocialButton::PartyArmy(i as u8), ThemedButton::Crest, node, flat)).with_children(|army| {
                let node = Node { width: Val::Px(58.0), height: Val::Px(58.0), flex_shrink: 0.0, display: Display::None, ..default() };
                army.spawn((PartyCrest(i as u8), ImageNode::default(), node, FocusPolicy::Pass, Pickable::IGNORE));
                text(army, faction_label(code), 15.0, PAPER, None, Face::Strong);
            });
        }
    });
}

fn mode_buttons(r: &mut ChildSpawnerCommands<'_>) {
    for (i, mode) in PARTY_MODES.into_iter().enumerate() {
        segment(r, SocialButton::PartyMode(i as u8), mode.label(), Val::Px(68.0), 42.0, 25.0);
    }
}

fn party_head(r: &mut ChildSpawnerCommands<'_>) {
    r.spawn((Node { align_items: AlignItems::Center, column_gap: Val::Px(8.0), ..grow() }, SocialBlock::InParty)).with_children(|r| {
        text(r, "CODE", 15.0, MUTED, None, Face::Display);
        text(r, "", 26.0, GO_EDGE, None, SocialText::PartyCode);
        quiet(r, SocialButton::PartyCopy, "COPY CODE", 104.0);
        r.spawn(grow());
        mode_buttons(r);
    });
}

fn party_body(m: &mut ChildSpawnerCommands<'_>) {
    let halves = || Node { align_items: AlignItems::FlexStart, ..row(BODY_GAP) };
    let half = || Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(8.0), ..grow() };
    m.spawn((halves(), SocialBlock::NoParty)).with_children(|p| {
        p.spawn(half()).with_children(|open| {
            heading(open, "OPEN A PARTY");
            text(open, "Queue for automatch with friends. A party always plays on one team.", 15.0, PAPER, None, ());
            open.spawn(row(4.0)).with_children(mode_buttons);
            open.spawn(Node { height: Val::Px(8.0), ..default() });
            heading(open, "YOUR ARMY");
            army_buttons(open);
        });
        p.spawn(half()).with_children(|join| {
            heading(join, "JOIN A PARTY");
            text(join, "Copy the code a friend sent you, or type it in.", 15.0, PAPER, None, ());
            let paste = (SocialButton::PartyPaste, ThemedButton::Chip);
            button(join, paste, "PASTE CODE & JOIN", (), Val::Px(230.0), 42.0, 19.0, ROW_BG, BRASS);
            join.spawn(row(8.0)).with_children(|r| {
                text_field(r, SocialButton::PartyType, SocialText::TypedCode, 230.0, 38.0);
                quiet(r, SocialButton::PartyJoin, "JOIN", 72.0);
            });
        });
    });
    m.spawn((halves(), SocialBlock::InParty)).with_children(|p| {
        p.spawn(half()).with_children(|squad| {
            heading(squad, "THE PARTY");
            squad.spawn(column(0.0)).with_children(|list| {
                for i in 0..MAX_PARTY as u8 {
                    list.spawn((column(0.0), SocialBlock::Member(i))).with_children(|member| spawn_member(member, i));
                }
            });
            squad.spawn(Node { height: Val::Px(4.0), ..default() });
            heading(squad, "YOUR ARMY");
            army_buttons(squad);
        });
        p.spawn(half()).with_children(|search| {
            search.spawn((column(8.0), SocialBlock::Vetoes)).with_children(spawn_party_search);
            search.spawn((column(8.0), SocialBlock::NoVetoes)).with_children(|note| {
                heading(note, "THE SEARCH");
                text(note, "", 15.0, MUTED, None, SocialText::SearchNote);
            });
        });
    });
    m.spawn(grow());
    // What the panel has to say stands at its foot, whoever is in the party.
    m.spawn(Node { flex_shrink: 0.0, ..column(3.0) }).with_children(|news| {
        news.spawn(row(10.0)).with_children(|r| {
            r.spawn((SocialBlock::InParty, Node::default())).with_children(|r| text(r, "", 20.0, GO_EDGE, None, M78Text::AmTimer));
            r.spawn(grow());
            text(r, "", 13.0, MUTED, None, M78Text::AmServer);
        });
        text(news, "", 14.0, GO_EDGE, None, M78Text::AmNotice);
        text(news, "", 15.0, PAPER, None, SocialText::PartyStatus);
    });
}

/// Who it is and what they bring, whether they are ready, and the way out the leader has for them.
fn spawn_member(member: &mut ChildSpawnerCommands<'_>, i: u8) {
    member.spawn(Node { height: Val::Px(45.0), ..row(10.0) }).with_children(|line| {
        line.spawn(Node { flex_direction: FlexDirection::Column, ..grow() }).with_children(|who| {
            text(who, "", 16.0, PAPER, None, (SocialText::MemberName(i), Face::Strong));
            text(who, "", 13.0, MUTED, None, SocialText::MemberArmy(i));
        });
        button(line, (SocialButton::PartyKick(i), ThemedButton::Link), "REMOVE", (), Val::Px(70.0), 28.0, 15.0, ROW_BG, STEEL_EDGE);
        let end = Node { width: Val::Px(84.0), flex_shrink: 0.0, justify_content: JustifyContent::FlexEnd, ..default() };
        line.spawn(end).with_children(|end| text(end, "", 16.0, MUTED, None, SocialText::MemberReady(i)));
    });
    hairline(member);
}

/// The leader's: against whom, on which sides, the larger queues to wait in as well, and the maps
/// not to play.
fn spawn_party_search(v: &mut ChildSpawnerCommands<'_>) {
    heading(v, "WHAT TO SEARCH FOR");
    v.spawn(row(4.0)).with_children(|r| {
        for (vs_ai, label, width) in [(false, "PLAYERS", 100.0), (true, "VS AI", 80.0)] {
            segment(r, M78Button::AmOpponents(vs_ai), label, Val::Px(width), 34.0, 20.0);
        }
        r.spawn(grow());
        r.spawn((AiLevelRow, Node { display: Display::None, ..default() }))
            .with_children(|level| text(level, "", 15.0, MUTED, None, (M78Text::AmAiLevel, Face::Strong)));
    });
    v.spawn((AiLevelRow, Node { display: Display::None, ..row(2.0) })).with_children(|r| {
        for i in 0..AI_BRACKETS {
            segment(r, M78Button::AmAiBracket(i as u8), &bracket_label(i), Val::Auto, 28.0, 17.0);
        }
    });
    v.spawn(row(4.0)).with_children(|r| {
        for (side, label, width) in [(Side::Allies, "ALLIES", 84.0), (Side::Axis, "AXIS", 64.0)] {
            segment(r, M78Button::AmSide(side), label, Val::Px(width), 34.0, 20.0);
        }
        r.spawn(grow());
        for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
            segment(r, M78Button::AmAlso(i as u8), &format!("ALSO {}", mode.label()), Val::Px(84.0), 34.0, 17.0);
        }
    });
    v.spawn(Node { padding: UiRect::top(Val::Px(4.0)), ..row(4.0) }).with_children(|r| {
        heading(r, "MAP VETOES");
        r.spawn(Node { width: Val::Px(8.0), ..default() });
        text(r, "", 15.0, GO_EDGE, None, (M78Text::AmVetoTitle, Face::Strong));
        r.spawn(grow());
        for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
            segment(r, M78Button::AmVetoTab(i as u8), mode.label(), Val::Px(50.0), 28.0, 17.0);
        }
    });
    // A hair under a half each: rounded up to whole pixels, two halves are more than a line.
    let node = Node { flex_wrap: FlexWrap::Wrap, column_gap: Val::Percent(2.0), row_gap: Val::Px(1.0), ..default() };
    v.spawn(node).with_children(|maps| {
        for i in 0..VETO_BUTTONS as u8 {
            let node = Node {
                width: Val::Percent(48.8),
                height: Val::Px(25.0),
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(8.0)),
                border: UiRect::left(Val::Px(2.0)),
                overflow: Overflow::clip(),
                ..default()
            };
            let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
            maps.spawn((Button, M78Button::AmVeto(i), ThemedButton::Line, node, flat)).with_children(|map| {
                text(map, "", 14.0, PAPER, None, (M78Text::PartyVeto(i), Face::Strong));
            });
        }
    });
}

fn party_foot(r: &mut ChildSpawnerCommands<'_>) {
    quiet(r, SocialButton::PartyLeave, "LEAVE PARTY", 118.0);
    quiet(r, SocialButton::PartyDisband, "DISBAND", 90.0);
    r.spawn(grow());
    quiet(r, SocialButton::Open(Sheet::Friends), "FRIENDS", 90.0);
    quiet(r, SocialButton::Close, "CLOSE", 76.0);
    button(r, (M78Button::AmLaunchNow, ThemedButton::Chip), "LAUNCH NOW WITH AI", (), Val::Px(200.0), 40.0, 19.0, ROW_BG, BRASS);
    let mut main = |kind: SocialButton, label: &str, role: Option<SocialText>, fill: Color| {
        let primary = (kind, ThemedButton::Cta);
        match role {
            Some(role) => button(r, primary, label, role, Val::Px(210.0), 44.0, 22.0, fill, GO_EDGE),
            None => button(r, primary, label, (), Val::Px(210.0), 44.0, 22.0, fill, GO_EDGE),
        }
    };
    main(SocialButton::PartyCreate, "CREATE PARTY", None, GO);
    main(SocialButton::PartyFind, "FIND MATCH", None, GO);
    main(SocialButton::PartyCancel, "CANCEL SEARCH", None, STOP_BG);
    main(SocialButton::PartyReady, "READY", Some(SocialText::ReadyLabel), GO);
}

fn ladder_head(r: &mut ChildSpawnerCommands<'_>) {
    for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
        segment(r, SocialButton::BoardMode(i as u8), mode.label(), Val::Px(68.0), 42.0, 25.0);
    }
    r.spawn(grow());
    text_field(r, SocialButton::BoardSearch, SocialText::Search, 276.0, 34.0);
    quiet(r, SocialButton::BoardRefresh, "REFRESH", 84.0);
}

fn ladder_body(m: &mut ChildSpawnerCommands<'_>) {
    m.spawn(Node { align_items: AlignItems::FlexStart, ..row(BODY_GAP) }).with_children(|cols| {
        cols.spawn(Node { width: Val::Px(546.0), flex_shrink: 0.0, ..column(0.0) }).with_children(|left| {
            list_head(left, &BOARD_COLS);
            for i in 0..BOARD_ROWS as u8 {
                let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
                // A gap, so that two of them never share a line of a small screen.
                let gap = UiRect::bottom(Val::Px(2.0));
                let node = Node { border: UiRect::left(Val::Px(2.0)), margin: gap, ..list_row(36.0) };
                left.spawn((Button, SocialButton::BoardRow(i), ThemedButton::Line, node, flat)).with_children(|line| {
                    for (col, (_, width)) in BOARD_COLS.into_iter().enumerate() {
                        let face = if col == 1 { Face::Strong } else { Face::Body };
                        text(line, "", 15.0, PAPER, Some(width), (SocialText::BoardCell(i, col as u8), face));
                    }
                });
            }
            let note = Node { padding: UiRect::top(Val::Px(10.0)), ..column(8.0) };
            left.spawn(note).with_children(|note| {
                text(note, "", 14.0, MUTED, None, SocialText::BoardStatus);
                text(note, "Click a player for their card, their record and their matches. Positions count every army; the level is 1 to 20.", 13.0, MUTED, None, ());
            });
        });
        cols.spawn(Node { flex_direction: FlexDirection::Column, ..grow() }).with_children(|right| {
            right.spawn(Node { height: Val::Px(24.0), ..row(0.0) }).with_children(|r| {
                text(r, "", 15.0, BRASS, None, (SocialText::MatchesTitle, Face::Display));
            });
            for i in 0..MATCH_ROWS as u8 {
                right.spawn((column(0.0), SocialBlock::Match(i))).with_children(|played| {
                    hairline(played);
                    played.spawn(Node { padding: UiRect::vertical(Val::Px(6.0)), ..column(2.0) }).with_children(|lines| {
                        text(lines, "", 14.0, PAPER, None, (SocialText::MatchHead(i), Face::Strong));
                        text(lines, "", 13.0, GOOD, None, SocialText::MatchWinners(i));
                        text(lines, "", 13.0, MUTED, None, SocialText::MatchLosers(i));
                    });
                });
            }
            text(right, "", 14.0, MUTED, None, SocialText::MatchesStatus);
        });
    });
}

fn ladder_foot(r: &mut ChildSpawnerCommands<'_>) {
    r.spawn(grow()).with_children(|who| text(who, "", 14.0, MUTED, None, M78Text::AmIdentity));
    quiet(r, M78Button::LinkSteam, "LINK STEAM / IMPORT RANK", 210.0);
    close_button(r);
}

/// The way out of a panel with nothing to confirm.
fn close_button(r: &mut ChildSpawnerCommands<'_>) {
    button(r, (SocialButton::Close, ThemedButton::Chip), "CLOSE", (), Val::Px(120.0), 38.0, 18.0, ROW_BG, BRASS);
}

fn watch_head(r: &mut ChildSpawnerCommands<'_>) {
    let node = Node { padding: UiRect::top(Val::Px(8.0)), ..grow() };
    r.spawn(node).with_children(|note| {
        let words = "You see a match late, so that nobody can pass on what you see. The caster overlay opens by itself (O hides it).";
        text(note, words, 14.0, MUTED, None, ());
    });
    quiet(r, SocialButton::WatchRefresh, "REFRESH", 84.0);
}

fn watch_body(m: &mut ChildSpawnerCommands<'_>) {
    list_head(m, &WATCH_COLS);
    for i in 0..WATCH_ROWS as u8 {
        m.spawn((column(0.0), SocialBlock::Watch(i))).with_children(|game| {
            game.spawn(list_row(58.0)).with_children(|line| {
                for (col, (_, width)) in WATCH_COLS.into_iter().enumerate() {
                    text(line, "", 13.0, PAPER, Some(width), SocialText::WatchCell(i, col as u8));
                }
                line.spawn(grow());
                button(line, (SocialButton::Watch(i), ThemedButton::Chip), "WATCH", (), Val::Px(80.0), 34.0, 17.0, GO, GO_EDGE);
            });
            hairline(game);
        });
    }
}

fn watch_foot(r: &mut ChildSpawnerCommands<'_>) {
    r.spawn(grow()).with_children(|news| text(news, "", 14.0, MUTED, None, SocialText::WatchStatus));
    close_button(r);
}

fn spawn_sheets(mut commands: Commands) {
    sheet(&mut commands, Sheet::Party, "PARTY", [party_head, party_body, party_foot]);
    sheet(&mut commands, Sheet::Ladder, "LEADERBOARDS", [ladder_head, ladder_body, ladder_foot]);
    sheet(&mut commands, Sheet::Watch, "WATCH LIVE", [watch_head, watch_body, watch_foot]);
}

// ---------------------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------------------

fn apply_button(online: &mut OnlineState, lobby: &mut LobbyState, button: SocialButton) {
    online.social.typing = None;
    match button {
        // The dock and every other way to the friends put them away again, too.
        SocialButton::Open(Sheet::Friends) if online.social.drawer_open() => online.social.close_drawer(),
        SocialButton::Open(sheet) => open_sheet(online, lobby, sheet),
        SocialButton::Close => online.social.open = None,
        SocialButton::PartyMode(i) => {
            let Some(mode) = PARTY_MODES.get(usize::from(i)).copied() else { return };
            if online.social.party.is_some() {
                send_mm(online, DirectoryMsg::PartyMode { mode });
            } else {
                online.social.new_party_mode = mode;
            }
        }
        SocialButton::PartyArmy(i) => {
            if online.social.party.is_some() {
                choose_party_army(online, usize::from(i));
            } else if !online.searching() {
                online.toggle_army_of_one_side(usize::from(i));
            }
        }
        SocialButton::PartyCreate => create_party(online, lobby),
        SocialButton::PartyPaste => {
            let text = crate::startup::read_clipboard();
            join_party(online, lobby, text.as_deref());
        }
        SocialButton::PartyType => {
            leave_other_fields(online, lobby);
            online.social.typing = Some(Field::PartyCode);
        }
        SocialButton::PartyJoin => {
            let typed = Some(online.social.code.clone()).filter(|code| !code.trim().is_empty());
            let code = typed.or_else(crate::startup::read_clipboard);
            join_party(online, lobby, code.as_deref());
        }
        SocialButton::PartyCopy => {
            let Some(code) = online.social.party.as_ref().map(|p| p.code.clone()) else { return };
            online.social.party_status = if crate::startup::write_clipboard(&code) {
                "Party code copied. Send it to your friends.".into()
            } else {
                format!("No clipboard tool found; the code is {code}.")
            };
        }
        SocialButton::PartyKick(i) => {
            let member = online.social.party.as_ref().and_then(|p| p.members.get(usize::from(i)));
            if let Some(name) = member.map(|m| m.name.clone()) {
                send_mm(online, DirectoryMsg::PartyKick { name });
            }
        }
        SocialButton::PartyReady => {
            if let Some(ready) = online.social.me().map(|m| !m.ready) {
                send_mm(online, DirectoryMsg::PartyReady { ready });
            }
        }
        SocialButton::PartyFind => find_party_match(online),
        SocialButton::PartyCancel => crate::lobby::online::cancel_match(online),
        SocialButton::PartyLeave => send_mm(online, DirectoryMsg::PartyLeave),
        SocialButton::PartyDisband => send_mm(online, DirectoryMsg::PartyDisband),
        SocialButton::BoardMode(i) => {
            if let Some(mode) = TeamSize::AUTOMATCH.get(usize::from(i)) {
                online.social.board_mode = *mode;
                online.social.board.clear();
                request_board(online, lobby);
            }
        }
        SocialButton::BoardSearch => {
            leave_other_fields(online, lobby);
            online.social.typing = Some(Field::PlayerName);
        }
        SocialButton::BoardRefresh => {
            online.link_note.clear();
            request_board(online, lobby);
        }
        SocialButton::BoardRow(i) => {
            if let Some(row) = online.social.board.get(usize::from(i)).cloned() {
                look_up_card(online, lobby, &row);
            }
        }
        SocialButton::WatchRefresh => {
            online.social.watch_status.clear();
            refresh_browser(online, lobby);
        }
        SocialButton::Watch(i) => watch(online, lobby, usize::from(i)),
    }
}

fn handle_social_buttons(
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
    clicks: Query<(&SocialButton, &Interaction), Changed<Interaction>>,
) {
    if !lobby.open {
        return;
    }
    for (button, _) in clicks.iter().filter(|(_, i)| **i == Interaction::Pressed) {
        apply_button(&mut online, &mut lobby, *button);
    }
}

/// Typing in the panels' fields, and the search once the typing pauses.
fn type_into_sheets(
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
    keys: Res<ButtonInput<KeyCode>>,
    covers: Covers,
    mut typed: MessageReader<KeyboardInput>,
) {
    let on_screen = online.social.open.is_some() || online.social.drawer_open() || online.automatch_open;
    if !lobby.open || !on_screen || covers.have_keys(&lobby) {
        typed.clear();
        if online.social.typing.is_some() {
            online.social.typing = None;
        }
        return;
    }
    let online = &mut *online;
    // A click on a panel's field took the keyboard from every other one, so one that has it now
    // was clicked later.
    if online.social.typing.is_some() && (online.editing_search || lobby.text_field_focused()) {
        online.social.typing = None;
    }
    let Some(field) = online.social.typing else {
        typed.clear();
        send_paused_search(online);
        return;
    };
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::SuperLeft, KeyCode::SuperRight]);
    let mut enter = false;
    let (value, most) = match field {
        Field::PartyCode => (&mut online.social.code, PARTY_CODE_LEN + 1),
        // A name and the tag behind it.
        Field::PlayerName => (&mut online.social.search, 32 + MAX_TAG_CHARS),
        Field::FriendName => (&mut online.social.friends.typed, 32 + MAX_TAG_CHARS),
        Field::Message => (&mut online.social.friends.mail.typed, MAX_DIRECT_MESSAGE_CHARS),
    };
    let before = value.clone();
    for event in typed.read().filter(|e| e.state == ButtonState::Pressed) {
        match &event.logical_key {
            Key::Enter => enter = true,
            Key::Backspace => {
                value.pop();
            }
            Key::Character(t) if ctrl && t.eq_ignore_ascii_case("v") => {
                value.extend(crate::startup::read_clipboard().into_iter().flat_map(|t| t.chars().collect::<Vec<_>>()));
            }
            Key::Character(t) if !ctrl => value.push_str(t.as_str()),
            Key::Space => value.push(' '),
            _ => {}
        }
    }
    if *value != before {
        // A pasted message may have had several lines.
        let line = value.replace(['\n', '\t'], " ");
        // Messages that came back together may be longer; nothing of them is cut off.
        let most = most.max(before.chars().count());
        *value = line.chars().filter(|c| !c.is_control()).take(most).collect();
        match field {
            Field::PartyCode => value.make_ascii_uppercase(),
            Field::PlayerName => online.social.search_typed = Some(Instant::now()),
            Field::FriendName | Field::Message => {}
        }
    }
    if enter {
        // The next message can be written at once.
        online.social.typing = online.social.typing.filter(|field| *field == Field::Message);
        match field {
            Field::PartyCode => {
                let code = online.social.code.clone();
                join_party(online, &mut lobby, Some(&code));
            }
            Field::PlayerName => ask_board(online),
            Field::FriendName => {
                let name = online.social.friends.typed.clone();
                friends_ui::add_friend(online, &mut lobby, &name);
            }
            Field::Message => friends_ui::send_message(online),
        }
    }
    send_paused_search(online);
}

fn send_paused_search(online: &mut OnlineState) {
    if online.social.search_typed.is_some_and(|at| at.elapsed() >= SEARCH_PAUSE) {
        ask_board(online);
    }
}

/// Start the search of the party this player leads, or say what is in its way.
pub(crate) fn find_party_match(online: &mut OnlineState) {
    let Some(party) = online.social.party.as_ref().filter(|p| !p.queued) else { return };
    let why_not = match (party.is_leader(), &party.blocked) {
        (false, _) => Some(format!("{} leads the party and starts its search.", party.members[0].name)),
        (true, blocked) => blocked.clone(),
    };
    if let Some(why) = why_not {
        online.social.party_status.clear();
        online.tell(why);
        return;
    }
    let find = party_search(online);
    search_begins(online);
    send_mm(online, find);
}

/// The leader's search as the party's panel is set. A plain one goes out in the words every
/// server knows.
fn party_search(online: &OnlineState) -> DirectoryMsg {
    let vetoes = online.vetoes_of(online.am_mode).to_vec();
    let extra_modes: Vec<TeamSize> = online.modes().into_iter().filter(|mode| *mode != online.am_mode).collect();
    let also_vs_ai = online.am_also_ai.then(|| online.am_ai_brackets.stand_in());
    let options = online.search_options();
    if options != SearchOptions::default() {
        let vs_ai = online.am_vs_ai.then(|| online.am_ai_brackets.stand_in());
        // Against the AI alone there is one queue, the party's own.
        let (extra_modes, also_vs_ai) = if vs_ai.is_some() { (Vec::new(), None) } else { (extra_modes, also_vs_ai) };
        DirectoryMsg::PartySearchWith { vetoes, extra_modes, also_vs_ai, vs_ai, options }
    } else if online.am_vs_ai {
        DirectoryMsg::PartyQueueAi { vetoes, ai_difficulty: online.am_ai_brackets.stand_in() }
    } else if extra_modes.is_empty() && also_vs_ai.is_none() {
        DirectoryMsg::PartyQueue { vetoes }
    } else {
        DirectoryMsg::PartySearch { vetoes, extra_modes, also_vs_ai }
    }
}

/// Fill, edge, and whether the button is there at all.
fn button_look(online: &OnlineState, live: &[(&BrowserRow, &LiveMatch)], b: SocialButton) -> (Color, Color, bool) {
    let social = &online.social;
    let (queued, leads) = (social.queued(), social.leads());
    let pick = |on: bool, shown: bool| if on { (GO, GO_EDGE, shown) } else { (ROW_BG, STEEL_EDGE, shown) };
    let army = |on: bool| if on { (ROW_ON, BRASS, true) } else { (ROW_BG, STEEL_EDGE, true) };
    let go = |can: bool, shown: bool| if can { (GO, GO_EDGE, shown) } else { (OFF_BG, STEEL_EDGE, shown) };
    let waiting = online.dialing();
    match b {
        SocialButton::Open(Sheet::Friends) if social.drawer_open() => (BRASS_DIM, BRASS, true),
        SocialButton::Open(_) => (ROW_BG, BRASS, true),
        SocialButton::PartyMode(i) => {
            let current = social.party.as_ref().map_or(social.new_party_mode, |p| p.mode);
            let on = PARTY_MODES.get(usize::from(i)) == Some(&current);
            // Members read which queue it is; only the leader can change it.
            pick(on, on || social.party.is_none() || leads && !queued)
        }
        // A party that searches for both sides has an army for each.
        SocialButton::PartyArmy(i) if social.party.is_some() => army(chosen(online, M78Button::AmFaction(i))),
        SocialButton::PartyArmy(i) => army(online.pool_of(online.am_side()).contains(&usize::from(i))),
        SocialButton::PartyCreate => (if waiting { BRASS_DIM } else { GO }, GO_EDGE, social.party.is_none()),
        SocialButton::PartyPaste => (if waiting { BRASS_DIM } else { ROW_BG }, BRASS, social.party.is_none()),
        SocialButton::PartyJoin => (ROW_BG, BRASS, social.party.is_none()),
        SocialButton::PartyType => {
            let edge = if social.typing == Some(Field::PartyCode) { BRASS } else { STEEL_EDGE };
            (FIELD_BG, edge, social.party.is_none())
        }
        SocialButton::PartyKick(i) => (ROW_BG, STEEL_EDGE, leads && i > 0),
        SocialButton::PartyReady => {
            let ready = social.me().is_some_and(|m| m.ready);
            (if ready { ROW_BG } else { GO }, GO_EDGE, social.party.is_some() && !leads)
        }
        SocialButton::PartyFind => {
            go(social.party.as_ref().is_some_and(|p| p.blocked.is_none()), leads && !queued)
        }
        SocialButton::PartyCancel => (STOP_BG, GO_EDGE, leads && queued),
        SocialButton::PartyLeave => (ROW_BG, STEEL_EDGE, social.party.is_some()),
        SocialButton::PartyDisband => (ROW_BG, STEEL_EDGE, leads),
        SocialButton::PartyCopy => (ROW_BG, BRASS, social.party.is_some()),
        SocialButton::BoardMode(i) => pick(TeamSize::AUTOMATCH.get(usize::from(i)) == Some(&social.board_mode), true),
        SocialButton::BoardSearch => (FIELD_BG, if social.typing == Some(Field::PlayerName) { BRASS } else { STEEL_EDGE }, true),
        SocialButton::BoardRow(i) => (ROW_BG, STEEL_EDGE, social.board.get(usize::from(i)).is_some()),
        SocialButton::Watch(i) => go(live.get(usize::from(i)).is_some_and(|(row, _)| can_watch(row)), true),
        SocialButton::Close | SocialButton::BoardRefresh | SocialButton::WatchRefresh => (ROW_BG, STEEL_EDGE, true),
    }
}

#[allow(clippy::type_complexity)]
pub(crate) fn sync_sheets(
    online: Res<OnlineState>,
    lobby: Res<LobbyState>,
    mut sheets: Query<(&Sheet, &mut Node), (Without<SocialButton>, Without<SocialBlock>)>,
    mut blocks: Query<(&SocialBlock, &mut Node), (Without<SocialButton>, Without<Sheet>)>,
    mut buttons: Query<(&SocialButton, &Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor)>,
    mut texts: Query<(&SocialText, &mut Text, &mut TextColor)>,
) {
    let social = &online.social;
    for (sheet, mut node) in &mut sheets {
        set_display(&mut node, lobby.open && social.open == Some(*sheet));
    }
    let live = live_rows(&online.rows);
    // The buttons that open a panel stand outside of it.
    for (button, interaction, mut node, mut bg, mut edge) in &mut buttons {
        let (fill, border, shown) = button_look(&online, &live, *button);
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
        set_display(&mut node, shown);
    }
    if social.open.is_none() && !online.automatch_open {
        return;
    }
    let members = social.party.as_ref().map_or(0, |p| p.members.len());
    for (block, mut node) in &mut blocks {
        let shown = match *block {
            SocialBlock::NoParty => social.party.is_none(),
            SocialBlock::InParty => social.party.is_some(),
            SocialBlock::Member(i) => usize::from(i) < members,
            SocialBlock::Vetoes => social.leads() && !social.queued(),
            SocialBlock::NoVetoes => !social.leads() || social.queued(),
            SocialBlock::Match(i) => usize::from(i) < social.matches.len() + coh2_matches(&online).len(),
            SocialBlock::Watch(i) => usize::from(i) < live.len(),
        };
        set_display(&mut node, shown);
    }
    for (role, mut label, mut color) in &mut texts {
        let (value, tint) = social_text(&online, &lobby, &live, *role);
        set_text(&mut label, value);
        set_color(&mut color, tint);
    }
}

/// The armies on the party panel wear their crests, dimmed where they are not picked.
fn dress_party_crests(
    online: Res<OnlineState>,
    icons: Option<Res<UiIconBank>>,
    mut crests: Query<(&PartyCrest, &mut ImageNode, &mut Node)>,
) {
    let Some(icons) = icons.filter(|_| online.social.open == Some(Sheet::Party)) else { return };
    for (PartyCrest(i), mut image, mut node) in &mut crests {
        let symbol = faction_crest_symbol(LADDER_FACTIONS[usize::from(*i)], false);
        set_display(&mut node, icons.get(symbol).is_some());
        apply_icon_symbol(&mut image, &icons, Some(symbol));
        let picked = button_look(&online, &[], SocialButton::PartyArmy(*i)).0 == ROW_ON;
        let tint = Color::WHITE.with_alpha(if picked { 1.0 } else { 0.38 });
        if image.color != tint {
            image.color = tint;
        }
    }
}

/// Sample players and matches for the captured panels, over the War Room.
pub(crate) fn stage_sheet_demo(online: &mut OnlineState, sheet: Sheet) {
    let names = ["Ivanova", "Kowalski", "Player", "Baker", "Reyes", "Hartmann", "Lindqvist", "Moreau"];
    let social = &mut online.social;
    social.open = Some(sheet);
    social.board_mode = TeamSize::TwoVTwo;
    social.board = (0u32..8)
        .map(|i| LadderStanding {
            position: i + 1,
            name: names[i as usize].into(),
            faction: "aef".into(),
            mode: TeamSize::TwoVTwo,
            elo: 1_712.0 - 93.0 * f64::from(i),
            rank: 16 - i as u8,
            wins: 41 - 4 * i,
            losses: 12 + i,
            streak: 3 - i as i32,
        })
        .collect();
    let army = |i: usize| ["soviet", "aef", "german", "west_german"][i % 4].to_string();
    let played = |n: usize| MatchRecord {
        id: format!("{n:016x}"),
        mode: TeamSize::TwoVTwo,
        map: "4p_rails_and_metal".into(),
        duration_secs: 1_500 + 311 * n as u32,
        winning_team: (n % 2) as u8,
        ended_unix: unix_now() - 5_000 * (n as u64 + 1),
        players: (0..4)
            .map(|i| MatchPlayer {
                name: names[(i + n) % names.len()].into(),
                faction: army(i),
                team: u8::from(i > 1),
                old_elo: 1_200.0,
                new_elo: if i / 2 == n % 2 { 1_212.0 } else { 1_188.0 },
                party: false,
            })
            .collect(),
    };
    social.matches = (0..MATCH_ROWS).map(played).collect();
    let wire = poz2_version::wire_version();
    let running = |i: usize, server: &str, map: &str, size: TeamSize| BrowserRow {
        server_name: server.into(),
        matchmaker: "203.0.113.20:7778".into(),
        ping_ms: 38 + 27 * i as u32,
        listing: MatchListing {
            room_id: format!("{i:016x}"),
            title: "Automatch".into(),
            host_name: String::new(),
            map: map.into(),
            mode: size.label().into(),
            filled: 2 * size.per_team() as u32,
            max: 2 * size.per_team() as u32,
            spectators: 3 * i as u32,
            version: wire.clone(),
            status: MatchStatus::InGame,
            kind: MatchKind::Automatch,
            port: 7_801,
            live: Some(LiveMatch {
                teams: [0, 2].map(|side| (0..size.per_team()).map(|n| (names[(n + side + i) % names.len()].into(), army(side + n % 2))).collect()),
                elapsed_secs: 75 + 620 * i as u32,
                delay_secs: 120,
                max_spectators: 16,
                open: true,
            }),
        },
    };
    if sheet == Sheet::Watch {
        online.rows = vec![
            running(0, "Community EU", "4p_semois", TeamSize::OneVOne),
            running(1, "Community EU", "4p_rails_and_metal", TeamSize::TwoVTwo),
            running(2, "Community US", "8p_la_gleize", TeamSize::FourVFour),
        ];
        online.browser_status = "3 matches from 2 of 2 servers.".into();
    }
}

/// A sample party of three in the captured panel, its leader or a member looking on.
pub(crate) fn stage_party_demo(online: &mut OnlineState, you: usize) {
    let member = |(name, faction, ready): (&str, &str, bool)| PartyMember {
        name: name.into(),
        faction: faction.into(),
        alt_faction: None,
        pool: Vec::new(),
        alt_pool: Vec::new(),
        ready,
    };
    let mut members: Vec<PartyMember> =
        [("Ivanova", "soviet", true), ("Kowalski", "british", true), ("Baker", "aef", false)].map(member).into();
    members[you].name = "Player".into();
    let waiting = members[2].name.clone();
    let pool = poz2_net::ranked_map_pool(TeamSize::ThreeVThree);
    online.am_vetoes.insert(TeamSize::ThreeVThree, pool.into_iter().take(2).collect());
    online.am_vs_ai = you == 0;
    party_changed(online, PartyView {
        code: "WMQ8KW".into(),
        mode: TeamSize::ThreeVThree,
        both_sides: false,
        members,
        you,
        queued: false,
        blocked: Some(format!("Waiting for {waiting} to be ready.")),
    });
}

pub(crate) struct PartyAndLadderPlugin;

impl Plugin for PartyAndLadderPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_sheets).add_systems(
            Update,
            (handle_social_buttons, type_into_sheets, sync_sheets, dress_party_crests)
                .chain()
                .after(handle_lobby_ui_and_network)
                .after(crate::lobby::online::poll_online)
                .before(crate::open_lobby_server_session),
        );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::lobby::online::{handle_online_buttons, poll_online, sync_online_ui};
    use crate::ui_button::{Button, Interaction};
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, shown, ui_app, with};
    use poz2_net::{
        AutomatchRequest, DirectoryClient, GamePeer, GameServer, MatchmakerConfig, MatchmakerServer, PeerConfig, PrivateEloStore,
        SessionConfig,
    };

    pub(crate) const SIZES: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];

    fn sheet_app(w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true)).init_resource::<OnlineState>();
        app.add_systems(Startup, spawn_sheets).add_systems(
            Update,
            (
                handle_online_buttons,
                poll_online,
                handle_social_buttons,
                type_into_sheets,
                sync_online_ui,
                sync_sheets,
                crate::lobby::fit_lobby_button_labels,
            )
                .chain(),
        );
        settle(&mut app);
        app
    }

    /// The same, painted by its theme.
    fn themed_app(w: f32, h: f32) -> App {
        let mut app = sheet_app(w, h);
        app.insert_resource(crate::lobby::GameOptions::default()).add_plugins(crate::ui_theme::UiThemePlugin);
        app.add_systems(Update, dress_party_crests.after(sync_sheets));
        app
    }

    /// The open panel fits in every theme, with one button in brass at most. Its size.
    fn fits_in_every_theme(app: &mut App, what: &str) -> Vec2 {
        let mut size = Vec2::ZERO;
        for id in crate::ui_theme::UiThemeId::ALL {
            crate::lobby::online::search_tests::wear(app, id);
            check_layout(app, &format!("{what}, {id:?}"));
            let on_screen = |app: &App, e: &Entity| rect_of(app.world(), *e);
            let windows = with::<Skin>(app);
            let window = windows.iter().find(|e| app.world().get(**e) == Some(&Skin::Window) && on_screen(app, e).is_some()).unwrap();
            size = on_screen(app, window).unwrap().size();
            let edges = on_screen(app, window).unwrap();
            for button in with::<SocialButton>(app) {
                let Some(rect) = on_screen(app, &button) else { continue };
                let k = app.world().get::<ComputedNode>(button).unwrap().inverse_scale_factor();
                let clip = app.world().get::<bevy::ui::CalculatedClip>(button).map(crate::engine_helpers::clip_box);
                let room = clip.map_or(edges, |clip| edges.intersect(Rect { min: clip.min * k, max: clip.max * k }));
                assert!(room.inflate(0.5).contains(rect.min) && room.inflate(0.5).contains(rect.max), "{what}, {id:?}: {rect:?} cut by {room:?}");
            }
            let brass = with::<ThemedButton>(app);
            let brass = brass.iter().filter(|e| app.world().get(**e) == Some(&ThemedButton::Cta) && on_screen(app, e).is_some()).count();
            assert!(brass <= 1, "{what}, {id:?}: {brass} buttons in brass");
        }
        size
    }

    pub(crate) fn settle(app: &mut App) {
        for _ in 0..6 {
            app.update();
        }
    }

    fn online(app: &mut App) -> Mut<'_, OnlineState> {
        app.world_mut().resource_mut::<OnlineState>()
    }

    fn visible(app: &mut App, kind: SocialButton) -> Option<Entity> {
        let all = with::<SocialButton>(app);
        all.into_iter().find(|e| {
            app.world().get::<SocialButton>(*e) == Some(&kind) && rect_of(app.world(), *e).is_some()
        })
    }

    fn click(app: &mut App, kind: SocialButton) {
        let found = visible(app, kind).unwrap_or_else(|| panic!("{kind:?} is not on screen"));
        app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        app.world_mut().entity_mut(found).insert(Interaction::None);
        settle(app);
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            app.world_mut().write_message(KeyboardInput {
                text: None,
                key_code: KeyCode::KeyA,
                logical_key: Key::Character(c.to_string().into()),
                state: ButtonState::Pressed,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
        }
        app.update();
    }

    fn labels(app: &mut App) -> Vec<String> {
        let all = with::<Text>(app);
        let seen = all.into_iter().filter(|e| shown(app.world(), *e) && rect_of(app.world(), *e).is_some());
        seen.map(|e| app.world().get::<Text>(e).unwrap().0.clone()).filter(|t| !t.is_empty()).collect()
    }

    /// What shows of a text in a list that has been rolled up.
    fn below_the_top(world: &World, e: Entity, rect: Rect) -> Option<Rect> {
        let k = world.get::<ComputedNode>(e)?.inverse_scale_factor();
        let clip = world.get::<bevy::ui::CalculatedClip>(e).map(crate::engine_helpers::clip_box).filter(|c| c.height() > 0.0);
        let top = clip.map_or(rect.min.y, |c| rect.min.y.max(c.min.y * k));
        (rect.max.y > top + 0.5).then_some(Rect { min: Vec2::new(rect.min.x, top), max: rect.max })
    }

    pub(crate) fn check_layout(app: &mut App, what: &str) {
        settle(app);
        let size = app.world_mut().query::<&Window>().single(app.world()).unwrap().size();
        let screen = Rect::from_corners(Vec2::ZERO, size / app.world().resource::<UiScale>().0);
        let mut boxes: Vec<Rect> = Vec::new();
        for e in with::<Button>(app) {
            let Some(rect) = rect_of(app.world(), e) else { continue };
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{what}: {rect:?} off screen");
            for other in &boxes {
                assert!(!overlap(rect, *other), "{what}: {rect:?} over {other:?}");
            }
            boxes.push(rect);
        }
        assert!(!boxes.is_empty(), "{what}: nothing on screen");
        let texts: Vec<(Entity, Rect)> = with::<Text>(app)
            .into_iter()
            .filter(|e| shown(app.world(), *e) && !app.world().get::<Text>(*e).unwrap().0.is_empty())
            .filter_map(|e| Some((e, below_the_top(app.world(), e, rect_of(app.world(), e)?)?)))
            .collect();
        for (i, (e, rect)) in texts.iter().enumerate() {
            let line = &app.world().get::<Text>(*e).unwrap().0;
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{what}: '{line}' off screen");
            // Nor outside the panel that clips it.
            if let Some(clip) = app.world().get::<bevy::ui::CalculatedClip>(*e) {
                let k = app.world().get::<ComputedNode>(*e).unwrap().inverse_scale_factor();
                assert!(rect.max.y <= crate::engine_helpers::clip_box(clip).max.y * k + 1.5, "{what}: '{line}' cut off below");
            }
            for (e, other) in &texts[i + 1..] {
                let under = &app.world().get::<Text>(*e).unwrap().0;
                assert!(!overlap(*rect, *other), "{what}: '{line}' {rect:?} overlaps '{under}' {other:?}");
            }
        }
        assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
        assert_eq!(flat_boxes(app), Vec::<String>::new(), "{what}");
    }

    const LONG: &str = "Oberstleutnant Wolfgang Longname";

    fn party(size: usize, you: usize, queued: bool) -> PartyView {
        let member = |i: usize| PartyMember {
            name: format!("{} {i}", &LONG[..30]),
            faction: ["german", "west_german"][i % 2].into(),
            alt_faction: None,
            pool: Vec::new(),
            alt_pool: Vec::new(),
            ready: i > 0,
        };
        PartyView {
            code: "WMQ8KW".into(),
            mode: TeamSize::FourVFour,
            both_sides: false,
            members: (0..size).map(member).collect(),
            you,
            queued,
            blocked: (!queued).then(|| {
                format!("{LONG} and {LONG} are on different sides. Pick all Allies or all Axis.")
            }),
        }
    }

    /// `view` searching as Allies and as Axis, with the longest army names.
    fn both_sides(mut view: PartyView) -> PartyView {
        view.both_sides = true;
        for m in &mut view.members {
            m.alt_faction = Some("british".into());
            m.pool = vec!["german".into(), "west_german".into()];
            m.alt_pool = vec!["soviet".into(), "aef".into(), "british".into()];
        }
        view
    }

    fn standing(i: u32) -> LadderStanding {
        LadderStanding {
            position: 1_000 + i,
            name: LONG.into(),
            faction: "german".into(),
            mode: TeamSize::FourVFour,
            elo: 2_345.6,
            rank: 20,
            wins: 1_234,
            losses: 1_234,
            streak: 3,
        }
    }

    fn record(i: u64) -> MatchRecord {
        let player = |n: usize| MatchPlayer {
            name: LONG.into(),
            faction: if n < 4 { "british" } else { "german" }.into(),
            team: u8::from(n >= 4),
            old_elo: 1_000.0,
            new_elo: if n < 4 { 1_024.0 } else { 976.0 },
            party: n < 4,
        };
        MatchRecord {
            id: format!("{i:016x}"),
            mode: TeamSize::FourVFour,
            map: "8p_a_map_with_quite_a_long_name_indeed".into(),
            duration_secs: 5_999,
            winning_team: 0,
            ended_unix: unix_now() - i * 40_000,
            players: (0..8).map(player).collect(),
        }
    }

    fn live_row(size: TeamSize, elapsed_secs: u32, spectators: u32, version: &str) -> BrowserRow {
        let side = |faction: &str| vec![(LONG.to_string(), faction.to_string()); size.per_team()];
        BrowserRow {
            server_name: "A community server with a long name".into(),
            matchmaker: "203.0.113.20:7778".into(),
            ping_ms: 123,
            listing: MatchListing {
                room_id: "00".into(),
                title: "Automatch".into(),
                host_name: String::new(),
                map: "8p_a_map_with_quite_a_long_name_indeed".into(),
                mode: size.label().into(),
                filled: 8,
                max: 8,
                spectators,
                version: version.into(),
                status: MatchStatus::InGame,
                kind: MatchKind::Automatch,
                port: 7801,
                live: Some(LiveMatch {
                    teams: [side("british"), side("german")],
                    elapsed_secs,
                    delay_secs: 120,
                    max_spectators: 16,
                    open: spectators < 16,
                }),
            },
        }
    }

    /// Every panel, empty and with the longest names in every row, at every window size.
    #[test]
    fn the_panels_fit_every_window() {
        for (w, h) in SIZES {
            let mut app = themed_app(w, h);
            let mut sizes = Vec::new();
            for sheet in [Sheet::Party, Sheet::Ladder, Sheet::Watch] {
                online(&mut app).social.open = Some(sheet);
                sizes.push(fits_in_every_theme(&mut app, &format!("{w}x{h} empty {sheet:?}")));
            }
            online(&mut app).social.open = Some(Sheet::Party);
            for (what, view) in [
                ("leader", party(4, 0, false)),
                ("member", party(4, 3, false)),
                ("searching", party(4, 0, true)),
                ("alone", party(1, 0, false)),
                ("both sides", both_sides(party(4, 0, false))),
                ("member of both sides", both_sides(party(4, 3, true))),
            ] {
                party_changed(&mut online(&mut app), view);
                let mut maps = poz2_net::ranked_map_pool(TeamSize::FourVFour);
                maps.sort_by_key(|map| std::cmp::Reverse(map.len()));
                online(&mut app).am_vetoes.insert(TeamSize::FourVFour, maps.into_iter().take(3).collect());
                online(&mut app).matchmaker = "community-matchmaker.example.org:7780".into();
                online(&mut app).am_vs_ai = true;
                online(&mut app).searching_vs_ai = true;
                online(&mut app).am_notice = Some((
                    format!("Match aborted ({LONG} left) \u{2014} returned to priority queue, 0 Elo lost"),
                    true,
                ));
                sizes.push(fits_in_every_theme(&mut app, &format!("{w}x{h} party, {what}")));
            }
            let mut state = online(&mut app);
            state.social.party = None;
            state.social.open = Some(Sheet::Ladder);
            state.social.board = (0..BOARD_ROWS as u32).map(standing).collect();
            state.social.matches = (0..MATCH_ROWS as u64).map(record).collect();
            state.social.search = LONG.into();
            sizes.push(fits_in_every_theme(&mut app, &format!("{w}x{h} full ladder")));

            link_lost(&mut online(&mut app), "No server answered.");
            sizes.push(fits_in_every_theme(&mut app, &format!("{w}x{h} ladder without a server")));

            let wire = poz2_version::wire_version();
            let mut state = online(&mut app);
            state.social.open = Some(Sheet::Watch);
            state.rows = (0..WATCH_ROWS as u32).map(|i| live_row(TeamSize::FourVFour, i * 700, i, &wire)).collect();
            state.browser_status = "8 matches from 3 of 3 servers.".into();
            sizes.push(fits_in_every_theme(&mut app, &format!("{w}x{h} full watch list")));
            assert!(sizes.iter().all(|size| (*size - sizes[0]).length() < 1.0), "{w}x{h}: one frame for all: {sizes:?}");
        }
    }

    /// The buttons of a party depend on who looks at it.
    #[test]
    fn the_leader_searches_and_members_say_they_are_ready() {
        let mut app = sheet_app(1920.0, 1080.0);
        online(&mut app).social.open = Some(Sheet::Party);
        settle(&mut app);
        assert!(visible(&mut app, SocialButton::PartyCreate).is_some());
        assert!(visible(&mut app, SocialButton::PartyLeave).is_none());

        party_changed(&mut online(&mut app), party(3, 0, false));
        settle(&mut app);
        assert!(labels(&mut app).iter().any(|t| t == "WMQ8KW"));
        for there in [SocialButton::PartyFind, SocialButton::PartyDisband, SocialButton::PartyKick(1)] {
            assert!(visible(&mut app, there).is_some(), "{there:?}");
        }
        for gone in [SocialButton::PartyCreate, SocialButton::PartyReady, SocialButton::PartyKick(0), SocialButton::PartyCancel] {
            assert!(visible(&mut app, gone).is_none(), "{gone:?}");
        }
        assert_eq!(online(&mut app).am_mode, TeamSize::FourVFour, "the vetoes are from the party's maps");

        party_changed(&mut online(&mut app), party(3, 1, true));
        settle(&mut app);
        for gone in [SocialButton::PartyFind, SocialButton::PartyCancel, SocialButton::PartyDisband] {
            assert!(visible(&mut app, gone).is_none(), "{gone:?}");
        }
        assert!(visible(&mut app, SocialButton::PartyReady).is_some());
        assert!(online(&mut app).searching());
        assert!(labels(&mut app).iter().any(|t| t.starts_with("SEARCHING \u{b7} ") && t.ends_with("4v4 \u{b7} OKW")), "{:?}", labels(&mut app));

        apply_message(&mut online(&mut app), &[], DirectoryMsg::PartyClosed { reason: "The leader closed the party.".into() });
        settle(&mut app);
        assert!(!online(&mut app).searching() && visible(&mut app, SocialButton::PartyCreate).is_some());
        assert!(labels(&mut app).iter().any(|t| t == "The leader closed the party."));
    }

    #[test]
    fn a_code_is_typed_or_pasted_and_a_wrong_one_explained() {
        let mut app = sheet_app(1920.0, 1080.0);
        online(&mut app).social.open = Some(Sheet::Party);
        settle(&mut app);
        click(&mut app, SocialButton::PartyType);
        type_text(&mut app, "k7m-2qxzz");
        assert_eq!(online(&mut app).social.code, "K7M-2QX", "room for a dash, no more");
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        for wrong in [None, Some("see you at eight"), Some("K7M")] {
            let mut online = online(&mut app);
            join_party(&mut online, &mut state, wrong);
            assert!(online.social.party_status.contains("no party code"), "{wrong:?}");
        }
    }

    #[test]
    fn answers_to_older_questions_are_dropped() {
        let mut online = OnlineState::default();
        online.social.search = "ann".into();
        let rows = vec![standing(1)];
        let mode = TeamSize::OneVOne;
        for late in [
            DirectoryMsg::LeaderboardRows { mode, faction: None, rows: rows.clone() },
            DirectoryMsg::LadderSearchRows { mode, name: "an".into(), rows: rows.clone() },
            DirectoryMsg::LadderSearchRows { mode: TeamSize::FourVFour, name: "ann".into(), rows: rows.clone() },
            // Of the player on a card, not the list's.
            DirectoryMsg::MatchHistoryRows { name: Some("Ann".into()), mode: None, rows: vec![record(1)] },
        ] {
            apply_message(&mut online, &[], late);
        }
        assert!(online.social.board.is_empty() && online.social.matches.is_empty());
        apply_message(&mut online, &[], DirectoryMsg::LadderSearchRows { mode, name: "ann".into(), rows });
        assert_eq!(online.social.board.len(), 1);
    }

    #[test]
    fn lines_read_well() {
        assert_eq!((min_sec(120), min_sec(5)), ("2m 00s".into(), "0m 05s".into()));
        assert_eq!((ago(100, 130), ago(100, 7_400), ago(0, 200_000)), ("just now".into(), "2 h ago".into(), "2 d ago".into()));
        let mut m = record(1);
        m.players.truncate(2);
        m.players[1].name = "Ben".into();
        assert_eq!(match_side(&m, 0), "Oberstleutnan… (British) +24, Ben (British) +24");
        let mut before = party(2, 1, false);
        let now = party(3, 1, false);
        assert!(party_news(Some(&before), &now).unwrap().ends_with("joined."));
        assert!(party_news(Some(&now), &before).unwrap().ends_with("left."));
        assert_eq!(party_news(Some(&before), &before), None);
        before.code = "AAAAAA".into();
        assert!(party_news(Some(&before), &now).unwrap().starts_with("You are in "));
    }

    /// The server tags the members while two of them have one name.
    #[test]
    fn a_member_who_gets_a_tag_has_not_left() {
        let of = |names: &[&str]| {
            let mut party = party(names.len(), 0, false);
            party.members.iter_mut().zip(names).for_each(|(member, name)| member.name = (*name).into());
            party
        };
        let (two, three) = (of(&["Boris", "Anna"]), of(&["Boris", "Anna#0011", "Anna#0022"]));
        assert!(party_news(Some(&two), &three).unwrap().starts_with("Anna#00"));
        assert!(party_news(Some(&two), &three).unwrap().ends_with(" joined."));
        // Nothing says which of the two is gone.
        assert_eq!(party_news(Some(&three), &two).as_deref(), Some("Anna left."));
        assert_eq!(party_news(Some(&three), &of(&["Anna#0011", "Anna#0022"])).as_deref(), Some("Boris left."));
        assert_eq!(party_news(Some(&of(&["Boris", "Anna"])), &of(&["Boris", "Anna#0011"])), None);
        assert_eq!(party_news(Some(&of(&["Boris", "Anna#0011"])), &of(&["Boris", "Anna#0022"])).as_deref(), Some("Anna#0022 joined."));
    }

    #[track_caller]
    fn run_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        let start = Instant::now();
        while !done(app) {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}: {:?}", labels(app));
            std::thread::sleep(Duration::from_millis(10));
            app.update();
        }
        settle(app);
    }

    fn matchmaker() -> MatchmakerServer {
        let session_template = SessionConfig { tick_hz: 0, ..SessionConfig::default() };
        let cfg = MatchmakerConfig { session_host: "127.0.0.1".into(), session_template, ..MatchmakerConfig::default() };
        MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
    }

    fn set_server(app: &mut App, mm: &MatchmakerServer, name: &str) {
        let mut lobby = app.world_mut().resource_mut::<LobbyState>();
        lobby.ranked.server_addr = format!("127.0.0.1:{}", mm.local_addr().port() - 1);
        lobby.player_name = name.into();
    }

    /// Two game clients through a real matchmaker: open, join by code, ready, search, and both
    /// are sent to the same side of the same session with the server's address kept.
    #[test]
    fn a_party_of_two_queues_from_the_panel_and_is_matched() {
        let mm = matchmaker();
        let (mut ann, mut ben) = (sheet_app(1920.0, 1080.0), sheet_app(1280.0, 720.0));
        set_server(&mut ann, &mm, "Ann");
        set_server(&mut ben, &mm, "Ben");
        let home = ann.world().resource::<LobbyState>().ranked.server_addr.clone();
        for app in [&mut ann, &mut ben] {
            let lobby = app.world_mut().remove_resource::<LobbyState>().unwrap();
            let mut lobby = lobby;
            open_sheet(&mut app.world_mut().resource_mut::<OnlineState>(), &mut lobby, Sheet::Party);
            app.insert_resource(lobby);
            settle(app);
        }
        click(&mut ann, SocialButton::PartyCreate);
        run_until(&mut ann, "the party opens", |app| online(app).social.party.is_some());
        let code = online(&mut ann).social.party.as_ref().unwrap().code.clone();
        click(&mut ben, SocialButton::PartyType);
        type_text(&mut ben, &code.to_lowercase());
        let typed = online(&mut ben).social.code.clone();
        ben.world_mut().resource_scope(|world, mut lobby: Mut<LobbyState>| {
            join_party(&mut world.resource_mut::<OnlineState>(), &mut lobby, Some(&typed));
        });
        run_until(&mut ben, "Ben is in", |app| online(app).social.party.is_some());
        click(&mut ben, SocialButton::PartyArmy(2));
        click(&mut ben, SocialButton::PartyReady);
        // Ticked beside the army he came with (issue #113).
        run_until(&mut ann, "Ben is ready", |app| {
            let party = online(app).social.party.as_ref().unwrap().clone();
            party.blocked.is_none() && party.members[1].faction == "aef" && party.members[1].pool == ["soviet", "aef"]
        });
        click(&mut ann, SocialButton::PartyFind);
        for app in [&mut ann, &mut ben] {
            run_until(app, "both search", |app| online(app).searching());
        }
        let rivals: Vec<DirectoryClient> = ["Carl", "Dora"]
            .into_iter()
            .map(|name| {
                let c = DirectoryClient::connect(&mm.local_addr().to_string(), Duration::from_secs(5)).unwrap();
                c.send(DirectoryMsg::QueueAutomatch(AutomatchRequest {
                    name: name.into(),
                    mode: TeamSize::TwoVTwo,
                    faction: "german".into(),
                    vetoes: Vec::new(),
                    client_version: poz2_version::wire_version(),
                    stats_hash: String::new(),
                    ..Default::default()
                }))
                .unwrap();
                c
            })
            .collect();
        let mut asked = Vec::new();
        for app in [&mut ann, &mut ben] {
            run_until(app, "a match", |app| app.world().resource::<LobbyState>().pending_server_session.is_some());
            let state = online(app);
            assert!(!state.searching() && state.social.open.is_none() && state.social.party.is_some());
            assert!(state.am_status.contains("Carl") && state.am_status.contains("Dora"), "{}", state.am_status);
            let mut lobby = app.world_mut().resource_mut::<LobbyState>();
            assert_eq!(lobby.ranked.server_addr, home, "the next search asks the same server");
            asked.push(lobby.take_server_session_request().unwrap());
        }
        assert_eq!(asked[0].addr, asked[1].addr);
        assert!(asked.iter().all(|r| !r.spectator));
        drop(rivals);
    }

    fn tick_side(app: &mut App, side: Side) {
        let button = M78Button::AmSide(side);
        let all = with::<M78Button>(app);
        let found = all
            .into_iter()
            .find(|e| app.world().get::<M78Button>(*e) == Some(&button) && rect_of(app.world(), *e).is_some())
            .unwrap_or_else(|| panic!("{side:?} is not on screen"));
        app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        app.world_mut().entity_mut(found).insert(Interaction::None);
        settle(app);
    }

    /// The leader has the party search as Allies and as Axis: every member then names an army
    /// for each side, the row shows both, and the search is for both. A member has no say in it.
    #[test]
    fn a_party_searches_for_both_sides() {
        let mm = matchmaker();
        let (mut ann, mut ben) = (sheet_app(1920.0, 1080.0), sheet_app(1920.0, 1080.0));
        for (app, name) in [(&mut ann, "Ann"), (&mut ben, "Ben")] {
            set_server(app, &mm, name);
            online(app).social.open = Some(Sheet::Party);
            settle(app);
        }
        click(&mut ann, SocialButton::PartyCreate);
        run_until(&mut ann, "the party opens", |app| online(app).social.party.is_some());
        let code = online(&mut ann).social.party.as_ref().unwrap().code.clone();
        ben.world_mut().resource_scope(|world, mut lobby: Mut<LobbyState>| {
            join_party(&mut world.resource_mut::<OnlineState>(), &mut lobby, Some(&code));
        });
        run_until(&mut ben, "Ben is in", |app| online(app).social.party.is_some());
        let armies = |app: &mut App| -> Vec<(String, Option<String>)> {
            let state = online(app);
            state.social.party.as_ref().unwrap().members.iter().map(|m| (m.faction.clone(), m.alt_faction.clone())).collect()
        };
        let both = |app: &mut App| online(app).social.party.as_ref().is_some_and(|p| p.both_sides);

        tick_side(&mut ann, Side::Axis);
        run_until(&mut ben, "both sides for Ben", both);
        // Ben never picked: the army he keeps for the other side is sent for him.
        let pair = ("soviet".to_string(), Some("german".to_string()));
        for app in [&mut ann, &mut ben] {
            run_until(app, "an army for each side", |app| armies(app) == [pair.clone(), pair.clone()]);
            assert!(online(app).side_on(Side::Allies) && online(app).side_on(Side::Axis));
            let row = format!("{} / {}", faction_label("soviet"), faction_label("german"));
            assert_eq!(labels(app).iter().filter(|t| **t == row).count(), 2, "{:?}", labels(app));
        }
        // Another Axis army is his second choice, not a move over to the Axis.
        let okw = LADDER_FACTIONS.iter().position(|f| *f == "west_german").unwrap();
        click(&mut ben, SocialButton::PartyArmy(okw as u8));
        run_until(&mut ben, "his other army", |app| {
            armies(app)[1] == ("soviet".to_string(), Some("west_german".to_string()))
        });
        assert_eq!(online(&mut ben).pool_codes(Side::Axis), ["german", "west_german"]);
        let row = format!("{} / {} or {}", faction_label("soviet"), faction_label("german"), faction_label("west_german"));
        run_until(&mut ann, "Ann reads it", |app| labels(app).contains(&row));
        // The leader decides, whatever a member ticks in the War Room.
        toggle_party_side(&mut online(&mut ben), Side::Allies);
        assert!(online(&mut ben).social.party_status.contains("leader decides"));
        assert!(both(&mut ben));

        click(&mut ben, SocialButton::PartyReady);
        run_until(&mut ann, "Ben is ready", |app| online(app).social.party.as_ref().is_some_and(|p| p.blocked.is_none()));
        click(&mut ann, SocialButton::PartyFind);
        for (app, axis) in [(&mut ann, &["german"][..]), (&mut ben, &["german", "west_german"])] {
            run_until(app, "the search", |app| online(app).searching());
            let mut sought = online(app).searching_for.active_factions.clone();
            sought.sort();
            let want: Vec<&str> = axis.iter().copied().take(1).chain(["soviet"]).chain(axis.iter().copied().skip(1)).collect();
            assert_eq!(sought, want);
        }
        click(&mut ann, SocialButton::PartyCancel);
        run_until(&mut ann, "the search ends", |app| !online(app).searching());

        // Without the Allies the party plays the Axis, and the leader with it.
        tick_side(&mut ann, Side::Allies);
        run_until(&mut ann, "one side", |app| !online(app).social.party.as_ref().unwrap().both_sides);
        assert_eq!(armies(&mut ann)[0].0, "german");
        assert!(online(&mut ann).side_on(Side::Axis) && !online(&mut ann).side_on(Side::Allies));
    }

    /// The leader's search against the AI is the party's, and computers may fill the team.
    #[test]
    fn a_party_searches_against_the_ai_and_launches_without_waiting() {
        let mm = matchmaker();
        let mut app = sheet_app(1920.0, 1080.0);
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr =
            format!("127.0.0.1:{}", mm.local_addr().port() - 1);
        online(&mut app).social.new_party_mode = TeamSize::ThreeVThree;
        online(&mut app).social.open = Some(Sheet::Party);
        settle(&mut app);
        click(&mut app, SocialButton::PartyCreate);
        run_until(&mut app, "the party opens", |app| online(app).social.party.is_some());
        let friend = DirectoryClient::connect(&mm.local_addr().to_string(), Duration::from_secs(5)).unwrap();
        let join = DirectoryMsg::PartyJoin {
            code: online(&mut app).social.party.as_ref().unwrap().code.clone(),
            name: "Ben".into(),
            faction: "aef".into(),
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
        };
        friend.send(join).unwrap();
        friend.send(DirectoryMsg::PartyReady { ready: true }).unwrap();
        run_until(&mut app, "Ben is ready", |app| online(app).social.party.as_ref().is_some_and(|p| p.blocked.is_none()));
        online(&mut app).am_vs_ai = true;
        online(&mut app).am_ai_brackets = poz2_net::AiBrackets::of_level(20);
        settle(&mut app);
        click(&mut app, SocialButton::PartyFind);
        run_until(&mut app, "the search", |app| online(app).can_launch_with_ai());
        send_mm(&mut online(&mut app), DirectoryMsg::LaunchVsAi);
        run_until(&mut app, "a match", |app| app.world().resource::<LobbyState>().pending_server_session.is_some());
        let req = app.world_mut().resource_mut::<LobbyState>().take_server_session_request().unwrap();
        let mut peer = crate::connect_server_session(&req, "").unwrap();
        run_until(&mut app, "the room", |_| {
            peer.poll();
            peer.lobby().is_some()
        });
        let levels: Vec<Option<u8>> = peer.lobby().unwrap().seats.iter().map(|s| s.ai_difficulty).collect();
        let computers: Vec<u8> = levels.iter().flatten().copied().collect();
        assert_eq!(computers.len(), 4, "{levels:?}");
        assert!(computers.iter().all(|level| *level == computers[0] && (16..=20).contains(level)), "{levels:?}");
    }

    /// Without a server the panel explains and stays usable.
    #[test]
    fn the_ladder_panel_works_without_a_server() {
        let mut app = sheet_app(1280.0, 720.0);
        // A port nobody listens on: bound once, then given back.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr = format!("127.0.0.1:{}", free - 1);
        app.world_mut().spawn((SocialButton::Open(Sheet::Ladder), Button, Node {
            width: Val::Px(40.0),
            height: Val::Px(12.0),
            ..default()
        }, BackgroundColor::DEFAULT, BorderColor::DEFAULT));
        settle(&mut app);
        click(&mut app, SocialButton::Open(Sheet::Ladder));
        run_until(&mut app, "the answer", |app| online(app).social.offline.is_some());
        assert!(labels(&mut app).iter().any(|t| t.contains("Everything else works without one")));
        check_layout_of_sheet(&mut app);
        click(&mut app, SocialButton::Close);
        assert_eq!(online(&mut app).social.open, None);
    }

    fn check_layout_of_sheet(app: &mut App) {
        assert_eq!(cut_texts(app), Vec::<String>::new());
    }

    /// The window said "Nobody is playing right now. 1 match(es) from 1 of 1 server(s).": the
    /// browser counts the matches in their lobby too.
    #[test]
    fn an_empty_watch_live_never_says_both_that_nobody_plays_and_that_somebody_does() {
        let mut online = OnlineState::default();
        online.browser_status = "1 match from 1 of 1 server.".into();
        online.rows = vec![live_row(TeamSize::OneVOne, 0, 0, "")];
        online.rows[0].listing.live = None;
        for (rows, listed) in [(1, "One is listed"), (3, "3 are listed")] {
            online.rows = vec![online.rows[0].clone(); rows];
            let said = nothing_to_watch(&online);
            assert!(said.starts_with("No match to watch right now.") && said.contains(listed), "{said}");
            assert!(!said.contains("Nobody") && !said.contains("server"), "{said}");
        }
        online.rows.clear();
        online.browser_status = "Asking 3 servers...".into();
        assert_eq!(nothing_to_watch(&online), "Nobody is playing right now. Asking 3 servers...");
        online.browser_status.clear();
        assert_eq!(nothing_to_watch(&online), "Nobody is playing right now.");
    }

    /// The list from a real server, and the click that joins as a delayed spectator.
    #[test]
    fn watch_live_joins_a_running_match_as_a_spectator() {
        let mm = matchmaker();
        let session =
            SessionConfig { tick_hz: 0, team_size: TeamSize::OneVOne, start_countdown_ms: 0, ..SessionConfig::default() };
        let server = GameServer::bind("127.0.0.1:0", session, PrivateEloStore::in_memory()).unwrap();
        mm.set_custom_sessions(vec![server.watch()]);
        let mut app = sheet_app(1920.0, 1080.0);
        set_server(&mut app, &mm, "Watcher");
        let mut peers: Vec<GamePeer> = ["Ann", "Bo"]
            .into_iter()
            .map(|name| {
                let cfg = PeerConfig { name: name.into(), ..PeerConfig::default() };
                GamePeer::connect(&server.local_addr().to_string(), cfg).unwrap()
            })
            .collect();
        let start = Instant::now();
        while !server.broadcast_info().running {
            assert!(start.elapsed() < Duration::from_secs(20), "the match never started");
            for peer in &mut peers {
                peer.poll();
                if peer.player_id().is_some() && peer.lobby().is_some_and(|l| l.lobby_host == peer.player_id()) {
                    let _ = peer.send(poz2_net::NetMsg::ForceStart);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        app.world_mut().resource_scope(|world, mut lobby: Mut<LobbyState>| {
            open_sheet(&mut world.resource_mut::<OnlineState>(), &mut lobby, Sheet::Watch);
        });
        run_until(&mut app, "the live match", |app| {
            let at = online(app).rows.iter().any(|r| r.listing.live.is_some());
            if !at && online(app).social.open.is_some() {
                app.world_mut().resource_scope(|world, lobby: Mut<LobbyState>| {
                    refresh_browser(&mut world.resource_mut::<OnlineState>(), &lobby);
                });
            }
            at
        });
        let seen = labels(&mut app).join("\n");
        assert!(seen.contains("Ann (") && seen.contains("Bo (") && seen.contains("in 2m 00s"), "{seen}");
        click(&mut app, SocialButton::Watch(0));
        let mut lobby = app.world_mut().resource_mut::<LobbyState>();
        let request = lobby.take_server_session_request().expect("a session to join");
        assert!(request.spectator && !request.self_host && !lobby.ranked.spectator);
        assert_eq!(request.addr, server.local_addr().to_string());
        assert_eq!(request.room_id, Some(poz2_net::room_id_of(server.session_id())));
        assert_eq!(online(&mut app).social.open, None);
    }

    #[test]
    fn a_full_match_or_another_build_is_explained() {
        let wire = poz2_version::wire_version();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let mut online = OnlineState::default();
        online.rows = vec![
            live_row(TeamSize::OneVOne, 600, 16, &wire),
            live_row(TeamSize::OneVOne, 600, 0, "0.1.0+0ddba11"),
            live_row(TeamSize::OneVOne, 600, 2, &wire),
            BrowserRow { listing: MatchListing { live: None, ..live_row(TeamSize::OneVOne, 0, 0, &wire).listing }, ..live_row(TeamSize::OneVOne, 0, 0, &wire) },
        ];
        let live: Vec<u32> = live_rows(&online.rows).iter().map(|(r, _)| r.listing.spectators).collect();
        assert_eq!(live, [2, 16, 0], "what can be watched first, and only running matches");
        watch(&mut online, &mut state, 1);
        assert!(online.social.watch_status.contains("No more spectators"));
        watch(&mut online, &mut state, 2);
        assert!(online.social.watch_status.contains("same build"));
        assert!(state.pending_server_session.is_none());
        watch(&mut online, &mut state, 0);
        assert_eq!(state.take_server_session_request().unwrap().addr, "203.0.113.20:7801");
    }
}
