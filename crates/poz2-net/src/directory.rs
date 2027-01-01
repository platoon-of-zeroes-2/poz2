//! Milestone 78 (BUG-441 and BUG-442): the match directory and matchmaker wire protocol.
//!
//! A `poz2-server` runs a small matchmaker beside its session port (by default the session
//! port plus one, see [`matchmaker_addr_for`]). Clients speak [`DirectoryMsg`] to it inside
//! the usual length-prefixed JSON frames ([`crate::NetMessage::Directory`]) to:
//!
//! - list the server's matches ([`MatchListing`]: room, title, host, map, mode, seats,
//!   build, Open / In-Game), which the **Browse Matches** modal filters with
//!   [`BrowserFilter`];
//! - form a party of two to four, by code or by invitation, and queue together, always on one
//!   team;
//! - keep a list of friends and see what they are doing ([`crate::friends`]);
//! - write to a friend, who gets it at once or when they are back
//!   ([`DirectoryMsg::SendDirectMessage`]);
//! - wait in the automatch queues, several at once if they like, and receive
//!   [`DirectoryMsg::MatchFound`];
//! - see how many players wait in each queue ([`DirectoryMsg::QueryQueuePulse`]);
//! - read the Rank 1-20 leaderboards, player standings and the latest results;
//! - prove who they are ([`DirectoryMsg::AuthChallenge`]) and look at each other's
//!   [`PlayerCard`];
//! - swap a P2P room's ticket for a six-character code and back
//!   ([`DirectoryMsg::RegisterRoomCode`], [`crate::room_registry`]);
//! - find a running match to watch, [`LiveMatch::delay_secs`] behind the players.
//!
//! A **community directory** ([`CommunityDirectory`]) is an optional JSON file or URL that
//! lists servers to query. The default is empty: no server, domain or address is built in.

use serde::{Deserialize, Serialize};

use crate::automatch::{
    AutomatchRequest, AutomatchSearch, ModeQueueCount, PartyProfile, PartyView, QueueStatus, SearchOptions, SearchStatus,
};
use crate::device_pairing::DevicePairingRefusal;
use crate::direct_messages::{DirectConversation, DirectMessage, DirectMessageRefusal};
use crate::draft::TeamSize;
use crate::friends::{FriendEntry, FriendRequestView, FriendStatus};
use crate::ladder::{LadderChange, LadderStanding, MatchRecord, PlayerCard};
use crate::session::{BroadcastInfo, SpectatorPolicy};
use crate::session_proto::{HIDDEN_FACTION, SessionLobby, SessionPhase, room_id_of};

/// Schema id of a community directory file.
pub const DIRECTORY_SCHEMA: &str = "poz2.directory.v1";

/// Default session port of `poz2-server`.
pub const DEFAULT_SESSION_PORT: u16 = 7777;

/// One computer of the player's own account ([`DirectoryMsg::Account`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceView {
    pub label: String,
    /// In seconds since 1970; 0 when nobody knows.
    #[serde(default)]
    pub added_unix: u64,
    #[serde(default)]
    pub last_seen_unix: u64,
    /// It is the one this connection comes from.
    #[serde(default)]
    pub this_one: bool,
}

/// Whether a listed match can be joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchStatus {
    /// In its lobby with a free seat.
    Open,
    /// In its lobby, every seat taken.
    Full,
    /// Drafting or playing.
    InGame,
    Finished,
}

impl MatchStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Full => "Full",
            Self::InGame => "In-Game",
            Self::Finished => "Finished",
        }
    }
}

/// Custom lobby or a match the automatcher made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchKind {
    Custom,
    Automatch,
}

/// One match a server lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchListing {
    /// Session id in hex.
    pub room_id: String,
    pub title: String,
    /// The lobby host's name (or the server's name when nobody hosts yet).
    pub host_name: String,
    /// Scenario stem, empty while the map is still to be drafted.
    pub map: String,
    /// `"1v1"` to `"4v4"`.
    pub mode: String,
    pub filled: u32,
    pub max: u32,
    #[serde(default)]
    pub spectators: u32,
    /// The server build ([`poz2_version::wire_version`]).
    pub version: String,
    pub status: MatchStatus,
    pub kind: MatchKind,
    /// The session port to join on the same host.
    pub port: u16,
    /// The running match as a spectator would find it (`None` outside a match, when nobody may
    /// watch it, and from servers that do not say).
    #[serde(default)]
    pub live: Option<LiveMatch>,
}

/// What the Watch Live list says about a running match. It holds nothing the players could
/// use against each other: armies are public from the match start on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveMatch {
    /// `(name, faction)` per team. A seat nobody took has no name.
    pub teams: [Vec<(String, String)>; 2],
    pub elapsed_secs: u32,
    /// How far behind the match its spectators are.
    pub delay_secs: u32,
    pub max_spectators: u32,
    /// Another spectator can be let in.
    pub open: bool,
}

impl LiveMatch {
    /// Seconds until spectators see the match begin (0 once they do).
    pub fn starts_in_secs(&self) -> u32 {
        self.delay_secs.saturating_sub(self.elapsed_secs)
    }
}

