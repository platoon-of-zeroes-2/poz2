//! Milestone 40 session protocol: dedicated or client-hosted lockstep relay with reconnect
//! tokens, AI takeover, snapshot handback, self-healing desync recovery, host failover and the
//! ranked draft / match-flow messages.
//!
//! Every frame is a [`crate::NetMessage::Session`] wrapping one [`NetMsg`], on the same
//! length-prefixed JSON codec as the original lobby protocol. Messages are one bidirectional
//! enum; each variant's doc says who sends it. The server ignores server-only variants that a
//! client sends (it answers [`NetMsg::Error`]).
//!
//! # Tick and hash semantics
//!
//! Tick `0` is the freshly built world. The server seals bundle `t` (`t >= 1`); a peer applies
//! bundle `t` and steps once, after which its world is "at tick `t`". A [`NetMsg::StateHash`],
//! a [`NetMsg::SnapshotOffer`] and a [`NetMsg::ResyncSnapshot`] for tick `t` all describe the
//! world at tick `t` in that sense, so `catch_up` after a snapshot holds the bundles `> t`.

use poz2_sim::{PlayerId, SimCommand};
use serde::{Deserialize, Serialize};

use crate::draft::{DraftAction, DraftMode, DraftState, TeamSize};
use crate::ladder::PlayerCard;
use crate::protocol::TickBundle;
use crate::session::SpectatorPolicy;
use crate::sides::{MapSides, clean_picks};

/// How a lobby seat is currently driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeatStatus {
    /// Nobody holds the seat.
    Open,
    /// A human is connected and in sync.
    Connected,
    /// The human's stream dropped; the grace window is running.
    Disconnected,
    /// The grace window ran out; the lockstep AI drives this army until the human returns.
    AiTakeover,
    /// The human is loading an authoritative snapshot (reconnect or desync recovery).
    Resyncing,
}

/// One seat of a session lobby.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSeat {
    pub player_id: PlayerId,
    pub name: String,
    /// `0` or `1`.
    pub team: u8,
    /// Spawn position index; flips with [`SessionLobby::sides_swapped`].
    pub start_position: u8,
    pub faction_code: String,
    #[serde(default)]
    pub commanders: Vec<String>,
    #[serde(default)]
    pub bulletins: Vec<String>,
    pub status: SeatStatus,
    /// Whether the lockstep stream has switched this army to the AI
    /// (`SimCommand::SetAiTakeover { enabled: true }` was sealed and not yet undone).
    #[serde(default)]
    pub ai_takeover: bool,
    #[serde(default)]
    pub ready: bool,
    /// Milestone 65: the build this seat's human runs (`0.65.0+abc1234`, see
    /// [`poz2_version::wire_version`]), as their [`NetMsg::Hello`] announced it. Empty for
    /// an open seat or a client from before Milestone 65 (older servers never send it).
    #[serde(default)]
    pub client_version: String,
    /// Rank, record and flag of an automatch player, from the matchmaker. Everyone sees every
    /// card; it says nothing about the army.
    #[serde(default)]
    pub card: Option<PlayerCard>,
    /// This army has no human at all: the server's AI plays it at this level (1..=20), driven
    /// like a dropped player's by [`SessionLobby::ai_driver`].
    #[serde(default)]
    pub ai_difficulty: Option<u8>,
    /// The lobby host closed the seat ([`NetMsg::SetSeatAi`]): it is [`SeatStatus::Open`], and
    /// nobody may sit in it.
    #[serde(default)]
    pub closed: bool,
}

/// Reserved [`SessionSeat::faction_code`] of a seat whose army the receiver may not know
/// yet ([`SessionLobby::viewed_from_team`]). No army uses it and no client may claim it.
pub const HIDDEN_FACTION: &str = "hidden";

impl SessionSeat {
    /// The server withheld this seat's faction, commanders and bulletins from us.
    pub fn loadout_hidden(&self) -> bool {
        self.faction_code == HIDDEN_FACTION
    }

