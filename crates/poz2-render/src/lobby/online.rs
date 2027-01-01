//! Online play in the Custom Match lobby.
//!
//! - **P2P room codes (BUG-440).** *Host Match* (private) hosts the ordinary LAN match and opens
//!   an `iroh` endpoint in front of it ([`poz2_net::P2pTunnelHost`]); the lobby shows the
//!   room code with a *Copy* button: six letters the matchmaker keeps for the room
//!   ([`poz2_net::RoomCodeLease`]), or the whole `POZ2-...` ticket when it cannot be reached.
//!   *Join* takes either from the address field (or the clipboard), dials the host
//!   through NAT with no port forwarding ([`poz2_net::P2pTunnelGuest`]) and joins over the
//!   tunnel as if on the LAN.
//! - **Browse Matches (BUG-441).** A modal that asks every server of the optional community
//!   directory, plus the server in the address box, for its match list
//!   ([`poz2_net::query_matches`]) and filters it by mode, text and open seats, with ping
//!   and build checks and a one-click Join.
//! - **Automatch (BUG-442).** The War Room ([`super::war_room`]) to pick match sizes, an army
//!   for one side or both and up to three map vetoes, then *Find Match*, against other players,
//!   the AI or whichever comes first; the matchmaker's `MatchFound` joins its session through
//!   the lobby's dedicated-server path. When somebody leaves that session's room, `MatchAborted`
//!   puts the others back into the queue. A search goes on behind every screen of the menu
//!   ([`super::search_bar`]). The post-match screens show the player's rank badge.
//! - **Host Match.** *Private* opens a P2P room only its code leads to; *Public* takes the
//!   host seat of an empty lobby on a listed server, or lists a match hosted on this machine.
//! - **Parties, leaderboards and Watch Live** are panels of their own
//!   ([`crate::party_and_ladder`]) over the same matchmaker connection and server list.
//!
//! Slow network work (relay handshakes, hole punching, server queries) runs on background
//! threads; the frame loop only polls channels.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_map::MapCatalogEntry;
use poz2_net::{
    AiLevels, AutomatchRequest, AutomatchSearch, BrowserFilter, CommunityDirectory, DirectoryClient, DirectoryMsg, LADDER_FACTIONS, LadderChange,
    LadderStanding, MatchListing, MatchStatus, MatchmakerConfig, MatchmakerServer, ModeQueueCount, P2P_CONNECT_TIMEOUT, P2pNetwork,
    P2pTunnelGuest, P2pTunnelHost, PartyMember, PlayerCard, QueueStatus, RoomCode, RoomCodeLease, SearchOptions, SearchStatus, ServerRoomCode, TeamSize, faction_label, matchmaker_addr_for,
    normalize_matchmaker_addr, rank_title, ranked_map_pool, session_addr_on,
};
use poz2_sim::AiLevel;

use super::devices::Devices;
use super::friends_ui;
use super::host_mode::{self, HostMode, HostSwitch};
use super::player_auth::{AuthState, PlayerAuth, is_social, starts_search};
use super::{
    BRASS, BRASS_DIM, BUTTON_TEXT, FIELD_BG, GO, GO_EDGE, INK, LobbyState, MUTED,
    NetMode, PAPER, PARCHMENT, PLATE_BG, ROW_BG, STEEL_EDGE, button_hover_style, host_match,
    join_match, map_names::map_name, set_display, widgets, window,
};
use crate::party_and_ladder::{self, Sheet, SocialState};
use crate::player_cards::{MatchFoundAlert, PlayerCardRegistry, PlayerCardView};
use crate::player_names::is_own_name;
use crate::site_ladder::{SiteLadder, merged, record_label};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::Side;
use crate::ui_theme::{Face, ThemedButton, hairline};
use super::war_room::segment;
use widgets::row;

/// Rows the Browse Matches list shows.
pub const BROWSER_ROWS: usize = 10;
/// Rows of the War Room's leaderboard.
pub const LEADER_ROWS: usize = 5;
/// Map veto buttons of one queue (the largest ranked pool has 16 maps).
pub const VETO_BUTTONS: usize = 16;
/// How long one server may take to answer the browser.
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
/// Environment variable naming a community directory (a URL or a local JSON file).
pub const DIRECTORY_ENV: &str = "POZ2_SERVER_DIRECTORY";

pub(crate) const GOOD: Color = Color::srgb(0.45, 0.86, 0.40);
pub(crate) const BAD: Color = Color::srgb(0.97, 0.34, 0.27);
pub(crate) const OFF_BG: Color = Color::srgb(0.10, 0.10, 0.10);
/// A map that is struck out.
pub(crate) const VETO_BG: Color = Color::srgb(0.36, 0.12, 0.10);
pub(crate) const STOP_BG: Color = Color::srgb(0.42, 0.12, 0.10);

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// A background job's answer channel (a `Mutex` so the resource stays `Sync`).
pub(crate) struct Pending<T>(Mutex<Receiver<T>>);

impl<T> Pending<T> {
    pub(super) fn new(rx: Receiver<T>) -> Self {
        Self(Mutex::new(rx))
    }

    pub(super) fn try_recv(&self) -> Result<T, TryRecvError> {
        match self.0.lock() {
            Ok(rx) => rx.try_recv(),
            Err(_) => Err(TryRecvError::Disconnected),
        }
    }
}

/// One row of the match browser: a listing and the server that gave it.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserRow {
    pub server_name: String,
    /// The matchmaker the listing came from.
    pub matchmaker: String,
    pub ping_ms: u32,
    pub listing: MatchListing,
}

impl BrowserRow {
    pub fn compatible(&self) -> bool {
        self.listing.compatible_with(&poz2_version::wire_version())
    }
}

/// What one browser refresh found.
#[derive(Debug, Default)]
pub struct BrowseResult {
    pub rows: Vec<BrowserRow>,
    /// `(server, error)` for servers that did not answer.
    pub failed: Vec<(String, String)>,
    pub asked: usize,
    /// The community directory's servers.
    pub servers: Vec<KnownServer>,
    /// Who waits in the queues of each matchmaker that says so.
    pub pulses: Vec<(String, Vec<ModeQueueCount>)>,
}

/// A server of the community directory, for the automatch panel's region line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownServer {
    pub name: String,
    pub region: String,
    pub matchmaker: String,
}

/// Whose card the server was asked for.
#[derive(Debug, Clone, PartialEq)]
enum CardAsked {
    Own,
    /// A player whose card is open, and the army to show on it.
    Of { name: String, faction: String },
    /// Whoever has a name that was to be added as a friend.
    Namesakes { name: String },
}

/// Where a room code leads.
enum FoundRoom {
    /// To a friend's game: the dialled tunnel, with the ticket it was dialled by.
    Tunnel(String, P2pTunnelGuest),
    /// To a room on a server, which is joined like a listed one.
    OnServer(ServerRoomCode),
}

/// Milestone 78's online state (P2P room, browser, automatch).
#[derive(Resource)]
pub struct OnlineState {
    /// Public relays (the game) or loopback only (tests).
    pub p2p_network: P2pNetwork,
    pub p2p_host: Option<P2pTunnelHost>,
    pub p2p_guest: Option<P2pTunnelGuest>,
    /// The open room's code to pass on: the short one, or the whole ticket without one.
    pub room_code: Option<String>,
    /// The open room's whole ticket, which works without any server.
    room_ticket: Option<String>,
    /// The matchmaker that keeps short room codes; `None` for the one of this build
    /// ([`room_code_server`]).
    pub room_server: Option<String>,
    lease: Option<RoomCodeLease>,
    pending_lease: Option<Pending<Result<RoomCodeLease, String>>>,
    lease_tried: Option<Instant>,
    /// A join was started and the host has not answered it yet.
    joining: bool,
    /// The line in [`Self::p2p_status`] that says why a join failed.
    refused: Option<String>,
    /// A room code led to the server's room that is being joined.
    joining_by_code: bool,
    /// Scroll the lobby sidebar down to the room code on the next frame.
    pub reveal_room: bool,
    pub p2p_status: String,
    /// The seat to reclaim once the tunnel to a left room is up again.
    pub(super) p2p_rejoin_token: Option<String>,
    pending_host: Option<Pending<Result<P2pTunnelHost, String>>>,
    /// The room a code led to.
    pending_guest: Option<Pending<Result<FoundRoom, String>>>,

    pub browser_open: bool,
    pub filter: BrowserFilter,
    pub editing_search: bool,
    pub rows: Vec<BrowserRow>,
    pub browser_status: String,
    /// A URL or local file of a community directory (`POZ2_SERVER_DIRECTORY` or
    /// `"directory"` in `server.json`). Empty by default.
    pub directory_source: Option<String>,
    pending_browse: Option<Pending<BrowseResult>>,
    /// When the list was last asked for: an open browser keeps its player counts live.
    browsed_at: Option<Instant>,
    pub servers: Vec<KnownServer>,

    /// What *Host Match* opens the lobby as.
    pub host_mode: HostMode,
    /// The lobby on its way from one [`HostMode`] to another.
    pub(super) switch: HostSwitch,
    /// *Host Match* (public) waits for the server list.
    public_host_wanted: bool,
    /// This machine hosts the public match itself, so it also has to list it.
    pub(super) list_self_host: bool,
    pub(super) self_listing: Option<MatchmakerServer>,
    /// A line about the last server the player asked to join or host on.
    pub host_status: String,

    pub automatch_open: bool,
    /// The maps lie over the War Room ([`super::veto_modal`]). They go when it does
    /// ([`Self::vetoes_shown`]).
    pub veto_modal_open: bool,
    /// The match size searched for, or the first of several: the one whose ladder is shown.
    pub am_mode: TeamSize,
    /// The sizes searched for beside [`Self::am_mode`].
    pub am_extra_modes: Vec<TeamSize>,
    /// Index into [`LADDER_FACTIONS`]: the army the War Room looks at, whose kit and ladder are
    /// shown. It is always one of those searched with.
    pub am_faction: usize,
    /// The army kept for the other side; see [`Self::army_of`].
    am_other_faction: usize,
    /// Issue #113: armies ticked beside those two. The match draws one of its side
    /// ([`Self::pool_of`]).
    am_ticked: BTreeSet<usize>,
    /// Search as the other side too, and take whichever match comes first.
    pub am_both_sides: bool,
    /// The maps struck from each ranked queue, at most three of each. A queue is never blocked by
    /// them: they are the wishes the draft goes by.
    pub am_vetoes: BTreeMap<TeamSize, Vec<String>>,
    /// The queue whose maps the War Room lists.
    pub veto_tab: TeamSize,
    /// Others may watch this player's automatches ([`super::GameOptions::allow_live_spectating`]).
    pub allow_spectators: bool,
    pub am_client: Option<DirectoryClient>,
    pending_mm: Option<Pending<Result<DirectoryClient, String>>>,
    /// The connection is being made without the player having asked for it.
    quiet_dial: bool,
    /// Sent once the matchmaker connection is up.
    pub(super) outbox: Vec<DirectoryMsg>,
    pub queue: Option<QueueStatus>,
    /// When the running search started, on this machine's clock.
    pub am_since: Option<Instant>,
    /// Round trip to the matchmaker.
    pub am_ping_ms: Option<u32>,
    am_ping_sent: Option<(u32, Instant)>,
    pub am_status: String,
    /// Search for a match against the AI only, at a level of [`Self::am_ai_levels`].
    pub am_vs_ai: bool,
    /// Search for players, and take a match against the AI when none come.
    pub am_also_ai: bool,
    /// Issue #116: the levels to draw the AI's from.
    pub am_ai_levels: AiLevels,
    /// Who waits in each queue, as the server last said. Empty when it does not say.
    pub queue_pulse: Vec<ModeQueueCount>,
    /// What the running search is for.
    pub(crate) searching_for: SearchStatus,
    /// The running search is one against the AI.
    pub(crate) searching_vs_ai: bool,
    /// What became of a match that was called off, and whether that is good news.
    pub am_notice: Option<(String, bool)>,
    /// The match was called off and the server puts this player back into the queue: its next
    /// `Queued` starts the search again.
    requeue_expected: bool,
    /// The room of a called-off match has to be left.
    room_called_off: bool,
    /// A match was found that the player has not been called to.
    match_found: bool,
    /// The same news for the windows lying over the lobby ([`super::search_bar::answer_call`]).
    pub(super) called_to_match: bool,
    /// The match the queue found, from the call until its room is left or the match begins
    /// ([`track_found_match`]).
    found_session: Option<FoundMatch>,
    /// The last found match could not be joined: its room, and what the player reads about it.
    unreachable: Option<(String, String)>,
    /// When that room closed under the player: the news why comes a moment later.
    found_lost_at: Option<Instant>,
    /// Who this player is to the matchmaker.
    pub auth: PlayerAuth,
    /// The local player's card, with their CoH2 rank.
    pub my_card: Option<PlayerCard>,
    /// The server answers in order.
    cards_asked: VecDeque<CardAsked>,
    /// The card of a leaderboard player, to be opened.
    found_card: Option<PlayerCardView>,
    /// What the server knows about a player whose card was opened.
    card_news: Option<PlayerCardView>,
    /// What came of the last click on *Link Steam*.
    pub link_note: String,
    /// What the community site said about this player's Steam account last.
    pub(crate) link_status: Option<super::profile_setup::LinkStatus>,
    pub(crate) link_watch: Option<super::profile_setup::LinkWatch>,
    /// The community site's ladder, and what the players on it brought along from CoH2.
    pub(crate) site: SiteLadder,
    pub leaderboard: Vec<LadderStanding>,
    /// Every ladder row of the local player.
    pub standings: Vec<LadderStanding>,
    /// The local player's row from the last finished automatch.
    pub last_change: Option<LadderChange>,
    /// The matchmaker the automatch panel talks to.
    pub matchmaker: String,
    /// The party, the leaderboards panel and the Watch Live list.
    pub social: SocialState,
    /// The player's computers, and device codes.
    pub(crate) devices: Devices,
}

impl Default for OnlineState {
    fn default() -> Self {
        Self {
            p2p_network: P2pNetwork::Internet,
            p2p_host: None,
            p2p_guest: None,
            room_code: None,
            room_ticket: None,
            room_server: None,
            lease: None,
            pending_lease: None,
            lease_tried: None,
            joining: false,
            refused: None,
            joining_by_code: false,
            reveal_room: false,
            p2p_status: String::new(),
            p2p_rejoin_token: None,
            pending_host: None,
            pending_guest: None,
            browser_open: false,
            filter: BrowserFilter::default(),
            editing_search: false,
            rows: Vec::new(),
            browser_status: String::new(),
            directory_source: None,
            pending_browse: None,
            browsed_at: None,
            servers: Vec::new(),
            host_mode: HostMode::default(),
            switch: HostSwitch::default(),
            public_host_wanted: false,
            list_self_host: false,
            self_listing: None,
            host_status: String::new(),
            automatch_open: false,
            veto_modal_open: false,
            am_mode: TeamSize::OneVOne,
            am_extra_modes: Vec::new(),
            am_faction: 0,
            am_other_faction: 1,
            am_ticked: BTreeSet::new(),
            am_both_sides: false,
            am_vetoes: BTreeMap::new(),
            veto_tab: TeamSize::OneVOne,
            allow_spectators: true,
            am_client: None,
            pending_mm: None,
            quiet_dial: false,
            outbox: Vec::new(),
            queue: None,
            am_since: None,
            am_ping_ms: None,
            am_ping_sent: None,
            am_status: "Pick your match sizes, your armies and up to three maps to veto.".into(),
            am_vs_ai: false,
            am_also_ai: false,
            am_ai_levels: AiLevels::bracket_of(AiLevel::DEFAULT),
            queue_pulse: Vec::new(),
            searching_for: SearchStatus::default(),
            searching_vs_ai: false,
            am_notice: None,
            requeue_expected: false,
            room_called_off: false,
            match_found: false,
            called_to_match: false,
            found_session: None,
            unreachable: None,
            found_lost_at: None,
            auth: PlayerAuth::default(),
            my_card: None,
            cards_asked: VecDeque::new(),
            found_card: None,
            card_news: None,
            link_note: String::new(),
            link_status: None,
            link_watch: None,
            site: SiteLadder::default(),
            leaderboard: Vec::new(),
            standings: Vec::new(),
            last_change: None,
            matchmaker: String::new(),
            social: SocialState::default(),
            devices: Devices::default(),
        }
    }
}