impl MatchListing {
    /// The listing for a session lobby. Seats its host closed are none that anybody can take.
    pub fn from_lobby(lobby: &SessionLobby, title: &str, server_name: &str, port: u16, kind: MatchKind) -> Self {
        let filled = lobby.occupied().count() as u32;
        let max = lobby.seats.iter().filter(|seat| !seat.closed).count() as u32;
        let status = match lobby.phase {
            SessionPhase::Lobby if filled < max => MatchStatus::Open,
            SessionPhase::Lobby => MatchStatus::Full,
            SessionPhase::Drafting | SessionPhase::InMatch => MatchStatus::InGame,
            SessionPhase::Finished => MatchStatus::Finished,
        };
        let host_name = lobby
            .lobby_host
            .and_then(|id| lobby.seat(id))
            .map(|seat| seat.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| server_name.to_string());
        Self {
            room_id: room_id_of(lobby.session_id),
            title: title.to_string(),
            host_name,
            map: lobby.map.clone().unwrap_or_default(),
            mode: lobby.team_size.label().to_string(),
            filled,
            max,
            spectators: lobby.spectators.len() as u32,
            version: poz2_version::wire_version(),
            status,
            kind,
            port,
            live: None,
        }
    }

    /// The listing with what spectators need to know about `lobby`'s running match.
    pub fn with_broadcast(mut self, lobby: &SessionLobby, info: &BroadcastInfo) -> Self {
        let hz = if lobby.tick_hz == 0 { poz2_sim::SIM_TICK_HZ } else { lobby.tick_hz };
        let secs = |ticks: u64| (ticks / u64::from(hz)).min(u64::from(u32::MAX)) as u32;
        let watchable = info.policy != SpectatorPolicy::Disabled;
        self.live = (watchable && info.running && lobby.phase == SessionPhase::InMatch).then(|| LiveMatch {
            teams: [0u8, 1].map(|team| {
                let seats = lobby.seats.iter().filter(|seat| seat.team.min(1) == team);
                seats.map(|seat| (seat.name.clone(), seat.faction_code.clone())).collect()
            }),
            elapsed_secs: secs(info.elapsed_ticks),
            delay_secs: secs(info.delay_ticks),
            max_spectators: info.max_spectators,
            open: info.open,
        });
        self
    }

    /// Whether the Watch button applies.
    pub fn watchable(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.open)
    }

    pub fn team_size(&self) -> Option<TeamSize> {
        TeamSize::parse(&self.mode)
    }

    /// Whether a client on `local_wire` can play in it.
    pub fn compatible_with(&self, local_wire: &str) -> bool {
        poz2_version::builds_match(&self.version, local_wire)
    }

    /// Whether the Join button applies (open custom lobby).
    pub fn joinable(&self) -> bool {
        self.kind == MatchKind::Custom && self.status == MatchStatus::Open
    }
}

/// What a server says about itself with its list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    /// Players waiting per automatch queue (`"1v1"` to `"4v4"`).
    #[serde(default)]
    pub queued: Vec<(String, u32)>,
    /// The same by side, a row for every queue. Empty from servers that do not say.
    #[serde(default)]
    pub queue_pulse: Vec<ModeQueueCount>,
}