    /// [`Self::commanders`] as retail server ids, at most [`crate::MAX_LOADOUT_PICKS`]. Clients
    /// send the ids as text; anything else in the list is left out.
    pub fn commander_ids(&self) -> Vec<u32> {
        Self::ids(&self.commanders)
    }

    /// [`Self::bulletins`] as retail server ids, like [`Self::commander_ids`].
    pub fn bulletin_ids(&self) -> Vec<u32> {
        Self::ids(&self.bulletins)
    }

    /// Somebody may still sit down here.
    pub fn is_free(&self) -> bool {
        self.status == SeatStatus::Open && !self.closed
    }

    fn ids(picks: &[String]) -> Vec<u32> {
        clean_picks(&picks.iter().filter_map(|id| id.trim().parse().ok()).collect::<Vec<u32>>())
    }

    /// Withhold the army: the faction reads [`HIDDEN_FACTION`], the picks are gone.
    fn hide_loadout(&mut self) {
        self.faction_code = HIDDEN_FACTION.to_string();
        self.commanders.clear();
        self.bulletins.clear();
    }
}

/// Where the session is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionPhase {
    Lobby,
    Drafting,
    InMatch,
    Finished,
}

/// Authoritative lobby view the server shares with every connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionLobby {
    pub session_id: u64,
    pub team_size: TeamSize,
    pub phase: SessionPhase,
    /// Scenario stem, such as `"4p_vaux_farmlands"`. A lobby has a map from the start, which its
    /// host changes with [`NetMsg::SetMap`]; `None` while a draft has yet to settle on one, and
    /// from servers before v0.96.2 until the match starts.
    #[serde(default)]
    pub map: Option<String>,
    pub seats: Vec<SessionSeat>,
    /// The seat that may force-start, swap players and pause without a vote.
    #[serde(default)]
    pub lobby_host: Option<PlayerId>,
    #[serde(default)]
    pub spectators: Vec<String>,
    #[serde(default)]
    pub draft: Option<DraftState>,
    /// Teams spawn at each other's start positions. Settled when the lobby opens
    /// ([`crate::SessionConfig::map_sides`]); the lobby host changes it with
    /// [`NetMsg::SetMapSides`], and `Rematch { swap_sides: true }` turns it round.
    #[serde(default)]
    pub sides_swapped: bool,
    /// [`Self::sides_swapped`] is how the server's coin fell, and nobody's choice.
    #[serde(default)]
    pub sides_randomized: bool,
    pub match_id: u64,
    pub seed: u64,
    #[serde(default)]
    pub paused: bool,
    /// Lockstep tick rate the server seals at (`0` = sealed by hand, as in tests).
    pub tick_hz: u32,
    /// Peers send [`NetMsg::StateHash`] for every tick that is a multiple of this.
    pub hash_interval: u64,
    /// Milestone 41b: the match rules every peer builds its world with (set by the lobby
    /// host with [`NetMsg::SetMatchRules`]; carried by [`NetMsg::MatchStart`]).
    #[serde(default)]
    pub rules: poz2_sim::MatchRules,
    /// An automatch's room before the start: milliseconds until it starts on its own (sooner
    /// once everybody is ready). `None` outside the room, and in it until the first player is
    /// there. The server sends the lobby again every second while it runs.
    #[serde(default)]
    pub automatch_countdown_ms: Option<u64>,
    /// The lobby host pressed Start: milliseconds until the match begins, in whole seconds,
    /// unless a player calls it off ([`NetMsg::CancelStart`]). The server sends the lobby again
    /// every second while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_countdown_ms: Option<u32>,
    /// The matchmaker set this session up. Leaving it before the start costs Elo, unless it is
    /// against the AI.
    #[serde(default)]
    pub is_automatch: bool,
    /// The build the server runs ([`poz2_version::wire_version`]); empty from one that does not
    /// say, which is one from before v0.96.2.
    #[serde(default)]
    pub server_build: String,
    /// The match list shows this lobby. One that is not listed is found by its id only
    /// ([`NetMsg::SetListed`]).
    #[serde(default = "default_true")]
    pub listed: bool,
}