impl OnlineState {
    pub fn faction(&self) -> &'static str {
        LADDER_FACTIONS[self.am_faction.min(LADDER_FACTIONS.len() - 1)]
    }

    /// The army this player picked for a side.
    pub fn army_of(&self, side: Side) -> usize {
        let on = |i: &usize| Side::of(LADDER_FACTIONS[(*i).min(LADDER_FACTIONS.len() - 1)]) == side;
        [self.am_faction, self.am_other_faction]
            .into_iter()
            .find(on)
            .or_else(|| (0..LADDER_FACTIONS.len()).find(on))
            .unwrap_or(0)
    }

    /// The side the War Room looks at: the first choice.
    pub fn am_side(&self) -> Side {
        Side::of(self.faction())
    }

    pub fn side_on(&self, side: Side) -> bool {
        self.am_both_sides || side == self.am_side()
    }

    /// The armies ticked for `side`, in ladder order: what the match may draw there. Never none.
    pub fn pool_of(&self, side: Side) -> Vec<usize> {
        let first = self.army_of(side);
        let of_side = |i: &usize| Side::of(LADDER_FACTIONS[*i]) == side && (*i == first || self.am_ticked.contains(i));
        (0..LADDER_FACTIONS.len()).filter(of_side).collect()
    }

    /// The same for the matchmaker, which needs no list where there is nothing to draw.
    pub(crate) fn pool_codes(&self, side: Side) -> Vec<String> {
        let pool = self.pool_of(side);
        if pool.len() < 2 { Vec::new() } else { pool.into_iter().map(|i| LADDER_FACTIONS[i].to_string()).collect() }
    }

    /// Every army the next match may be played with, those of the side looked at first.
    pub(crate) fn ticked_armies(&self) -> Vec<usize> {
        let mut sides = vec![self.am_side()];
        sides.extend(self.am_both_sides.then(|| other_side(self.am_side())));
        sides.into_iter().flat_map(|side| self.pool_of(side)).collect()
    }

    /// Those as the matchmaker calls them.
    pub(crate) fn ticked_codes(&self) -> Vec<String> {
        self.ticked_armies().into_iter().map(|i| LADDER_FACTIONS[i].to_string()).collect()
    }

    /// Tick `pool` for `side` and nothing else there. `first` is the one of them looked at.
    pub(crate) fn set_pool(&mut self, side: Side, pool: &[usize], first: usize) {
        self.am_ticked.retain(|i| Side::of(LADDER_FACTIONS[*i]) != side);
        self.am_ticked.extend(pool);
        if side == self.am_side() {
            self.am_faction = first;
        } else {
            self.am_other_faction = first;
        }
    }

    /// The army that speaks for each side searched, the first choice first.
    pub fn armies(&self) -> Vec<&'static str> {
        let other = if self.am_side() == Side::Allies { Side::Axis } else { Side::Allies };
        let mut armies = vec![self.faction()];
        armies.extend(self.am_both_sides.then(|| LADDER_FACTIONS[self.army_of(other)]));
        armies
    }

    /// The match sizes searched for, smallest first.
    pub fn modes(&self) -> Vec<TeamSize> {
        let on = |mode: &TeamSize| *mode == self.am_mode || self.am_extra_modes.contains(mode);
        TeamSize::AUTOMATCH.into_iter().filter(on).collect()
    }

    /// The maps the queue looked at can land on.
    /// The maps to strike from are on screen.
    pub fn vetoes_shown(&self) -> bool {
        self.automatch_open && self.veto_modal_open
    }

    pub fn veto_pool(&self) -> Vec<String> {
        ranked_map_pool(self.veto_tab)
    }

    /// Say `line` where the War Room's status stands: a party has its own.
    pub(crate) fn tell(&mut self, line: String) {
        if self.social.party.is_some() {
            self.social.party_status = line;
        } else {
            self.am_status = line;
        }
    }

    /// The maps struck from `mode`'s queue.
    pub fn vetoes_of(&self, mode: TeamSize) -> &[String] {
        self.am_vetoes.get(&mode).map_or(&[], Vec::as_slice)
    }

    /// What a search says beside its queues and armies. The vetoes of a search in one queue fit
    /// into the message every server knows; several queues need a list each.
    pub(crate) fn search_options(&self) -> SearchOptions {
        let modes = self.modes();
        let apart = modes.len() > 1 && modes.iter().any(|mode| !self.vetoes_of(*mode).is_empty());
        let lists = modes.iter().map(|mode| (*mode, self.vetoes_of(*mode).to_vec()));
        SearchOptions {
            mode_vetoes: if apart { lists.collect() } else { Vec::new() },
            allow_spectators: self.allow_spectators,
            ..SearchOptions::default()
        }
        .with_ai_levels(if self.wants_ai() { self.am_ai_levels } else { AiLevels::NONE })
    }

    /// Look at `side`, whose army becomes the first choice. The other keeps its army.
    pub(crate) fn look_at_side(&mut self, side: Side) {
        if side != self.am_side() {
            let army = self.army_of(side);
            self.am_other_faction = std::mem::replace(&mut self.am_faction, army);
        }
    }

    /// Look at army `i`, if it is one of those ticked for a side that is searched.
    fn look_at_army(&mut self, i: usize) {
        if self.ticked_armies().contains(&i) {
            self.look_at_side(Side::of(LADDER_FACTIONS[i]));
            // The one looked at until now stays ticked.
            let before = std::mem::replace(&mut self.am_faction, i);
            self.am_ticked.insert(before);
        }
    }

    /// What the party's server says this player has picked: armies, and some for the other side
    /// too. `before` is what it said last. A party that searches for both leaves the War Room at the
    /// side it looks at, and at the army, while that is one of them.
    pub(crate) fn follow_party(&mut self, me: &PartyMember, before: Option<&PartyMember>, both_sides: bool) {
        let looked_at = self.am_side();
        let index = |code: &String| LADDER_FACTIONS.iter().position(|f| f == code);
        let same = before.is_some_and(|b| b.faction == me.faction);
        let same_alt = before.is_some_and(|b| b.alt_faction == me.alt_faction);
        for (army, pool, same) in [(Some(&me.faction), &me.pool, same), (me.alt_faction.as_ref(), &me.alt_pool, same_alt)] {
            let Some(army) = army.and_then(index) else { continue };
            let side = Side::of(LADDER_FACTIONS[army]);
            self.look_at_side(side);
            let pool: Vec<usize> = pool.iter().filter_map(index).collect();
            let keep = same && pool.contains(&self.am_faction);
            self.set_pool(side, &pool, if keep { self.am_faction } else { army });
        }
        self.am_both_sides = both_sides;
        let own = Side::of(&me.faction);
        self.look_at_side(if both_sides || own == Side::Neutral { looked_at } else { own });
    }

    /// Queue for `side` as well, or no longer. One side always stays.
    fn toggle_side(&mut self, side: Side) {
        if !self.side_on(side) {
            self.am_both_sides = true;
            self.look_at_side(side);
        } else if self.am_both_sides {
            self.look_at_side(if side == Side::Allies { Side::Axis } else { Side::Allies });
            self.am_both_sides = false;
        }
    }

    /// Tick army `i` for its side, or take the tick back: the match draws one of those ticked. One
    /// always stays. Whoever was not searching as that side does so with this army alone.
    fn toggle_army(&mut self, i: usize) {
        let Some(code) = LADDER_FACTIONS.get(i) else { return };
        let side = Side::of(code);
        let pool = self.pool_of(side);
        let was_on = self.side_on(side);
        self.am_both_sides |= !was_on;
        self.look_at_side(side);
        if !was_on {
            self.set_pool(side, &[], i);
        } else if !pool.contains(&i) {
            self.am_ticked.insert(i);
            self.look_at_army(i);
        } else if let Some(next) = pool.into_iter().find(|other| *other != i) {
            self.am_ticked.remove(&i);
            if self.am_faction == i {
                self.am_faction = next;
            }
        }
    }

    /// The same where only one side can be chosen: an army of the other one is a move over to it.
    pub(crate) fn toggle_army_of_one_side(&mut self, i: usize) {
        let side = LADDER_FACTIONS.get(i).map(|code| Side::of(code));
        if side == Some(self.am_side()) {
            self.toggle_army(i);
        } else if let Some(side) = side {
            self.look_at_side(side);
            self.set_pool(side, &[], i);
        }
    }

    /// Search for `mode` too, or no longer. One size always stays.
    fn toggle_mode(&mut self, mode: TeamSize) {
        if let Some(at) = self.am_extra_modes.iter().position(|m| *m == mode) {
            self.am_extra_modes.remove(at);
        } else if mode != self.am_mode {
            self.am_extra_modes.push(mode);
            self.veto_tab = mode;
        } else if let Some(next) = self.modes().into_iter().find(|m| *m != mode) {
            self.am_extra_modes.retain(|m| *m != next);
            self.am_mode = next;
        }
    }

    /// The party of `size` searches for `mode` too, or no longer. The queue it is opened for is
    /// the server's to change: the answer is the one to ask it for.
    fn toggle_party_mode(&mut self, mode: TeamSize, size: usize) -> Option<TeamSize> {
        if mode == self.am_mode {
            return self.modes().into_iter().find(|m| *m != mode);
        }
        if mode == TeamSize::OneVOne || mode.per_team() < size {
            self.tell(format!("A party of {size} does not play {}.", mode.label()));
        } else {
            self.toggle_mode(mode);
        }
        None
    }

    pub fn wants_ai(&self) -> bool {
        self.am_vs_ai || self.am_also_ai
    }

    pub fn wants_players(&self) -> bool {
        !self.am_vs_ai
    }

    /// Search for matches against players (`false`) or the AI (`true`) as well, or no longer.
    /// One of the two always stays.
    fn toggle_opponents(&mut self, ai: bool) {
        let (mut players, mut computers) = (self.wants_players(), self.wants_ai());
        let which = if ai { &mut computers } else { &mut players };
        *which = !*which;
        if players || computers {
            (self.am_vs_ai, self.am_also_ai) = (!players, players && computers);
        }
    }

    pub fn p2p_busy(&self) -> bool {
        self.pending_host.is_some() || self.pending_guest.is_some()
    }

    /// The room of the match hosted here stands.
    pub(super) fn has_room(&self) -> bool {
        self.p2p_host.is_some()
    }

    /// This machine runs the public match itself, and lists it.
    pub(crate) fn lists_self_host(&self) -> bool {
        self.list_self_host
    }

    /// The server's room the player is in is reached by a code, or by none any more (`None`): its
    /// code takes the place of the one of a P2P room this player still hosts behind it.
    pub(super) fn share_server_room(&mut self, room: Option<&ServerRoomCode>) {
        let ticket = room.and_then(|room| room.encode().ok());
        let shared = self.room_ticket.as_ref().filter(|ticket| ServerRoomCode::is_meant_by(ticket));
        if shared == ticket.as_ref() {
            return;
        }
        self.reveal_room = ticket.is_some();
        self.room_ticket = ticket.or_else(|| self.p2p_host.as_ref().map(P2pTunnelHost::room_code));
        self.room_code.clone_from(&self.room_ticket);
        (self.lease, self.pending_lease, self.lease_tried) = (None, None, None);
    }

    /// The code shown leads to a server's room.
    pub(super) fn shares_server_room(&self) -> bool {
        self.room_ticket.as_ref().is_some_and(|ticket| ServerRoomCode::is_meant_by(ticket))
    }

    /// The server list is asked for a place to host a public match.
    pub(super) fn wants_public_host(&self) -> bool {
        self.public_host_wanted
    }

    /// Look for a listed lobby to host in, else host a listed one on this machine.
    pub(super) fn want_public_host(&mut self, lobby: &LobbyState) {
        self.public_host_wanted = true;
        self.host_status = "Looking for a server to host on...".into();
        refresh_browser(self, lobby);
    }

    pub(super) fn stop_looking_for_a_host(&mut self) {
        self.public_host_wanted = false;
    }

    /// Host nowhere and look for no place to: the lobby is the player's own again.
    pub(super) fn stop_hosting(&mut self) {
        self.stop_looking_for_a_host();
        self.pending_host = None;
        self.close_rooms();
        self.host_status.clear();
    }

    /// The room being dialled is not wanted any more: a tunnel that still comes is dropped.
    pub(super) fn stop_dialing_room(&mut self) {
        if self.pending_guest.take().is_some() {
            self.p2p_status.clear();
        }
        self.p2p_rejoin_token = None;
    }

    /// The end of the session's connection is somebody else's to tell the player: the lobby on its
    /// way from one mode to another, or the match the queue found.
    pub(super) fn says_what_became_of_it(&self) -> bool {
        self.switch.has_the_line() || self.joining_found_match()
    }

    /// The server let the player in: how they came there, and what became of the room before, is
    /// old news. Where they host is not.
    pub(super) fn let_into_session(&mut self) {
        self.joining_by_code = false;
        if !self.host_status.starts_with("Hosting ") {
            self.host_status.clear();
        }
    }

    /// The session is over or never began, and `line` says why, where the player joined it.
    pub(super) fn session_lost(&mut self, line: String) {
        if std::mem::take(&mut self.joining_by_code) {
            self.host_status.clear();
            self.refuse(line);
        } else {
            self.host_status = line;
        }
    }

    /// Take the room down, and leave the one that was joined: the match behind it is over.
    pub(crate) fn close_rooms(&mut self) {
        self.close_room();
        self.p2p_guest = None;
        self.joining = false;
        self.p2p_status.clear();
    }

    fn close_room(&mut self) {
        self.p2p_host = None;
        self.room_code = None;
        self.room_ticket = None;
        self.lease = None;
        self.pending_lease = None;
        self.lease_tried = None;
    }

    /// Say why a join came to nothing, for the lobby and the main menu to show in red.
    fn refuse(&mut self, line: String) {
        self.p2p_status.clone_from(&line);
        self.refused = Some(line);
        self.joining = false;
        self.p2p_guest = None;
        self.p2p_rejoin_token = None;
    }

    /// A join came to nothing, and the menu says so in red.
    #[cfg(test)]
    pub(super) fn is_refused(&self) -> bool {
        self.refused.as_ref() == Some(&self.p2p_status)
    }

    /// The match browser's questions are out.
    #[cfg(test)]
    pub(super) fn is_browsing(&self) -> bool {
        self.pending_browse.is_some()
    }

    pub fn searching(&self) -> bool {
        self.queue.is_some() || self.am_since.is_some()
    }

    /// The queue found a match and its session is being joined; whether that still goes on, the
    /// session's connection knows.
    pub(crate) fn joining_found_match(&self) -> bool {
        self.found_session.is_some()
    }

    /// The match that was found counts for the ladder.
    pub(super) fn found_is_rated(&self) -> bool {
        self.found_session.as_ref().is_some_and(|found| found.rated)
    }

    /// How long the running search has taken.
    pub fn search_time(&self) -> Option<Duration> {
        match (self.am_since, &self.queue) {
            (Some(since), _) => Some(since.elapsed()),
            (None, Some(q)) => Some(Duration::from_millis(q.waited_ms)),
            (None, None) => None,
        }
    }

    /// `SEARCHING · 00:42 · 1v1, 2v2 · Soviet / Wehrmacht`, while a search runs.
    pub fn search_line(&self) -> Option<String> {
        let secs = self.search_time()?.as_secs();
        let time = format!("{:02}:{:02}", secs / 60, secs % 60);
        Some(["SEARCHING".to_string(), time].into_iter().chain(self.search_terms()).collect::<Vec<_>>().join(" \u{b7} "))
    }

    /// What the running search is for: its sizes, its armies, and the AI if it is one of them.
    fn search_terms(&self) -> Vec<String> {
        let search = &self.searching_for;
        let list = |of: Vec<&str>, by: &str| (!of.is_empty()).then(|| of.join(by));
        let modes = match search.active_modes.is_empty() {
            true => vec![self.am_mode.label()],
            false => search.active_modes.iter().map(|m| m.label()).collect(),
        };
        let armies = match search.active_factions.is_empty() {
            true => vec![faction_label(self.faction())],
            false => armies_in_short(&search.active_factions),
        };
        let levels = search.ai_levels().label();
        let ai = self.searching_vs_ai.then_some("vs. AI").or(search.vs_ai.map(|_| "players or AI"));
        let ai = ai.map(|ai| if levels.is_empty() { ai.to_string() } else { format!("{ai} {levels}") });
        [list(modes, ", "), list(armies, " / "), ai].into_iter().flatten().collect()
    }

    /// The matchmaker's name, region and ping: `Community EU (Europe)  |  38 ms`.
    pub fn server_line(&self) -> String {
        let name = match self.servers.iter().find(|s| s.matchmaker.eq_ignore_ascii_case(&self.matchmaker)) {
            Some(s) if !s.region.trim().is_empty() => format!("{} ({})", s.name, s.region.trim()),
            Some(s) => s.name.clone(),
            None if self.matchmaker.is_empty() => "No server yet".to_string(),
            None => self.matchmaker.clone(),
        };
        let link = match (&self.am_client, self.am_ping_ms) {
            _ if self.pending_mm.is_some() => "connecting...".to_string(),
            (Some(_), Some(ms)) => format!("{ms} ms"),
            (Some(_), None) => "measuring ping...".to_string(),
            (None, _) => "not connected".to_string(),
        };
        format!("{name}  |  {link}")
    }

    /// The search can go on with computers in the seats of the missing teammates.
    pub(crate) fn can_launch_with_ai(&self) -> bool {
        let leads = self.social.party.as_ref().is_none_or(|p| p.is_leader());
        let modes = &self.searching_for.active_modes;
        // Alone against the AI there is nobody to wait for, unless players are searched for too.
        let team = self.am_mode != TeamSize::OneVOne || modes.iter().any(|m| *m != TeamSize::OneVOne);
        let waits = self.searching_vs_ai && team || !self.searching_vs_ai && self.searching_for.vs_ai.is_some();
        self.queue.is_some() && waits && leads
    }

    /// The player's Steam account is linked: there is nothing left to link.
    pub(crate) fn steam_linked(&self) -> bool {
        matches!(self.auth.state, AuthState::Verified { steam_linked: true, .. })
            || self.my_card.as_ref().is_some_and(|c| c.steam_linked)
            || self.link_status.as_ref().is_some_and(|s| s.steam_linked)
    }

    /// The best place and rating to show for this player: the ladder of the size and army looked
    /// at, else the player's card, else their best ladder.
    pub(crate) fn headline_standing(&self) -> (Option<u32>, Option<f64>, Option<u8>) {
        if let Some(row) = self.my_standing() {
            return (Some(row.position), Some(row.elo), Some(row.rank));
        }
        let best = self.best_standing();
        let card = self.my_card.as_ref();
        let place = card.and_then(|c| c.position.or(c.best_position)).or(best.map(|b| b.position));
        let elo = card.map(|c| c.global_elo).filter(|elo| *elo > 0.0).or(best.map(|b| b.elo));
        (place.filter(|p| *p > 0), elo, elo.map(poz2_net::rank_from_elo))
    }

    /// This player's Steam account is linked, by the word of the server or of the site.
    pub(crate) fn verified(&self) -> bool {
        self.auth_verified() || self.link_status.as_ref().is_some_and(|s| s.steam_linked)
    }

    /// What the community site knows, which needs no server.
    fn site_line(&self) -> Option<String> {
        let status = self.link_status.as_ref().filter(|s| s.steam_linked)?;
        let career = self.site.career.as_ref();
        let mut parts = vec!["\u{2605} Verified  |  Steam linked".to_string()];
        let rank = status.coh2_imported_rank.or_else(|| career.and_then(|c| c.coh2_rank()));
        parts.extend(rank.map(|rank| format!("CoH2 Rank {rank}")));
        parts.extend(career.and_then(|c| c.starting_elo()).map(|elo| format!("Starts at ELO {elo:.0}")));
        Some(parts.join("  |  "))
    }

    /// The player's proof, rating and CoH2 rank, as the server knows them.
    pub(super) fn auth_verified(&self) -> bool {
        matches!(self.auth.state, AuthState::Verified { .. })
    }

    pub(crate) fn identity_line(&self, lobby: &LobbyState) -> (String, Color) {
        if !self.auth_verified()
            && let Some(line) = self.site_line()
        {
            return (line, GOOD);
        }
        let (steam_linked, global_elo) = match &self.auth.state {
            _ if lobby.identity.is_none() => return ("Not verified: no player key on this computer".into(), MUTED),
            AuthState::Idle => return ("Not verified: no server connection".into(), MUTED),
            AuthState::Pending => return ("Verifying your player key...".into(), MUTED),
            AuthState::Failed(why) => return (format!("Not verified: {why}"), BAD),
            AuthState::Verified { steam_linked, global_elo } => (*steam_linked, *global_elo),
        };
        // The card is asked for again after a visit to the link page; the proof is not.
        let card = self.my_card.as_ref();
        let site = self.link_status.as_ref().filter(|s| s.steam_linked);
        let linked = steam_linked || site.is_some() || card.is_some_and(|c| c.steam_linked);
        let elo = card.map_or(global_elo, |c| c.global_elo);
        let mut parts = vec!["\u{2605} Verified".to_string()];
        parts.push(if linked { "Steam linked" } else { "Steam not linked" }.into());
        parts.push(if elo > 0.0 { format!("Global ELO {elo:.0}") } else { "No global ELO yet".into() });
        let rank = card.and_then(|c| c.coh2_imported_rank).or_else(|| site.and_then(|s| s.coh2_imported_rank));
        parts.extend(rank.map(|rank| format!("CoH2 Rank {rank}")));
        (parts.join("  |  "), GOOD)
    }

    /// The player at this computer is another one now: what is known is about the one before.
    pub(super) fn forget_player(&mut self) {
        self.stop_search();
        self.devices.hung_up();
        self.social.friends.forget();
        forget_sent_cards(self);
        self.my_card = None;
        self.standings.clear();
        self.last_change = None;
        self.link_note.clear();
        (self.link_status, self.link_watch) = (None, None);
        self.site.forget_own();
    }

    /// The matchmaker connection is being made.
    pub(crate) fn dialing(&self) -> bool {
        self.pending_mm.is_some()
    }

    pub(crate) fn stop_search(&mut self) {
        self.queue = None;
        self.am_since = None;
    }

    /// The browser rows that pass the filters: open and compatible first, then by ping. The
    /// search finds a map by its file, as the server names it, and by the name `catalog` gives it.
    pub fn visible_rows(&self, catalog: &[MapCatalogEntry]) -> Vec<&BrowserRow> {
        let found = |listing: &MatchListing| {
            self.filter.accepts(listing)
                || !(self.filter.search.trim().is_empty() || listing.map.is_empty())
                    && self.filter.accepts(&MatchListing { map: map_name(catalog, &listing.map), ..listing.clone() })
        };
        let mut rows: Vec<&BrowserRow> = self.rows.iter().filter(|r| found(&r.listing)).collect();
        rows.sort_by_key(|r| (r.listing.status != MatchStatus::Open, !r.compatible(), r.ping_ms));
        rows
    }

    /// The local player's ladder row for the panel's queue and army.
    pub fn my_standing(&self) -> Option<&LadderStanding> {
        self.standings
            .iter()
            .find(|s| s.mode == self.am_mode && s.faction == self.faction())
    }

    /// Row `i` of the panel's board: the server's players, then those with a CoH2 rank only.
    pub(super) fn army_row(&self, i: usize) -> Option<LadderStanding> {
        if !self.automatch_open {
            return None;
        }
        merged(&self.leaderboard, &self.site.army_board.rows, self.am_mode, LEADER_ROWS, &self.site.me).into_iter().nth(i)
    }

    /// The best of the local player's ladder rows.
    pub fn best_standing(&self) -> Option<&LadderStanding> {
        self.standings.iter().max_by(|a, b| a.elo.total_cmp(&b.elo))
    }
}

/// The post-match line for a ladder change: `RANK 6 ▲ (was 5) | +12 Elo | 1v1 USF`.
pub fn ladder_change_text(change: &LadderChange) -> String {
    let arrow = match change.new_rank.cmp(&change.old_rank) {
        std::cmp::Ordering::Greater => format!(" (up from {})", change.old_rank),
        std::cmp::Ordering::Less => format!(" (down from {})", change.old_rank),
        std::cmp::Ordering::Equal => String::new(),
    };
    format!(
        "RANK {}{arrow} | {} | {:+.0} Elo ({:.0}) | {}W {}L | {} {}",
        change.new_rank,
        rank_title(change.new_rank),
        change.delta(),
        change.new_elo,
        change.wins,
        change.losses,
        change.mode.label(),
        faction_label(&change.faction)
    )
}

/// `POZ2-ABCDEFGH…WXYZ` for status lines (a full code is long).
pub fn short_code(code: &str) -> String {
    let code = code.trim();
    if code.chars().count() <= 22 {
        return code.to_string();
    }
    let head: String = code.chars().take(14).collect();
    let tail: String = code.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}...{tail}")
}

