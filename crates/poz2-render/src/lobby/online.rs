//! Online play in the Custom Match lobby.
//!
//! - **P2P room codes (BUG-440).** *Host Online (P2P)* hosts the ordinary LAN match and opens
//!   an `iroh` endpoint in front of it ([`poz2_net::P2pTunnelHost`]); the lobby shows the
//!   room code with a *Copy* button: six letters the matchmaker keeps for the room
//!   ([`poz2_net::RoomCodeLease`]), or the whole `POZ2-...` ticket when it cannot be reached.
//!   *Join Room Code* takes either from the address field (or the clipboard), dials the host
//!   through NAT with no port forwarding ([`poz2_net::P2pTunnelGuest`]) and joins over the
//!   tunnel as if on the LAN.
//! - **Browse Matches (BUG-441).** A modal that asks every server of the optional community
//!   directory, plus the server in the address box, for its match list
//!   ([`poz2_net::query_matches`]) and filters it by mode, text and open seats, with ping
//!   and build checks and a one-click Join.
//! - **Automatch (BUG-442).** A panel to pick a queue, an army and up to three map vetoes,
//!   then *Find Match*, against other players or with them against the AI; the matchmaker's
//!   `MatchFound` joins its session through the lobby's dedicated-server path. When somebody
//!   leaves that session's room, `MatchAborted` puts the others back into the queue. The
//!   panel shows the ladder's Rank 1-20 leaderboard, and the lobby sidebar and the post-match
//!   screens show the player's rank badge.
//! - **Host Match.** *Private* opens a P2P room only its code leads to; *Public* takes the
//!   host seat of an empty lobby on a listed server, or lists a match hosted on this machine.
//! - **Parties, leaderboards and Watch Live** are panels of their own
//!   ([`crate::party_and_ladder`]) over the same matchmaker connection and server list.
//!
//! Slow network work (relay handshakes, hole punching, server queries) runs on background
//! threads; the frame loop only polls channels.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::{
    AutomatchRequest, BrowserFilter, CommunityDirectory, DirectoryClient, DirectoryMsg, LADDER_FACTIONS, LadderChange,
    LadderStanding, MatchListing, MatchStatus, MatchmakerConfig, MatchmakerServer, P2P_CONNECT_TIMEOUT, P2pNetwork,
    P2pTunnelGuest, P2pTunnelHost, PlayerCard, QueueStatus, RoomCode, RoomCodeLease, TeamSize, faction_label, matchmaker_addr_for,
    normalize_matchmaker_addr, rank_title, ranked_map_pool, session_addr_on,
};
use poz2_sim::AiLevel;

use super::player_auth::{AuthState, PlayerAuth, starts_search};
use super::{
    BRASS, BRASS_DIM, BUTTON_TEXT, FIELD_BG, GO, GO_EDGE, INK, LobbyState, MODAL_SCRIM, MUTED,
    NetMode, PANEL_BG, PAPER, PARCHMENT, PLATE_BG, ROW_BG, STEEL_EDGE, ai_level_tier, button_hover_style, host_match,
    join_match, map_stem_title, set_display, spawn_paper_header, widgets,
};
use crate::party_and_ladder::{self, Sheet, SocialState};
use crate::player_cards::{MatchFoundAlert, PlayerCardRegistry, PlayerCardView};
use crate::site_ladder::{SiteLadder, merged, record_label};
use crate::ui_chrome::{Chrome, NoChrome, Plate};
use widgets::row;

/// Rows the Browse Matches list shows.
pub const BROWSER_ROWS: usize = 10;
/// Rows of the automatch leaderboard.
pub const LEADER_ROWS: usize = 10;
/// Map veto buttons (the largest ranked pool has 16 maps).
pub const VETO_BUTTONS: usize = 16;
/// How long one server may take to answer the browser.
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
/// Environment variable naming a community directory (a URL or a local JSON file).
pub const DIRECTORY_ENV: &str = "POZ2_SERVER_DIRECTORY";

/// The AI levels with a name of their own; the stepper beside them reaches the rest.
const AI_PRESETS: [(&str, u8); 5] = [("Easy", 4), ("Standard", 8), ("Hard", 12), ("Expert", 16), ("Brutal", 20)];

const ALLIED_TINT: Color = Color::srgb(0.16, 0.25, 0.36);
const AXIS_TINT: Color = Color::srgb(0.33, 0.15, 0.13);
const GOOD: Color = Color::srgb(0.45, 0.86, 0.40);
const BAD: Color = Color::srgb(0.97, 0.34, 0.27);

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
    /// A row of the leaderboard.
    Of(LadderStanding),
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
    /// Scroll the lobby sidebar down to the room code on the next frame.
    pub reveal_room: bool,
    pub p2p_status: String,
    /// The seat to reclaim once the tunnel to a left room is up again.
    pub(super) p2p_rejoin_token: Option<String>,
    pending_host: Option<Pending<Result<P2pTunnelHost, String>>>,
    /// The dialled tunnel, with the ticket it was dialled by.
    pending_guest: Option<Pending<Result<(String, P2pTunnelGuest), String>>>,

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

    /// *Host Match* lists the match for everyone instead of opening a room-code room.
    pub host_public: bool,
    /// *Host Match* (public) waits for the server list.
    public_host_wanted: bool,
    /// This machine hosts the public match itself, so it also has to list it.
    pub(super) list_self_host: bool,
    pub(super) self_listing: Option<MatchmakerServer>,
    /// A line about the last server the player asked to join or host on.
    pub host_status: String,

    pub automatch_open: bool,
    pub am_mode: TeamSize,
    /// Index into [`LADDER_FACTIONS`].
    pub am_faction: usize,
    pub am_vetoes: Vec<String>,
    pub am_client: Option<DirectoryClient>,
    pending_mm: Option<Pending<Result<DirectoryClient, String>>>,
    /// Sent once the matchmaker connection is up.
    outbox: Vec<DirectoryMsg>,
    pub queue: Option<QueueStatus>,
    /// When the running search started, on this machine's clock.
    pub am_since: Option<Instant>,
    /// Round trip to the matchmaker.
    pub am_ping_ms: Option<u32>,
    am_ping_sent: Option<(u32, Instant)>,
    pub am_status: String,
    /// Search for a match against the AI, at this level.
    pub am_vs_ai: bool,
    pub am_ai_level: u8,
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
    /// Who this player is to the matchmaker.
    pub auth: PlayerAuth,
    /// The local player's card, with their CoH2 rank.
    pub my_card: Option<PlayerCard>,
    /// The server answers in order.
    cards_asked: VecDeque<CardAsked>,
    /// The card of a leaderboard player, to be opened.
    found_card: Option<PlayerCardView>,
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
            host_public: false,
            public_host_wanted: false,
            list_self_host: false,
            self_listing: None,
            host_status: String::new(),
            automatch_open: false,
            am_mode: TeamSize::OneVOne,
            am_faction: 0,
            am_vetoes: Vec::new(),
            am_client: None,
            pending_mm: None,
            outbox: Vec::new(),
            queue: None,
            am_since: None,
            am_ping_ms: None,
            am_ping_sent: None,
            am_status: "Pick a queue, an army and up to three maps to veto.".into(),
            am_vs_ai: false,
            am_ai_level: AiLevel::DEFAULT,
            searching_vs_ai: false,
            am_notice: None,
            requeue_expected: false,
            room_called_off: false,
            match_found: false,
            auth: PlayerAuth::default(),
            my_card: None,
            cards_asked: VecDeque::new(),
            found_card: None,
            link_note: String::new(),
            link_status: None,
            link_watch: None,
            site: SiteLadder::default(),
            leaderboard: Vec::new(),
            standings: Vec::new(),
            last_change: None,
            matchmaker: String::new(),
            social: SocialState::default(),
        }
    }
}