fn default_true() -> bool {
    true
}

impl SessionPhase {
    /// Loadouts can still change, so the teams may not see each other's. The match start
    /// locks and reveals them.
    pub fn hides_enemy_loadouts(self) -> bool {
        matches!(self, Self::Lobby | Self::Drafting)
    }
}

impl SessionLobby {
    /// This lobby as a player of `team` may see it: until the match locks, every seat of
    /// the other team (open and reserved ones too) has its loadout withheld. The server
    /// applies this before the frame leaves, so a modified client has nothing to read.
    /// The AI's armies in a custom lobby are its host's to pick and nobody's secret.
    pub fn viewed_from_team(mut self, team: u8) -> Self {
        if self.phase.hides_enemy_loadouts() {
            let set_up_by_host = |seat: &SessionSeat| !self.is_automatch && seat.ai_difficulty.is_some();
            for seat in self.seats.iter_mut().filter(|seat| seat.team != team && !set_up_by_host(seat)) {
                seat.hide_loadout();
            }
        }
        self
    }

    /// Whether the server is known to run the build `local_wire`, so that it understands every
    /// message this build has. An older one hangs up on a message it does not know.
    pub fn same_build(&self, local_wire: &str) -> bool {
        !self.server_build.is_empty() && poz2_version::builds_match(&self.server_build, local_wire)
    }

    pub fn seat(&self, player_id: PlayerId) -> Option<&SessionSeat> {
        self.seats.iter().find(|seat| seat.player_id == player_id)
    }

    /// The peer that runs the AI for dropped and AFK seats ([`NetMsg::AiCommands`]): the
    /// lowest seat whose human is connected and in sync.
    pub fn ai_driver(&self) -> Option<PlayerId> {
        self.seats
            .iter()
            .filter(|seat| seat.status == SeatStatus::Connected)
            .map(|seat| seat.player_id)
            .min()
    }

    /// Seats that are taken (anything but [`SeatStatus::Open`]), by a human or the AI.
    pub fn occupied(&self) -> impl Iterator<Item = &SessionSeat> {
        self.seats
            .iter()
            .filter(|seat| seat.status != SeatStatus::Open)
    }

    /// [`Self::occupied`] without the AI's own armies.
    fn humans(&self) -> impl Iterator<Item = &SessionSeat> {
        self.occupied().filter(|seat| seat.ai_difficulty.is_none())
    }

    /// Milestone 65: compare every occupied seat's build with `local_wire`, the local
    /// client's [`poz2_version::wire_version`]; `me` is the local seat (`None` for a
    /// spectator). A server from before Milestone 65 echoes no build for the local seat,
    /// which reads as [`poz2_version::LobbyBuildCheck::Unchecked`].
    pub fn build_check(&self, me: Option<PlayerId>, local_wire: &str) -> poz2_version::LobbyBuildCheck {
        poz2_version::check_lobby_builds(
            local_wire,
            self.humans().map(|seat| poz2_version::SeatBuild {
                name: &seat.name,
                client_version: &seat.client_version,
                is_local: Some(seat.player_id) == me,
            }),
        )
    }

    /// Why the armies of the occupied seats may not fight each other
    /// ([`crate::army_conflict`]), or `None`.
    pub fn army_conflict(&self) -> Option<String> {
        crate::army_conflict(self.occupied().map(|seat| (seat.team, seat.faction_code.as_str())))
    }

    /// Milestone 65, server side: why the occupied seats may not start a match together
    /// (two of them announced different builds), or `None`.
    pub fn build_conflict(&self) -> Option<String> {
        poz2_version::first_build_conflict(self.humans().map(|seat| poz2_version::SeatBuild {
            name: &seat.name,
            client_version: &seat.client_version,
            is_local: false,
        }))
    }
}

/// Where a reconnecting peer's world stands, so the server can skip or shorten its resync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumePoint {
    pub tick: u64,
    pub state_hash: u64,
}