/// Matchmaker messages (both directions).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant, reason = "wire envelope, built once per frame")]
pub enum DirectoryMsg {
    /// C→S. List the server's matches.
    ListMatches,
    /// C→S. Join (or re-join with new choices) an automatch queue.
    QueueAutomatch(AutomatchRequest),
    /// C→S. Like [`DirectoryMsg::QueueAutomatch`], for several queues, both sides or also the AI.
    /// Servers before v0.96 hang up on it: send what [`DirectoryMsg::search`] makes.
    SearchAutomatch(AutomatchSearch),
    /// C→S. [`DirectoryMsg::SearchAutomatch`] with vetoes per queue or without spectators. On the
    /// wire it is one flat object, the older one with more fields. Servers that do not know it hang
    /// up: send what [`DirectoryMsg::search_with`] makes.
    SearchAutomatchWith {
        #[serde(flatten)]
        search: AutomatchSearch,
        #[serde(flatten)]
        options: SearchOptions,
    },
    /// C→S. Leave every queue.
    CancelAutomatch,
    /// C→S. Top of a board; `faction` `None` is every army.
    Leaderboard {
        mode: TeamSize,
        #[serde(default)]
        faction: Option<String>,
        limit: u32,
    },
    /// C→S. Every ladder row of `name`, which may have a tag (`Ann#1234`). A bare name that
    /// several players on the ladder share brings the rows of them all, each with its tag.
    Standings { name: String },
    /// C→S. Players on `mode`'s board whose name contains `name`; with a whole tag (`Ann#1234`)
    /// that player only.
    LadderSearch { mode: TeamSize, name: String, limit: u32 },
    /// C→S. The latest results, newest first: everyone's, or those `name` played in, understood
    /// as in [`DirectoryMsg::Standings`].
    MatchHistory {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        mode: Option<TeamSize>,
        limit: u32,
    },
    /// C→S. Open a party and lead it. `client_version` and `stats_hash` as in
    /// [`AutomatchRequest`].
    PartyCreate {
        name: String,
        mode: TeamSize,
        faction: String,
        client_version: String,
        #[serde(default)]
        stats_hash: String,
    },
    /// C→S. Join the party with this code.
    PartyJoin {
        code: String,
        name: String,
        faction: String,
        client_version: String,
        #[serde(default)]
        stats_hash: String,
    },
    /// C→S. Leave the party. Whoever has been in it longest leads it on.
    PartyLeave,
    /// C→S. Leader: close the party.
    PartyDisband,
    /// C→S. Leader: send a member away, by the name the [`PartyView`] has for them.
    PartyKick { name: String },
    /// C→S. Leader: which queue the party is for.
    PartyMode { mode: TeamSize },
    /// C→S. The sender's army, and the armies of the same side they may be given instead
    /// ([`crate::PartyMember::pool`]). A matchmaker older than v0.99.2 goes by `faction` alone.
    PartyFaction {
        faction: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pool: Vec<String>,
    },
    /// C→S. Leader: search for both sides at once, each member with one Allied and one Axis army
    /// ([`PartyView::both_sides`]), or for the side of [`DirectoryMsg::PartyFaction`] alone. The
    /// members are asked for their ready again. A matchmaker older than v0.96.1 does not know this
    /// message or the next.
    PartyBothSides { both_sides: bool },
    /// C→S. The sender's army for the other side than [`DirectoryMsg::PartyFaction`]'s, or none.
    PartyAltFaction {
        #[serde(default)]
        faction: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pool: Vec<String>,
    },
    /// C→S. The sender's ready check. Taking it back also takes the party out of the queue.
    PartyReady { ready: bool },
    /// C→S. Leader: queue the whole party ([`DirectoryMsg::CancelAutomatch`] ends it).
    PartyQueue {
        #[serde(default)]
        vetoes: Vec<String>,
    },
    /// C→S. Leader: queue the whole party against the AI ([`AutomatchRequest::vs_ai`]).
    PartyQueueAi {
        #[serde(default)]
        vetoes: Vec<String>,
        ai_difficulty: u8,
    },
    /// C→S. Leader: queue the whole party in its own queue and in `extra_modes`, and with
    /// `also_vs_ai` as in [`AutomatchSearch::also_vs_ai`]. Every queue must have room for the whole
    /// party on one team.
    PartySearch {
        #[serde(default)]
        vetoes: Vec<String>,
        #[serde(default)]
        extra_modes: Vec<TeamSize>,
        #[serde(default)]
        also_vs_ai: Option<u8>,
    },
    /// C→S. Leader: [`DirectoryMsg::PartySearch`] with [`SearchOptions`], which the leader chooses
    /// for the whole party. The leader's vetoes are the party's.
    PartySearchWith {
        #[serde(default)]
        vetoes: Vec<String>,
        #[serde(default)]
        extra_modes: Vec<TeamSize>,
        #[serde(default)]
        also_vs_ai: Option<u8>,
        /// Only against the AI of this level, as with [`DirectoryMsg::PartyQueueAi`].
        #[serde(default)]
        vs_ai: Option<u8>,
        #[serde(flatten)]
        options: SearchOptions,
    },
    /// C→S. Ask a friend (or anybody whose key the sender knows) into the sender's party. Whoever is
    /// in none gets a new one, made from `profile`, and leads it. Refused with an
    /// [`DirectoryMsg::Error`] when the other one is offline or the party has no room.
    InviteToParty {
        target_pubkey: String,
        #[serde(default)]
        profile: PartyProfile,
    },
    /// S→C. `from_name` asks the receiver into their party. [`DirectoryMsg::PartyJoin`] with the
    /// code works as well as the answer below.
    PartyInviteReceived {
        party_code: String,
        from_name: String,
        from_pubkey: String,
        member_count: u8,
        max_members: u8,
    },
    /// C→S. Take the invitation, which joins the party like [`DirectoryMsg::PartyJoin`], or turn it
    /// down.
    RespondPartyInvite {
        party_code: String,
        accept: bool,
        #[serde(default)]
        profile: PartyProfile,
    },
    /// S→C, to the party's leader.
    PartyInviteDeclined { from_name: String },
    /// C→S. Ask the verified player called `target_name` (case does not matter) to be friends.
    /// `Ann#1234` ([`poz2_version::format_tag`]) always works. A bare name works while only one
    /// player other than the sender has it; otherwise the answer is a [`DirectoryMsg::Error`]
    /// that lists them with their tags, and nobody is asked.
    /// Whoever has asked the sender already is a friend at once. Answered with a
    /// [`DirectoryMsg::FriendsList`]. This and the other friend messages need a key the
    /// connection has proved ([`DirectoryMsg::AuthProof`]).
    AddFriend { target_name: String },
    /// C→S. Answer the request of `requester_pubkey`. Both get their new list when it is accepted.
    RespondFriendRequest { requester_pubkey: String, accept: bool },
    /// C→S. End a friendship, for both. Both get their new list.
    RemoveFriend { pubkey_hex: String },
    /// C→S.
    QueryFriends,
    /// S→C.
    FriendsList { friends: Vec<FriendEntry>, incoming_requests: Vec<FriendRequestView> },
    /// S→C. Somebody has just asked the receiver to be friends.
    FriendRequestReceived(FriendRequestView),
    /// S→C. What a friend is doing now, whenever that changes.
    FriendPresence { pubkey_hex: String, name: String, status: FriendStatus },
    /// C→S. Write `text` to a friend. Answered with a [`DirectoryMsg::DirectMessage`] once the
    /// server has it, or a [`DirectoryMsg::DirectMessageRefused`]. Servers before v0.97 hang up on
    /// this message and the next two: send them only after a [`DirectoryMsg::DirectMessages`] has
    /// come on this connection.
    SendDirectMessage {
        friend_pubkey: String,
        text: String,
        /// Anything; the answer repeats it, so that the sender knows which message it is about.
        #[serde(default)]
        tag: u64,
    },
    /// C→S. All the server has of the messages with this friend, or with `None` the latest few of
    /// every friend. Answered with [`DirectoryMsg::DirectMessages`].
    QueryDirectMessages {
        #[serde(default)]
        friend_pubkey: Option<String>,
    },
    /// C→S. The sender has seen the friend's messages up to and with the one with this id. Nothing
    /// else makes them read, not even an answer.
    MarkDirectMessagesRead { friend_pubkey: String, up_to_id: u64 },
    /// S→C. A new message with a friend, theirs or the receiver's own ([`DirectMessage::outgoing`]).
    /// It goes to every connection of both players.
    DirectMessage {
        friend_pubkey: String,
        friend_name: String,
        message: DirectMessage,
        /// How many of the friend's messages the receiver has not read, with this one.
        #[serde(default)]
        unread: u32,
        /// That of [`DirectoryMsg::SendDirectMessage`] on the connection that sent it, else 0.
        #[serde(default)]
        tag: u64,
    },
    /// S→C. The answer to [`DirectoryMsg::QueryDirectMessages`], whoever wrote last first. The
    /// latest of all friends also come by themselves after the [`DirectoryMsg::AuthResult`] that
    /// verifies the player, even when there are none.
    DirectMessages { conversations: Vec<DirectConversation> },
    /// S→C, to every connection of the player who has read something.
    DirectMessagesRead { friend_pubkey: String, up_to_id: u64, unread: u32 },
    /// S→C. The server did not take a message (`tag` is its), or a question about messages. No other
    /// refusal of direct messages comes as an [`DirectoryMsg::Error`].
    DirectMessageRefused {
        /// As the sender wrote it; empty for a question about all friends.
        friend_pubkey: String,
        #[serde(default)]
        tag: u64,
        reason: DirectMessageRefusal,
        /// The reason in words for the player.
        message: String,
    },
    /// C→S. The sender, or the party they lead, searches against the AI: start now, the AI takes
    /// the empty places.
    LaunchVsAi,
    /// S→C. Sent on connect, and again after every [`DirectoryMsg::AuthResult`]. A client with a
    /// key answers the first one, waits for the result before it queues, and answers a later one
    /// only to take another name. Never answering is fine: the player is then unverified.
    AuthChallenge { nonce_hex: String },
    /// C→S. [`crate::PlayerIdentity::sign_challenge`] of the latest challenge under
    /// `display_name`, which the server then keeps for this key.
    AuthProof {
        pubkey_hex: String,
        signature_hex: String,
        display_name: String,
        /// The client's build ([`poz2_version::wire_version`]), for the server's count of the
        /// versions in use. Clients before v0.97 do not say, and older servers do not look at it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        client_version: String,
    },
    /// S→C. What this server can do beyond v0.99.3, sent on connect: for messages that an older one
    /// would hang up on ([`crate::device_pairing::DEVICE_PAIRING_FEATURE`]). Older clients do not
    /// know it and pass it over, as they do the next one.
    Features { features: Vec<String> },
    /// S→C. Who the player is here, after an [`DirectoryMsg::AuthResult`] that verifies them and
    /// whenever the list changes. A player with several computers is one account, with one key:
    /// their friends, tag and ladder go by `account_key`, whichever key this connection proved.
    Account {
        account_key: String,
        /// The player's computers; empty for a player with one.
        #[serde(default)]
        devices: Vec<DeviceView>,
    },
    /// C→S. Keep this encrypted [`crate::DeviceBundle`] until another computer asks for it, for
    /// [`crate::DEVICE_CODE_TTL`] at most. Takes the place of an earlier one of the player. Send
    /// this and the next two only to a server whose [`DirectoryMsg::Features`] has
    /// [`crate::device_pairing::DEVICE_PAIRING_FEATURE`].
    OfferDevicePairing { lookup_hex: String, sealed_hex: String },
    /// C→S. Take the offered bundle back. There is no answer.
    WithdrawDevicePairing,
    /// C→S. Hand out the bundle under this token, once. Needs no player key: the new computer
    /// may not have a name yet.
    RedeemDevicePairing { lookup_hex: String },
    /// S→C. The bundle is there for so long.
    DevicePairingOffered { lookup_hex: String, expires_in_secs: u32 },
    /// S→C. To the computer that offered the bundle: another one has it now.
    DevicePairingTaken { lookup_hex: String },
    /// S→C. The bundle the token stands for. The server has forgotten it.
    DevicePairingBundle { lookup_hex: String, sealed_hex: String },
    /// S→C. An offer or a token the server did not take.
    DevicePairingRefused { reason: DevicePairingRefusal },
    /// S→C. `ok` when the name is the player's now; `message` says why not. `verified` when this
    /// connection has proved a key, now or before.
    AuthResult {
        ok: bool,
        player_id: String,
        verified: bool,
        steam_linked: bool,
        global_elo: f64,
        message: String,
    },
    /// C→S. The card of one player in `mode`, with one army or (`None`) all of them. `name` may
    /// have a tag (`Ann#1234`). When a bare name can mean several players the card says who else
    /// ([`PlayerCard::namesakes`]).
    GetPlayerCard {
        name: String,
        mode: TeamSize,
        #[serde(default)]
        faction: Option<String>,
    },
    /// S→C. `None` when nobody by that name is known.
    PlayerCard(Option<PlayerCard>),
    /// C→S. A P2P host asks for a short code for the `POZ2-...` ticket of its room. The code is
    /// good while this connection stays open, for [`crate::ROOM_CODE_TTL`] at most; asking again
    /// with the same ticket renews it. Broken tickets are answered with an
    /// [`DirectoryMsg::Error`].
    RegisterRoomCode { ticket: String },
    /// S→C.
    RoomCodeRegistered { code: String },
    /// C→S. Which ticket does this code stand for? Case, spaces and dashes do not matter.
    ResolveRoomCode { code: String },
    /// S→C. `ticket` is `None` when no open room has this code.
    RoomCodeResolved {
        code: String,
        #[serde(default)]
        ticket: Option<String>,
    },
    /// C→S / S→C. Round trip for the ping column.
    Ping { seq: u32 },
    Pong { seq: u32 },
    /// S→C.
    MatchList { server: ServerInfo, matches: Vec<MatchListing> },
    /// S→C. Where the player stands in the queue (sent on join and every second).
    Queued(QueueStatus),
    /// S→C. Follows every [`DirectoryMsg::Queued`]: all that the player searches for.
    Searching(SearchStatus),
    /// C→S. How many players wait in each queue? Ask once: the answer comes at once, and again
    /// whenever it has changed, at most once a second, while the connection is open.
    QueryQueuePulse,
    /// S→C. A row for every queue.
    QueuePulse(Vec<ModeQueueCount>),
    /// S→C. The player left the queue.
    QueueLeft,
    /// S→C. The automatcher made a match: join session `port` on this host.
    MatchFound {
        room_id: String,
        mode: TeamSize,
        map: String,
        port: u16,
        team: u8,
        /// `(name, faction)` per team. Every faction leaves the server as
        /// [`HIDDEN_FACTION`]: armies stay secret until the match starts. The receiver is in it
        /// under their own name; another player of the same name has a tag (`Ann#1234`).
        #[serde(serialize_with = "roster_without_armies")]
        roster: [Vec<(String, String)>; 2],
        /// Each team's mean ladder Elo when matched.
        team_elo: [f64; 2],
        /// The result moves the ladder, and leaving costs Elo. Servers before v0.96.2 do not say.
        #[serde(default = "default_true")]
        rated: bool,
    },
    /// S→C. A match that was found does not take place: `dodgers` left its room or never came.
    /// With `priority_requeue` the receiver is searching again, ahead of everybody else, if a
    /// [`DirectoryMsg::Queued`] follows; if not (their party changed), their next search within
    /// ten minutes comes first.
    MatchAborted {
        reason: String,
        dodgers: Vec<String>,
        priority_requeue: bool,
        /// The [`DirectoryMsg::MatchFound`] this is about: the news can come when the receiver has
        /// been matched again. Empty from servers before v0.96.2.
        #[serde(default)]
        room_id: String,
    },
    /// S→C.
    LeaderboardRows {
        mode: TeamSize,
        #[serde(default)]
        faction: Option<String>,
        rows: Vec<LadderStanding>,
    },
    /// S→C.
    StandingsRows { name: String, rows: Vec<LadderStanding> },
    /// S→C.
    LadderSearchRows { mode: TeamSize, name: String, rows: Vec<LadderStanding> },
    /// S→C.
    MatchHistoryRows {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        mode: Option<TeamSize>,
        rows: Vec<MatchRecord>,
    },
    /// S→C. The receiver's party changed.
    PartyState(PartyView),
    /// S→C. The receiver is in no party any more, and why.
    PartyClosed { reason: String },
    /// S→C. A finished automatch moved these ladder rows (each player gets their own).
    LadderUpdate(Vec<LadderChange>),
    /// S→C.
    Error { message: String },
}