// ---------------------------------------------------------------------------------------
// P2P
// ---------------------------------------------------------------------------------------

/// The matchmaker that keeps short room codes: the same one for everybody with this build,
/// whatever server they play on. `None` without a server, and for tests on one machine.
fn room_code_server(online: &OnlineState, lobby: &LobbyState) -> Option<String> {
    if let Some(addr) = &online.room_server {
        return Some(normalize_matchmaker_addr(addr));
    }
    if online.p2p_network == P2pNetwork::Loopback {
        return None;
    }
    let addr = poz2_net::default_server_addr().unwrap_or(&lobby.ranked.server_addr);
    (!addr.trim().is_empty()).then(|| normalize_matchmaker_addr(&matchmaker_addr_for(addr)))
}

/// How long the matchmaker may take over a room code.
const ROOM_CODE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long until a room without a short code asks for one again.
const LEASE_RETRY: Duration = Duration::from_secs(30);

/// Get the open room its short code, keep it alive, and get another when it is lost. Until
/// then, and without a server, the whole ticket is the code.
fn drive_lease(online: &mut OnlineState, lobby: &LobbyState) {
    let Some(ticket) = online.room_ticket.clone() else { return };
    if let Some(rx) = &online.pending_lease {
        match rx.try_recv() {
            Ok(answer) => {
                online.pending_lease = None;
                online.lease = answer.ok();
            }
            Err(TryRecvError::Disconnected) => online.pending_lease = None,
            Err(TryRecvError::Empty) => {}
        }
    }
    let code = online.lease.as_ref().and_then(RoomCodeLease::poll);
    if code.is_none() {
        online.lease = None;
    }
    let shown = code.unwrap_or_else(|| ticket.clone());
    if online.room_code.as_ref() != Some(&shown) {
        online.room_code = Some(shown);
    }
    let due = online.lease_tried.is_none_or(|at| at.elapsed() >= LEASE_RETRY);
    if online.lease.is_some() || online.pending_lease.is_some() || !due {
        return;
    }
    online.lease_tried = Some(Instant::now());
    let Some(server) = room_code_server(online, lobby) else { return };
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("poz2-room-code".into()).spawn(move || {
        let _ = tx.send(RoomCodeLease::open(&server, &ticket, ROOM_CODE_TIMEOUT).map_err(|e| format!("{e:#}")));
    });
    if spawned.is_ok() {
        online.pending_lease = Some(Pending::new(rx));
    }
}

/// `text` is meant as a room code, broken ones included: a bad code is told apart from an
/// address, and why it is bad is said.
fn meant_as_code(text: &str) -> bool {
    RoomCode::looks_like_code(text) || ServerRoomCode::is_meant_by(text) || super::is_room_code(text)
}

/// A private *Host Match*: host the LAN match (if not already) and open a room in front of it.
/// A second click closes the room.
pub fn host_p2p(online: &mut OnlineState, lobby: &mut LobbyState) {
    if online.p2p_busy() {
        return;
    }
    if online.p2p_host.is_some() {
        online.close_room();
        online.p2p_status = "Online room closed. LAN players can still join.".into();
        return;
    }
    if matches!(lobby.net, NetMode::Client { .. }) {
        online.p2p_status = "You joined someone else's match; leave it before hosting.".into();
        return;
    }
    if !matches!(lobby.net, NetMode::Host(_)) {
        host_match(lobby);
    }
    let NetMode::Host(host) = &lobby.net else {
        online.p2p_status = format!("Could not host: {}", lobby.status_text);
        return;
    };
    let Ok(mut target) = host.local_addr() else {
        online.p2p_status = "Could not read the host port.".into();
        return;
    };
    if target.ip().is_unspecified() {
        target.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    let network = online.p2p_network;
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("poz2-p2p-open".into()).spawn(move || {
        let _ = tx.send(P2pTunnelHost::start(target, network).map_err(|e| format!("{e:#}")));
    });
    match spawned {
        Ok(_) => {
            online.pending_host = Some(Pending::new(rx));
            online.p2p_status = "Opening an online room (finding a relay)...".into();
        }
        Err(err) => online.p2p_status = format!("Could not open a room: {err}"),
    }
}

/// Dial the room in the address field (or on the clipboard).
pub fn join_p2p(online: &mut OnlineState, lobby: &mut LobbyState, clipboard: impl FnOnce() -> Option<String>) {
    if online.p2p_busy() {
        return;
    }
    let rejoin_token = online.p2p_rejoin_token.take();
    if matches!(lobby.net, NetMode::Host(_)) || online.p2p_host.is_some() {
        online.p2p_status = "You are hosting; close the room before joining another.".into();
        return;
    }
    let field = lobby.join_addr.trim().to_string();
    let code = if meant_as_code(&field) {
        field
    } else {
        match clipboard().filter(|c| meant_as_code(c)) {
            Some(code) => {
                lobby.join_addr = code.trim().to_string();
                code.trim().to_string()
            }
            None => {
                online.p2p_status =
                    "Copy the host's room code, then Paste & Join on the main menu."
                        .into();
                return;
            }
        }
    };
    lobby.editing_join_addr = false;
    let network = online.p2p_network;
    let server = room_code_server(online, lobby);
    let (tx, rx) = mpsc::channel();
    let typed = code.clone();
    let dial = move || {
        // Only a short code is looked up; a whole ticket needs no server.
        let ticket = match (poz2_net::RoomCodeInput::parse(&typed)?, server) {
            (poz2_net::RoomCodeInput::Ticket(ticket), _) => ticket,
            (_, None) => return Err("no server to look the short code up; ask for the long one".to_string()),
            (_, Some(server)) => {
                poz2_net::resolve_room_code(&server, &typed, ROOM_CODE_TIMEOUT).map_err(|e| format!("{e:#}"))?
            }
        };
        if ServerRoomCode::is_meant_by(&ticket) {
            return ServerRoomCode::decode(&ticket).map(FoundRoom::OnServer);
        }
        let tunnel = P2pTunnelGuest::connect(&ticket, network, P2P_CONNECT_TIMEOUT).map_err(|e| format!("{e:#}"))?;
        Ok(FoundRoom::Tunnel(ticket, tunnel))
    };
    let spawned = std::thread::Builder::new().name("poz2-p2p-dial".into()).spawn(move || {
        let _ = tx.send(dial());
    });
    match spawned {
        Ok(_) => {
            online.p2p_rejoin_token = rejoin_token;
            online.pending_guest = Some(Pending::new(rx));
            online.p2p_status = format!("Reaching room {} (no port forwarding needed)...", short_code(&code));
        }
        Err(err) => online.p2p_status = format!("Could not dial: {err}"),
    }
}

/// *Paste & Join*: join whatever invitation is on the clipboard, a room code or a LAN
/// `ip:port`. Without one, a code already in the address field will do.
pub fn paste_and_join(online: &mut OnlineState, lobby: &mut LobbyState, clipboard: impl FnOnce() -> Option<String>) {
    let pasted = clipboard().map(|t| t.trim().to_string()).unwrap_or_default();
    if meant_as_code(&pasted) {
        lobby.join_addr = pasted;
        join_p2p(online, lobby, || None);
    } else if pasted.parse::<std::net::SocketAddr>().is_ok() {
        lobby.join_addr = pasted;
        lobby.editing_join_addr = false;
        join_match(lobby, None);
        online.joining = matches!(lobby.net, NetMode::Client { .. });
        online.p2p_status.clone_from(&lobby.status_text);
    } else if meant_as_code(&lobby.join_addr) {
        join_p2p(online, lobby, || None);
    } else {
        online.p2p_status = "No room code on the clipboard: copy your friend's code, then Paste & Join.".into();
    }
}


/// The listed lobby a public host takes: open, on this build and still empty, so its first
/// player is its host. The wanted size and the nearest server win.
fn empty_public_lobby(rows: &[BrowserRow], size: TeamSize) -> Option<&BrowserRow> {
    rows.iter()
        .filter(|r| r.compatible() && r.listing.joinable() && r.listing.filled == 0)
        .min_by_key(|r| (r.listing.team_size() != Some(size), r.ping_ms))
}

/// The server list is in: host on an empty listed lobby, or on this machine.
fn host_public_match(online: &mut OnlineState, lobby: &mut LobbyState) {
    online.public_host_wanted = false;
    if let Some(row) = empty_public_lobby(&online.rows, lobby.ranked.size).cloned() {
        lobby.ranked.server_addr = session_addr_on(&row.matchmaker, row.listing.port);
        if let Some(size) = row.listing.team_size() {
            lobby.ranked.size = size;
        }
        lobby.request_server_connect();
        // The first seat of the room makes its host; from the stands nobody hosts.
        if let Some(request) = &mut lobby.pending_server_session {
            request.spectator = false;
            request.room_id = Some(row.listing.room_id.clone());
        }
        online.host_status = format!("Hosting {} on {}, listed for everyone.", row.listing.mode, row.server_name);
    } else if matches!(lobby.net, NetMode::Host(_)) {
        // The guests of the lobby hosted here could not come along to a room on this machine.
        lobby.ranked.status = format!("Could not find a free room on a server. {}", online.browser_status);
    } else {
        lobby.request_self_host_server();
        online.list_self_host = true;
        online.host_status = "Hosting on this machine (ports 7777 and 7778). Players find it at your address; \
            from outside your network use a private room code."
            .into();
    }
}

/// List a public match this machine hosts, for as long as it runs.
pub(crate) fn list_self_hosted_match(
    mut online: ResMut<OnlineState>,
    lobby: Res<LobbyState>,
    bridge: Res<crate::SessionPeerBridge>,
) {
    if !online.list_self_host {
        return;
    }
    if !bridge.is_attached() {
        // Still opening while the request waits; afterwards the match is over or never came up.
        if lobby.pending_server_session.is_none() {
            online.list_self_host = false;
            online.self_listing = None;
        }
        return;
    }
    if online.self_listing.is_some() {
        return;
    }
    let watch = bridge.peer.as_ref().and_then(|peer| {
        let peer = peer.lock().unwrap_or_else(|poison| poison.into_inner());
        peer.hosted().map(|server| server.watch())
    });
    let Some(watch) = watch else { return };
    let cfg = MatchmakerConfig {
        server_name: format!("{}'s machine", lobby.player_name),
        custom_title: format!("{}'s match", lobby.player_name),
        ..MatchmakerConfig::default()
    };
    match MatchmakerServer::bind(&format!("0.0.0.0:{}", watch.port().saturating_add(1)), cfg) {
        Ok(listing) => {
            listing.set_custom_sessions(vec![watch]);
            online.self_listing = Some(listing);
        }
        Err(err) => {
            online.list_self_host = false;
            online.host_status = format!("Your match runs, but it could not be listed: {err:#}");
        }
    }
}

/// Finish background room work.
pub fn poll_p2p(online: &mut OnlineState, lobby: &mut LobbyState) {
    // *Rejoin* on a room code: the tunnel first, then the seat behind it.
    if let Some(saved) = lobby.pending_room_rejoin.take() {
        online.p2p_rejoin_token = Some(saved.rejoin_token);
        join_p2p(online, lobby, || None);
        lobby.status_text.clone_from(&online.p2p_status);
    }
    if let Some(rx) = &online.pending_host {
        match rx.try_recv() {
            Ok(Ok(tunnel)) => {
                let code = tunnel.room_code();
                online.p2p_status = if tunnel.has_relay() {
                    "Online room open. Share the room code: friends join with no port forwarding.".into()
                } else {
                    "Room open without a relay (offline?): the code works on this network only.".into()
                };
                lobby.status_text = format!("Hosting online room {}.", short_code(&code));
                online.room_code = Some(code.clone());
                online.room_ticket = Some(code);
                online.reveal_room = true;
                online.p2p_host = Some(tunnel);
                online.pending_host = None;
            }
            Ok(Err(err)) => {
                online.p2p_status = format!("Could not open the online room: {err}");
                online.pending_host = None;
            }
            Err(TryRecvError::Disconnected) => online.pending_host = None,
            Err(TryRecvError::Empty) => {}
        }
    }
    // In a match or in a room by now: what is found too late pulls the player out of neither.
    let settled = online.joining_found_match() || lobby.session_view.is_some() || lobby.pending_launch.is_some() || !lobby.open;
    if let Some(rx) = &online.pending_guest {
        match rx.try_recv() {
            Ok(_) if settled => online.stop_dialing_room(),
            Ok(Ok(FoundRoom::OnServer(room))) => {
                online.pending_guest = None;
                online.p2p_rejoin_token = None;
                online.stop_looking_for_a_host();
                online.switch.joined_elsewhere();
                online.p2p_status.clear();
                online.host_status = "Joining your friend's room on its server...".into();
                online.joining_by_code = true;
                request_session(lobby, room.addr, None, false, Some(poz2_net::room_id_of(room.session_id)));
            }
            Ok(Ok(FoundRoom::Tunnel(ticket, tunnel))) => {
                online.pending_guest = None;
                let code = lobby.join_addr.clone();
                lobby.join_addr = tunnel.local_addr().to_string();
                join_match(lobby, online.p2p_rejoin_token.take());
                lobby.join_addr = code;
                if matches!(lobby.net, NetMode::Client { .. }) {
                    // The tunnel stands; whether the host lets this player in is not said yet.
                    lobby.joined_room = Some(ticket);
                    online.joining = true;
                    online.p2p_status = "Room reached. Waiting for the host to let you in...".into();
                    lobby.status_text.clone_from(&online.p2p_status);
                    online.p2p_guest = Some(tunnel);
                } else {
                    online.refuse(format!("The room answered, but the lobby cannot be joined: {}", lobby.status_text));
                }
            }
            Ok(Err(err)) => {
                online.pending_guest = None;
                online.refuse(format!("Could not reach the room: {err}"));
                lobby.status_text.clone_from(&online.p2p_status);
                lobby.join_refusal = Some(err);
            }
            Err(TryRecvError::Disconnected) => online.pending_guest = None,
            Err(TryRecvError::Empty) => {}
        }
    }
    if online.joining {
        match &lobby.net {
            NetMode::Client { client, .. } if client.has_joined() => {
                online.joining = false;
                online.p2p_status = "The host let you in.".into();
            }
            NetMode::Client { .. } => {}
            _ => {
                let why = lobby.join_refusal.clone().unwrap_or_else(|| lobby.status_text.clone());
                online.refuse(format!("Could not join: {why}"));
            }
        }
    }
    drive_lease(online, lobby);
    if let Some(host) = &online.p2p_host
        && online.room_code.is_some()
        && online.p2p_status.starts_with("Online room open")
    {
        let n = host.stats().connections;
        if n > 0 {
            online.p2p_status = format!("Online room open: {n} player(s) joined through the tunnel.");
        }
    }
}

// ---------------------------------------------------------------------------------------
// Browser
// ---------------------------------------------------------------------------------------

/// The community directory source: `POZ2_SERVER_DIRECTORY`, else `server.json`'s
/// `"directory"`. Nothing by default.
pub fn default_directory_source() -> Option<String> {
    std::env::var(DIRECTORY_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let dir = poz2_vfs::paths::exe_dir()?;
            let (_, cfg) = crate::startup::load_server_json(&dir)?;
            cfg.ok()?.directory.filter(|s| !s.trim().is_empty())
        })
}

/// Read a directory from a URL or a local file.
pub fn load_directory(source: &str) -> Result<CommunityDirectory, String> {
    let text = if source.starts_with("https://") || source.starts_with("http://") {
        crate::updater::fetch_text(source, 512 * 1024)?
    } else {
        std::fs::read_to_string(source).map_err(|e| format!("{source}: {e}"))?
    };
    CommunityDirectory::parse(&text).map_err(|e| format!("{source}: {e:#}"))
}

/// The servers a refresh asks: the directory's, then the one in the address box.
pub fn browse_targets(directory: &CommunityDirectory, current_server: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = directory
        .servers
        .iter()
        .map(|s| (s.name.clone(), s.matchmaker_addr()))
        .collect();
    let current = current_server.trim();
    if !current.is_empty() {
        let mm = matchmaker_addr_for(current);
        if !out.iter().any(|(_, a)| a.eq_ignore_ascii_case(&mm)) {
            out.push(("Current server".into(), mm));
        }
    }
    out
}

/// Ask every target for its matches (blocking; run it on a thread).
pub fn run_browse(targets: Vec<(String, String)>, directory_error: Option<String>) -> BrowseResult {
    let mut result = BrowseResult { asked: targets.len(), ..BrowseResult::default() };
    if let Some(err) = directory_error {
        result.failed.push(("Community directory".into(), err));
    }
    let handles: Vec<_> = targets
        .into_iter()
        .map(|(name, addr)| {
            std::thread::spawn(move || {
                let answer = poz2_net::query_matches(&addr, QUERY_TIMEOUT);
                (name, addr, answer)
            })
        })
        .collect();
    for handle in handles {
        let Ok((name, addr, answer)) = handle.join() else { continue };
        match answer {
            Ok((info, matches, ping_ms)) => {
                if !info.queue_pulse.is_empty() {
                    result.pulses.push((addr.clone(), info.queue_pulse.clone()));
                }
                let server_name = if info.name.trim().is_empty() { name.clone() } else { info.name.clone() };
                result.rows.extend(matches.into_iter().map(|listing| BrowserRow {
                    server_name: server_name.clone(),
                    matchmaker: addr.clone(),
                    ping_ms,
                    listing,
                }));
            }
            Err(err) => result.failed.push((name, format!("{err:#}"))),
        }
    }
    result
}

/// Start a refresh in the background.
pub fn refresh_browser(online: &mut OnlineState, lobby: &LobbyState) {
    if online.pending_browse.is_some() {
        return;
    }
    if online.directory_source.is_none() {
        online.directory_source = default_directory_source();
    }
    let source = online.directory_source.clone();
    let current = lobby.ranked.server_addr.clone();
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("poz2-browse".into()).spawn(move || {
        let (directory, error) = match source.as_deref() {
            Some(src) => match load_directory(src) {
                Ok(dir) => (dir, None),
                Err(err) => (CommunityDirectory::default(), Some(err)),
            },
            None => (CommunityDirectory::default(), None),
        };
        let servers = directory
            .servers
            .iter()
            .map(|s| KnownServer { name: s.name.clone(), region: s.region.clone(), matchmaker: s.matchmaker_addr() })
            .collect();
        let _ = tx.send(BrowseResult { servers, ..run_browse(browse_targets(&directory, &current), error) });
    });
    if spawned.is_ok() {
        online.pending_browse = Some(Pending::new(rx));
        online.browsed_at = Some(Instant::now());
        // A live refresh of a list on screen leaves its status line alone.
        if online.rows.is_empty() {
            online.browser_status = "Asking servers for their matches...".into();
        }
    }
}

/// How often an open browser asks again, so its player counts stay live.
const LIVE_REFRESH: Duration = Duration::from_secs(8);

fn poll_browser(online: &mut OnlineState, lobby: &mut LobbyState) {
    if online.pending_browse.is_none() {
        if online.public_host_wanted {
            host_public_match(online, lobby);
        } else if (online.browser_open || online.social.open == Some(Sheet::Watch))
            && online.browsed_at.is_some_and(|at| at.elapsed() >= LIVE_REFRESH)
        {
            refresh_browser(online, lobby);
        }
    }
    let Some(rx) = &online.pending_browse else { return };
    match rx.try_recv() {
        Ok(result) => {
            online.pending_browse = None;
            online.rows = result.rows;
            online.servers = result.servers;
            // Until the matchmaker connection brings live counts, the list's will do.
            let asked = result.pulses.into_iter().find(|(addr, _)| addr.eq_ignore_ascii_case(&online.matchmaker));
            if let Some((_, counts)) = asked.filter(|_| online.queue_pulse.is_empty()) {
                online.queue_pulse = counts;
            }
            let answered = result.asked.saturating_sub(result.failed.iter().filter(|(n, _)| n != "Community directory").count());
            online.browser_status = if result.asked == 0 {
                "No servers to ask: set a server address, or a community directory (POZ2_SERVER_DIRECTORY).".into()
            } else {
                let found = match online.rows.len() {
                    0 => "No matches".to_string(),
                    1 => "1 match".to_string(),
                    n => format!("{n} matches"),
                };
                let servers = if result.asked == 1 { "server" } else { "servers" };
                let mut line = format!("{found} from {answered} of {} {servers}.", result.asked);
                if let Some((name, err)) = result.failed.first() {
                    line.push_str(&format!(" {name}: {err}"));
                }
                line
            };
        }
        Err(TryRecvError::Disconnected) => online.pending_browse = None,
        Err(TryRecvError::Empty) => {}
    }
}