/// Why the server asked for or sent a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResyncReason {
    Reconnect,
    Desync,
    Spectator,
    Failover,
}

/// What a [`NetMsg::ResyncSnapshot`] asks the peer to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ResyncBase {
    /// Load `snapshot_bytes` (world at `tick`), then apply `catch_up`.
    #[default]
    Snapshot,
    /// The peer's own world at `tick` is already correct; apply `catch_up` only.
    KeepWorld,
    /// No snapshot exists: rebuild from the match setup and replay `catch_up` from tick 1.
    FromStart,
}

/// Progress of a tactical pause vote (Milestone 41b). Enabling or disabling the pause
/// needs at least half of each team's connected players (`ceil(n / 2)`, so 1 of 1, 1 of 2,
/// 2 of 3, 2 of 4); a team with nobody connected needs none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseVoteTally {
    pub team0_yes: u8,
    pub team0_needed: u8,
    pub team1_yes: u8,
    pub team1_needed: u8,
    /// Seats that voted for the change.
    #[serde(default)]
    pub voters: Vec<PlayerId>,
}

impl PauseVoteTally {
    /// Both teams reached their half.
    pub fn passes(&self) -> bool {
        !self.voters.is_empty()
            && self.team0_yes >= self.team0_needed
            && self.team1_yes >= self.team1_needed
    }

    /// `"Allies 1/2 | Axis 0/1"`.
    pub fn label(&self) -> String {
        format!(
            "Allies {}/{} | Axis {}/{}",
            self.team0_yes, self.team0_needed, self.team1_yes, self.team1_needed
        )
    }
}

/// Points of one shared telestrator stroke are capped at this.
pub const TELESTRATOR_MAX_POINTS: usize = 256;