impl DirectoryMsg {
    /// The message that starts `search`: the one every server knows when it says enough.
    pub fn search(search: AutomatchSearch) -> Self {
        if search.is_plain() { Self::QueueAutomatch(search.request) } else { Self::SearchAutomatch(search) }
    }

    /// [`Self::search`] with `options`, which only make a difference when they are not the default.
    pub fn search_with(search: AutomatchSearch, options: SearchOptions) -> Self {
        if options == SearchOptions::default() { Self::search(search) } else { Self::SearchAutomatchWith { search, options } }
    }
}

fn default_true() -> bool {
    true
}

fn roster_without_armies<S: serde::Serializer>(
    roster: &[Vec<(String, String)>; 2],
    ser: S,
) -> Result<S::Ok, S::Error> {
    roster
        .each_ref()
        .map(|team| team.iter().map(|(name, _)| (name.as_str(), HIDDEN_FACTION)).collect::<Vec<_>>())
        .serialize(ser)
}

/// One server in a community directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommunityServer {
    pub name: String,
    /// The matchmaker `host:port` (`host` alone means the session port plus one, 7778).
    pub address: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub description: String,
}

impl CommunityServer {
    /// The matchmaker address to dial.
    pub fn matchmaker_addr(&self) -> String {
        normalize_matchmaker_addr(&self.address)
    }
}