/// Join the `index`th visible browser row through the lobby's dedicated-server path.
pub fn join_listing(online: &mut OnlineState, lobby: &mut LobbyState, index: usize) -> bool {
    let Some(row) = online.visible_rows(&lobby.catalog).get(index).map(|r| (*r).clone()) else {
        return false;
    };
    if !row.compatible() {
        online.browser_status = format!(
            "{} runs {}; you run {}. Update first.",
            row.server_name,
            poz2_version::display_wire(&row.listing.version),
            poz2_version::display_wire(&poz2_version::wire_version())
        );
        return false;
    }
    if !row.listing.joinable() {
        online.browser_status = format!("That match is {}.", row.listing.status.label());
        return false;
    }
    lobby.ranked.server_addr = session_addr_on(&row.matchmaker, row.listing.port);
    if let Some(size) = row.listing.team_size()
        && TeamSize::ALL.contains(&size)
    {
        lobby.ranked.size = size;
    }
    let ok = lobby.request_server_connect();
    if let Some(request) = lobby.pending_server_session.as_mut().filter(|_| ok) {
        request.room_id = Some(row.listing.room_id.clone());
    }
    if ok {
        online.stop_looking_for_a_host();
        online.stop_dialing_room();
        online.switch.joined_elsewhere();
        online.joining_by_code = false;
        online.browser_open = false;
        online.browser_status = format!("Joining {} on {}...", row.listing.title, row.server_name);
        online.host_status.clone_from(&online.browser_status);
    }
    ok
}

// ---------------------------------------------------------------------------------------
// Automatch
// ---------------------------------------------------------------------------------------

/// Connect the automatch panel to the matchmaker beside the address box's server. A party
/// lives on its connection, so nothing moves that while there is one.
pub fn ensure_matchmaker(online: &mut OnlineState, lobby: &mut LobbyState) {
    online.quiet_dial = false;
    lobby.fill_empty_server_addr();
    let party = online.social.party.is_some() || online.social.friends.is_joining();
    if party && online.am_client.as_ref().is_some_and(|c| c.is_connected()) {
        prove_identity(online, lobby);
        return;
    }
    let wanted = matchmaker_addr_for(&lobby.ranked.server_addr);
    if online.am_client.as_ref().is_some_and(|c| c.is_connected() && c.addr() == wanted) {
        prove_identity(online, lobby);
        return;
    }
    if online.pending_mm.is_some() && online.matchmaker == wanted {
        return;
    }
    online.am_client = None;
    online.auth = PlayerAuth::default();
    online.social.friends.forget();
    online.devices.hung_up();
    forget_sent_cards(online);
    online.am_ping_ms = None;
    online.am_ping_sent = None;
    online.matchmaker = wanted.clone();
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("poz2-mm-dial".into()).spawn(move || {
        let _ = tx.send(DirectoryClient::connect(&normalize_matchmaker_addr(&wanted), QUERY_TIMEOUT).map_err(|e| format!("{e:#}")));
    });
    if spawned.is_ok() {
        online.pending_mm = Some(Pending::new(rx));
    }
}

/// Friends are on the server this player is connected to, wherever the address box points by now.
/// Connect to the one beside it only without any.
pub(crate) fn keep_matchmaker(online: &mut OnlineState, lobby: &mut LobbyState) {
    if online.am_client.as_ref().is_some_and(|c| c.is_connected()) {
        online.quiet_dial = false;
        prove_identity(online, lobby);
    } else {
        ensure_matchmaker(online, lobby);
    }
}

/// Connect in the background, for the friends list and invitations. A server that does not
/// answer is not worth a word: the player has not asked for one.
pub(crate) fn connect_quietly(online: &mut OnlineState, lobby: &mut LobbyState) {
    if online.am_client.is_none() && online.pending_mm.is_none() {
        ensure_matchmaker(online, lobby);
        online.quiet_dial = true;
    }
}

/// Prove the player's name to the connected matchmaker, if it asked and does not know it yet.
fn prove_identity(online: &mut OnlineState, lobby: &LobbyState) {
    let client = online.am_client.as_ref().filter(|c| c.is_connected());
    if let (Some(client), Some(key)) = (client, &lobby.identity) {
        online.auth.prove(client, key, &lobby.player_name);
    }
}

/// Send `msg`, as soon as there is a connection and it may go out.
pub(crate) fn send_mm(online: &mut OnlineState, msg: DirectoryMsg) {
    if is_social(&msg) {
        online.social.friends.asked(&msg);
    }
    match &online.am_client {
        Some(client) if client.is_connected() => {
            let Some(msg) = online.auth.hold(msg) else { return };
            if let Err(err) = client.send(msg) {
                online.am_status = format!("Matchmaker: {err:#}");
            }
        }
        _ => online.outbox.push(msg),
    }
}

/// Ask for the player's own card, which has their CoH2 rank.
pub(crate) fn ask_own_card(online: &mut OnlineState, lobby: &LobbyState) {
    online.cards_asked.push_back(CardAsked::Own);
    let (name, mode) = (lobby.player_name.clone(), online.am_mode);
    let faction = Some(online.faction().to_string());
    send_mm(online, DirectoryMsg::GetPlayerCard { name, mode, faction });
}

/// Open the card of the player in `row` with what the row says. The server and the community
/// site fill in the rest.
pub(crate) fn look_up_card(online: &mut OnlineState, lobby: &LobbyState, row: &LadderStanding) {
    online.found_card = Some(PlayerCardView::from_standing(row));
    ask_about(online, lobby, &row.name, row.mode, &row.faction);
}

/// Ask who has `name`, which several players do.
pub(super) fn ask_namesakes(online: &mut OnlineState, name: &str) {
    online.cards_asked.push_back(CardAsked::Namesakes { name: name.to_string() });
    send_mm(online, DirectoryMsg::GetPlayerCard { name: name.to_string(), mode: online.am_mode, faction: None });
}

/// Bring what is known about the player called `name` up to date.
pub(crate) fn ask_about(online: &mut OnlineState, lobby: &LobbyState, name: &str, mode: TeamSize, faction: &str) {
    online.site.refresh(name, lobby);
    if online.am_client.is_none() && online.pending_mm.is_none() {
        return;
    }
    online.cards_asked.push_back(CardAsked::Of { name: name.to_string(), faction: faction.to_string() });
    let faction = Some(faction.to_string()).filter(|f| !f.is_empty());
    send_mm(online, DirectoryMsg::GetPlayerCard { name: name.to_string(), mode, faction });
    let limit = crate::site_ladder::CAREER_MATCHES;
    send_mm(online, DirectoryMsg::MatchHistory { name: Some(name.to_string()), mode: None, limit });
}

/// The connection is gone: what was asked on it gets no answer, what waits to be sent does.
fn forget_sent_cards(online: &mut OnlineState) {
    let waiting = online.outbox.iter().filter(|m| matches!(m, DirectoryMsg::GetPlayerCard { .. })).count();
    let sent = online.cards_asked.len().saturating_sub(waiting);
    online.cards_asked.drain(..sent);
}

fn card_arrived(online: &mut OnlineState, lobby: &LobbyState, card: Option<PlayerCard>) {
    match online.cards_asked.pop_front() {
        Some(CardAsked::Own) => online.my_card = card,
        // Of a player the server has no card of, what is shown already stays.
        Some(CardAsked::Of { name, faction }) => {
            // Of several players of a bare name the server sends the first: nobody knows whether
            // the open card is that one's.
            let meant = card.filter(|card| card.namesakes.len() < 2 || poz2_net::split_tag(&name).is_some());
            online.card_news = meant.map(|card| PlayerCardView { faction, ..PlayerCardView::from_card(&card) });
        }
        Some(CardAsked::Namesakes { name }) => friends_ui::namesakes_arrived(online, lobby, &name, card.as_ref()),
        None => {}
    }
}

/// Open the community site's page that links a Steam account to this player's key. Returns
/// what to tell the player.
pub(super) fn link_steam(lobby: &LobbyState, origin: Option<&str>, open: impl FnOnce(&str) -> std::io::Result<()>) -> String {
    let Some(player) = &lobby.identity else {
        return "This computer could not keep a player key, so there is nothing to link.".into();
    };
    let Some(origin) = origin else {
        return "No community site is set up: update.json beside the game names it.".into();
    };
    // Signed anew for every press: the site does not take an old signature.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    match open(&crate::bug_report::steam_link_url(origin, player, &lobby.player_name, now)) {
        Ok(()) => "The link page is open in your browser. Sign in there; the game notices by itself.".into(),
        Err(err) => format!("No browser opened ({err})."),
    }
}

/// Ask for the board of the panel's queue and army, and the player's own rows.
pub fn request_ladder(online: &mut OnlineState, lobby: &mut LobbyState) {
    ensure_matchmaker(online, lobby);
    let mode = online.am_mode;
    let faction = Some(online.faction().to_string());
    send_mm(online, DirectoryMsg::Leaderboard { mode, faction, limit: LEADER_ROWS as u32 });
    send_mm(online, DirectoryMsg::Standings { name: lobby.player_name.clone() });
    ask_own_card(online, lobby);
    let origin = online.site.origin();
    online.site.army_board.ask(origin.as_deref(), mode, Some(online.faction()), "", LEADER_ROWS);
    online.site.ask_own(lobby);
}

/// *Find Match*.
pub fn find_match(online: &mut OnlineState, lobby: &mut LobbyState) {
    if let Some(why) = lobby.stats_hash_pending() {
        online.am_status = why.into();
        return;
    }
    ensure_matchmaker(online, lobby);
    send_mm(online, DirectoryMsg::search_with(wanted_search(online, lobby), online.search_options()));
    online.am_since = Some(Instant::now());
    search_begins(online);
    online.am_status = format!("Searching: {}...", online.search_terms().join(" \u{b7} "));
}

/// What the War Room is set to, as the matchmaker takes it.
pub(crate) fn wanted_search(online: &OnlineState, lobby: &LobbyState) -> AutomatchSearch {
    let armies = online.armies();
    AutomatchSearch {
        request: AutomatchRequest {
            name: lobby.player_name.clone(),
            mode: online.am_mode,
            faction: online.faction().to_string(),
            vetoes: online.vetoes_of(online.am_mode).to_vec(),
            client_version: poz2_version::wire_version(),
            stats_hash: lobby.stats_hash.clone(),
            pubkey_hex: lobby.player_key(),
            vs_ai: online.am_vs_ai,
            ai_difficulty: online.am_ai_levels.stand_in(),
            ..Default::default()
        },
        extra_modes: online.modes().into_iter().filter(|mode| *mode != online.am_mode).collect(),
        // One army is said by the request alone, which every server understands.
        side_factions: if armies.len() > 1 { armies.iter().map(|a| a.to_string()).collect() } else { Vec::new() },
        also_vs_ai: online.am_also_ai.then(|| online.am_ai_levels.stand_in()),
        allied_pool: if online.side_on(Side::Allies) { online.pool_codes(Side::Allies) } else { Vec::new() },
        axis_pool: if online.side_on(Side::Axis) { online.pool_codes(Side::Axis) } else { Vec::new() },
    }
}

pub(crate) fn other_side(side: Side) -> Side {
    if side == Side::Allies { Side::Axis } else { Side::Allies }
}

/// `Soviet`, `Random Axis (2)`: a side with one army by its name, one with more by how many.
fn armies_in_short(codes: &[String]) -> Vec<&'static str> {
    let of = |side: Side| codes.iter().filter(move |code| Side::of(code) == side);
    let first = codes.first().map_or(Side::Allies, |code| Side::of(code));
    let sides = [first, other_side(first)].into_iter().filter(|side| of(*side).next().is_some());
    let name = |side: Side| match (side, of(side).count()) {
        (Side::Allies, 2) => "Random Allies (2)",
        (Side::Allies, 3) => "Random Allies (3)",
        (Side::Axis, 2) => "Random Axis (2)",
        _ => of(side).next().map_or("", |code| faction_label(code)),
    };
    sides.map(name).collect()
}

/// The player starts a search of the kind the panel is set to.
pub(crate) fn search_begins(online: &mut OnlineState) {
    let options = online.search_options();
    online.searching_vs_ai = online.am_vs_ai;
    online.searching_for = SearchStatus {
        active_modes: online.modes(),
        active_factions: online.ticked_codes(),
        vs_ai: online.wants_ai().then(|| online.am_ai_levels.stand_in()),
        ai_brackets: options.ai_brackets,
        ai_level_mask: options.ai_level_mask,
    };
    online.am_notice = None;
    online.requeue_expected = false;
    online.found_lost_at = None;
}

/// *Cancel Search*.
pub fn cancel_match(online: &mut OnlineState) {
    online.outbox.retain(|m| !starts_search(m));
    online.auth.drop_search();
    online.am_notice = None;
    online.requeue_expected = false;
    // Also before the server confirmed the search: it may have queued us already.
    if online.am_client.is_some() {
        // Only the leader stops a party's search. A member steps back from it instead.
        let member = online.social.party.as_ref().is_some_and(|p| !p.is_leader());
        send_mm(online, if member { DirectoryMsg::PartyReady { ready: false } } else { DirectoryMsg::CancelAutomatch });
    }
    online.stop_search();
    online.am_status = "Search cancelled.".into();
}

/// Strike a map from the queue looked at, or take it back: at most three of each queue.
pub fn toggle_veto(online: &mut OnlineState, map: &str) {
    let mode = online.veto_tab;
    let struck = online.am_vetoes.entry(mode).or_default();
    if let Some(i) = struck.iter().position(|v| v == map) {
        struck.remove(i);
    } else if struck.len() < poz2_net::MAX_VETOES_PER_PLAYER {
        struck.push(map.to_string());
    } else {
        online.tell(format!("At most {} vetoes in {}: clear one first.", poz2_net::MAX_VETOES_PER_PLAYER, mode.label()));
    }
}

/// Handle one matchmaker message.
pub fn apply_mm_message(online: &mut OnlineState, lobby: &mut LobbyState, msg: DirectoryMsg) {
    let Some(msg) = super::devices::apply_message(online, lobby, msg) else { return };
    match msg {
        // A confirmation that crossed a Cancel on the way starts nothing.
        DirectoryMsg::Queued(_) if online.am_since.is_none() && !online.requeue_expected => {}
        DirectoryMsg::Queued(status) => {
            online.am_since.get_or_insert_with(Instant::now);
            online.requeue_expected = false;
            online.am_status = format!("{} in queue  |  within {:.0} Elo of yours", status.queued, status.search_range);
            online.queue = Some(status);
        }
        DirectoryMsg::Searching(status) if online.searching() => {
            online.searching_vs_ai = status.vs_ai.is_some() && online.am_vs_ai;
            online.searching_for = status;
        }
        DirectoryMsg::Searching(_) => {}
        DirectoryMsg::QueuePulse(counts) => online.queue_pulse = counts,
        // Only ever answers our own Cancel, which stopped the search already.
        DirectoryMsg::QueueLeft => {}
        DirectoryMsg::Pong { seq } => {
            if let Some((_, sent)) = online.am_ping_sent.filter(|(s, _)| *s == seq) {
                online.am_ping_ms = Some(sent.elapsed().as_millis() as u32);
            }
        }
        DirectoryMsg::AuthChallenge { nonce_hex } => {
            online.auth.challenged(nonce_hex);
            prove_identity(online, lobby);
        }
        DirectoryMsg::AuthResult { ok, verified, steam_linked, global_elo, message, .. } => {
            online.auth.finished(if ok {
                AuthState::Verified { steam_linked, global_elo }
            } else {
                AuthState::Failed(message)
            });
            ask_own_card(online, lobby);
            // Only a proven key has friends; everybody else would be refused.
            friends_ui::signed_in(online, verified);
        }
        DirectoryMsg::PlayerCard(card) => card_arrived(online, lobby, card),
        DirectoryMsg::MatchAborted { reason, dodgers, priority_requeue, room_id } => {
            match_called_off(online, lobby, &reason, &dodgers, priority_requeue, &room_id);
        }
        DirectoryMsg::MatchFound { mode, map, port, team, roster, room_id, rated, .. } => {
            online.stop_search();
            online.stop_dialing_room();
            online.joining_by_code = false;
            online.am_notice = None;
            online.requeue_expected = false;
            online.match_found = true;
            online.called_to_match = true;
            // The match's room is part of the menu.
            lobby.open = true;
            // The session keeps the army this seat was matched with, so the loadout is that army's.
            let side = &roster[usize::from(team.min(1))];
            let me = side.iter().find(|(name, _)| name.eq_ignore_ascii_case(&lobby.player_name));
            let army = me.map_or(online.faction().to_string(), |(_, army)| army.clone());
            super::session_room::field_army(lobby, &army);
            // The match's lobby stands where the player was browsing.
            online.automatch_open = false;
            online.veto_modal_open = false;
            online.browser_open = false;
            // Names only: the enemy's armies show on the loading screen.
            let foes: Vec<&str> = roster[usize::from(1 - team.min(1))].iter().map(|(name, _)| name.as_str()).collect();
            // The address box keeps the server: its next matchmaker is not beside this session.
            let addr = session_addr_on(&online.matchmaker, port);
            let found = FoundMatch { addr: addr.clone(), room_id: room_id.clone(), rated, seated: false };
            online.found_session = Some(found);
            online.found_lost_at = None;
            request_session(lobby, addr, Some(mode), false, Some(room_id));
            online.social.open = None;
            online.am_status = format!(
                "Match found! {} on {} against {}. Joining...",
                mode.label(),
                map_name(&lobby.catalog, &map),
                if foes.is_empty() { "the AI".into() } else { foes.join(", ") }
            );
            lobby.status_text.clone_from(&online.am_status);
            online.host_status.clone_from(&online.am_status);
        }
        DirectoryMsg::LeaderboardRows { mode, faction: Some(faction), rows } => {
            if mode == online.am_mode && faction == online.faction() {
                online.leaderboard = rows;
            }
        }
        DirectoryMsg::StandingsRows { name, rows } => {
            if name.eq_ignore_ascii_case(&lobby.player_name) {
                online.standings = rows;
            }
        }
        DirectoryMsg::LadderUpdate(changes) => {
            if let Some(mine) = changes.into_iter().find(|c| c.name.eq_ignore_ascii_case(&lobby.player_name)) {
                online.am_status = ladder_change_text(&mine);
                online.last_change = Some(mine);
            }
            let name = lobby.player_name.clone();
            send_mm(online, DirectoryMsg::Standings { name });
            let (mode, faction) = (online.am_mode, Some(online.faction().to_string()));
            send_mm(online, DirectoryMsg::Leaderboard { mode, faction, limit: LEADER_ROWS as u32 });
            ask_own_card(online, lobby);
            party_and_ladder::results_changed(online);
        }
        // A friend who is offline is no reason to stop looking for a match.
        DirectoryMsg::Error { message }
            if online.social.friends.is_answer(
                &message,
                online.queue.is_some(),
                online.searching() && online.queue.is_none(),
            ) =>
        {
            friends_ui::refused(online, message);
        }
        // The search is sent again once the connection is back.
        DirectoryMsg::Error { message } if online.social.friends.is_list_refusal(&message) => {}
        DirectoryMsg::Error { message } => {
            // What a member of a searching party may not do does not end the party's search.
            if !online.social.party.as_ref().is_some_and(|p| p.queued) {
                online.stop_search();
            }
            online.am_status = format!("Matchmaker: {message}");
            online.social.party_status = message;
        }
        other => party_and_ladder::apply_message(online, &lobby.catalog, other),
    }
}

/// The match the queue found for the player.
#[derive(Debug, Clone, PartialEq)]
struct FoundMatch {
    addr: String,
    /// Every room of a server can have the same address.
    room_id: String,
    rated: bool,
    /// The room has let the player in.
    seated: bool,
}

impl FoundMatch {
    fn is_meant_by(&self, request: &super::ServerSessionRequest) -> bool {
        request.addr == self.addr && request.room_id.as_ref() == Some(&self.room_id)
    }
}