/// One session frame. Direction is noted per variant (C = client/peer, S = server).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NetMsg {
    /// C→S. First frame on every connection. `reconnect_token` reclaims a seat (mid-match
    /// reconnect or failover); `failover_addr` opts this peer into hosting if the host dies;
    /// `resume` lets the server skip the snapshot when the peer's world already matches.
    Hello {
        name: String,
        #[serde(default)]
        reconnect_token: Option<u64>,
        #[serde(default)]
        failover_addr: Option<String>,
        #[serde(default)]
        resume: Option<ResumePoint>,
        #[serde(default)]
        spectator: bool,
        /// Milestone 65: this client's build ([`poz2_version::wire_version`]). The server
        /// relays it in [`SessionSeat::client_version`] and refuses to start a draft or
        /// match while the seats' builds differ. Older clients send none (`""`); older
        /// servers ignore it.
        #[serde(default)]
        client_version: String,
        /// This client's stats, as in [`MatchLobbyConfig::stats_hash`](crate::MatchLobbyConfig):
        /// a player whose stats differ from the seated ones, or from what a ranked server asks
        /// for ([`SessionConfig::expected_stats_hash`](crate::SessionConfig)), is refused.
        /// Clients from before v0.92 send none.
        #[serde(default)]
        stats_hash: String,
        /// The player key ([`crate::PlayerIdentity::pubkey_hex`]), if they have one. A seat the
        /// matchmaker holds for a verified player is given only to their key.
        #[serde(default)]
        pubkey_hex: Option<String>,
        /// The room meant, as [`crate::room_id_of`] writes it, where one port serves several
        /// ([`crate::SessionHub`]). `None` takes the server's open custom lobby. A server with one
        /// room does not look at it, and clients from before v0.96.2 send none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room_id: Option<String>,
    },
    /// C→S. Faction, commanders and bulletins; kept across rematches. Until the match starts
    /// the server shows them to the sender's own team and to spectators only.
    SetLoadout {
        #[serde(default)]
        faction_code: Option<String>,
        #[serde(default)]
        commanders: Option<Vec<String>>,
        #[serde(default)]
        bulletins: Option<Vec<String>>,
    },
    /// C→S. Ready toggle for the ready check (routed into the draft while one runs).
    SetReady { ready: bool },
    /// C→S. Lobby host opens a team/map draft once every seat is taken.
    StartDraft { mode: DraftMode },
    /// C→S. One draft step (veto, re-roll, captain pick, host swap, ready).
    Draft(DraftAction),
    /// C→S. Lobby host launches with the current teams. With two or more people in the lobby a
    /// countdown comes first ([`SessionLobby::launch_countdown_ms`]).
    ForceStart,
    /// C→S. Any player calls off the start that is being counted down to. Without a countdown it
    /// does nothing.
    CancelStart,
    /// C→S. Orders for the next sealed tick; the player id comes from the connection.
    Commands { commands: Vec<SimCommand> },
    /// C→S. World hash at `tick` (every `hash_interval` ticks).
    StateHash { tick: u64, hash: u64 },
    /// C→S. Answer to [`NetMsg::SnapshotRequest`]: this peer's world at `tick`.
    SnapshotOffer {
        tick: u64,
        state_hash: u64,
        #[serde(with = "b64")]
        snapshot_bytes: Vec<u8>,
    },
    /// C→S. The peer loaded a [`NetMsg::ResyncSnapshot`] and its world now hashes to
    /// `state_hash` at `tick`; `ok` is whether the snapshot's own hash checked out.
    ResyncAck {
        tick: u64,
        state_hash: u64,
        ok: bool,
    },
    /// C→S request (a vote; immediate from the lobby host only when the server allows the
    /// host override) and S→C broadcast once applied. A request for the state the match is
    /// already in withdraws the sender's vote.
    TacticalPause { paused: bool, by: PlayerId },
    /// S→C. A tactical pause vote changed: switching the pause to `target_paused` has
    /// `tally` so far (Milestone 41b). An empty tally means no vote is open.
    TacticalPauseVote {
        target_paused: bool,
        tally: PauseVoteTally,
    },
    /// C→S. Lobby host sets the match rules (lobby phase only); the lobby broadcast and
    /// [`NetMsg::MatchStart`] carry them to every peer.
    SetMatchRules { rules: poz2_sim::MatchRules },
    /// C→S, in the lobby (a draft makes its own teams). Move to the other team, into an open
    /// seat or in exchange with the AI. `player_id` is the player to move: oneself (or `None`),
    /// or for the lobby host anybody. The player keeps seat id and token, gives up the claimed
    /// start, and gets an army of the new side if theirs fights on the other one.
    SwitchTeam {
        #[serde(default)]
        player_id: Option<PlayerId>,
    },
    /// C→S. Lobby host chooses which end of the map each team starts from
    /// ([`SessionLobby::sides_swapped`]); [`MapSides::Random`] leaves it to the coin of
    /// this lobby's `session_id`. Claimed starts are void when the sides change.
    SetMapSides { sides: MapSides },
    /// C→S. Lobby host picks the map, by its scenario stem. The server knows no maps, so the
    /// clients have to say whether they have it. Claimed starts are void. Like the three messages
    /// after it, only for a server on the same build ([`SessionLobby::same_build`]).
    SetMap { map: String },
    /// C→S. Lobby host gives a seat without a person to the AI at level `difficulty` (1..=20),
    /// with the army `faction` if one is named; or, without a level, opens the seat to people or
    /// closes it ([`SessionSeat::closed`]).
    SetSeatAi {
        player_id: PlayerId,
        difficulty: Option<u8>,
        #[serde(default)]
        faction: Option<String>,
        #[serde(default)]
        closed: bool,
    },
    /// C→S. Lobby host changes how many seats there are, as far as the people in them fit. If the
    /// map is not one for that size, another takes its place.
    SetTeamSize { size: TeamSize },
    /// C→S. Lobby host shows the lobby in the match list or takes it off
    /// ([`SessionLobby::listed`]). Whoever is in it stays.
    SetListed { listed: bool },
    /// C→S, in the lobby: the lobby host decides whether anybody may watch, and how closely.
    /// Turning it off sends the spectators away. S→C, to the players: what applies, on every change
    /// and after a [`NetMsg::Welcome`] unless it is the default. A server older than the message
    /// hangs up on it, so send it only to one on the same build.
    SetSpectatorPolicy(SpectatorPolicy),
    /// C→S. Milestone 47 Team Pick starts ([`poz2_sim::MatchRules::team_start_pick`]):
    /// claim start `spot_index` (`0..per_team`) of your team's side of the map, in the
    /// lobby or draft. A start has one owner: a teammate's claim stands. Claiming the one you
    /// hold gives it up. The server tells only your own team ([`NetMsg::TeamStartPicks`]).
    ClaimStartSpot { spot_index: usize },
    /// S→C, sent only to the seats of `team` (never the enemy team or spectators): that
    /// team's current start picks, `(seat player id, spot index)`. The finished picks reach
    /// everyone only inside [`NetMsg::MatchStart`] (as sim player ids in
    /// `rules.team_start_assignments`), once the match is under way.
    TeamStartPicks { team: u8, picks: Vec<(PlayerId, usize)> },
    /// C→S. Orders the AI gave a dropped or AFK seat's army (`player_id`, whose
    /// [`SessionSeat::ai_takeover`] is on and whose human is away). Only the
    /// [`SessionLobby::ai_driver`] may send them; they are sealed under `player_id`.
    AiCommands {
        player_id: PlayerId,
        commands: Vec<SimCommand>,
    },
    /// C→S and S→C. A telestrator arrow drawn on the tactical map, in world `(x, z)`
    /// metres. The server stamps the sender's `team` and seat (`from`) and relays it to
    /// that team's other players only.
    TelestratorStroke {
        team: u8,
        color_idx: u8,
        points: Vec<(f32, f32)>,
        #[serde(default)]
        from: Option<PlayerId>,
    },
    /// C→S. Vote (or lobby-host order) to replay the same teams and loadouts.
    RequestRematch { swap_sides: bool },
    /// C→S. The winning team as this peer's sim saw it; a majority finishes the match.
    ReportResult { winning_team: u8 },
    /// C→S. Show (or hide) this player's rating on the public board.
    SetEloVisibility { public: bool },
    /// C→S chat line. With `team_only` only the sender's own team gets it (spectators have
    /// none). Lines sent too fast are dropped with an [`NetMsg::Error`].
    Chat {
        text: String,
        #[serde(default)]
        team_only: bool,
    },
    /// C→S.
    Ping { seq: u32 },

    /// S→C. Seat assignment (`player_id: None` for spectators) and the persistent token.
    Welcome {
        session_id: u64,
        player_id: Option<PlayerId>,
        reconnect_token: u64,
        lobby: SessionLobby,
    },
    /// S→C. Lobby changed.
    Lobby(SessionLobby),
    /// S→C. Ready check state.
    ReadyCheck {
        ready: Vec<PlayerId>,
        waiting: Vec<PlayerId>,
    },
    /// S→C. Match launched with this lobby (map, seats, seed, tick rate).
    MatchStart { lobby: SessionLobby },
    /// S→C. One sealed lockstep tick.
    Tick(TickBundle),
    /// S→C. Send a [`NetMsg::SnapshotOffer`] of your current world.
    SnapshotRequest { reason: ResyncReason },
    /// S→C. Load this world, then apply `catch_up` (bundles after `tick`).
    ResyncSnapshot {
        tick: u64,
        state_hash: u64,
        #[serde(with = "b64")]
        snapshot_bytes: Vec<u8>,
        #[serde(default)]
        catch_up: Vec<TickBundle>,
        #[serde(default)]
        base: ResyncBase,
        reason: ResyncReason,
    },
    /// S→C. `player_id`'s hash at `tick` was `got`, the agreed one `expected`; a resync follows.
    DesyncDetected {
        tick: u64,
        player_id: PlayerId,
        expected: u64,
        got: u64,
    },
    /// S→C, to everybody, right after the [`NetMsg::DesyncDetected`]s of a hash round: the worlds of
    /// `players` (called `names`) are not the match's any more, and the match is paused until they
    /// are ([`NetMsg::DesyncResolved`]). Their resync is on its way by itself.
    DesyncAlert {
        tick: u64,
        players: Vec<PlayerId>,
        names: Vec<String>,
    },
    /// S→C. Everybody plays the same match again, or is gone; a pause that was only for this ends
    /// with the [`NetMsg::TacticalPause`] that follows.
    DesyncResolved { tick: u64 },
    /// C→S. This player has read the map of match `match_id` ([`SessionLobby::match_id`]) and sees
    /// the battlefield. The first tick waits for it ([`crate::SessionConfig::opening_hold_ms`]).
    /// Only for a server on the same build.
    WorldReady { match_id: u64 },
    /// S→C, to the players: every battlefield stands, or has been waited for long enough, and the
    /// first tick comes in `ms`. A player who returns meanwhile is told what is left. Only for a
    /// client on the server's build.
    OpeningCount { ms: u32 },
    /// C→S. This player's world is wrong, or looks it: send the match's
    /// ([`NetMsg::ResyncSnapshot`]). Ignored while one is on its way.
    RequestResync,
    /// S→C. Seat connection state changed.
    SeatStatus {
        player_id: PlayerId,
        status: SeatStatus,
        ai_takeover: bool,
    },
    /// S→C. Ordered failover candidates (lowest `PlayerId` first) and seat token digests, so a
    /// promoted peer can check returning players' tokens.
    FailoverRoster {
        session_id: u64,
        peers: Vec<(PlayerId, String)>,
        seat_digests: Vec<(PlayerId, u64)>,
    },
    /// S→C, to spectators only, when they join, when a match starts and when it pauses: the
    /// match reaches them `delay_ticks` late ([`crate::SessionConfig::spectator_delay_ticks`]).
    /// `starts_in_ticks` is how long until they see its start (`0` once they have), and
    /// `on_hold` means the players have paused, so nothing new is coming.
    SpectatorFeed {
        delay_ticks: u64,
        #[serde(default)]
        starts_in_ticks: u64,
        #[serde(default)]
        on_hold: bool,
    },
    /// S→C. A spectator arrived.
    SpectatorJoin { name: String, spectators: u32 },
    /// S→C. Same seats, teams, factions, commanders and bulletins; ready check follows.
    Rematch {
        swap_sides: bool,
        lobby: SessionLobby,
    },
    /// S→C, private to one player: their own rating after a finished match. `public_board`
    /// lists only players who opted in with [`NetMsg::SetEloVisibility`].
    PrivateEloStore {
        rating: f64,
        delta: f64,
        games: u32,
        public_board: Vec<(String, f64)>,
    },
    /// S→C. The majority agreed on the result.
    MatchFinished { winning_team: u8 },
    /// S→C chat line, `team_only` as the sender chose. `sender_team` is `None` for a spectator.
    ChatFrom {
        sender: String,
        text: String,
        #[serde(default)]
        team_only: bool,
        #[serde(default)]
        sender_team: Option<u8>,
    },
    /// S→C.
    Pong { seq: u32 },
    /// S→C.
    Error { message: String },
}