/// An optional list of community servers (a local file or a URL the player configures).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CommunityDirectory {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub servers: Vec<CommunityServer>,
}

impl CommunityDirectory {
    /// Parse a directory file. Entries with no address are dropped; duplicates collapse.
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let mut dir: CommunityDirectory = serde_json::from_str(text)?;
        if !dir.schema.is_empty() && dir.schema != DIRECTORY_SCHEMA {
            anyhow::bail!("directory schema {} is not {DIRECTORY_SCHEMA}", dir.schema);
        }
        dir.schema = DIRECTORY_SCHEMA.to_string();
        let mut seen = std::collections::BTreeSet::new();
        dir.servers.retain(|s| {
            let addr = s.address.trim().to_ascii_lowercase();
            !addr.is_empty() && seen.insert(addr)
        });
        for s in &mut dir.servers {
            s.name = s.name.trim().chars().take(48).collect();
            if s.name.is_empty() {
                s.name = s.address.clone();
            }
        }
        Ok(dir)
    }
}

/// The matchmaker for a session server at `session_addr` (`host:port` or `host`): the
/// same host, port plus one.
pub fn matchmaker_addr_for(session_addr: &str) -> String {
    let (host, port) = split_host_port(session_addr, DEFAULT_SESSION_PORT);
    join_host_port(&host, port.saturating_add(1))
}