/// Forget the match the queue found once it is neither on the way nor in its room: the player
/// left it, could not get in, went somewhere else, or it has begun.
fn track_found_match(online: &mut OnlineState, lobby: &mut LobbyState, bridge: Option<&crate::SessionPeerBridge>) {
    let Some(found) = &mut online.found_session else { return };
    let going_there = lobby.pending_server_session.as_ref().map(|request| found.is_meant_by(request));
    if going_there.unwrap_or_else(|| bridge.is_some_and(crate::SessionPeerBridge::in_automatch_room)) {
        found.seated |= going_there.is_none() && bridge.is_some_and(crate::SessionPeerBridge::has_seat);
        return;
    }
    let Some(found) = online.found_session.take() else { return };
    if going_there.is_some() {
        return;
    }
    // Without a line of the match's own, the one attached is to the room the player was in before.
    let closed = bridge.is_none_or(|bridge| !bridge.is_attached());
    if closed {
        online.found_lost_at = Some(Instant::now());
    }
    // A line that failed says why; a player who gave up on it themselves needs no telling.
    let failed = Some(&lobby.ranked.status).filter(|status| status.starts_with("Could not")).cloned();
    let refused = || bridge.filter(|_| closed)?.status.strip_prefix("Disconnected: ").map(str::to_string);
    if !found.seated && let Some(why) = failed.or_else(refused) {
        found_match_unreachable(online, lobby, found.room_id, &why);
    }
}

/// The room of the found match could not be reached or did not let the player in. They are back in
/// the War Room with the reason in front of them, unless they have opened something else meanwhile;
/// what the server makes of it follows ([`match_called_off`]).
fn found_match_unreachable(online: &mut OnlineState, lobby: &mut LobbyState, room_id: String, why: &str) {
    let notice = format!("Could not join your match. {why}");
    online.am_notice = Some((notice.clone(), false));
    online.am_status = "Find a match when you are ready.".into();
    online.host_status.clone_from(&notice);
    if just_lost_found_match(online, lobby) {
        lobby.status_text.clone_from(&notice);
        online.automatch_open = true;
    } else {
        online.social.friends.say(notice.clone(), false);
    }
    online.unreachable = Some((room_id, notice));
    online.found_lost_at = None;
}

/// How long after its room closed the news of a called-off match may take. The session hangs up
/// first, and the matchmaker hears of it from the session.
const NEWS_OF_A_LOST_ROOM: Duration = Duration::from_secs(3);

/// The room of the found match closed under the player just now, and they have gone nowhere else.
fn just_lost_found_match(online: &OnlineState, lobby: &LobbyState) -> bool {
    let in_menu = lobby.open && lobby.pending_launch.is_none() && !online.browser_open && online.social.open.is_none();
    let in_no_room =
        lobby.session_view.is_none() && lobby.pending_server_session.is_none() && matches!(lobby.net, NetMode::Offline);
    in_menu && in_no_room && online.found_lost_at.is_some_and(|at| at.elapsed() < NEWS_OF_A_LOST_ROOM)
}

/// The player sits in the room of the match the queue found, or is on the way into it.
fn in_found_match(online: &OnlineState, lobby: &LobbyState) -> bool {
    // The lobby keeps the room's view while the match is played.
    let seated = |view: &super::session_view::SessionView| view.session.is_automatch && view.me.is_some();
    lobby.session_view.as_ref().map_or(online.found_session.is_some(), |view| lobby.open && seated(view))
}

/// The match the player is in, or on the way into, is not the one in room `room_id`: they have been
/// matched again since. A server that does not name the room leaves it open.
fn in_another_match(online: &OnlineState, lobby: &LobbyState, room_id: &str) -> bool {
    let view = lobby.session_view.as_ref().map(|view| poz2_net::room_id_of(view.session.session_id));
    let here = view.or_else(|| Some(online.found_session.as_ref()?.room_id.clone()));
    !room_id.is_empty() && here.is_some_and(|here| here != room_id)
}

/// Somebody left the room of the found match or never came. Whoever waits there leaves it too and
/// gets the panel the search goes on in. The news can also come late, as the leaver's own bill
/// does: a player who is somewhere else by then reads it and keeps the screen, the room and the
/// search they have.
fn match_called_off(
    online: &mut OnlineState,
    lobby: &mut LobbyState,
    reason: &str,
    dodgers: &[String],
    requeue: bool,
    room_id: &str,
) {
    let notice = if requeue {
        format!("Match aborted ({} left) \u{2014} returned to priority queue, 0 Elo lost", dodgers.join(", "))
    } else {
        format!("Match aborted: {reason}")
    };
    // Whoever walked out of the room is no longer there; they are named among the leavers.
    let left = dodgers.iter().any(|name| name.eq_ignore_ascii_case(&lobby.player_name));
    let was_there = !in_another_match(online, lobby, room_id)
        && (in_found_match(online, lobby) || !left && just_lost_found_match(online, lobby));
    online.found_lost_at = None;
    online.requeue_expected = requeue && (was_there || !online.searching());
    // The server waits a minute for its players. One who could not get in has read why at once, and
    // this must not take the reason away.
    let could_not_join = online.unreachable.take_if(|(room, _)| room == room_id);
    let still_read = could_not_join.filter(|(_, why)| online.am_notice.as_ref().is_some_and(|(shown, _)| shown == why));
    online.am_notice = Some((still_read.map_or(notice.clone(), |(_, why)| format!("{why}\n{reason}")), requeue));
    if was_there || !online.searching() {
        online.am_status = if requeue { "Searching again..." } else { "Find a match when you are ready." }.into();
    }
    if !was_there {
        online.social.friends.say(notice, requeue);
        return;
    }
    lobby.status_text.clone_from(&notice);
    online.host_status = notice;
    online.stop_search();
    online.found_session = None;
    lobby.pending_server_session = None;
    online.room_called_off = true;
    online.browser_open = false;
    online.social.open = None;
    online.veto_modal_open = false;
    online.automatch_open = true;
}

/// Ask for the session at `addr`, whatever the address box says: the room `room_id` of that server,
/// or its open lobby.
pub(crate) fn request_session(
    lobby: &mut LobbyState,
    addr: String,
    size: Option<TeamSize>,
    spectator: bool,
    room_id: Option<String>,
) {
    lobby.ranked.status = format!("Connecting to poz2-server at {addr}...");
    lobby.pending_server_session = Some(super::ServerSessionRequest {
        addr,
        self_host: false,
        spectator,
        player_name: lobby.player_name.clone(),
        size: size.unwrap_or(lobby.ranked.size),
        mode: lobby.ranked.mode,
        data_dir: None,
        pubkey_hex: lobby.player_key(),
        room_id,
    });
}

/// The map a server speaks of as `stem`, which is empty until the draft has settled on one.
pub(crate) fn map_title(catalog: &[MapCatalogEntry], stem: &str) -> String {
    if stem.is_empty() { "Map not drafted".into() } else { map_name(catalog, stem) }
}

/// Measure the round trip to the matchmaker every few seconds while the panel is of use.
fn ping_matchmaker(online: &mut OnlineState) {
    const EVERY: Duration = Duration::from_secs(4);
    let wanted = online.automatch_open || online.searching() || online.social.open == Some(Sheet::Party);
    let last = online.am_ping_sent;
    if !wanted || last.is_some_and(|(_, at)| at.elapsed() < EVERY) {
        return;
    }
    let Some(client) = online.am_client.as_ref().filter(|c| c.is_connected()) else { return };
    let seq = last.map_or(1, |(seq, _)| seq.wrapping_add(1));
    if client.send(DirectoryMsg::Ping { seq }).is_ok() {
        online.am_ping_sent = Some((seq, Instant::now()));
    }
}

/// The next server of the community directory becomes the automatch server.
fn next_automatch_server(online: &mut OnlineState, lobby: &mut LobbyState) {
    if online.searching() || online.servers.is_empty() {
        return;
    }
    let at = online.servers.iter().position(|s| s.matchmaker.eq_ignore_ascii_case(&online.matchmaker));
    let next = &online.servers[at.map_or(0, |i| (i + 1) % online.servers.len())].matchmaker;
    let (_, port) = poz2_net::directory::split_host_port(next, poz2_net::directory::DEFAULT_SESSION_PORT + 1);
    lobby.ranked.server_addr = session_addr_on(next, port.saturating_sub(1));
    online.leaderboard.clear();
    online.standings.clear();
    request_ladder(online, lobby);
}

pub(super) fn poll_automatch(online: &mut OnlineState, lobby: &mut LobbyState) {
    if let Some(rx) = &online.pending_mm {
        match rx.try_recv() {
            Ok(Ok(client)) => {
                online.pending_mm = None;
                online.auth.connected(lobby.identity.is_some());
                online.am_client = Some(client);
                // The server answers with the counts now and with every change of them.
                online.queue_pulse.clear();
                send_mm(online, DirectoryMsg::QueryQueuePulse);
                for msg in std::mem::take(&mut online.outbox) {
                    send_mm(online, msg);
                }
            }
            // Nobody asked for this connection, so nobody has to hear that there is none.
            Ok(Err(_)) if online.quiet_dial => {
                online.pending_mm = None;
                online.outbox.clear();
                forget_sent_cards(online);
            }
            Ok(Err(err)) => {
                online.pending_mm = None;
                online.outbox.clear();
                forget_sent_cards(online);
                online.stop_search();
                online.am_status = format!(
                    "No matchmaker at {} ({err}). Set the server address in Custom Matches to a poz2-server.",
                    online.matchmaker
                );
                party_and_ladder::link_lost(online, "No server answered.");
            }
            Err(TryRecvError::Disconnected) => online.pending_mm = None,
            Err(TryRecvError::Empty) => {}
        }
    }
    ping_matchmaker(online);
    let messages = online.am_client.as_ref().map(|c| c.poll()).unwrap_or_default();
    for msg in messages {
        apply_mm_message(online, lobby, msg);
    }
    for msg in online.auth.release() {
        send_mm(online, msg);
    }
    if online.am_client.as_ref().is_some_and(|c| !c.is_connected()) {
        online.am_client = None;
        online.auth = PlayerAuth::default();
        online.devices.hung_up();
        online.queue_pulse.clear();
        forget_sent_cards(online);
        online.requeue_expected = false;
        // A server of before the friends lists hangs up when it is asked for one.
        if online.social.friends.hung_up(&online.matchmaker) && online.social.party.is_none() {
            if online.searching() {
                find_match(online, lobby);
            } else {
                ensure_matchmaker(online, lobby);
            }
            return;
        }
        online.social.friends.forget();
        if online.searching() {
            online.stop_search();
            online.am_status = "Lost the matchmaker; search stopped.".into();
        }
        party_and_ladder::link_lost(online, "Lost the connection to the server.");
    }
}

// ---------------------------------------------------------------------------------------
// UI
// ---------------------------------------------------------------------------------------

/// Buttons of the M78 controls.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum M78Button {
    /// Close the room of the match hosted here, or open one.
    HostP2p,
    /// Join the room code or address on the clipboard.
    PasteJoin,
    CopyCode,
    /// How *Host Match* opens the lobby.
    HostAs(HostMode),
    /// Open the lobby as [`Self::HostAs`] says.
    HostMatch,
    OpenBrowser,
    OpenAutomatch,
    CloseBrowser,
    CloseAutomatch,
    /// `0` All, `1..=4` 1v1..4v4.
    BrowserMode(u8),
    BrowserOpenOnly,
    BrowserSearch,
    BrowserRefresh,
    BrowserJoin(u8),
    AmMode(u8),
    /// A size a party searches for beside its own.
    AmAlso(u8),
    AmFaction(u8),
    /// Show the maps of this size's queue.
    AmVetoTab(u8),
    AmVeto(u8),
    /// Lay the maps over the War Room, and put them away.
    AmOpenVetoes,
    AmCloseVetoes,
    /// Take back every veto of the size looked at.
    AmClearVetoes,
    AmFind,
    AmCancel,
    AmRefresh,
    /// The next server of the community directory.
    AmServer,
    /// Edit the queued army's commanders and bulletins.
    AmLoadout,
    /// Search for matches against other players (`false`), against the AI (`true`), or both.
    AmOpponents(bool),
    /// Search as this side too.
    AmSide(Side),
    /// Show the loadout and ladder of this one of the armies ticked.
    AmKit(u8),
    /// A bracket of five ranks of the AI ([`AiLevels::toggled_bracket`]).
    AmAiBracket(u8),
    /// One rank of the AI, `1..=20` ([`AiLevels::picked`]).
    AmAiRank(u8),
    /// Computers take the seats of the teammates still missing.
    AmLaunchNow,
    LinkSteam,
}

/// Texts the M78 sync writes.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum M78Text {
    RoomCode,
    P2pStatus,
    BrowserStatus,
    BrowserSearch,
    BrowserOpenOnly,
    BrowserCell { row: u8, col: u8 },
    AmStatus,
    AmTimer,
    AmServer,
    /// The name of a commander or bulletin (`0..3`) of the army looked at, and a bulletin's effect.
    AmCommander(u8),
    AmBulletin(u8),
    AmBulletinEffect(u8),
    /// Whose loadout is shown.
    AmArmyTitle,
    /// `Selected: Soviet`, or `Random (2)` with several armies ticked.
    AmSelected(Side),
    /// An army on its [`M78Button::AmKit`], where there is no crest of it.
    AmKitName(u8),
    AmFactionName(u8),
    /// The big `#1` and the line under it.
    AmPosition,
    AmStanding,
    /// `★ Name · Verified`. The standing beside it says the rest.
    AmBadge,
    /// Row by match size, column 0 Allies, 1 Axis, 2 Flex.
    AmPulse { row: u8, col: u8 },
    HostStatus,
    /// `2 / 3 VETOED`, of the size looked at.
    AmVetoTitle,
    /// The same for every size searched for, on the War Room's way to the maps.
    AmVetoSummary,
    AmVetoNote,
    AmVeto(u8),
    /// A map in the list of the party's panel.
    PartyVeto(u8),
    AmRank,
    AmLeader(u8),
    AmAiLevel,
    AmNotice,
    AmIdentity,
    PostgameRank,
}

/// The two modals, and the maps over the second.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum M78Layer {
    Browser,
    Automatch,
    MapVetoes,
}

/// The row to pick the AI's level in, there while the search is to be against the AI.
#[derive(Component)]
pub struct AiLevelRow;

/// The browser's row (hidden when empty).
#[derive(Component, Clone, Copy)]
pub struct M78BrowserRow(pub u8);

/// The post-match rank badge (hidden without a ladder result).
#[derive(Component)]
pub struct M78PostgameBadge;

const BROWSER_COLS: [(&str, f32); 9] = [
    ("Server", 150.0),
    ("Match", 180.0),
    ("Host", 120.0),
    ("Map", 180.0),
    ("Mode", 50.0),
    ("Players", 60.0),
    ("Ping", 62.0),
    ("Build", 114.0),
    ("Status", 80.0),
];

fn text_node(parent: &mut ChildSpawnerCommands<'_>, text: &str, size: f32, color: Color, role: Option<M78Text>, width: Option<f32>) {
    match role {
        Some(role) => widgets::text(parent, text, size, color, width, role),
        None => widgets::text(parent, text, size, color, width, ()),
    }
}

#[allow(clippy::too_many_arguments)]
fn button(
    parent: &mut ChildSpawnerCommands<'_>,
    kind: M78Button,
    label: &str,
    role: Option<M78Text>,
    width: Val,
    height: f32,
    size: f32,
    bg: Color,
    edge: Color,
) {
    match role {
        Some(role) => widgets::button(parent, kind, label, role, width, height, size, bg, edge),
        None => widgets::button(parent, kind, label, (), width, height, size, bg, edge),
    }
}

/// The room code's field: a whole ticket is long and has no spaces, so it breaks anywhere and
/// the field grows with it.
pub(crate) fn spawn_room_code(r: &mut ChildSpawnerCommands<'_>, min_height: f32, size: f32) {
    r.spawn((
        Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            min_height: Val::Px(min_height),
            align_items: AlignItems::Center,
            padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(FIELD_BG),
        BorderColor::all(STEEL_EDGE),
    ))
    .with_children(|field| {
        field.spawn((
            Text::new("No online room"),
            TextFont { font_size: FontSize::Px(size), ..default() },
            TextColor(MUTED),
            TextLayout::linebreak(bevy::text::LineBreak::AnyCharacter),
            Node { max_width: Val::Percent(100.0), ..default() },
            FocusPolicy::Pass,
            Pickable::IGNORE,
            M78Text::RoomCode,
        ));
    });
}

/// The room this lobby is reached by, for its host to read out or copy; it shows while there is
/// one. The buttons have a column of their own, so the code keeps its lines when *Copy* comes.
pub(super) fn spawn_lobby_room_code(col: &mut ChildSpawnerCommands<'_>) {
    const BUTTONS_W: f32 = 96.0;
    let node = Node { display: Display::None, align_items: AlignItems::Stretch, ..row(4.0) };
    col.spawn((LobbyRoomCode, node)).with_children(|r| {
        spawn_room_code(r, 28.0, 13.0);
        let buttons = Node {
            width: Val::Px(BUTTONS_W),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::FlexEnd,
            row_gap: Val::Px(4.0),
            ..default()
        };
        r.spawn(buttons).with_children(|c| {
            let full = Val::Percent(100.0);
            button(c, M78Button::CopyCode, "Copy", None, full, 28.0, 12.0, ROW_BG, BRASS);
            button(c, M78Button::HostP2p, "Close Room", None, full, 28.0, 12.0, STOP_BG, GO_EDGE);
        });
    });
}

/// How a room or a join goes.
pub(super) fn spawn_room_status(col: &mut ChildSpawnerCommands<'_>) {
    text_node(col, "", 12.0, MUTED, Some(M78Text::P2pStatus), None);
}

/// The room code in the Match Lobby.
#[derive(Component)]
pub struct LobbyRoomCode;

/// Straight to a server or a host whose address one knows, and the captains' draft.
fn spawn_direct_rows(m: &mut ChildSpawnerCommands<'_>) {
    use super::{LobbyButton, LobbyTextRole, M41LobbyButton, plain_text, spawn_button, spawn_m41_button};
    let named = |r: &mut ChildSpawnerCommands<'_>, words: &str| widgets::text(r, words, 15.0, BRASS, Some(130.0), Face::Display);
    m.spawn(row(8.0)).with_children(|r| {
        named(r, "DIRECT SERVER");
        super::draft_modal::spawn_server_buttons(r);
        window::grow(r);
        let draft = (M41LobbyButton::OpenDraft, ThemedButton::Tool);
        spawn_m41_button(r, draft, None, "CAPTAINS' DRAFT", Val::Px(160.0), 34.0, 16.0);
    });
    m.spawn(row(8.0)).with_children(|r| {
        named(r, "LAN OR ADDRESS");
        let addr = Some(LobbyTextRole::JoinAddr);
        spawn_button(r, LobbyButton::JoinAddr, "", addr, Val::Px(280.0), 34.0, 16.0, FIELD_BG, STEEL_EDGE);
        let mut tool = |button: LobbyButton, label, width| {
            spawn_button(r, (button, ThemedButton::Tool), label, None, Val::Px(width), 34.0, 16.0, ROW_BG, STEEL_EDGE);
        };
        tool(LobbyButton::Join, "JOIN", 110.0);
        tool(LobbyButton::Host, "HOST ON LAN", 170.0);
        r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() })
            .with_children(|news| plain_text(news, "", 14.0, PAPER, LobbyTextRole::Status));
    });
}

/// Whether *Host Match* keeps the lobby to the AI, lists it for everyone or gives it a room code.
fn spawn_host_toggle(r: &mut ChildSpawnerCommands<'_>) {
    for mode in HostMode::ALL {
        segment(r, M78Button::HostAs(mode), mode.label(), Val::Px(92.0), 40.0, 19.0);
    }
}

/// Whether the choice behind a War Room button is made.
pub(crate) fn chosen(online: &OnlineState, b: M78Button) -> bool {
    match b {
        M78Button::AmMode(i) | M78Button::AmAlso(i) => {
            TeamSize::AUTOMATCH.get(usize::from(i)).is_some_and(|m| online.modes().contains(m))
        }
        M78Button::AmVetoTab(i) => TeamSize::AUTOMATCH.get(usize::from(i)) == Some(&online.veto_tab),
        M78Button::AmOpponents(true) => online.wants_ai(),
        M78Button::AmOpponents(false) => online.wants_players(),
        M78Button::AmSide(side) => online.side_on(side),
        M78Button::AmKit(i) => usize::from(i) == online.am_faction,
        M78Button::AmAiBracket(i) => online.am_ai_levels.has_bracket(usize::from(i)),
        M78Button::AmAiRank(rank) => online.am_ai_levels.has(rank),
        M78Button::AmFaction(i) => {
            let i = usize::from(i);
            LADDER_FACTIONS.get(i).is_some_and(|code| {
                let side = Side::of(code);
                online.side_on(side) && online.pool_of(side).contains(&i)
            })
        }
        _ => false,
    }
}