impl OnlineState {
    pub fn faction(&self) -> &'static str {
        LADDER_FACTIONS[self.am_faction.min(LADDER_FACTIONS.len() - 1)]
    }

    pub fn p2p_busy(&self) -> bool {
        self.pending_host.is_some() || self.pending_guest.is_some()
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

    pub fn searching(&self) -> bool {
        self.queue.is_some() || self.am_since.is_some()
    }

    /// How long the running search has taken.
    pub fn search_time(&self) -> Option<Duration> {
        match (self.am_since, &self.queue) {
            (Some(since), _) => Some(since.elapsed()),
            (None, Some(q)) => Some(Duration::from_millis(q.waited_ms)),
            (None, None) => None,
        }
    }

    /// `SEARCHING 2v2 AS OKW  1:07`, while a search runs.
    pub fn search_line(&self) -> Option<String> {
        let secs = self.search_time()?.as_secs();
        Some(format!(
            "SEARCHING {}{} AS {}   {}:{:02}",
            self.am_mode.label(),
            if self.searching_vs_ai { " VS. AI" } else { "" },
            faction_label(self.faction()).to_uppercase(),
            secs / 60,
            secs % 60
        ))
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
        self.queue.is_some() && self.searching_vs_ai && self.am_mode != TeamSize::OneVOne && leads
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

    /// The matchmaker connection is being made.
    pub(crate) fn dialing(&self) -> bool {
        self.pending_mm.is_some()
    }

    pub(crate) fn stop_search(&mut self) {
        self.queue = None;
        self.am_since = None;
    }

    /// The browser rows that pass the filters: open and compatible first, then by ping.
    pub fn visible_rows(&self) -> Vec<&BrowserRow> {
        let mut rows: Vec<&BrowserRow> = self.rows.iter().filter(|r| self.filter.accepts(&r.listing)).collect();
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
    fn army_row(&self, i: usize) -> Option<LadderStanding> {
        if !self.automatch_open {
            return None;
        }
        merged(&self.leaderboard, &self.site.army_board.rows, self.am_mode, LEADER_ROWS).into_iter().nth(i)
    }

    /// The best of the local player's ladder rows.
    pub fn best_standing(&self) -> Option<&LadderStanding> {
        self.standings.iter().max_by(|a, b| a.elo.total_cmp(&b.elo))
    }
}

/// `RANK 7 | Private | 1,183 Elo | 5W 3L` for a ladder row.
pub fn rank_badge_text(row: &LadderStanding) -> String {
    format!(
        "RANK {} | {} | {:.0} Elo | {}W {}L ({} {})",
        row.rank,
        rank_title(row.rank),
        row.elo,
        row.wins,
        row.losses,
        row.mode.label(),
        faction_label(&row.faction)
    )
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
    RoomCode::looks_like_code(text) || super::is_room_code(text)
}

/// *Host Online (P2P)*: host the LAN match (if not already) and open a room in front of it.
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

/// *Join Room Code*: dial the room in the address field (or on the clipboard).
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
                    "Type or paste (Ctrl+V) the host's room code into the address field, then Join Room Code."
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
            (_, None) => return Err("no server to look the short code up; ask for the long one (POZ2-...)".to_string()),
            (_, Some(server)) => {
                poz2_net::resolve_room_code(&server, &typed, ROOM_CODE_TIMEOUT).map_err(|e| format!("{e:#}"))?
            }
        };
        let tunnel = P2pTunnelGuest::connect(&ticket, network, P2P_CONNECT_TIMEOUT).map_err(|e| format!("{e:#}"))?;
        Ok((ticket, tunnel))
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

/// *Host Match*, public or private.
pub fn host_online(online: &mut OnlineState, lobby: &mut LobbyState) {
    if !online.host_public {
        if online.p2p_host.is_none() {
            host_p2p(online, lobby);
        }
        return;
    }
    if !matches!(lobby.net, NetMode::Offline) {
        online.host_status = "You are in a room already; leave it before hosting a public match.".into();
        return;
    }
    online.public_host_wanted = true;
    online.host_status = "Looking for a server to host on...".into();
    refresh_browser(online, lobby);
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
        online.host_status = format!("Hosting {} on {}, listed for everyone.", row.listing.mode, row.server_name);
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
    if let Some(rx) = &online.pending_guest {
        match rx.try_recv() {
            Ok(Ok((ticket, tunnel))) => {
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
            let answered = result.asked.saturating_sub(result.failed.iter().filter(|(n, _)| n != "Community directory").count());
            online.browser_status = if result.asked == 0 {
                "No servers to ask: set a server address, or a community directory (POZ2_SERVER_DIRECTORY).".into()
            } else {
                let mut line = format!("{} match(es) from {answered} of {} server(s).", online.rows.len(), result.asked);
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
    let Some(row) = online.visible_rows().get(index).map(|r| (*r).clone()) else {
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
    if ok {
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
    lobby.fill_empty_server_addr();
    if online.social.party.is_some() && online.am_client.as_ref().is_some_and(|c| c.is_connected()) {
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

/// Prove the player's name to the connected matchmaker, if it asked and does not know it yet.
fn prove_identity(online: &mut OnlineState, lobby: &LobbyState) {
    let client = online.am_client.as_ref().filter(|c| c.is_connected());
    if let (Some(client), Some(key)) = (client, &lobby.identity) {
        online.auth.prove(client, key, &lobby.player_name);
    }
}

/// Send `msg`, as soon as there is a connection and it may go out.
pub(crate) fn send_mm(online: &mut OnlineState, msg: DirectoryMsg) {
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

/// Ask for the card of the player in `row` and open it when it comes.
pub(crate) fn look_up_card(online: &mut OnlineState, row: LadderStanding) {
    let (name, mode, faction) = (row.name.clone(), row.mode, Some(row.faction.clone()));
    if online.am_client.is_none() && online.pending_mm.is_none() {
        // No server to ask: the row is a card, and the community site fills it in.
        online.found_card = Some(PlayerCardView::from_standing(&row));
        return;
    }
    online.cards_asked.push_back(CardAsked::Of(row));
    send_mm(online, DirectoryMsg::GetPlayerCard { name, mode, faction });
}

/// The connection is gone: what was asked on it gets no answer, what waits to be sent does.
fn forget_sent_cards(online: &mut OnlineState) {
    let waiting = online.outbox.iter().filter(|m| matches!(m, DirectoryMsg::GetPlayerCard { .. })).count();
    let sent = online.cards_asked.len().saturating_sub(waiting);
    online.cards_asked.drain(..sent);
}

fn card_arrived(online: &mut OnlineState, card: Option<PlayerCard>) {
    match online.cards_asked.pop_front() {
        Some(CardAsked::Own) => online.my_card = card,
        Some(CardAsked::Of(row)) => {
            let known = card.map(|card| PlayerCardView { faction: row.faction.clone(), ..PlayerCardView::from_card(&card) });
            online.found_card = Some(known.unwrap_or_else(|| PlayerCardView::from_standing(&row)));
        }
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
    let req = AutomatchRequest {
        name: lobby.player_name.clone(),
        mode: online.am_mode,
        faction: online.faction().to_string(),
        vetoes: online.am_vetoes.clone(),
        client_version: poz2_version::wire_version(),
        stats_hash: lobby.stats_hash.clone(),
        pubkey_hex: lobby.pubkey_hex(),
        vs_ai: online.am_vs_ai,
        ai_difficulty: online.am_ai_level,
    };
    send_mm(online, DirectoryMsg::QueueAutomatch(req));
    online.am_since = Some(Instant::now());
    search_begins(online);
    online.am_status = format!(
        "Searching for a {} match{} as {}...",
        online.am_mode.label(),
        if online.am_vs_ai { " against the AI" } else { "" },
        faction_label(online.faction())
    );
}

/// The player starts a search of the kind the panel is set to.
pub(crate) fn search_begins(online: &mut OnlineState) {
    online.searching_vs_ai = online.am_vs_ai;
    online.am_notice = None;
    online.requeue_expected = false;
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

/// Toggle a map veto (at most three, all from the queue's pool).
pub fn toggle_veto(online: &mut OnlineState, map: &str) {
    if let Some(i) = online.am_vetoes.iter().position(|v| v == map) {
        online.am_vetoes.remove(i);
    } else if online.am_vetoes.len() < poz2_net::MAX_VETOES_PER_PLAYER {
        online.am_vetoes.push(map.to_string());
    } else {
        online.am_status = format!("At most {} vetoes: clear one first.", poz2_net::MAX_VETOES_PER_PLAYER);
    }
}

/// Handle one matchmaker message.
pub fn apply_mm_message(online: &mut OnlineState, lobby: &mut LobbyState, msg: DirectoryMsg) {
    match msg {
        // A confirmation that crossed a Cancel on the way starts nothing.
        DirectoryMsg::Queued(_) if online.am_since.is_none() && !online.requeue_expected => {}
        DirectoryMsg::Queued(status) => {
            online.am_since.get_or_insert_with(Instant::now);
            online.requeue_expected = false;
            online.am_status = format!("{} in queue  |  within {:.0} Elo of yours", status.queued, status.search_range);
            online.queue = Some(status);
        }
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
        DirectoryMsg::AuthResult { ok, steam_linked, global_elo, message, .. } => {
            online.auth.finished(if ok {
                AuthState::Verified { steam_linked, global_elo }
            } else {
                AuthState::Failed(message)
            });
            ask_own_card(online, lobby);
        }
        DirectoryMsg::PlayerCard(card) => card_arrived(online, card),
        DirectoryMsg::MatchAborted { reason, dodgers, priority_requeue } => {
            match_called_off(online, lobby, &reason, &dodgers, priority_requeue);
        }
        DirectoryMsg::MatchFound { mode, map, port, team, roster, .. } => {
            online.stop_search();
            online.am_notice = None;
            online.requeue_expected = false;
            online.match_found = true;
            // The match's room is part of the menu.
            lobby.open = true;
            // The session keeps the army this seat queued with, so the loadout is that army's.
            super::session_room::field_army(lobby, online.faction());
            // Names only: the enemy's armies show on the loading screen.
            let foes: Vec<&str> = roster[usize::from(1 - team.min(1))].iter().map(|(name, _)| name.as_str()).collect();
            // The address box keeps the server: its next matchmaker is not beside this session.
            request_session(lobby, session_addr_on(&online.matchmaker, port), Some(mode), false);
            online.social.open = None;
            online.am_status = format!(
                "Match found! {} on {} against {}. Joining...",
                mode.label(),
                map_stem_title(&map),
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
        DirectoryMsg::Error { message } => {
            // What a member of a searching party may not do does not end the party's search.
            if !online.social.party.as_ref().is_some_and(|p| p.queued) {
                online.stop_search();
            }
            online.am_status = format!("Matchmaker: {message}");
            online.social.party_status = message;
        }
        other => party_and_ladder::apply_message(online, other),
    }
}

/// Somebody left the room of the found match or never came: leave it too, say what happened,
/// and show the panel the search goes on in.
fn match_called_off(online: &mut OnlineState, lobby: &mut LobbyState, reason: &str, dodgers: &[String], requeue: bool) {
    online.stop_search();
    lobby.pending_server_session = None;
    online.room_called_off = true;
    online.requeue_expected = requeue;
    let notice = if requeue {
        format!("Match aborted ({} left) \u{2014} returned to priority queue, 0 Elo lost", dodgers.join(", "))
    } else {
        format!("Match aborted: {reason}")
    };
    lobby.status_text.clone_from(&notice);
    online.host_status.clone_from(&notice);
    online.am_status = if requeue { "Searching again..." } else { "Find a match when you are ready." }.into();
    online.am_notice = Some((notice, requeue));
    online.browser_open = false;
    if online.social.party.is_some() {
        online.social.open = Some(Sheet::Party);
    } else {
        online.social.open = None;
        online.automatch_open = true;
    }
}

/// Ask for the session at `addr`, whatever the address box says.
pub(crate) fn request_session(lobby: &mut LobbyState, addr: String, size: Option<TeamSize>, spectator: bool) {
    lobby.ranked.status = format!("Connecting to poz2-server at {addr}...");
    lobby.pending_server_session = Some(super::ServerSessionRequest {
        addr,
        self_host: false,
        spectator,
        player_name: lobby.player_name.clone(),
        size: size.unwrap_or(lobby.ranked.size),
        mode: lobby.ranked.mode,
        data_dir: None,
        pubkey_hex: lobby.pubkey_hex(),
    });
}

/// `4p_semois` as `Semois`.
pub(crate) fn map_title(stem: &str) -> String {
    if stem.is_empty() { "Map not drafted".into() } else { map_stem_title(stem) }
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

fn poll_automatch(online: &mut OnlineState, lobby: &mut LobbyState) {
    if let Some(rx) = &online.pending_mm {
        match rx.try_recv() {
            Ok(Ok(client)) => {
                online.pending_mm = None;
                online.auth.connected(lobby.identity.is_some());
                online.am_client = Some(client);
                for msg in std::mem::take(&mut online.outbox) {
                    send_mm(online, msg);
                }
            }
            Ok(Err(err)) => {
                online.pending_mm = None;
                online.outbox.clear();
                forget_sent_cards(online);
                online.stop_search();
                online.am_status = format!(
                    "No matchmaker at {} ({err}). Set the server address (Ranked panel) to a poz2-server.",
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
        forget_sent_cards(online);
        online.requeue_expected = false;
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
    HostP2p,
    JoinP2p,
    /// Join the room code or address on the clipboard.
    PasteJoin,
    CopyCode,
    HostPublic,
    HostPrivate,
    /// Host as [`Self::HostPublic`] or [`Self::HostPrivate`] says.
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
    AmFaction(u8),
    AmVeto(u8),
    AmFind,
    AmCancel,
    AmRefresh,
    /// The next server of the community directory.
    AmServer,
    /// Edit the queued army's commanders and bulletins.
    AmLoadout,
    /// Search for a match against other players (`false`) or against the AI.
    AmOpponents(bool),
    /// Index into [`AI_PRESETS`].
    AmAiPreset(u8),
    AmAiLower,
    AmAiHigher,
    /// Computers take the seats of the teammates still missing.
    AmLaunchNow,
    LinkSteam,
}

/// Texts the M78 sync writes.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum M78Text {
    RoomCode,
    P2pStatus,
    LobbyRank,
    HostP2pLabel,
    BrowserStatus,
    BrowserSearch,
    BrowserOpenOnly,
    BrowserCell { row: u8, col: u8 },
    AmStatus,
    AmTimer,
    AmServer,
    AmLoadout,
    HostStatus,
    AmVetoTitle,
    AmVeto(u8),
    AmRank,
    AmLeader(u8),
    AmAiLevel,
    AmNotice,
    AmIdentity,
    PostgameRank,
}

/// The two modals.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum M78Layer {
    Browser,
    Automatch,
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
    ("Server", 120.0),
    ("Match", 150.0),
    ("Host", 100.0),
    ("Map", 150.0),
    ("Mode", 44.0),
    ("Players", 60.0),
    ("Ping", 52.0),
    ("Build", 104.0),
    ("Status", 72.0),
];

fn text_node(parent: &mut ChildBuilder<'_>, text: &str, size: f32, color: Color, role: Option<M78Text>, width: Option<f32>) {
    match role {
        Some(role) => widgets::text(parent, text, size, color, width, role),
        None => widgets::text(parent, text, size, color, width, ()),
    }
}

#[allow(clippy::too_many_arguments)]
fn button(
    parent: &mut ChildBuilder<'_>,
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
pub(crate) fn spawn_room_code(r: &mut ChildBuilder<'_>, min_height: f32, size: f32) {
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
        BorderColor(STEEL_EDGE),
    ))
    .with_children(|field| {
        field.spawn((
            Text::new("No online room"),
            TextFont { font_size: size, ..default() },
            TextColor(MUTED),
            TextLayout::new_with_linebreak(bevy::text::LineBreak::AnyCharacter),
            Node { min_width: Val::Px(0.0), max_width: Val::Percent(100.0), ..default() },
            FocusPolicy::Pass,
            PickingBehavior::IGNORE,
            M78Text::RoomCode,
        ));
    });
}

/// The sidebar's online block: the P2P room and the rank badge.
pub fn spawn_online_controls(col: &mut ChildBuilder<'_>) {
    col.spawn(row(4.0)).with_children(|r| {
        button(r, M78Button::HostP2p, "Host Online (P2P)", Some(M78Text::HostP2pLabel), Val::Percent(49.0), 32.0, 12.0, Color::srgb(0.14, 0.27, 0.34), STEEL_EDGE);
        button(r, M78Button::JoinP2p, "Join Room Code", None, Val::Percent(49.0), 32.0, 12.0, Color::srgb(0.15, 0.25, 0.19), STEEL_EDGE);
    });
    col.spawn(row(4.0)).with_children(|r| {
        spawn_room_code(r, 26.0, 12.0);
        button(r, M78Button::CopyCode, "Copy", None, Val::Px(58.0), 26.0, 12.0, ROW_BG, BRASS);
    });
    text_node(col, "", 11.0, MUTED, Some(M78Text::P2pStatus), None);
    text_node(col, "UNRANKED", 12.0, BRASS, Some(M78Text::LobbyRank), None);
}

/// Browse Matches and Automatch, pinned in the sidebar footer above Resume Match so they
/// show without scrolling.
pub fn spawn_online_footer(col: &mut ChildBuilder<'_>) {
    col.spawn(row(4.0)).with_children(|r| {
        button(r, M78Button::OpenBrowser, "Browse Matches", None, Val::Percent(49.0), 32.0, 12.0, ROW_BG, BRASS);
        button(r, M78Button::OpenAutomatch, "Automatch", None, Val::Percent(49.0), 32.0, 12.0, BRASS_DIM, GO_EDGE);
    });
}

/// Whether *Host Match* lists the match for everyone or keeps it to its room code.
fn spawn_host_toggle(r: &mut ChildBuilder<'_>) {
    button(r, M78Button::HostPublic, "Host Public", None, Val::Px(110.0), 36.0, 13.0, ROW_BG, STEEL_EDGE);
    button(r, M78Button::HostPrivate, "Host Private", None, Val::Px(110.0), 36.0, 13.0, ROW_BG, STEEL_EDGE);
}

/// *vs. Players* or *vs. AI*.
pub(crate) fn spawn_opponents(r: &mut ChildBuilder<'_>) {
    for (vs_ai, label) in [(false, "vs. Players"), (true, "vs. AI")] {
        button(r, M78Button::AmOpponents(vs_ai), label, None, Val::Px(98.0), 32.0, 13.0, ROW_BG, STEEL_EDGE);
    }
}

/// The AI's level: five by name, all twenty by steps.
pub(crate) fn spawn_ai_level_row(parent: &mut ChildBuilder<'_>) {
    parent.spawn((AiLevelRow, Node { display: Display::None, ..row(4.0) })).with_children(|r| {
        for (i, (label, _)) in AI_PRESETS.into_iter().enumerate() {
            button(r, M78Button::AmAiPreset(i as u8), label, None, Val::Px(72.0), 30.0, 12.0, ROW_BG, STEEL_EDGE);
        }
        button(r, M78Button::AmAiLower, "-", None, Val::Px(28.0), 30.0, 15.0, ROW_BG, BRASS);
        button(r, M78Button::AmAiHigher, "+", None, Val::Px(28.0), 30.0, 15.0, ROW_BG, BRASS);
        text_node(r, "", 12.0, PAPER, Some(M78Text::AmAiLevel), Some(100.0));
    });
}

pub(crate) fn spawn_launch_now(r: &mut ChildBuilder<'_>) {
    let label = "LAUNCH NOW WITH AI TEAMMATES";
    button(r, M78Button::AmLaunchNow, label, None, Val::Px(300.0), 44.0, 14.0, GO, GO_EDGE);
}

pub(crate) fn spawn_link_steam(r: &mut ChildBuilder<'_>) {
    let label = "Link Steam / Import CoH2 Rank";
    button(r, M78Button::LinkSteam, label, None, Val::Px(250.0), 30.0, 13.0, ROW_BG, BRASS);
}

/// The riveted frame of an online window.
#[derive(Component)]
pub(crate) struct OnlineFrame;

/// The dark sheet in it that everything is written on: the steel plate has a bright seam down
/// its middle, which stood behind the text as a white stripe.
#[derive(Component)]
pub(crate) struct OnlineSlate;

/// Width of the frame that shows round [`OnlineSlate`], px.
pub(crate) const ONLINE_FRAME_PX: f32 = 12.0;

fn modal_scrim(root: &mut ChildBuilder<'_>, layer: M78Layer, width: f32, body: impl FnOnce(&mut ChildBuilder<'_>)) {
    root.spawn((
        layer,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(MODAL_SCRIM),
        ZIndex(209),
        GlobalZIndex(209),
        FocusPolicy::Block,
    ))
    .with_children(|scrim| {
        scrim
            .spawn((
                OnlineFrame,
                Node {
                    width: Val::Px(width),
                    max_width: Val::Percent(96.0),
                    max_height: Val::Percent(94.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    padding: UiRect::all(Val::Px(ONLINE_FRAME_PX)),
                    border: UiRect::all(Val::Px(2.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                Chrome::Plate(Plate::Window),
                BackgroundColor(PANEL_BG),
                BorderColor(STEEL_EDGE),
            ))
            .with_children(|frame| {
                frame
                    .spawn((
                        OnlineSlate,
                        Node {
                            min_height: Val::Px(0.0),
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Stretch,
                            padding: UiRect::all(Val::Px(8.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            row_gap: Val::Px(6.0),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        NoChrome,
                        BackgroundColor(crate::gui::OPTIONS_SLATE),
                        BorderColor(Color::srgba(0.01, 0.012, 0.016, 0.95)),
                    ))
                    .with_children(body);
            });
    });
}

/// The Browse Matches and Automatch modals, children of the lobby root.
pub fn spawn_online_modals(root: &mut ChildBuilder<'_>) {
    modal_scrim(root, M78Layer::Browser, 1134.0, |m| {
        spawn_paper_header(m, "BROWSE MATCHES");
        m.spawn(row(6.0)).with_children(|r| {
            for (i, label) in ["All", "1v1", "2v2", "3v3", "4v4"].into_iter().enumerate() {
                button(r, M78Button::BrowserMode(i as u8), label, None, Val::Px(58.0), 30.0, 13.0, ROW_BG, STEEL_EDGE);
            }
            button(r, M78Button::BrowserOpenOnly, "Open only: Off", Some(M78Text::BrowserOpenOnly), Val::Px(130.0), 30.0, 12.0, ROW_BG, STEEL_EDGE);
            r.spawn((
                Button,
                M78Button::BrowserSearch,
                Node {
                    flex_grow: 1.0,
                    height: Val::Px(30.0),
                    align_items: AlignItems::Center,
                    padding: UiRect::horizontal(Val::Px(8.0)),
                    border: UiRect::all(Val::Px(1.5)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(FIELD_BG),
                BorderColor(STEEL_EDGE),
                FocusPolicy::Block,
            ))
            .with_children(|f| text_node(f, "Search map or room...", 13.0, MUTED, Some(M78Text::BrowserSearch), None));
            button(r, M78Button::BrowserRefresh, "Refresh", None, Val::Px(96.0), 30.0, 13.0, ROW_BG, BRASS);
        });
        m.spawn((row(6.0), BackgroundColor(Color::srgba(0.55, 0.42, 0.24, 0.30))))
            .with_children(|head| {
                for (label, w) in BROWSER_COLS {
                    text_node(head, label, 12.0, PARCHMENT, None, Some(w));
                }
            });
        for i in 0..BROWSER_ROWS as u8 {
            m.spawn((
                M78BrowserRow(i),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(30.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    padding: UiRect::horizontal(Val::Px(4.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(ROW_BG),
                BorderColor(STEEL_EDGE),
            ))
            .with_children(|line| {
                for (col, (_, w)) in BROWSER_COLS.into_iter().enumerate() {
                    text_node(line, "", 12.0, PAPER, Some(M78Text::BrowserCell { row: i, col: col as u8 }), Some(w));
                }
                line.spawn(Node { flex_grow: 1.0, ..default() });
                button(line, M78Button::BrowserJoin(i), "Join", None, Val::Px(64.0), 24.0, 12.0, GO, GO_EDGE);
            });
        }
        text_node(m, "", 12.0, MUTED, Some(M78Text::BrowserStatus), None);
        text_node(
            m,
            "Servers come from the address in the Ranked panel and an optional community directory (POZ2_SERVER_DIRECTORY or \"directory\" in server.json).",
            11.0,
            MUTED,
            None,
            None,
        );
        m.spawn(row(6.0)).with_children(|r| {
            spawn_host_toggle(r);
            button(r, M78Button::HostMatch, "HOST MATCH", None, Val::Px(170.0), 36.0, 14.0, GO, GO_EDGE);
            text_node(r, "", 12.0, PAPER, Some(M78Text::HostStatus), Some(470.0));
            r.spawn(Node { flex_grow: 1.0, ..default() });
            button(r, M78Button::CloseBrowser, "Close", None, Val::Px(140.0), 36.0, 14.0, PLATE_BG, STEEL_EDGE);
        });
    });

    modal_scrim(root, M78Layer::Automatch, 1134.0, |m| {
        spawn_paper_header(m, "AUTOMATCH");
        m.spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(14.0),
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|cols| {
            cols.spawn(Node {
                width: Val::Px(604.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            })
            .with_children(|left| {
                text_node(left, "Queue", 13.0, BRASS, None, None);
                left.spawn(row(6.0)).with_children(|r| {
                    for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
                        button(r, M78Button::AmMode(i as u8), mode.label(), None, Val::Px(80.0), 32.0, 14.0, ROW_BG, STEEL_EDGE);
                    }
                    spawn_opponents(r);
                });
                spawn_ai_level_row(left);
                text_node(left, "Army", 13.0, BRASS, None, None);
                left.spawn(row(6.0)).with_children(|r| {
                    for (i, code) in LADDER_FACTIONS.into_iter().enumerate() {
                        let tint = if poz2_net::ladder::faction_is_allied(code) == Some(true) { ALLIED_TINT } else { AXIS_TINT };
                        button(r, M78Button::AmFaction(i as u8), faction_label(code), None, Val::Px(104.0), 32.0, 13.0, tint, STEEL_EDGE);
                    }
                });
                text_node(left, "Map vetoes", 13.0, BRASS, Some(M78Text::AmVetoTitle), None);
                left.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(4.0),
                    row_gap: Val::Px(4.0),
                    ..default()
                })
                .with_children(|grid| {
                    for i in 0..VETO_BUTTONS as u8 {
                        button(grid, M78Button::AmVeto(i), "", Some(M78Text::AmVeto(i)), Val::Px(147.0), 28.0, 11.0, ROW_BG, STEEL_EDGE);
                    }
                });
                text_node(left, "Loadout", 13.0, BRASS, None, None);
                text_node(left, "", 12.0, PAPER, Some(M78Text::AmLoadout), None);
                text_node(left, "", 12.0, MUTED, Some(M78Text::AmServer), None);
                left.spawn(row(8.0)).with_children(|r| {
                    button(r, M78Button::AmLoadout, "Edit Loadout", None, Val::Px(140.0), 32.0, 13.0, ROW_BG, BRASS);
                    button(r, M78Button::AmServer, "Next Server", None, Val::Px(140.0), 32.0, 13.0, ROW_BG, STEEL_EDGE);
                });
                text_node(left, "", 20.0, GO_EDGE, Some(M78Text::AmTimer), None);
                text_node(left, "", 14.0, GO_EDGE, Some(M78Text::AmNotice), None);
                text_node(left, "", 13.0, PAPER, Some(M78Text::AmStatus), None);
                left.spawn(row(8.0)).with_children(|r| {
                    button(r, M78Button::AmFind, "FIND MATCH", None, Val::Px(220.0), 44.0, 17.0, GO, GO_EDGE);
                    button(r, M78Button::AmCancel, "CANCEL SEARCH", None, Val::Px(220.0), 44.0, 17.0, Color::srgb(0.42, 0.12, 0.10), GO_EDGE);
                    spawn_launch_now(r);
                });
            });
            cols.spawn((
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    min_width: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(3.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    border: UiRect::all(Val::Px(1.5)),
                    ..default()
                },
                NoChrome,
                BackgroundColor(ROW_BG),
                BorderColor(BRASS),
            ))
            .with_children(|right| {
                text_node(right, "YOU", 12.0, MUTED, None, None);
                text_node(right, "", 13.0, MUTED, Some(M78Text::AmIdentity), None);
                spawn_link_steam(right);
                right.spawn(Node { height: Val::Px(6.0), ..default() });
                text_node(right, "YOUR RANK", 12.0, MUTED, None, None);
                text_node(right, "UNRANKED", 15.0, BRASS, Some(M78Text::AmRank), None);
                right.spawn(Node { height: Val::Px(6.0), ..default() });
                text_node(right, "LEADERBOARD", 12.0, MUTED, None, None);
                for i in 0..LEADER_ROWS as u8 {
                    text_node(right, "", 12.0, PAPER, Some(M78Text::AmLeader(i)), None);
                }
                right.spawn(Node { height: Val::Px(6.0), ..default() });
                button(right, M78Button::AmRefresh, "Refresh Ladder", None, Val::Px(160.0), 28.0, 12.0, ROW_BG, BRASS);
            });
        });
        m.spawn(row(6.0)).with_children(|r| {
            text_node(
                r,
                "Allies meet Axis. The server pairs you by Elo on a map nobody vetoed; Rank 1-20 follows your Elo for each army and queue.",
                11.0,
                MUTED,
                None,
                Some(800.0),
            );
            r.spawn(Node { flex_grow: 1.0, ..default() });
            button(r, M78Button::CloseAutomatch, "Close", None, Val::Px(140.0), 36.0, 14.0, PLATE_BG, STEEL_EDGE);
        });
    });
}

/// The post-match rank badge (a child of the victory banner and the stats dossier).
pub fn spawn_postgame_rank_badge(parent: &mut ChildBuilder<'_>) {
    parent
        .spawn((
            M78PostgameBadge,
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
            BorderColor(GO_EDGE),
        ))
        .with_children(|badge| text_node(badge, "", 15.0, GO_EDGE, Some(M78Text::PostgameRank), None));
}

/// Apply one click.
pub fn apply_online_button(online: &mut OnlineState, lobby: &mut LobbyState, button: M78Button) {
    match button {
        M78Button::HostP2p => host_p2p(online, lobby),
        M78Button::JoinP2p => join_p2p(online, lobby, crate::startup::read_clipboard),
        M78Button::PasteJoin => paste_and_join(online, lobby, crate::startup::read_clipboard),
        M78Button::HostPublic => online.host_public = true,
        M78Button::HostPrivate => online.host_public = false,
        M78Button::HostMatch => host_online(online, lobby),
        M78Button::CopyCode => {
            online.p2p_status = match &online.room_code {
                Some(code) if crate::startup::write_clipboard(code) => "Room code copied. Paste it to your friends.".into(),
                Some(_) => "The clipboard cannot be reached here; read the code out instead.".into(),
                None => "Host Online (P2P) first: it makes a room code.".into(),
            };
        }
        M78Button::OpenBrowser => {
            online.social.open = None;
            online.browser_open = true;
            online.automatch_open = false;
            lobby.editing_join_addr = false;
            refresh_browser(online, lobby);
        }
        // A party queues from its own panel.
        M78Button::OpenAutomatch if online.social.party.is_some() => party_and_ladder::open_sheet(online, lobby, Sheet::Party),
        M78Button::OpenAutomatch => {
            online.social.open = None;
            online.automatch_open = true;
            online.browser_open = false;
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
        M78Button::CloseAutomatch => online.automatch_open = false,
        M78Button::BrowserMode(i) => {
            online.filter.mode = i.checked_sub(1).and_then(|m| TeamSize::AUTOMATCH.get(usize::from(m)).copied());
        }
        M78Button::BrowserOpenOnly => online.filter.open_only = !online.filter.open_only,
        M78Button::BrowserSearch => online.editing_search = !online.editing_search,
        M78Button::BrowserRefresh => refresh_browser(online, lobby),
        M78Button::BrowserJoin(i) => {
            join_listing(online, lobby, usize::from(i));
        }
        M78Button::AmMode(i) => {
            if !online.searching()
                && let Some(mode) = TeamSize::AUTOMATCH.get(usize::from(i)).copied()
                && mode != online.am_mode
            {
                online.am_mode = mode;
                online.am_vetoes.clear();
                online.leaderboard.clear();
                request_ladder(online, lobby);
            }
        }
        M78Button::AmFaction(i) => {
            if !online.searching() && usize::from(i) < LADDER_FACTIONS.len() && usize::from(i) != online.am_faction {
                online.am_faction = usize::from(i);
                online.leaderboard.clear();
                request_ladder(online, lobby);
            }
        }
        M78Button::AmVeto(i) => {
            if !online.searching()
                && let Some(map) = ranked_map_pool(online.am_mode).get(usize::from(i)).cloned()
            {
                toggle_veto(online, &map);
            }
        }
        M78Button::AmFind => {
            if !online.searching() {
                find_match(online, lobby);
            }
        }
        M78Button::AmCancel => cancel_match(online),
        M78Button::AmOpponents(vs_ai) => {
            if !online.searching() {
                online.am_vs_ai = vs_ai;
            }
        }
        M78Button::AmAiPreset(i) => {
            if let Some((_, level)) = AI_PRESETS.get(usize::from(i)).filter(|_| !online.searching()) {
                online.am_ai_level = *level;
            }
        }
        M78Button::AmAiLower | M78Button::AmAiHigher => {
            if !online.searching() {
                let up = button == M78Button::AmAiHigher;
                let level = if up { online.am_ai_level.saturating_add(1) } else { online.am_ai_level.saturating_sub(1) };
                online.am_ai_level = AiLevel::new(level).get();
            }
        }
        M78Button::AmLaunchNow => {
            if online.can_launch_with_ai() {
                send_mm(online, DirectoryMsg::LaunchVsAi);
                online.am_status = "Filling your team with AI teammates...".into();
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

/// Background results, matchmaker messages, typing in the search box, Escape and paste.
pub fn poll_online(
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
    keys: Res<ButtonInput<KeyCode>>,
    mut typed: EventReader<KeyboardInput>,
    bridge: Option<ResMut<crate::SessionPeerBridge>>,
    alert: Option<ResMut<MatchFoundAlert>>,
    cards: Option<ResMut<PlayerCardRegistry>>,
) {
    let (online, lobby) = (&mut *online, &mut *lobby);
    poll_p2p(online, lobby);
    poll_browser(online, lobby);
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
    if let Some((card, mut cards)) = online.found_card.take().zip(cards) {
        cards.show_looked_up(card);
    }
    if !lobby.open {
        typed.clear();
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
    if keys.just_pressed(KeyCode::Escape) {
        online.browser_open = false;
        online.automatch_open = false;
        online.editing_search = false;
    }
    if online.browser_open && online.editing_search {
        for ev in typed.read() {
            if !ev.state.is_pressed() {
                continue;
            }
            match &ev.logical_key {
                Key::Enter | Key::Escape => online.editing_search = false,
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
            scroll.offset_y = 100_000.0;
        }
    }
}

fn browser_cell(row: &BrowserRow, col: u8) -> (String, Color) {
    let l = &row.listing;
    match col {
        0 => (row.server_name.clone(), PAPER),
        1 => (l.title.clone(), PAPER),
        2 => (l.host_name.clone(), PAPER),
        3 => (if l.map.is_empty() { "To be drafted".into() } else { map_stem_title(&l.map) }, PAPER),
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

fn veto_label(online: &OnlineState, i: usize) -> Option<(String, bool)> {
    let pool = ranked_map_pool(online.am_mode);
    let map = pool.get(i)?;
    let vetoed = online.am_vetoes.contains(map);
    let title = map_stem_title(map);
    Some((if vetoed { format!("VETO  {title}") } else { title }, vetoed))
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
) {
    for mut node in &mut ai_rows {
        set_display(&mut node, online.am_vs_ai);
    }
    for (layer, mut node) in &mut layers {
        let shown = lobby.open
            && match layer {
                M78Layer::Browser => online.browser_open,
                M78Layer::Automatch => online.automatch_open,
            };
        set_display(&mut node, shown);
    }
    let visible = online.visible_rows();
    for (r, mut node) in &mut rows {
        set_display(&mut node, usize::from(r.0) < visible.len());
    }
    for mut node in &mut badges {
        set_display(&mut node, online.last_change.is_some());
    }
    let pool = ranked_map_pool(online.am_mode);
    for (b, mut bg, mut edge, mut node, interaction) in &mut buttons {
        let (fill, border, shown) = online_button_style(&online, &lobby, *b, &visible, pool.len());
        let (fill, border) = button_hover_style(fill, border, interaction.copied().unwrap_or(Interaction::None));
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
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

fn online_button_style(
    online: &OnlineState,
    lobby: &LobbyState,
    b: M78Button,
    visible: &[&BrowserRow],
    pool: usize,
) -> (Color, Color, bool) {
    let selected = |on: bool, base: Color| if on { (GO, GO_EDGE, true) } else { (base, STEEL_EDGE, true) };
    match b {
        M78Button::HostP2p => {
            if online.p2p_host.is_some() {
                (Color::srgb(0.34, 0.16, 0.12), GO_EDGE, true)
            } else {
                (Color::srgb(0.14, 0.27, 0.34), STEEL_EDGE, true)
            }
        }
        M78Button::JoinP2p => {
            let busy = online.pending_guest.is_some();
            (if busy { BRASS_DIM } else { Color::srgb(0.15, 0.25, 0.19) }, STEEL_EDGE, true)
        }
        M78Button::PasteJoin => {
            let busy = online.pending_guest.is_some();
            (if busy { BRASS_DIM } else { GO }, GO_EDGE, true)
        }
        M78Button::HostPublic => selected(online.host_public, ROW_BG),
        M78Button::HostPrivate => selected(!online.host_public, ROW_BG),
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
            (if can { GO } else { Color::srgb(0.10, 0.10, 0.10) }, if can { GO_EDGE } else { STEEL_EDGE }, row.is_some())
        }
        M78Button::AmMode(i) => selected(TeamSize::AUTOMATCH.get(usize::from(i)) == Some(&online.am_mode), ROW_BG),
        M78Button::AmFaction(i) => {
            let code = LADDER_FACTIONS[usize::from(i).min(LADDER_FACTIONS.len() - 1)];
            let tint = if poz2_net::ladder::faction_is_allied(code) == Some(true) { ALLIED_TINT } else { AXIS_TINT };
            if usize::from(i) == online.am_faction { (tint, GO_EDGE, true) } else { (tint, STEEL_EDGE, true) }
        }
        M78Button::AmVeto(i) => {
            let shown = usize::from(i) < pool;
            let vetoed = veto_label(online, usize::from(i)).is_some_and(|(_, v)| v);
            if vetoed { (Color::srgb(0.36, 0.12, 0.10), BAD, shown) } else { (ROW_BG, STEEL_EDGE, shown) }
        }
        M78Button::AmFind => (GO, GO_EDGE, !online.searching() && !lobby.player_name.trim().is_empty()),
        M78Button::AmCancel => (Color::srgb(0.42, 0.12, 0.10), GO_EDGE, online.searching()),
        M78Button::AmServer => (ROW_BG, STEEL_EDGE, online.servers.len() > 1 && !online.searching()),
        M78Button::AmLoadout => (ROW_BG, BRASS, !online.searching()),
        // While a search runs, only what it searches for stays.
        M78Button::AmOpponents(vs_ai) => {
            let (fill, edge, _) = selected(vs_ai == online.am_vs_ai, ROW_BG);
            (fill, edge, vs_ai == online.am_vs_ai || !online.searching())
        }
        M78Button::AmAiPreset(i) => {
            let on = AI_PRESETS.get(usize::from(i)).is_some_and(|(_, level)| *level == online.am_ai_level);
            let (fill, edge, _) = selected(on, ROW_BG);
            (fill, edge, !online.searching())
        }
        M78Button::AmAiLower | M78Button::AmAiHigher => (ROW_BG, BRASS, !online.searching()),
        M78Button::AmLaunchNow => (GO, GO_EDGE, online.can_launch_with_ai()),
        M78Button::LinkSteam => (ROW_BG, BRASS, lobby.identity.is_some()),
        M78Button::OpenAutomatch => (BRASS_DIM, GO_EDGE, true),
        M78Button::OpenBrowser | M78Button::BrowserRefresh | M78Button::AmRefresh => (ROW_BG, BRASS, true),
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
        M78Text::HostP2pLabel => (
            if online.p2p_host.is_some() { "Close Online Room" } else { "Host Online (P2P)" }.into(),
            BUTTON_TEXT,
        ),
        M78Text::P2pStatus => {
            let failed = online.refused.as_ref() == Some(&online.p2p_status);
            (online.p2p_status.clone(), if failed { BAD } else { MUTED })
        }
        M78Text::LobbyRank => match online.best_standing() {
            Some(row) => (rank_badge_text(row), BRASS),
            None => match online.site.career.as_ref().and_then(|c| c.coh2_rank()) {
                Some(rank) => (format!("CoH2 Rank {rank} | play Automatch to earn a rank here"), BRASS),
                None => ("UNRANKED | play Automatch to earn a Rank 1-20".into(), MUTED),
            },
        },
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
            Some(r) => browser_cell(r, col),
            None => (String::new(), PAPER),
        },
        M78Text::AmStatus => (online.am_status.clone(), if online.searching() { BRASS } else { PAPER }),
        M78Text::AmNotice => match &online.am_notice {
            Some((notice, good)) => (notice.clone(), if *good { GO_EDGE } else { BAD }),
            None => (String::new(), GO_EDGE),
        },
        M78Text::AmAiLevel => {
            let level = online.am_ai_level;
            (format!("Level {level} ({})", ai_level_tier(level)), PAPER)
        }
        M78Text::AmIdentity if !online.link_note.is_empty() => (online.link_note.clone(), PAPER),
        M78Text::AmIdentity => online.identity_line(lobby),
        M78Text::AmTimer => (online.search_line().unwrap_or_default(), GO_EDGE),
        M78Text::AmServer => (format!("Server: {}", online.server_line()), MUTED),
        M78Text::AmLoadout => (super::session_room::army_loadout_line(lobby, online.faction()), PAPER),
        // A server that did not answer is the lobby's news.
        M78Text::HostStatus if lobby.ranked.status.starts_with("Could not") => (lobby.ranked.status.clone(), BAD),
        M78Text::HostStatus => (online.host_status.clone(), PAPER),
        M78Text::AmVetoTitle => (
            format!(
                "Map vetoes ({}/{}) from the {} pool",
                online.am_vetoes.len(),
                poz2_net::MAX_VETOES_PER_PLAYER,
                online.am_mode.label()
            ),
            BRASS,
        ),
        M78Text::AmVeto(i) => match veto_label(online, usize::from(i)) {
            Some((label, vetoed)) => (label, if vetoed { BAD } else { BUTTON_TEXT }),
            None => (String::new(), BUTTON_TEXT),
        },
        M78Text::AmRank => match online.my_standing() {
            Some(row) => (rank_badge_text(row), BRASS),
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
                let me = r.name.eq_ignore_ascii_case(&lobby.player_name);
                (
                    format!(
                        "{:>2}. {}  |  Rank {}  |  {:.0}  |  {}",
                        r.position,
                        r.name,
                        r.rank,
                        r.elo,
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
    online.browser_status = "5 match(es) from 3 of 3 server(s).".into();
    online.browser_open = true;
}

/// Sample automatch panel for the tour.
pub fn stage_automatch_demo(online: &mut OnlineState) {
    online.automatch_open = true;
    online.am_mode = TeamSize::OneVOne;
    online.am_faction = 2;
    let pool = ranked_map_pool(TeamSize::OneVOne);
    online.am_vetoes = pool.iter().take(2).cloned().collect();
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
    online.stop_search();
    online.browser_open = false;
    online.automatch_open = false;
    online.editing_search = false;
}

#[cfg(test)]
#[path = "online_automatch_tests.rs"]
mod automatch_tests;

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

    /// BUG-440: Host Online (P2P) hosts the lobby and shows a room code; Join Room Code on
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
        assert!(line.starts_with("SEARCHING 1v1 AS ") && line.ends_with("1:07"), "{line}");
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

    /// Host Public takes the host seat of an empty listed lobby and hosts here without one;
    /// Host Private opens a room code.
    #[test]
    fn host_match_follows_the_public_private_toggle() {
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

        online.rows = vec![busy];
        host_public_match(&mut online, &mut state);
        assert!(state.take_server_session_request().expect("a host request").self_host);
        assert!(online.list_self_host);

        let mut online = OnlineState { p2p_network: P2pNetwork::Loopback, host_public: false, ..OnlineState::default() };
        host_online(&mut online, &mut state);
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
        assert_eq!(online.visible_rows().len(), 1);
        online.filter.mode = Some(TeamSize::FourVFour);
        assert!(online.visible_rows().is_empty());
        online.filter.mode = Some(TeamSize::TwoVTwo);
        online.filter.search = "test".into();
        assert_eq!(online.visible_rows().len(), 1);
        online.filter.open_only = true;
        assert_eq!(online.visible_rows().len(), 1);
        let (cell, _) = browser_cell(online.visible_rows()[0], 1);
        assert_eq!(cell, "Test lobby");

        online.browser_open = true;
        assert!(join_listing(&mut online, &mut state, 0));
        let req = state.take_server_session_request().expect("connect request");
        assert_eq!(req.addr, format!("127.0.0.1:{}", session.local_addr().port()));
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
        assert_eq!(online.am_vetoes.len(), 3);
        toggle_veto(&mut online, &pool[0]);
        assert_eq!(online.am_vetoes.len(), 2);
        stage_ladder_result_demo(&mut online);
        let line = ladder_change_text(online.last_change.as_ref().unwrap());
        assert!(line.starts_with("RANK 8 (up from 7)"), "{line}");
        assert!(line.contains("+12 Elo"), "{line}");
        stage_automatch_demo(&mut online);
        assert!(online.my_standing().is_some());
        assert!(rank_badge_text(online.my_standing().unwrap()).starts_with("RANK "));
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
}