/// A matchmaker address as typed: `host` alone gets port 7778.
pub fn normalize_matchmaker_addr(addr: &str) -> String {
    let (host, port) = split_host_port(addr, DEFAULT_SESSION_PORT + 1);
    join_host_port(&host, port)
}

/// `host:port` of a session `port` on the host of `matchmaker_addr`.
pub fn session_addr_on(matchmaker_addr: &str, port: u16) -> String {
    let (host, _) = split_host_port(matchmaker_addr, DEFAULT_SESSION_PORT + 1);
    join_host_port(&host, port)
}

/// Split `host:port`, `[v6]:port`, `host` or `v6` (no port), with `default` when absent.
pub fn split_host_port(addr: &str, default: u16) -> (String, u16) {
    let addr = addr.trim();
    if let Some(rest) = addr.strip_prefix('[')
        && let Some((host, tail)) = rest.split_once(']')
    {
        let port = tail.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default);
        return (host.to_string(), port);
    }
    match addr.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host.to_string(), port.parse().unwrap_or(default)),
        _ => (addr.to_string(), default),
    }
}

fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// The Browse Matches filters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BrowserFilter {
    /// `None` is All.
    pub mode: Option<TeamSize>,
    /// Matched against the title, map, host name, room id and size (`2v2`), without case.
    pub search: String,
    pub open_only: bool,
}