/// The Custom Matches window and the Automatch War Room, children of the lobby root.
pub fn spawn_online_modals(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((M78Layer::Browser, window::shade(209))).with_children(|over| {
        window::window(over, BROWSER_WINDOW, (), (), spawn_browser);
    });

    super::war_room::spawn_war_room(root);
    super::veto_modal::spawn_veto_modal(root);
}

const BROWSER_WINDOW: Vec2 = Vec2::new(1240.0, 780.0);
/// A line of the list of matches.
const BROWSER_LINE: f32 = 33.0;

/// The list of matches, the ways to one that is not in it, and the way to make one.
fn spawn_browser(m: &mut ChildSpawnerCommands<'_>) {
    let line = |height: f32| Node { height: Val::Px(height), padding: UiRect::horizontal(Val::Px(6.0)), ..row(8.0) };
    m.spawn(Node { height: Val::Px(44.0), ..row(6.0) }).with_children(|r| {
        widgets::text(r, "BROWSE MATCHES", 30.0, PAPER, None, ());
        r.spawn(Node { width: Val::Px(12.0), ..default() });
        for (i, label) in ["ALL", "1V1", "2V2", "3V3", "4V4"].into_iter().enumerate() {
            segment(r, M78Button::BrowserMode(i as u8), label, Val::Px(60.0), 40.0, 22.0);
        }
        window::grow(r);
        let open_only = (M78Button::BrowserOpenOnly, ThemedButton::Pick);
        widgets::button(r, open_only, "Open only: Off", M78Text::BrowserOpenOnly, Val::Px(132.0), 34.0, 16.0, ROW_BG, STEEL_EDGE);
        r.spawn((
            Button,
            M78Button::BrowserSearch,
            Node {
                width: Val::Px(270.0),
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(FIELD_BG),
            BorderColor::all(STEEL_EDGE),
            FocusPolicy::Block,
        ))
        .with_children(|f| widgets::text(f, "Search map or room...", 16.0, MUTED, None, (M78Text::BrowserSearch, Face::Body)));
        let refresh = (M78Button::BrowserRefresh, ThemedButton::Tool);
        widgets::button(r, refresh, "REFRESH", (), Val::Px(90.0), 34.0, 17.0, ROW_BG, STEEL_EDGE);
    });
    hairline(m);
    m.spawn(window::column(0.0)).with_children(|list| {
        list.spawn(line(24.0)).with_children(|head| {
            for (label, w) in BROWSER_COLS {
                widgets::text(head, label, 13.0, MUTED, Some(w), ());
            }
        });
        hairline(list);
        for i in 0..BROWSER_ROWS as u8 {
            list.spawn((M78BrowserRow(i), window::column(0.0))).with_children(|game| {
                game.spawn(line(BROWSER_LINE)).with_children(|line| {
                    for (col, (_, w)) in BROWSER_COLS.into_iter().enumerate() {
                        let face = if col == 1 { Face::Strong } else { Face::Body };
                        widgets::text(line, "", 14.0, PAPER, Some(w), (M78Text::BrowserCell { row: i, col: col as u8 }, face));
                    }
                    window::grow(line);
                    let join = (M78Button::BrowserJoin(i), ThemedButton::Chip);
                    widgets::button(line, join, "JOIN", (), Val::Px(64.0), 26.0, 16.0, ROW_BG, BRASS);
                });
                hairline(game);
            });
        }
    });
    widgets::text(m, "", 14.0, MUTED, None, M78Text::BrowserStatus);
    window::grow(m);
    let source = "The list comes from the direct server below and an optional community directory (POZ2_SERVER_DIRECTORY or \"directory\" in server.json).";
    widgets::text(m, source, 13.0, MUTED, None, ());
    spawn_direct_rows(m);
    hairline(m);
    m.spawn(Node { height: Val::Px(46.0), ..row(6.0) }).with_children(|r| {
        spawn_host_toggle(r);
        let news = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), padding: UiRect::horizontal(Val::Px(8.0)), ..default() };
        r.spawn(news).with_children(|news| widgets::text(news, "", 14.0, PAPER, None, M78Text::HostStatus));
        let close = (M78Button::CloseBrowser, ThemedButton::Tool);
        widgets::button(r, close, "CLOSE", (), Val::Px(90.0), 36.0, 17.0, ROW_BG, STEEL_EDGE);
        let host = (M78Button::HostMatch, ThemedButton::Cta);
        widgets::button(r, host, "HOST MATCH", (), Val::Px(200.0), 44.0, 22.0, GO, GO_EDGE);
    });
}

/// The post-match rank badge (a child of the victory banner and the stats dossier).
pub fn spawn_postgame_rank_badge(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            M78PostgameBadge,
            crate::ui_theme::DarkGround,
            Node {
                display: Display::None,
                padding: UiRect::axes(Val::Px(14.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.5)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::srgba(0.10, 0.08, 0.05, 0.92)),
            BorderColor::all(GO_EDGE),
        ))
        .with_children(|badge| text_node(badge, "", 15.0, GO_EDGE, Some(M78Text::PostgameRank), None));
}

/// Apply one click.
pub fn apply_online_button(online: &mut OnlineState, lobby: &mut LobbyState, button: M78Button) {
    match button {
        M78Button::HostP2p => host_p2p(online, lobby),
        M78Button::PasteJoin => paste_and_join(online, lobby, crate::startup::read_clipboard),
        M78Button::HostAs(mode) => online.host_mode = mode,
        M78Button::HostMatch => host_mode::host_match_as_chosen(online, lobby),
        M78Button::CopyCode => {
            online.p2p_status = match &online.room_code {
                Some(code) if crate::startup::write_clipboard(code) => "Room code copied. Paste it to your friends.".into(),
                Some(_) => "The clipboard cannot be reached here; read the code out instead.".into(),
                None => "Host a match first: that makes a room code.".into(),
            };
        }
        M78Button::OpenBrowser => {
            online.social.open = None;
            online.browser_open = true;
            online.automatch_open = false;
            lobby.editing_join_addr = false;
            refresh_browser(online, lobby);
        }
        M78Button::OpenAutomatch => {
            online.social.open = None;
            online.automatch_open = true;
            online.veto_modal_open = false;
            online.browser_open = false;
            online.veto_tab = online.am_mode;
            lobby.editing_join_addr = false;
            request_ladder(online, lobby);
            if online.servers.is_empty() {
                refresh_browser(online, lobby); // the directory names the regions
            }
        }
        M78Button::CloseBrowser => {
            online.browser_open = false;
            online.editing_search = false;
        }
        M78Button::CloseAutomatch => {
            online.automatch_open = false;
            online.veto_modal_open = false;
            online.social.close_drawer();
            online.social.typing = None;
        }
        M78Button::BrowserMode(i) => {
            online.filter.mode = i.checked_sub(1).and_then(|m| TeamSize::AUTOMATCH.get(usize::from(m)).copied());
        }
        M78Button::BrowserOpenOnly => online.filter.open_only = !online.filter.open_only,
        M78Button::BrowserSearch => online.editing_search = !online.editing_search,
        M78Button::BrowserRefresh => refresh_browser(online, lobby),
        M78Button::BrowserJoin(i) => {
            join_listing(online, lobby, usize::from(i));
        }
        M78Button::AmMode(i) | M78Button::AmAlso(i) => {
            let Some(mode) = TeamSize::AUTOMATCH.get(usize::from(i)).copied().filter(|_| !online.searching()) else {
                return;
            };
            if let Some(party) = &online.social.party {
                let (leads, size) = (party.is_leader(), party.members.len());
                if !leads {
                    online.tell("Your party's leader picks the match sizes.".into());
                } else if let Some(mode) = online.toggle_party_mode(mode, size) {
                    send_mm(online, DirectoryMsg::PartyMode { mode });
                }
            } else {
                let looked_at = online.am_mode;
                online.toggle_mode(mode);
                if online.am_mode != looked_at {
                    online.leaderboard.clear();
                    request_ladder(online, lobby);
                }
            }
        }
        M78Button::AmFaction(i) if online.social.party.is_some() => {
            if !online.searching() {
                party_and_ladder::choose_party_army(online, usize::from(i));
            }
        }
        M78Button::AmSide(side) if online.social.party.is_some() => {
            if !online.searching() {
                party_and_ladder::toggle_party_side(online, side);
            }
        }
        M78Button::AmFaction(i) => {
            if !online.searching() {
                change_army(online, lobby, |online| online.toggle_army(usize::from(i)));
            }
        }
        M78Button::AmSide(side) => {
            if !online.searching() {
                change_army(online, lobby, |online| online.toggle_side(side));
            }
        }
        // Looking changes nothing about a running search.
        M78Button::AmKit(i) => change_army(online, lobby, |online| online.look_at_army(usize::from(i))),
        M78Button::AmVetoTab(i) => {
            if let Some(mode) = TeamSize::AUTOMATCH.get(usize::from(i)) {
                online.veto_tab = *mode;
            }
        }
        M78Button::AmVeto(i) => {
            if !online.searching()
                && let Some(map) = online.veto_pool().get(usize::from(i)).cloned()
            {
                toggle_veto(online, &map);
            }
        }
        M78Button::AmOpenVetoes => {
            // The drawer would lie under them, and take Escape first.
            online.social.close_drawer();
            online.social.typing = None;
            if !online.modes().contains(&online.veto_tab) {
                online.veto_tab = online.modes().first().copied().unwrap_or(online.am_mode);
            }
            online.veto_modal_open = true;
        }
        M78Button::AmCloseVetoes => online.veto_modal_open = false,
        M78Button::AmClearVetoes => {
            if !online.searching() {
                online.am_vetoes.remove(&online.veto_tab);
            }
        }
        M78Button::AmFind if online.social.party.is_some() => party_and_ladder::find_party_match(online),
        M78Button::AmFind => {
            if !online.searching() {
                find_match(online, lobby);
            }
        }
        M78Button::AmCancel => cancel_match(online),
        M78Button::AmOpponents(vs_ai) => {
            if !online.searching() {
                online.toggle_opponents(vs_ai);
            }
        }
        M78Button::AmAiBracket(i) => {
            if !online.searching() {
                online.am_ai_levels = online.am_ai_levels.toggled_bracket(usize::from(i));
            }
        }
        M78Button::AmAiRank(rank) => {
            if !online.searching() {
                online.am_ai_levels = online.am_ai_levels.picked(rank);
            }
        }
        M78Button::AmLaunchNow => {
            if online.can_launch_with_ai() {
                send_mm(online, DirectoryMsg::LaunchVsAi);
                online.am_status = "Starting against the AI...".into();
            }
        }
        M78Button::LinkSteam => {
            super::profile_setup::open_link_page(online, lobby);
        }
        M78Button::AmRefresh => {
            online.link_note.clear();
            request_ladder(online, lobby);
        }
        M78Button::AmServer => next_automatch_server(online, lobby),
        M78Button::AmLoadout => {
            super::session_room::field_army(lobby, online.faction());
            super::open_loadout(lobby, 0);
        }
    }
}

/// Change the armies searched with; the ladder shown follows the one looked at.
fn change_army(online: &mut OnlineState, lobby: &mut LobbyState, change: impl FnOnce(&mut OnlineState)) {
    let before = online.faction();
    change(online);
    if online.faction() != before {
        online.leaderboard.clear();
        request_ladder(online, lobby);
    }
}

/// Clicks on the M78 controls.
pub fn handle_online_buttons(
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
    clicks: Query<(&M78Button, &Interaction), Changed<Interaction>>,
) {
    if !lobby.open {
        return;
    }
    let pressed: Vec<M78Button> = clicks
        .iter()
        .filter_map(|(b, i)| (*i == Interaction::Pressed).then_some(*b))
        .collect();
    for b in pressed {
        apply_online_button(&mut online, &mut lobby, b);
    }
}

/// The match browser's fields let go of the keyboard when it closes, whoever closed it.
pub(super) fn leave_hidden_fields(online: &mut OnlineState, lobby: &mut LobbyState) {
    if !online.browser_open {
        online.editing_search = false;
        lobby.editing_join_addr = false;
        lobby.ranked.editing_server_addr &= lobby.ranked.open;
    }
}

/// Background results, matchmaker messages, typing in the search box and paste.
pub fn poll_online(
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
    keys: Res<ButtonInput<KeyCode>>,
    mut typed: MessageReader<KeyboardInput>,
    mut bridge: Option<ResMut<crate::SessionPeerBridge>>,
    alert: Option<ResMut<MatchFoundAlert>>,
    cards: Option<ResMut<PlayerCardRegistry>>,
    options: Option<Res<super::GameOptions>>,
) {
    if let Some(allowed) = options.map(|o| o.allow_live_spectating).filter(|allowed| *allowed != online.allow_spectators) {
        online.allow_spectators = allowed;
    }
    let (online, lobby) = (&mut *online, &mut *lobby);
    leave_hidden_fields(online, lobby);
    poll_p2p(online, lobby);
    poll_browser(online, lobby);
    let found = online.joining_found_match();
    track_found_match(online, lobby, bridge.as_deref());
    if let Some(bridge) = bridge.as_mut().filter(|bridge| found && !online.joining_found_match() && bridge.lost.is_some()) {
        // The War Room says it.
        bridge.lost = None;
    }
    poll_automatch(online, lobby);
    crate::site_ladder::poll_site(online);
    if std::mem::take(&mut online.match_found)
        && let Some(mut alert) = alert
    {
        alert.trigger();
    }
    if std::mem::take(&mut online.room_called_off)
        && let Some(mut bridge) = bridge
        && bridge.in_automatch_room()
    {
        bridge.detach();
    }
    if let Some(mut cards) = cards {
        if let Some(card) = online.found_card.take() {
            cards.show_looked_up(card);
        }
        if let Some(card) = online.card_news.take() {
            cards.learned(card);
        }
    }
    if !lobby.open {
        typed.clear();
        // The War Room may be there after the match, not what lay over it.
        if online.veto_modal_open {
            online.veto_modal_open = false;
        }
        return;
    }
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::SuperLeft, KeyCode::SuperRight]);
    // Ctrl+V pastes a room code (or an address) into the lobby's address field.
    if lobby.editing_join_addr
        && ctrl
        && keys.just_pressed(KeyCode::KeyV)
        && let Some(text) = crate::startup::read_clipboard()
    {
        lobby.join_addr = text.trim().chars().filter(|c| !c.is_whitespace()).take(240).collect();
    }
    if online.browser_open && online.editing_search {
        for ev in typed.read() {
            if !ev.state.is_pressed() {
                continue;
            }
            match &ev.logical_key {
                Key::Enter => online.editing_search = false,
                Key::Backspace => {
                    online.filter.search.pop();
                }
                Key::Character(t) if !ctrl && online.filter.search.chars().count() < 40 => {
                    online.filter.search.push_str(t.as_str());
                }
                Key::Space if online.filter.search.chars().count() < 40 => online.filter.search.push(' '),
                _ => {}
            }
        }
    } else {
        typed.clear();
    }
}

/// Bring the room code into view when a room opens (the sidebar's middle scrolls; Bevy
/// clamps the offset to the bottom).
pub fn reveal_online_room(mut online: ResMut<OnlineState>, mut lists: Query<(&super::ListScroll, &mut ScrollPosition)>) {
    if !online.reveal_room {
        return;
    }
    online.reveal_room = false;
    for (kind, mut scroll) in &mut lists {
        if *kind == super::ListScroll::Sidebar {
            scroll.y = 100_000.0;
        }
    }
}

fn browser_cell(row: &BrowserRow, catalog: &[MapCatalogEntry], col: u8) -> (String, Color) {
    let l = &row.listing;
    match col {
        0 => (row.server_name.clone(), PAPER),
        1 => (l.title.clone(), PAPER),
        2 => (l.host_name.clone(), PAPER),
        3 => (if l.map.is_empty() { "To be drafted".into() } else { map_name(catalog, &l.map) }, PAPER),
        4 => (l.mode.clone(), BRASS),
        5 => (format!("{}/{}", l.filled, l.max), PAPER),
        6 => (
            format!("{} ms", row.ping_ms),
            crate::net_status::LinkHealth::of_ping(row.ping_ms).color(),
        ),
        7 => {
            let label = poz2_version::display_wire(&l.version);
            (label, if row.compatible() { GOOD } else { BAD })
        }
        _ => (
            l.status.label().to_string(),
            if l.status == MatchStatus::Open { GOOD } else { MUTED },
        ),
    }
}

fn veto_label(online: &OnlineState, catalog: &[MapCatalogEntry], i: usize) -> Option<(String, bool)> {
    let pool = online.veto_pool();
    let map = pool.get(i)?;
    let vetoed = online.vetoes_of(online.veto_tab).contains(map);
    let title = map_name(catalog, map);
    Some((title, vetoed))
}

/// Everything the M78 controls show.
#[allow(clippy::type_complexity)]
pub fn sync_online_ui(
    online: Res<OnlineState>,
    lobby: Res<LobbyState>,
    mut texts: Query<(&M78Text, &mut Text, &mut TextColor)>,
    mut layers: Query<(&M78Layer, &mut Node), (Without<M78BrowserRow>, Without<M78Button>, Without<M78PostgameBadge>)>,
    mut rows: Query<(&M78BrowserRow, &mut Node), (Without<M78Layer>, Without<M78Button>, Without<M78PostgameBadge>)>,
    mut buttons: Query<
        (&M78Button, &mut BackgroundColor, &mut BorderColor, &mut Node, Option<&Interaction>),
        (Without<M78Layer>, Without<M78BrowserRow>, Without<M78PostgameBadge>),
    >,
    mut badges: Query<&mut Node, (With<M78PostgameBadge>, Without<M78Layer>, Without<M78BrowserRow>, Without<M78Button>)>,
    mut ai_rows: Query<
        &mut Node,
        (With<AiLevelRow>, Without<M78Layer>, Without<M78BrowserRow>, Without<M78Button>, Without<M78PostgameBadge>),
    >,
    mut room_codes: Query<
        &mut Node,
        (
            With<LobbyRoomCode>,
            Without<AiLevelRow>,
            Without<M78Layer>,
            Without<M78BrowserRow>,
            Without<M78Button>,
            Without<M78PostgameBadge>,
        ),
    >,
) {
    for mut node in &mut room_codes {
        set_display(&mut node, online.room_code.is_some() || online.pending_host.is_some());
    }
    for mut node in &mut ai_rows {
        set_display(&mut node, online.wants_ai());
    }
    for (layer, mut node) in &mut layers {
        let shown = lobby.open
            && match layer {
                M78Layer::Browser => online.browser_open,
                M78Layer::Automatch => online.automatch_open,
                M78Layer::MapVetoes => online.vetoes_shown(),
            };
        set_display(&mut node, shown);
    }
    let visible = online.visible_rows(&lobby.catalog);
    for (r, mut node) in &mut rows {
        set_display(&mut node, usize::from(r.0) < visible.len());
    }
    for mut node in &mut badges {
        set_display(&mut node, online.last_change.is_some());
    }
    let pool = online.veto_pool();
    for (b, mut bg, mut edge, mut node, interaction) in &mut buttons {
        let (fill, border, shown) = online_button_style(&online, &lobby, *b, &visible, pool.len());
        let (fill, border) = button_hover_style(fill, border, interaction.copied().unwrap_or(Interaction::None));
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
        set_display(&mut node, shown);
    }
    for (role, mut text, mut color) in &mut texts {
        let (value, tint) = online_text(&online, &lobby, *role, &visible);
        if text.0 != value {
            text.0 = value;
        }
        if color.0 != tint {
            color.0 = tint;
        }
    }
}

/// A checked choice in brass, an open one in plain steel; a running search keeps its choices.
fn picked(online: &OnlineState, b: M78Button) -> (Color, Color, bool) {
    let on = chosen(online, b);
    let look = matches!(b, M78Button::AmKit(_));
    match (on, online.searching() && !look) {
        (true, _) => (BRASS_DIM, GO_EDGE, true),
        (false, true) => (OFF_BG, STEEL_EDGE, true),
        (false, false) => (ROW_BG, STEEL_EDGE, true),
    }
}