/// How a session goes by in match lists, in [`crate::DirectoryMsg::MatchFound`] and in a
/// [`NetMsg::Hello`].
pub fn room_id_of(session_id: u64) -> String {
    format!("{session_id:016x}")
}

/// Token check value a failover host can verify without ever seeing the token.
pub fn token_digest(token: u64, session_id: u64) -> u64 {
    let mut input = b"poz2-seat-token-v1".to_vec();
    input.extend_from_slice(&token.to_be_bytes());
    input.extend_from_slice(&session_id.to_be_bytes());
    let digest = poz2_version::release::sha256(&input);
    digest.iter().take(8).fold(0, |acc, byte| (acc << 8) | u64::from(*byte))
}

/// Base64 (standard alphabet, padded) for snapshot bytes, so a binary snapshot costs 4/3 of
/// its size in a JSON frame instead of ~3.5x as a number array.
pub(crate) mod b64 {
    use serde::{Deserialize, Deserializer, Serializer};

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            out.push(ALPHABET[(n >> 18) as usize & 63] as char);
            out.push(ALPHABET[(n >> 12) as usize & 63] as char);
            out.push(if chunk.len() > 1 {
                ALPHABET[(n >> 6) as usize & 63] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                ALPHABET[n as usize & 63] as char
            } else {
                '='
            });
        }
        out
    }

    pub fn decode(text: &str) -> Result<Vec<u8>, String> {
        let bytes = text.as_bytes();
        if !bytes.len().is_multiple_of(4) {
            return Err("base64 length is not a multiple of 4".to_string());
        }
        let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
        for quad in bytes.chunks(4) {
            let mut n = 0u32;
            let mut pad = 0;
            for (i, &c) in quad.iter().enumerate() {
                let v = match c {
                    b'A'..=b'Z' => c - b'A',
                    b'a'..=b'z' => c - b'a' + 26,
                    b'0'..=b'9' => c - b'0' + 52,
                    b'+' => 62,
                    b'/' => 63,
                    b'=' if i >= 2 => {
                        pad += 1;
                        0
                    }
                    _ => return Err(format!("invalid base64 byte {c:#04x}")),
                };
                if pad > 0 && c != b'=' {
                    return Err("base64 data after padding".to_string());
                }
                n = (n << 6) | u32::from(v);
            }
            out.push((n >> 16) as u8);
            if pad < 2 {
                out.push((n >> 8) as u8);
            }
            if pad < 1 {
                out.push(n as u8);
            }
        }
        Ok(out)
    }

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        decode(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{NetMsg, SessionLobby, b64};

    /// Frames from builds before v0.93 lack the new fields.
    #[test]
    fn older_frames_still_read() {
        let read = |text: &str| serde_json::from_str::<NetMsg>(text).unwrap();
        assert_eq!(read(r#"{"Chat":{"text":"hi"}}"#), NetMsg::Chat { text: "hi".into(), team_only: false });
        assert_eq!(
            read(r#"{"ChatFrom":{"sender":"Ann","text":"hi"}}"#),
            NetMsg::ChatFrom { sender: "Ann".into(), text: "hi".into(), team_only: false, sender_team: None }
        );
        assert!(matches!(read(r#"{"Hello":{"name":"Ann"}}"#), NetMsg::Hello { pubkey_hex: None, .. }));
        let lobby: SessionLobby = serde_json::from_str(
            r#"{"session_id":1,"team_size":"OneVOne","phase":"Lobby","match_id":0,"seed":1,"tick_hz":8,"hash_interval":8,
                "seats":[{"player_id":1,"name":"","team":0,"start_position":0,"faction_code":"","status":"Open"}]}"#,
        )
        .unwrap();
        assert!(!lobby.is_automatch && lobby.automatch_countdown_ms.is_none());
        assert!(lobby.seats[0].card.is_none() && lobby.seats[0].ai_difficulty.is_none());
        // From before v0.96.2: every lobby was listed, and no build is known.
        assert!(lobby.listed && !lobby.sides_randomized && lobby.seats[0].is_free());
        assert!(!lobby.same_build("") && !lobby.same_build(&poz2_version::wire_version()));
        let ai = read(r#"{"SetSeatAi":{"player_id":2,"difficulty":null}}"#);
        assert_eq!(ai, NetMsg::SetSeatAi { player_id: 2, difficulty: None, faction: None, closed: false });
    }

    #[test]
    fn base64_roundtrips_every_tail_length() {
        for len in 0..40usize {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let text = b64::encode(&data);
            assert_eq!(text.len() % 4, 0);
            assert_eq!(b64::decode(&text).unwrap(), data);
        }
        assert_eq!(b64::encode(b"Man"), "TWFu");
        assert_eq!(b64::encode(b"Ma"), "TWE=");
        assert!(b64::decode("TW=u").is_err());
        assert!(b64::decode("abc").is_err());
    }
}