impl BrowserFilter {
    pub fn accepts(&self, listing: &MatchListing) -> bool {
        if let Some(mode) = self.mode
            && listing.mode != mode.label()
        {
            return false;
        }
        if self.open_only && listing.status != MatchStatus::Open {
            return false;
        }
        let needle = self.search.trim().to_lowercase();
        needle.is_empty()
            || [&listing.title, &listing.map, &listing.host_name, &listing.room_id, &listing.mode]
                .iter()
                .any(|field| field.to_lowercase().contains(&needle))
            || listing.map.replace('_', " ").to_lowercase().contains(&needle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_found_match_names_the_players_but_not_their_armies() {
        let msg = DirectoryMsg::MatchFound {
            room_id: "00aa".into(),
            mode: TeamSize::OneVOne,
            map: "2p_test".into(),
            port: 7000,
            team: 0,
            roster: [vec![("Ann".into(), "british".into())], vec![("Bob".into(), "west_german".into())]],
            team_elo: [1000.0, 1010.0],
            rated: false,
        };
        let wire = serde_json::to_string(&msg).unwrap();
        assert!(wire.contains("Ann") && wire.contains("Bob"));
        assert!(!wire.contains("british") && !wire.contains("west_german"), "{wire}");
        let DirectoryMsg::MatchFound { roster, rated, .. } = serde_json::from_str(&wire).unwrap() else {
            panic!("another message came back");
        };
        assert!(!rated);
        assert_eq!(roster[1], vec![("Bob".to_string(), HIDDEN_FACTION.to_string())]);
    }

    #[test]
    fn a_plain_search_stays_the_message_old_servers_know() {
        let request = AutomatchRequest { name: "Ann".into(), faction: "soviet".into(), ..Default::default() };
        let plain = DirectoryMsg::search(request.clone().into());
        assert_eq!(plain, DirectoryMsg::QueueAutomatch(request.clone()));

        let search = AutomatchSearch { extra_modes: vec![TeamSize::TwoVTwo], also_vs_ai: Some(7), ..request.clone().into() };
        let wire = serde_json::to_value(DirectoryMsg::search(search.clone())).unwrap();
        // One flat object: the old request with more fields.
        let body = &wire["SearchAutomatch"];
        assert_eq!((&body["name"], &body["extra_modes"][0]), (&"Ann".into(), &"TwoVTwo".into()));
        assert_eq!(serde_json::from_value::<AutomatchRequest>(body.clone()).unwrap(), request);
        assert_eq!(serde_json::from_value::<DirectoryMsg>(wire).unwrap(), DirectoryMsg::SearchAutomatch(search));
        let old = serde_json::to_value(&request).unwrap();
        assert_eq!(serde_json::from_value::<AutomatchSearch>(old).unwrap(), request.into());

        let info: ServerInfo = serde_json::from_str(r#"{"name":"old","version":"1","queued":[["1v1",2]]}"#).unwrap();
        assert!(info.queue_pulse.is_empty());
    }

    /// What a client says beyond the older messages is more fields of the same object, and every
    /// one of them may be missing.
    #[test]
    fn search_options_travel_only_when_they_say_something() {
        let request = AutomatchRequest { name: "Ann".into(), faction: "soviet".into(), ..Default::default() };
        let search = AutomatchSearch { extra_modes: vec![TeamSize::TwoVTwo], ..request.clone().into() };
        let plain = SearchOptions::default();
        assert!(plain.allow_spectators);
        assert_eq!(DirectoryMsg::search_with(request.clone().into(), plain.clone()), DirectoryMsg::QueueAutomatch(request));
        assert_eq!(DirectoryMsg::search_with(search.clone(), plain.clone()), DirectoryMsg::SearchAutomatch(search.clone()));

        let options = SearchOptions {
            mode_vetoes: vec![(TeamSize::TwoVTwo, vec!["4p_vaux_farmlands".into()])],
            allow_spectators: false,
            ..Default::default()
        };
        let msg = DirectoryMsg::search_with(search.clone(), options.clone());
        assert_eq!(msg, DirectoryMsg::SearchAutomatchWith { search: search.clone(), options });
        let wire = serde_json::to_value(&msg).unwrap();
        let body = &wire["SearchAutomatchWith"];
        assert_eq!((&body["name"], &body["allow_spectators"]), (&"Ann".into(), &false.into()));
        assert_eq!(body["mode_vetoes"], serde_json::json!([["TwoVTwo", ["4p_vaux_farmlands"]]]));
        assert_eq!(serde_json::from_value::<AutomatchSearch>(body.clone()).unwrap(), search);
        assert_eq!(serde_json::from_value::<DirectoryMsg>(wire).unwrap(), msg);

        let read = |text: &str| serde_json::from_str::<DirectoryMsg>(text).unwrap();
        assert_eq!(
            read(r#"{"PartySearchWith":{}}"#),
            DirectoryMsg::PartySearchWith {
                vetoes: Vec::new(),
                extra_modes: Vec::new(),
                also_vs_ai: None,
                vs_ai: None,
                options: plain,
            }
        );
        assert_eq!(
            read(r#"{"InviteToParty":{"target_pubkey":"aa"}}"#),
            DirectoryMsg::InviteToParty { target_pubkey: "aa".into(), profile: PartyProfile::default() }
        );
        assert_eq!(
            read(r#"{"RespondPartyInvite":{"party_code":"K7M2QX","accept":true}}"#),
            DirectoryMsg::RespondPartyInvite {
                party_code: "K7M2QX".into(),
                accept: true,
                profile: PartyProfile::default(),
            }
        );
    }

    /// What only makes an answer better may be missing, in both directions.
    #[test]
    fn direct_messages_can_do_without_the_extras() {
        let read = |text: &str| serde_json::from_str::<DirectoryMsg>(text).unwrap();
        assert_eq!(
            read(r#"{"SendDirectMessage":{"friend_pubkey":"aa","text":"hi"}}"#),
            DirectoryMsg::SendDirectMessage { friend_pubkey: "aa".into(), text: "hi".into(), tag: 0 }
        );
        assert_eq!(read(r#"{"QueryDirectMessages":{}}"#), DirectoryMsg::QueryDirectMessages { friend_pubkey: None });
        let message = r#"{"id":7,"outgoing":false,"text":"hi","sent_unix":9}"#;
        let bare = format!(r#"{{"DirectMessage":{{"friend_pubkey":"aa","friend_name":"Ann","message":{message}}}}}"#);
        assert!(matches!(read(&bare), DirectoryMsg::DirectMessage { unread: 0, tag: 0, .. }));
        let bare = r#"{"DirectMessages":{"conversations":[{"friend_pubkey":"aa","friend_name":"Ann"}]}}"#;
        let DirectoryMsg::DirectMessages { conversations } = read(bare) else { panic!("another message came back") };
        assert!(!conversations[0].complete && conversations[0].messages.is_empty());
        let refused = r#"{"DirectMessageRefused":{"friend_pubkey":"aa","reason":"Muted","message":"No."}}"#;
        assert!(matches!(read(refused), DirectoryMsg::DirectMessageRefused { reason: DirectMessageRefusal::Other, .. }));
    }

    fn listing(title: &str, map: &str, mode: &str, status: MatchStatus) -> MatchListing {
        MatchListing {
            room_id: "00000000000000aa".into(),
            title: title.into(),
            host_name: "Host".into(),
            map: map.into(),
            mode: mode.into(),
            filled: 1,
            max: 2,
            spectators: 0,
            version: poz2_version::wire_version(),
            status,
            kind: MatchKind::Custom,
            port: 7777,
            live: None,
        }
    }

    #[test]
    fn m78_browser_filters_by_mode_search_and_open_only() {
        let rows = [
            listing("Friday night", "4p_semois", "1v1", MatchStatus::Open),
            listing("Tank fest", "8p_la_gleize", "4v4", MatchStatus::InGame),
            listing("Casual", "4p_rails_and_metal", "2v2", MatchStatus::Open),
        ];
        let count = |f: &BrowserFilter| rows.iter().filter(|r| f.accepts(r)).count();
        assert_eq!(count(&BrowserFilter::default()), 3);
        assert_eq!(count(&BrowserFilter { mode: Some(TeamSize::FourVFour), ..Default::default() }), 1);
        assert_eq!(count(&BrowserFilter { open_only: true, ..Default::default() }), 2);
        assert_eq!(count(&BrowserFilter { search: "SEMOIS".into(), ..Default::default() }), 1);
        assert_eq!(count(&BrowserFilter { search: "tank".into(), ..Default::default() }), 1);
        assert_eq!(count(&BrowserFilter { search: "2V2".into(), ..Default::default() }), 1);
        assert_eq!(
            count(&BrowserFilter { search: "tank".into(), open_only: true, ..Default::default() }),
            0
        );
        assert!(rows[0].joinable() && !rows[1].joinable());
        assert!(rows[0].compatible_with(&poz2_version::wire_version()));
        assert!(!rows[0].compatible_with("0.1.0+deadbee"));
    }

    #[test]
    fn m78_community_directory_parses_and_defaults_are_empty() {
        assert!(CommunityDirectory::default().servers.is_empty(), "no built-in servers");
        let dir = CommunityDirectory::parse(
            r#"{"schema":"poz2.directory.v1","servers":[
                {"name":"EU community","address":"play.example.invalid","region":"EU"},
                {"name":"dup","address":"PLAY.example.invalid"},
                {"name":"","address":"10.0.0.5:9000"},
                {"name":"blank","address":"  "}
            ]}"#,
        )
        .unwrap();
        assert_eq!(dir.servers.len(), 2);
        assert_eq!(dir.servers[0].matchmaker_addr(), "play.example.invalid:7778");
        assert_eq!(dir.servers[1].name, "10.0.0.5:9000");
        assert_eq!(dir.servers[1].matchmaker_addr(), "10.0.0.5:9000");
        assert!(CommunityDirectory::parse(r#"{"schema":"other.v9","servers":[]}"#).is_err());
        assert!(CommunityDirectory::parse("not json").is_err());
    }

    #[test]
    fn m78_matchmaker_addresses() {
        assert_eq!(matchmaker_addr_for("10.0.0.9:7777"), "10.0.0.9:7778");
        assert_eq!(matchmaker_addr_for("10.0.0.9"), "10.0.0.9:7778");
        assert_eq!(matchmaker_addr_for("[::1]:9000"), "[::1]:9001");
        assert_eq!(session_addr_on("10.0.0.9:7778", 41000), "10.0.0.9:41000");
        assert_eq!(split_host_port("::1", 5), ("::1".to_string(), 5));
    }
}