fn online_button_style(
    online: &OnlineState,
    lobby: &LobbyState,
    b: M78Button,
    visible: &[&BrowserRow],
    pool: usize,
) -> (Color, Color, bool) {
    let selected = |on: bool, base: Color| if on { (GO, GO_EDGE, true) } else { (base, STEEL_EDGE, true) };
    match b {
        M78Button::HostP2p => (STOP_BG, GO_EDGE, online.p2p_host.is_some()),
        M78Button::PasteJoin => {
            let busy = online.pending_guest.is_some();
            (if busy { BRASS_DIM } else { GO }, GO_EDGE, true)
        }
        M78Button::HostAs(mode) => selected(online.host_mode == mode, ROW_BG),
        M78Button::HostMatch => {
            let busy = online.public_host_wanted || online.pending_host.is_some();
            (if busy { BRASS_DIM } else { GO }, GO_EDGE, true)
        }
        M78Button::CopyCode => (ROW_BG, BRASS, online.room_code.is_some()),
        M78Button::BrowserMode(i) => {
            let current = online.filter.mode.map_or(0, |m| TeamSize::AUTOMATCH.iter().position(|x| *x == m).unwrap_or(0) + 1);
            selected(usize::from(i) == current, ROW_BG)
        }
        M78Button::BrowserOpenOnly => selected(online.filter.open_only, ROW_BG),
        M78Button::BrowserSearch => (FIELD_BG, if online.editing_search { BRASS } else { STEEL_EDGE }, true),
        M78Button::BrowserJoin(i) => {
            let row = visible.get(usize::from(i));
            let can = row.is_some_and(|r| r.compatible() && r.listing.joinable());
            // Quiet: the one bright button of the window hosts a match.
            (if can { ROW_BG } else { OFF_BG }, if can { BRASS } else { STEEL_EDGE }, row.is_some())
        }
        M78Button::AmMode(i) => {
            let size = online.social.party.as_ref().map_or(1, |party| party.members.len());
            let fits = TeamSize::AUTOMATCH.get(usize::from(i)).is_some_and(|m| m.per_team() >= size);
            let fits = fits && (i > 0 || online.social.party.is_none());
            if fits { picked(online, b) } else { (OFF_BG, STEEL_EDGE, true) }
        }
        M78Button::AmVetoTab(_) => {
            if chosen(online, b) { (BRASS_DIM, GO_EDGE, true) } else { (ROW_BG, STEEL_EDGE, true) }
        }
        M78Button::AmAlso(i) => {
            // A party's own size stands above; its leader adds larger ones here.
            let shown = online.social.party.as_ref().is_none_or(|party| {
                let mode = TeamSize::AUTOMATCH.get(usize::from(i));
                party.is_leader() && mode.is_some_and(|m| *m != party.mode && m.per_team() >= party.members.len())
            });
            let (fill, edge, _) = picked(online, b);
            (fill, edge, shown)
        }
        M78Button::AmSide(_) => picked(online, b),
        M78Button::AmKit(i) => {
            let (fill, edge, _) = picked(online, b);
            let armies = online.ticked_armies();
            (fill, edge, armies.len() > 1 && armies.contains(&usize::from(i)))
        }
        // The card of the army that is not chosen steps back.
        M78Button::AmFaction(_) if chosen(online, b) => (BRASS_DIM, GO_EDGE, true),
        M78Button::AmFaction(_) => (ROW_BG.with_alpha(0.5), STEEL_EDGE.with_alpha(0.5), true),
        M78Button::AmVeto(i) => {
            let shown = usize::from(i) < pool;
            let struck = online.vetoes_of(online.veto_tab);
            let vetoed = online.veto_pool().get(usize::from(i)).is_some_and(|map| struck.contains(map));
            if vetoed { (VETO_BG, BAD, shown) } else { (ROW_BG, STEEL_EDGE, shown) }
        }
        M78Button::AmOpenVetoes | M78Button::AmCloseVetoes => (ROW_BG, STEEL_EDGE, true),
        M78Button::AmClearVetoes => {
            let can = !online.searching() && !online.vetoes_of(online.veto_tab).is_empty();
            (if can { ROW_BG } else { OFF_BG }, STEEL_EDGE, true)
        }
        // The party's leader starts its search, once everybody is ready.
        M78Button::AmFind if online.social.party.is_some() => {
            let party = online.social.party.as_ref();
            let ready = party.is_some_and(|p| p.blocked.is_none());
            let leads = party.is_some_and(|p| p.is_leader());
            (if ready { GO } else { OFF_BG }, if ready { GO_EDGE } else { STEEL_EDGE }, leads && !online.searching())
        }
        M78Button::AmFind => (GO, GO_EDGE, !online.searching() && !lobby.player_name.trim().is_empty()),
        M78Button::AmCancel => (STOP_BG, GO_EDGE, online.searching()),
        M78Button::AmServer => (ROW_BG, STEEL_EDGE, online.servers.len() > 1 && !online.searching()),
        M78Button::AmLoadout => (ROW_BG, BRASS, !online.searching()),
        // While a search runs, only what it searches for stays.
        M78Button::AmOpponents(_) | M78Button::AmAiBracket(_) | M78Button::AmAiRank(_) => picked(online, b),
        M78Button::AmLaunchNow => (GO, GO_EDGE, online.can_launch_with_ai()),
        M78Button::LinkSteam | M78Button::AmRefresh => (ROW_BG, BRASS, lobby.identity.is_some() && !online.steam_linked()),
        M78Button::OpenAutomatch => (BRASS_DIM, GO_EDGE, true),
        M78Button::OpenBrowser | M78Button::BrowserRefresh => (ROW_BG, BRASS, true),
        M78Button::CloseBrowser | M78Button::CloseAutomatch => (PLATE_BG, STEEL_EDGE, true),
    }
}

fn online_text(online: &OnlineState, lobby: &LobbyState, role: M78Text, visible: &[&BrowserRow]) -> (String, Color) {
    match role {
        M78Text::RoomCode => match &online.room_code {
            Some(code) => (code.clone(), BRASS),
            None if online.pending_host.is_some() => ("Opening room...".into(), MUTED),
            None => ("No online room".into(), MUTED),
        },
        M78Text::P2pStatus => {
            let failed = online.refused.as_ref() == Some(&online.p2p_status);
            (online.p2p_status.clone(), if failed { BAD } else { MUTED })
        }
        M78Text::BrowserStatus => (online.browser_status.clone(), MUTED),
        M78Text::BrowserSearch => {
            if online.editing_search {
                (format!("{}_", online.filter.search), BRASS)
            } else if online.filter.search.is_empty() {
                ("Search map or room...".into(), MUTED)
            } else {
                (online.filter.search.clone(), PAPER)
            }
        }
        M78Text::BrowserOpenOnly => (
            format!("Open only: {}", if online.filter.open_only { "On" } else { "Off" }),
            BUTTON_TEXT,
        ),
        M78Text::BrowserCell { row, col } => match visible.get(usize::from(row)) {
            Some(r) => browser_cell(r, &lobby.catalog, col),
            None => (String::new(), PAPER),
        },
        // In a party the leader waits for the others, and they for the leader.
        M78Text::AmStatus if online.social.party.is_some() && !online.searching() => party_and_ladder::party_line(online),
        M78Text::AmStatus => (online.am_status.clone(), if online.searching() { BRASS } else { PAPER }),
        M78Text::AmNotice => match &online.am_notice {
            Some((notice, good)) => (notice.clone(), if *good { GO_EDGE } else { BAD }),
            None => (String::new(), GO_EDGE),
        },
        M78Text::AmAiLevel => (online.am_ai_levels.label(), PAPER),
        // The badge says it all.
        M78Text::AmIdentity if online.steam_linked() && online.automatch_open => (String::new(), GOOD),
        M78Text::AmIdentity if !online.link_note.is_empty() => (online.link_note.clone(), PAPER),
        M78Text::AmIdentity => online.identity_line(lobby),
        M78Text::AmTimer => (online.search_line().unwrap_or_default(), GO_EDGE),
        M78Text::AmServer => (format!("Server: {}", online.server_line()), MUTED),
        M78Text::AmCommander(i) => {
            let name = super::session_room::army_commanders(lobby, online.faction()).into_iter().nth(usize::from(i));
            name.map_or_else(|| ("No commander".into(), MUTED), |name| (name.into(), PAPER))
        }
        M78Text::AmBulletin(i) | M78Text::AmBulletinEffect(i) => {
            let row = super::session_room::army_bulletins(lobby, online.faction()).into_iter().nth(usize::from(i));
            match (role, row) {
                (M78Text::AmBulletin(_), Some(row)) => (row.name.into(), PAPER),
                (M78Text::AmBulletin(_), None) => ("No bulletin".into(), MUTED),
                (_, row) => (row.map(|row| row.effect.to_string()).unwrap_or_default(), MUTED),
            }
        }
        M78Text::AmArmyTitle => {
            let army = faction_label(online.faction()).to_uppercase();
            // Beside the crests of several armies there is no room for more.
            (if online.ticked_armies().len() > 1 { army } else { format!("{army} LOADOUT") }, BRASS)
        }
        M78Text::AmSelected(side) => {
            let line = match online.pool_of(side).as_slice() {
                _ if !online.side_on(side) => return ("Not searching".into(), MUTED),
                [army] => format!("Selected: {}", faction_label(LADDER_FACTIONS[*army])),
                several => format!("Random ({})", several.len()),
            };
            (line, GO_EDGE)
        }
        M78Text::AmKitName(i) => {
            let name = ["SOV", "WEHR", "USF", "OKW", "UKF"][usize::from(i).min(LADDER_FACTIONS.len() - 1)];
            (name.into(), if chosen(online, M78Button::AmKit(i)) { GO_EDGE } else { PAPER })
        }
        M78Text::AmFactionName(i) => {
            let name = faction_label(LADDER_FACTIONS[usize::from(i).min(LADDER_FACTIONS.len() - 1)]);
            (name.into(), if chosen(online, M78Button::AmFaction(i)) { GO_EDGE } else { MUTED })
        }
        M78Text::AmPosition => match online.headline_standing().0 {
            Some(place) => (poz2_net::position_label(place), GO_EDGE),
            None => ("UNRANKED".into(), MUTED),
        },
        M78Text::AmStanding => match online.headline_standing() {
            (_, Some(elo), Some(level)) => (format!("{} ELO \u{b7} Lv {level}", widgets::thousands(elo)), PAPER),
            _ => ("Play a match to enter the ladder.".into(), MUTED),
        },
        M78Text::AmBadge => {
            if !online.steam_linked() {
                return (String::new(), GOOD);
            }
            (format!("\u{2605} {} \u{b7} Verified", lobby.player_name.trim()), GOOD)
        }
        M78Text::AmPulse { row, col } => {
            let mode = TeamSize::AUTOMATCH.get(usize::from(row)).copied().unwrap_or_default();
            match online.queue_pulse.iter().find(|count| count.mode == mode) {
                Some(count) => {
                    let n = [count.allied, count.axis, count.flex][usize::from(col).min(2)];
                    (n.to_string(), if n > 0 { GO_EDGE } else { MUTED })
                }
                None => ("-".into(), MUTED),
            }
        }
        // A server that did not answer is the lobby's news.
        M78Text::HostStatus if lobby.ranked.status.starts_with("Could not") => (lobby.ranked.status.clone(), BAD),
        M78Text::HostStatus => (online.host_status.clone(), PAPER),
        M78Text::AmVetoTitle => {
            let struck = online.vetoes_of(online.veto_tab).len();
            let line = format!("{struck} / {} VETOED", poz2_net::MAX_VETOES_PER_PLAYER);
            (line, if struck > 0 { GO_EDGE } else { MUTED })
        }
        M78Text::AmVetoSummary => {
            let most = poz2_net::MAX_VETOES_PER_PLAYER;
            let count = |mode: &TeamSize| online.vetoes_of(*mode).len();
            let line = match online.modes().as_slice() {
                [mode] => format!("{} \u{b7} {}/{most} vetoed", mode.label(), count(mode)),
                modes => {
                    let each = modes.iter().map(|mode| format!("{} {}/{most}", mode.label(), count(mode)));
                    each.collect::<Vec<_>>().join(" \u{b7} ")
                }
            };
            (line, PAPER)
        }
        M78Text::AmVetoNote => {
            let spent = online.vetoes_of(online.veto_tab).len() >= poz2_net::MAX_VETOES_PER_PLAYER;
            let line = match () {
                () if online.searching() => "Your vetoes stand while you search. Cancel the search to change them.",
                () if spent => "All of this size's vetoes are spent. Click a struck map to take one back.",
                () => super::veto_modal::VETO_NOTE,
            };
            (line.into(), MUTED)
        }
        // The party's list has no pictures to cross out.
        M78Text::PartyVeto(i) => match veto_label(online, &lobby.catalog, usize::from(i)) {
            Some((label, true)) => (format!("X  {label}"), BAD),
            Some((label, false)) => (label, BUTTON_TEXT),
            None => (String::new(), BUTTON_TEXT),
        },
        M78Text::AmVeto(i) => match veto_label(online, &lobby.catalog, usize::from(i)) {
            Some((label, vetoed)) => (label, if vetoed { BAD } else { BUTTON_TEXT }),
            None => (String::new(), BUTTON_TEXT),
        },
        M78Text::AmRank => match online.my_standing() {
            Some(row) => (
                format!("{} {} \u{b7} {}", row.mode.label(), faction_label(&row.faction), record_label(row)),
                BRASS,
            ),
            None => {
                let queue = format!("{} {}", online.am_mode.label(), faction_label(online.faction()));
                match online.site.own_board(online.am_mode, online.faction()) {
                    Some(board) => (format!("CoH2 {queue}: {}", board.line()), BRASS),
                    None => (format!("UNRANKED in {queue}"), MUTED),
                }
            }
        },
        M78Text::AmLeader(i) => match online.army_row(usize::from(i)) {
            Some(r) => {
                let me = is_own_name(&r.name, lobby);
                (
                    format!(
                        "{}  {}  \u{b7}  {} ELO  \u{b7}  Lv {}  \u{b7}  {}",
                        poz2_net::position_label(r.position),
                        r.name,
                        widgets::thousands(r.elo),
                        r.rank,
                        record_label(&r)
                    ),
                    if me { BRASS } else { PAPER },
                )
            }
            None if i == 0 => ("Nobody on this board yet.".into(), MUTED),
            None => (String::new(), PAPER),
        },
        M78Text::PostgameRank => match &online.last_change {
            Some(change) => (ladder_change_text(change), if change.won { GO_EDGE } else { PARCHMENT }),
            None => (String::new(), INK),
        },
    }
}

// ---------------------------------------------------------------------------------------
// Capture staging
// ---------------------------------------------------------------------------------------

/// Sample browser rows for the `--capture-ui` tour (no network).
pub fn stage_browser_demo(online: &mut OnlineState) {
    let wire = poz2_version::wire_version();
    let row = |server: &str, title: &str, host: &str, map: &str, mode: &str, filled, max, ping, status, version: &str| BrowserRow {
        server_name: server.into(),
        matchmaker: "203.0.113.20:7778".into(),
        ping_ms: ping,
        listing: MatchListing {
            room_id: format!("{:016x}", u64::from(ping) * 7919),
            title: title.into(),
            host_name: host.into(),
            map: map.into(),
            mode: mode.into(),
            filled,
            max,
            spectators: 0,
            version: version.into(),
            status,
            kind: poz2_net::MatchKind::Custom,
            port: 7777,
            live: None,
        },
    };
    online.rows = vec![
        row("Community EU", "Friday night 1v1", "Kowalski", "4p_semois", "1v1", 1, 2, 38, MatchStatus::Open, &wire),
        row("Community EU", "Casual 2v2", "Baker", "4p_rails_and_metal", "2v2", 3, 4, 41, MatchStatus::Open, &wire),
        row("Community US", "Tank fest", "Ivanova", "8p_la_gleize", "4v4", 8, 8, 112, MatchStatus::InGame, &wire),
        row("Community US", "Old build lobby", "Reyes", "6p_angermuende", "3v3", 2, 6, 120, MatchStatus::Open, "0.70.0+0ddba11"),
        row("Current server", "Custom match", "Hartmann", "", "2v2", 1, 4, 9, MatchStatus::Open, &wire),
    ];
    online.browser_status = "5 matches from 3 of 3 servers.".into();
    online.browser_open = true;
}

/// Sample automatch panel for the tour.
pub fn stage_automatch_demo(online: &mut OnlineState) {
    online.automatch_open = true;
    online.am_mode = TeamSize::OneVOne;
    online.am_faction = 2;
    online.veto_tab = TeamSize::OneVOne;
    let pool = ranked_map_pool(TeamSize::OneVOne);
    online.am_vetoes = [(TeamSize::OneVOne, pool.iter().take(2).cloned().collect())].into();
    let standing = |position, name: &str, elo: f64, wins, losses| LadderStanding {
        position,
        name: name.into(),
        faction: "aef".into(),
        mode: TeamSize::OneVOne,
        elo,
        rank: poz2_net::rank_from_elo(elo),
        wins,
        losses,
        streak: 0,
    };
    online.leaderboard = vec![
        standing(1, "Ivanova", 1712.0, 41, 12),
        standing(2, "Kowalski", 1544.0, 30, 15),
        standing(3, "Player", 1183.0, 9, 5),
        standing(4, "Baker", 1090.0, 6, 6),
        standing(5, "Reyes", 962.0, 3, 7),
    ];
    online.standings = vec![standing(3, "Player", 1183.0, 9, 5)];
    online.queue = Some(QueueStatus {
        mode: TeamSize::OneVOne,
        faction: "aef".into(),
        position: 1,
        queued: 3,
        waited_ms: 14_000,
        search_range: 290.0,
    });
    online.am_status = "3 in queue  |  within 290 Elo of yours".into();
}

/// The War Room of a linked player before a search, with every queue counted and friends about.
pub fn stage_war_room_demo(online: &mut OnlineState) {
    stage_automatch_demo(online);
    online.stop_search();
    online.queue = None;
    online.am_status = "Find a match when you are ready.".into();
    online.am_both_sides = true;
    online.am_other_faction = LADDER_FACTIONS.iter().position(|code| *code == "west_german").unwrap_or_default();
    // All three Allies and both Axis armies.
    online.am_ticked = (0..LADDER_FACTIONS.len()).collect();
    online.am_extra_modes = vec![TeamSize::TwoVTwo];
    // Against the AI as well, the hardest there is.
    online.am_also_ai = true;
    online.am_ai_levels = AiLevels::only(AiLevel::MAX);
    online.auth.finished(AuthState::Verified { steam_linked: true, global_elo: 1183.0 });
    let count = |mode, allied, axis, flex| ModeQueueCount { mode, allied, axis, flex };
    online.queue_pulse = vec![
        count(TeamSize::OneVOne, 6, 4, 2),
        count(TeamSize::TwoVTwo, 9, 11, 3),
        count(TeamSize::ThreeVThree, 5, 7, 0),
        count(TeamSize::FourVFour, 12, 15, 4),
    ];
    super::friends_ui::stage_friends_demo(online);
}

impl OnlineState {
    /// The lobby is on its way from one [`HostMode`] to another.
    pub(crate) fn changes_host_mode(&self) -> bool {
        self.switch.under_way()
    }
}

/// A sample open room for the lobby shot.
pub fn stage_room_demo(online: &mut OnlineState) {
    let code = RoomCode {
        endpoint_id: std::array::from_fn(|i| (i as u8).wrapping_mul(29) ^ 0x3C),
        relay_url: Some("https://relay.example.invalid./".into()),
        addrs: vec!["203.0.113.20:51820".parse().expect("addr")],
    };
    online.room_code = Some(code.encode());
    online.reveal_room = true;
    online.p2p_status = "Online room open. Share the room code: friends join with no port forwarding.".into();
}

/// A sample ladder result for the post-match shots.
pub fn stage_ladder_result_demo(online: &mut OnlineState) {
    online.last_change = Some(LadderChange {
        name: "Player".into(),
        faction: "aef".into(),
        mode: TeamSize::OneVOne,
        old_elo: 1171.0,
        new_elo: 1183.0,
        old_rank: 7,
        new_rank: 8,
        won: true,
        wins: 9,
        losses: 5,
    });
}

/// Put every M78 sheet away (between capture shots).
pub fn close_online_sheets(online: &mut OnlineState) {
    online.social.open = None;
    online.social.close_drawer();
    online.social.friends.mail = Default::default();
    online.stop_search();
    online.browser_open = false;
    online.automatch_open = false;
    online.veto_modal_open = false;
    online.editing_search = false;
    // What `stage_room_demo` put there.
    if online.p2p_host.is_none() {
        online.room_code = None;
        online.reveal_room = false;
        online.p2p_status.clear();
    }
}

#[cfg(test)]
#[path = "online_automatch_tests.rs"]
mod automatch_tests;

#[cfg(test)]
#[path = "online_search_tests.rs"]
pub(crate) mod search_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_net::{GameServer, MatchmakerConfig, MatchmakerServer, PrivateEloStore, SessionConfig};

    fn lobby() -> LobbyState {
        let mut state = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_langres/langres.sgb", true);
        state.host_bind_addr = "127.0.0.1:0".into();
        state.player_name = "Tester".into();
        state
    }

    #[track_caller]
    fn wait(mut done: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// BUG-440: a private Host Match hosts the lobby and shows a room code; Join on
    /// another client takes the code from the clipboard and joins through the tunnel.
    #[test]
    fn m78_lobby_hosts_a_room_and_a_guest_joins_by_code() {
        let mut host_online = OnlineState { p2p_network: P2pNetwork::Loopback, ..OnlineState::default() };
        let mut host_lobby = lobby();
        if host_lobby.lobby.slots.is_empty() {
            super::super::resize_slots(&mut host_lobby.lobby, 2, "Tester");
        }
        // Open the second seat to human players (it starts as a CPU).
        host_lobby.lobby.slots[1].controller = poz2_net::SlotController::Empty;
        host_p2p(&mut host_online, &mut host_lobby);
        assert!(matches!(host_lobby.net, NetMode::Host(_)), "{}", host_lobby.status_text);
        wait(|| {
            poll_p2p(&mut host_online, &mut host_lobby);
            host_online.room_code.is_some() || host_online.p2p_status.contains("Could not")
        });
        let code = host_online.room_code.clone().expect(&host_online.p2p_status);
        assert!(RoomCode::looks_like_code(&code));
        assert_eq!(online_text(&host_online, &host_lobby, M78Text::RoomCode, &[]).0, code, "all of it, to read out");

        let mut guest_online = OnlineState { p2p_network: P2pNetwork::Loopback, ..OnlineState::default() };
        let mut guest_lobby = lobby();
        guest_lobby.player_name = "Guest".into();
        guest_lobby.join_addr = "127.0.0.1:17777".into();
        let pasted = code.clone();
        join_p2p(&mut guest_online, &mut guest_lobby, move || Some(pasted));
        assert_eq!(guest_lobby.join_addr, code, "the clipboard code lands in the field");
        wait(|| {
            poll_p2p(&mut guest_online, &mut guest_lobby);
            guest_online.p2p_guest.is_some() || guest_online.p2p_status.contains("Could not")
        });
        assert!(matches!(guest_lobby.net, NetMode::Client { .. }), "{}", guest_online.p2p_status);
        let NetMode::Host(host) = &host_lobby.net else { unreachable!() };
        let start = std::time::Instant::now();
        while !host
            .lobby()
            .slots
            .iter()
            .any(|s| matches!(&s.controller, poz2_net::SlotController::Human { connected: true, name } if name == "Guest"))
        {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "guest never seated: {:?} / {}",
                host.lobby().slots.iter().map(|s| &s.controller).collect::<Vec<_>>(),
                guest_lobby.status_text
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        // A second click closes the room.
        host_p2p(&mut host_online, &mut host_lobby);
        assert!(host_online.room_code.is_none() && host_online.p2p_host.is_none());
    }

    /// PT-39: the room is six letters to read out; a friend types them in any case and lands
    /// in the lobby, and is told so only once the host let them in.
    #[test]
    fn a_six_letter_code_leads_to_the_room() {
        let mm = MatchmakerServer::bind("127.0.0.1:0", MatchmakerConfig::default()).unwrap();
        let server = Some(mm.local_addr().to_string());
        let online = || OnlineState { p2p_network: P2pNetwork::Loopback, room_server: server.clone(), ..OnlineState::default() };
        let (mut host_online, mut host_lobby) = (online(), lobby());
        super::super::resize_slots(&mut host_lobby.lobby, 2, "Tester");
        host_lobby.lobby.slots[1].controller = poz2_net::SlotController::Empty;
        host_p2p(&mut host_online, &mut host_lobby);
        wait(|| {
            poll_p2p(&mut host_online, &mut host_lobby);
            host_online.room_code.as_ref().is_some_and(|c| c.len() == poz2_net::SHORT_ROOM_CODE_LEN)
        });
        let code = host_online.room_code.clone().unwrap();
        assert!(super::super::is_room_code(&code) && !RoomCode::looks_like_code(&code), "{code}");

        let (mut guest_online, mut guest_lobby) = (online(), lobby());
        guest_lobby.player_name = "Guest".into();
        guest_lobby.join_addr = code.to_lowercase();
        join_p2p(&mut guest_online, &mut guest_lobby, || None);
        wait(|| {
            poll_p2p(&mut guest_online, &mut guest_lobby);
            super::super::poll_network(&mut guest_lobby);
            let joined = matches!(&guest_lobby.net, NetMode::Client { client, .. } if client.has_joined());
            assert!(joined || guest_online.p2p_status != "The host let you in.", "told too early");
            joined
        });
        wait(|| {
            poll_p2p(&mut guest_online, &mut guest_lobby);
            guest_online.p2p_status == "The host let you in."
        });

        // Nobody has this one, and the player hears it instead of waiting.
        let (mut lost, mut state) = (online(), lobby());
        state.join_addr = if code == "K7M2QX" { "K7M2QY" } else { "K7M2QX" }.into();
        join_p2p(&mut lost, &mut state, || None);
        wait(|| {
            poll_p2p(&mut lost, &mut state);
            !lost.p2p_busy()
        });
        assert!(matches!(state.net, NetMode::Offline));
        assert!(lost.p2p_status.starts_with("Could not "), "{}", lost.p2p_status);
    }

    /// PT-02: a host that says no is heard on the main menu, and nobody stays half joined.
    #[test]
    fn a_refusal_through_the_room_is_told() {
        let new = || OnlineState { p2p_network: P2pNetwork::Loopback, ..OnlineState::default() };
        let (mut host_online, mut host_lobby) = (new(), lobby());
        super::super::resize_slots(&mut host_lobby.lobby, 2, "Tester");
        host_p2p(&mut host_online, &mut host_lobby);
        wait(|| {
            poll_p2p(&mut host_online, &mut host_lobby);
            host_online.room_code.is_some()
        });
        // Both seats are taken: the second one is a computer's.
        let (mut online, mut state) = (new(), lobby());
        state.join_addr = host_online.room_code.clone().unwrap();
        join_p2p(&mut online, &mut state, || None);
        wait(|| {
            super::super::poll_network(&mut state);
            poll_p2p(&mut online, &mut state);
            online.p2p_status.starts_with("Could not join: ")
        });
        assert!(online.p2p_status.len() > "Could not join: ".len() + 5, "{}", online.p2p_status);
        assert!(matches!(state.net, NetMode::Offline));
        assert!(!online.p2p_busy() && online.p2p_guest.is_none());
        assert!(online_text(&online, &state, M78Text::P2pStatus, &[]).0.contains("Could not join: "));
    }

    #[test]
    fn m78_join_room_code_without_a_code_explains() {
        let mut online = OnlineState::default();
        let mut state = lobby();
        state.join_addr = "127.0.0.1:17777".into();
        join_p2p(&mut online, &mut state, || Some("not a code".into()));
        assert!(online.p2p_status.contains("room code"), "{}", online.p2p_status);
        assert!(!online.p2p_busy());
        assert_eq!(short_code("POZ2-ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"), "POZ2-ABCDEFGHI...4567");
    }

    /// One click takes a code or an address from the clipboard, and says so when neither is there.
    #[test]
    fn paste_and_join_takes_a_code_or_an_address() {
        let mut online = OnlineState { p2p_network: P2pNetwork::Loopback, ..OnlineState::default() };
        let mut state = lobby();
        state.join_addr = "127.0.0.1:17777".into();
        paste_and_join(&mut online, &mut state, || Some("see you at eight".into()));
        assert!(online.p2p_status.contains("No room code on the clipboard"), "{}", online.p2p_status);
        assert!(matches!(state.net, NetMode::Offline) && !online.p2p_busy());

        let mut host = lobby();
        super::super::resize_slots(&mut host.lobby, 2, "Tester");
        host.lobby.slots[1].controller = poz2_net::SlotController::Empty;
        host_match(&mut host);
        let NetMode::Host(served) = &host.net else { panic!("{}", host.status_text) };
        let addr = served.local_addr().unwrap().to_string();
        paste_and_join(&mut online, &mut state, || Some(format!(" {addr}\n")));
        assert_eq!(state.join_addr, addr);
        assert!(matches!(state.net, NetMode::Client { .. }), "{}", state.status_text);
    }

    /// The timer runs on this machine's clock from the click on, and Cancel stops it for good.
    #[test]
    fn the_search_timer_counts_and_cancel_stops_it() {
        let mut online = OnlineState::default();
        let mut state = lobby();
        assert_eq!(online.search_line(), None);
        online.am_since = Instant::now().checked_sub(Duration::from_secs(67));
        let line = online.search_line().unwrap();
        assert!(line == "SEARCHING \u{b7} 01:07 \u{b7} 1v1 \u{b7} Soviet", "{line}");
        assert_eq!(online_text(&online, &state, M78Text::AmTimer, &[]).0, line);
        cancel_match(&mut online);
        assert!(!online.searching() && online.search_line().is_none());
        // A queue report that was already on its way does not start the search again.
        let late = DirectoryMsg::Queued(QueueStatus {
            mode: TeamSize::OneVOne,
            faction: "soviet".into(),
            position: 1,
            queued: 1,
            waited_ms: 5,
            search_range: 100.0,
        });
        apply_mm_message(&mut online, &mut state, late);
        assert!(!online.searching());
    }

    /// Public takes the host seat of an empty listed lobby and hosts here without one; Private
    /// opens a room code, and vs AI hosts nothing.
    #[test]
    fn host_match_follows_the_three_options() {
        let mut online = OnlineState::default();
        stage_browser_demo(&mut online);
        let mut row = online.rows.iter().find(|r| r.compatible() && r.listing.joinable()).expect("an open row").clone();
        row.listing.filled = 0;
        row.listing.mode = TeamSize::TwoVTwo.label().into();
        assert!(empty_public_lobby(std::slice::from_ref(&row), TeamSize::OneVOne).is_some(), "any empty lobby will do");
        let (mut busy, mut wanted) = (row.clone(), row.clone());
        busy.listing.filled = 1;
        wanted.listing.mode = TeamSize::OneVOne.label().into();
        wanted.ping_ms = 300;
        let rows = [busy.clone(), row.clone(), wanted];
        assert_eq!(empty_public_lobby(&rows, TeamSize::OneVOne).unwrap().ping_ms, 300, "the wanted size first");
        assert!(empty_public_lobby(&[busy.clone()], TeamSize::OneVOne).is_none(), "never someone else's room");

        let mut state = lobby();
        online.rows = vec![row];
        host_public_match(&mut online, &mut state);
        let req = state.take_server_session_request().expect("a connect request");
        assert!(!req.self_host);
        assert_eq!(req.size, TeamSize::TwoVTwo);
        assert_eq!(req.room_id.as_ref(), Some(&online.rows[0].listing.room_id));

        online.rows = vec![busy];
        host_public_match(&mut online, &mut state);
        assert!(state.take_server_session_request().expect("a host request").self_host);
        assert!(online.list_self_host);

        let mut online = OnlineState { p2p_network: P2pNetwork::Loopback, ..OnlineState::default() };
        assert_eq!(online.host_mode, HostMode::Private, "nothing is listed for everyone unasked");
        apply_online_button(&mut online, &mut state, M78Button::HostAs(HostMode::VsAi));
        apply_online_button(&mut online, &mut state, M78Button::HostMatch);
        assert!(matches!(state.net, NetMode::Offline) && !online.p2p_busy());
        apply_online_button(&mut online, &mut state, M78Button::HostAs(HostMode::Private));
        apply_online_button(&mut online, &mut state, M78Button::HostMatch);
        assert!(matches!(state.net, NetMode::Host(_)) && online.p2p_busy());
    }

    /// BUG-441: the browser asks the current server, filters the list, and one click on Join
    /// asks the lobby to connect to that session.
    #[test]
    fn m78_browser_lists_filters_and_joins() {
        let mm = MatchmakerServer::bind(
            "127.0.0.1:0",
            MatchmakerConfig { session_host: "127.0.0.1".into(), custom_title: "Test lobby".into(), ..MatchmakerConfig::default() },
        )
        .unwrap();
        let session = GameServer::bind(
            "127.0.0.1:0",
            SessionConfig { tick_hz: 0, ..SessionConfig::default() },
            PrivateEloStore::in_memory(),
        )
        .unwrap();
        mm.set_custom_sessions(vec![session.watch()]);
        let session_port = mm.local_addr().port() - 1;
        let targets = browse_targets(&CommunityDirectory::default(), &format!("127.0.0.1:{session_port}"));
        assert_eq!(targets, vec![("Current server".to_string(), mm.local_addr().to_string())]);
        let result = run_browse(targets, None);
        assert_eq!(result.rows.len(), 1, "{:?}", result.failed);

        let mut online = OnlineState { rows: result.rows, ..OnlineState::default() };
        let mut state = lobby();
        assert_eq!(online.visible_rows(&state.catalog).len(), 1);
        online.filter.mode = Some(TeamSize::FourVFour);
        assert!(online.visible_rows(&state.catalog).is_empty());
        online.filter.mode = Some(TeamSize::TwoVTwo);
        online.filter.search = "test".into();
        assert_eq!(online.visible_rows(&state.catalog).len(), 1);
        online.filter.open_only = true;
        assert_eq!(online.visible_rows(&state.catalog).len(), 1);
        let (cell, _) = browser_cell(online.visible_rows(&state.catalog)[0], &state.catalog, 1);
        assert_eq!(cell, "Test lobby");

        online.browser_open = true;
        assert!(join_listing(&mut online, &mut state, 0));
        let req = state.take_server_session_request().expect("connect request");
        assert_eq!(req.addr, format!("127.0.0.1:{}", session.local_addr().port()));
        assert_eq!(req.room_id, Some(poz2_net::room_id_of(session.session_id())));
        assert!(!online.browser_open);

        // An incompatible build is refused with a reason.
        online.rows[0].listing.version = "0.1.0+0ddba11".into();
        assert!(!join_listing(&mut online, &mut state, 0));
        assert!(online.browser_status.contains("Update"), "{}", online.browser_status);
    }

    #[test]
    fn m78_vetoes_cap_at_three_and_ladder_text() {
        let mut online = OnlineState::default();
        let pool = ranked_map_pool(TeamSize::OneVOne);
        for map in pool.iter().take(4) {
            toggle_veto(&mut online, map);
        }
        assert_eq!(online.vetoes_of(TeamSize::OneVOne).len(), 3);
        toggle_veto(&mut online, &pool[0]);
        assert_eq!(online.vetoes_of(TeamSize::OneVOne).len(), 2);
        // Another size has three of its own, and says so to the server.
        online.veto_tab = TeamSize::FourVFour;
        assert_eq!(online.veto_pool(), ranked_map_pool(TeamSize::FourVFour));
        for map in online.veto_pool().iter().take(3) {
            toggle_veto(&mut online, map);
        }
        assert_eq!(online.vetoes_of(TeamSize::FourVFour).len(), 3);
        assert_eq!(online.vetoes_of(TeamSize::OneVOne).len(), 2);
        online.am_extra_modes = vec![TeamSize::FourVFour];
        let told = online.search_options().mode_vetoes;
        assert!(told.iter().any(|(mode, maps)| (*mode, maps.len()) == (TeamSize::FourVFour, 3)), "{told:?}");
        stage_ladder_result_demo(&mut online);
        let line = ladder_change_text(online.last_change.as_ref().unwrap());
        assert!(line.starts_with("RANK 8 (up from 7)"), "{line}");
        assert!(line.contains("+12 Elo"), "{line}");
        stage_automatch_demo(&mut online);
        assert!(online.my_standing().is_some());
    }

    /// BUG-442: the panel's Find Match queues on the server's matchmaker, a second player
    /// makes the match, and MatchFound asks the lobby to join the session.
    #[test]
    fn m78_automatch_panel_finds_a_match_and_joins_its_session() {
        let mm = MatchmakerServer::bind(
            "127.0.0.1:0",
            MatchmakerConfig {
                session_host: "127.0.0.1".into(),
                session_template: SessionConfig { tick_hz: 0, ..SessionConfig::default() },
                ..MatchmakerConfig::default()
            },
        )
        .unwrap();
        let mut online = OnlineState::default();
        let mut state = lobby();
        state.ranked.server_addr = format!("127.0.0.1:{}", mm.local_addr().port() - 1);
        online.am_faction = 0; // Soviet
        find_match(&mut online, &mut state);
        wait(|| {
            poll_automatch(&mut online, &mut state);
            online.queue.is_some() || online.am_status.starts_with("No matchmaker")
        });
        assert!(online.searching(), "{}", online.am_status);

        let rival = DirectoryClient::connect(&mm.local_addr().to_string(), Duration::from_secs(5)).unwrap();
        rival
            .send(DirectoryMsg::QueueAutomatch(AutomatchRequest {
                name: "Rival".into(),
                mode: TeamSize::OneVOne,
                faction: "german".into(),
                vetoes: Vec::new(),
                client_version: poz2_version::wire_version(),
                stats_hash: String::new(),
                ..Default::default()
            }))
            .unwrap();
        wait(|| {
            poll_automatch(&mut online, &mut state);
            state.pending_server_session.is_some()
        });
        let req = state.take_server_session_request().unwrap();
        assert_eq!(req.player_name, "Tester");
        assert!(req.addr.starts_with("127.0.0.1:"));
        assert!(!online.searching());
        assert!(online.am_status.starts_with("Match found!"), "{}", online.am_status);
    }

    /// A ranked server turns a game with other stats away before it searches, and the panel
    /// says so.
    #[test]
    fn ranked_automatch_refuses_edited_stats_before_the_queue() {
        let official = poz2_sim::stats_hash::OFFICIAL_VANILLA_STATS_HASH;
        let mm = MatchmakerServer::bind(
            "127.0.0.1:0",
            MatchmakerConfig { expected_stats_hash: Some(official.into()), ..MatchmakerConfig::default() },
        )
        .unwrap();
        let search = |hash: &str| {
            let (mut online, mut state) = (OnlineState::default(), lobby());
            state.ranked.server_addr = format!("127.0.0.1:{}", mm.local_addr().port() - 1);
            state.set_stats_hash(hash.into(), Vec::new());
            find_match(&mut online, &mut state);
            wait(|| {
                poll_automatch(&mut online, &mut state);
                online.queue.is_some() || !online.searching()
            });
            online
        };
        for bad in ["deadbeef", ""] {
            let online = search(bad);
            assert!(online.queue.is_none() && !online.searching());
            assert!(online.am_status.contains(poz2_net::RANKED_STATS_REFUSAL), "{}", online.am_status);
        }
        let online = search(official);
        assert!(online.queue.is_some(), "{}", online.am_status);
    }

    /// The match list and the vetoes speak of a map as the lobby's map list does, and typing
    /// that name finds its matches as well as typing the file's.
    #[test]
    fn the_match_list_and_the_vetoes_use_the_maps_own_names() {
        let stem = "8p_coh2_thesteppes_frontline";
        let own = MapCatalogEntry {
            scenario_path: format!("data/scenarios/mp/8p_primary/{stem}.sgb"),
            display_name: "Kornfelder".into(),
            max_players: 8,
            is_winter: false,
            lobby_visible: true,
            vp_count: 3,
            fuel_count: 2,
            mun_count: 2,
            minimap_path: None,
        };
        let mut online = OnlineState::default();
        stage_browser_demo(&mut online);
        online.rows.truncate(3);
        for (row, map) in online.rows.iter_mut().zip([stem, "8p_nordwind", ""]) {
            row.listing.map = map.into();
        }
        let catalog = [own];
        let cells: Vec<String> = online.rows.iter().map(|r| browser_cell(r, &catalog, 3).0).collect();
        assert_eq!(cells, ["Kornfelder", "Nordwind", "To be drafted"]);
        assert_eq!(browser_cell(&online.rows[0], &[], 3).0, "The Steppes Frontline");
        for (search, found) in [("kornf", 1), ("steppes", 1), ("nordwind", 1), ("8p_", 2), ("", 3), ("langres", 0)] {
            online.filter.search = search.into();
            assert_eq!(online.visible_rows(&catalog).len(), found, "{search:?}");
        }
        online.veto_tab = TeamSize::FourVFour;
        let at = online.veto_pool().iter().position(|m| m == stem).expect("a ranked map");
        assert_eq!(veto_label(&online, &catalog, at), Some(("Kornfelder".into(), false)));
        assert_eq!(map_title(&catalog, stem), "Kornfelder");
        assert_eq!(map_title(&catalog, ""), "Map not drafted");
    }
}
