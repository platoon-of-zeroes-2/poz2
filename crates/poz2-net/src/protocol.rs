//! Lobby, tick, and rejoin messages, plus the length-prefixed JSON frame codec.
//!
//! Each frame is a 4-byte big-endian `u32` byte count (capped at 16 MiB) followed by one
//! JSON [`NetMessage`]. The host and client never share a partial frame across reads.

use std::io::{self, ErrorKind, Read, Write};

use poz2_sim::SimCommand;
use serde::{Deserialize, Serialize};

/// Largest accepted frame payload. Larger length prefixes are a protocol error.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Largest set of orders one player may queue for one tick, encoded. Eight of them still fit
/// one [`MAX_FRAME_BYTES`] tick frame many times over.
pub const MAX_PLAYER_TICK_BYTES: usize = 256 * 1024;

/// Who drives a lobby slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotController {
    Human { name: String, connected: bool },
    TacticalAi,
    LlmAi { model: String },
    Empty,
}

/// One seat in the match lobby.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbySlot {
    pub player_id: u8,
    /// `0` = Allies, `1` = Axis.
    pub team: u8,
    /// Faction key such as `"soviet"`, `"german"`, `"aef"`, `"west_german"`, or `"british"`.
    pub faction_code: String,
    pub controller: SlotController,
    pub ready: bool,
    /// BUG-028: the host's skill level (`1..=20`) for a CPU seat, so every client's lobby
    /// shows the level the match plays at. Older peers send none and read `10`.
    #[serde(default = "default_ai_level")]
    pub ai_level: u8,
    /// Milestone 65: the build of the human in this seat (`0.65.0+abc1234`). The host
    /// stamps its own seat and copies each joiner's [`ClientMsg::Hello`]. Empty for CPU
    /// and open seats, and for anyone on a build from before Milestone 65.
    #[serde(default)]
    pub client_version: String,
    /// The general the host picked for a CPU seat (a [`poz2_sim::ai_personas`] id, or the id of
    /// "Random general"), so that guests see him in the lobby and on the loading screen. Empty
    /// for people, open seats, a CPU without one, and from hosts before v0.92 (BUG-726).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ai_persona: String,
    /// The commanders this player brings: at most [`crate::MAX_LOADOUT_PICKS`] retail server
    /// ids. The other team sees none until the match starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commanders: Vec<u32>,
    /// The Intel Bulletins this player brings, like [`Self::commanders`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bulletins: Vec<u32>,
}

/// [`LobbySlot::ai_level`] of a seat nobody set: [`poz2_sim::AiLevel::DEFAULT`].
pub fn default_ai_level() -> u8 {
    poz2_sim::AiLevel::DEFAULT
}

/// The tuning of the host's own mod list, for its guests to read. It decides nothing:
/// [`MatchLobbyConfig::stats_hash`] covers what it changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TuningMods {
    /// The mods that change how the match plays, by name and version, the strongest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// What they change for the whole match. What they change for single units is left out: it
    /// can be thousands of values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<poz2_vfs::ModTuningPatch>,
}

impl TuningMods {
    const MAX_NAMES: usize = 16;
    const MAX_NAME_CHARS: usize = 64;

    pub fn new(names: impl IntoIterator<Item = String>, mut patch: poz2_vfs::ModTuningPatch) -> Self {
        patch.units.clear();
        // JSON has no infinity: guests could not read a lobby with one in it.
        let readable = serde_json::to_vec(&patch).ok().and_then(|sent| serde_json::from_slice(&sent).ok());
        let patch = readable.filter(|back| *back == patch).unwrap_or_default();
        Self {
            names: names.into_iter().take(Self::MAX_NAMES).map(|name| Self::plain(&name)).collect(),
            patch: (patch != poz2_vfs::ModTuningPatch::default()).then_some(patch),
        }
    }

    fn plain(name: &str) -> String {
        name.trim().chars().filter(|c| !c.is_control()).take(Self::MAX_NAME_CHARS).collect()
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `Fast Frontline 1.0.0, Big Pop 2.1.0`. The names may come from another machine.
    fn describe(&self) -> Option<String> {
        let names: Vec<String> = self.names.iter().take(Self::MAX_NAMES).map(|name| Self::plain(name)).collect();
        (!names.is_empty()).then(|| names.join(", "))
    }
}

/// Authoritative lobby shared with every connected client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchLobbyConfig {
    pub match_id: u64,
    pub map_path: String,
    pub seed: u64,
    pub slots: Vec<LobbySlot>,
    pub started: bool,
    /// Milestone 41b: the host's match rules, so every client launches the same world.
    /// Older peers send none and get standard rules.
    #[serde(default)]
    pub rules: poz2_sim::MatchRules,
    /// Milestone 76 (BUG-431): the signed release the LAN host runs, so a joiner on an
    /// older build can update to it after verifying the signature
    /// ([`crate::release_sync`]). Older peers send and read none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_release: Option<Box<crate::release_sync::HostReleaseOffer>>,
    /// The host's native mods in load order, as `id@version`. Empty for a vanilla match, and
    /// from a host whose build knows no mods.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_mods: Vec<String>,
    /// [`poz2_vfs::lobby_set_hash`] of those mods: empty for a vanilla match.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mod_set_hash: String,
    /// [`ArmyStatsDb::content_hash`](poz2_sim::ArmyStatsDb::content_hash) of the host's game
    /// before those mods. A guest with other stats is turned away
    /// ([`crate::stats_conflict`]). Empty when the host does not know it or is from before
    /// v0.92.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stats_hash: String,
    /// The mods behind that hash, if there are any. Older peers send and read none.
    #[serde(default, skip_serializing_if = "TuningMods::is_empty")]
    pub tuning_mods: TuningMods,
    /// Team Pick: the starts claimed so far, as `(player_id, start on their team's side)`, one
    /// owner each. A client is sent its own team's only. When the match starts they become
    /// [`MatchRules::team_start_assignments`](poz2_sim::MatchRules::team_start_assignments),
    /// which count sim players, and this is empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start_picks: Vec<(u8, usize)>,
    /// The host left the map sides to the lobby's coin: [`Self::swap_map_sides`] is
    /// [`crate::map_sides_swapped`] of [`Self::seed`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub map_sides_randomized: bool,
    /// The teams start at each other's side of the map. Settled before the match, so that
    /// everybody picks starts on the right side.
    #[serde(default, skip_serializing_if = "is_false")]
    pub swap_map_sides: bool,
    /// The host pressed Start: milliseconds until the match begins, in whole seconds, unless a
    /// player calls it off ([`ClientMsg::CancelStart`]). The lobby is sent again every second
    /// while it runs. Older peers send and read none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_countdown_ms: Option<u32>,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's skip_serializing_if hands out a reference")]
fn is_false(flag: &bool) -> bool {
    !*flag
}

/// The native mods one peer plays with. Lockstep needs the same set, in the same order, on
/// every machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModSet {
    /// `id@version`, in load order. For people; the hash decides.
    pub active_mods: Vec<String>,
    /// [`poz2_vfs::lobby_set_hash`]: covers ids, versions, content and order. Empty without
    /// mods.
    pub mod_set_hash: String,
}

impl ModSet {
    pub fn of(mods: &[poz2_vfs::AppliedMod]) -> Self {
        Self {
            active_mods: mods.iter().map(poz2_vfs::AppliedMod::label).collect(),
            mod_set_hash: poz2_vfs::lobby_set_hash(mods),
        }
    }

    pub fn is_vanilla(&self) -> bool {
        self.active_mods.is_empty() && self.mod_set_hash.is_empty()
    }

    /// `fast-frontline@1.0.0 > other@2.0.0 (set 1a2b3c4d)`, or `Vanilla (no mods)`. The names
    /// may come from another machine, so they are cut short and stripped to plain text.
    pub fn describe(&self) -> String {
        const SHOWN: usize = 6;
        if self.is_vanilla() {
            return "Vanilla (no mods)".to_string();
        }
        let plain = |text: &str, max: usize| -> String {
            text.chars().filter(char::is_ascii_graphic).take(max).collect()
        };
        let mut names: Vec<String> = self.active_mods.iter().take(SHOWN).map(|name| plain(name, 80)).collect();
        if self.active_mods.len() > SHOWN {
            names.push(format!("{} more", self.active_mods.len() - SHOWN));
        }
        format!("{} (set {})", names.join(" > "), plain(&self.mod_set_hash, 8))
    }

    /// Why a player running `self` may not play in a match of `host`'s, or `None`.
    pub fn conflict_with_host(&self, host: &ModSet) -> Option<String> {
        if self == host {
            return None;
        }
        let fix = if host.is_vanilla() {
            "turn your mods off"
        } else {
            "enable the same mod versions in the same order"
        };
        Some(format!(
            "mod mismatch: the host runs {} but you run {}; {fix} under Mods, then join again",
            host.describe(),
            self.describe()
        ))
    }
}

impl MatchLobbyConfig {
    /// The seats that play, in sim player order: entry `i` is the `player_id` of the seat
    /// the match launches as sim player `i`. Seats are numbered from 1 and may have gaps;
    /// sim players are numbered from 0 and skip the empty seats.
    pub fn sim_seats(&self) -> Vec<u8> {
        self.slots
            .iter()
            .filter(|slot| slot.controller != SlotController::Empty)
            .map(|slot| slot.player_id)
            .collect()
    }

    /// The mods this match is played with.
    pub fn mod_set(&self) -> ModSet {
        ModSet {
            active_mods: self.active_mods.clone(),
            mod_set_hash: self.mod_set_hash.clone(),
        }
    }

    pub fn set_mods(&mut self, mods: ModSet) {
        self.active_mods = mods.active_mods;
        self.mod_set_hash = mods.mod_set_hash;
    }

    /// Why a player with these mods and stats may not play in this match, or `None`.
    pub(crate) fn setup_conflict(&self, mods: &ModSet, stats_hash: &str) -> Option<String> {
        // What both sides chose comes before what nobody may have noticed.
        mods.conflict_with_host(&self.mod_set()).or_else(|| {
            let why = crate::stats_conflict(&self.stats_hash, stats_hash)?;
            Some(match self.tuning_mods.describe() {
                Some(theirs) => format!("{why} The host plays with these mods: {theirs}."),
                None => why,
            })
        })
    }

    /// Whether the stats of this match are neither the retail ones nor explained by a mod.
    pub fn has_non_standard_stats(&self) -> bool {
        crate::stats_are_non_standard(&self.mod_set(), &self.stats_hash)
    }

    /// Why these armies may not fight each other ([`crate::army_conflict`]), or `None`.
    pub fn army_conflict(&self) -> Option<String> {
        crate::army_conflict(self.armies())
    }

    /// `(team, faction code)` of every seat that plays.
    pub(crate) fn armies(&self) -> impl Iterator<Item = (u8, &str)> {
        let playing = self.slots.iter().filter(|slot| slot.controller != SlotController::Empty);
        playing.map(|slot| (slot.team, slot.faction_code.as_str()))
    }

    /// Starts each team has to pick from.
    pub fn starts_per_team(&self) -> usize {
        self.slots.len().div_ceil(2)
    }

    /// Choose the map sides; [`MapSides::Random`](crate::MapSides::Random) asks this lobby's
    /// [`Self::seed`].
    pub fn set_map_sides(&mut self, sides: crate::MapSides) {
        self.map_sides_randomized = sides == crate::MapSides::Random;
        self.swap_map_sides = sides.swapped(self.seed);
    }

    /// Milestone 72: why the connected players may not start a match together (two of them
    /// announced different builds), or `None`.
    pub fn build_conflict(&self) -> Option<String> {
        poz2_version::first_build_conflict(self.slots.iter().filter_map(|slot| match &slot.controller {
            SlotController::Human { name, connected: true } => Some(poz2_version::SeatBuild {
                name,
                client_version: &slot.client_version,
                is_local: false,
            }),
            _ => None,
        }))
    }
}

/// One simulation tick, in deterministic `player_id` order.
///
/// Whose numbers `player_commands` uses depends on the protocol: a [`crate::NetHost`] seals
/// 0-based sim players (see [`MatchLobbyConfig::sim_seats`]), a [`crate::GameServer`] knows
/// nothing of the sim and seals 1-based seats, which each peer maps itself.
///
/// `host_state_hash` is the checksum the host recorded for this tick. After a rejoin, the
/// latest hash is the state the client must reproduce by replaying `history`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickBundle {
    pub tick: u64,
    pub player_commands: Vec<(u8, Vec<SimCommand>)>,
    #[serde(default)]
    pub host_state_hash: Option<u64>,
}

/// Messages a client writes to the host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello {
        player_name: String,
        #[serde(default)]
        rejoin_token: Option<String>,
        #[serde(default)]
        preferred_slot: Option<u8>,
        /// Milestone 65: this client's build ([`poz2_version::wire_version`]); older
        /// clients send none.
        #[serde(default)]
        client_version: String,
        /// This client's native mods ([`ModSet`]); nothing for vanilla and from builds that
        /// know no mods.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        active_mods: Vec<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        mod_set_hash: String,
        /// This client's stats, as in [`MatchLobbyConfig::stats_hash`].
        #[serde(default, skip_serializing_if = "String::is_empty")]
        stats_hash: String,
    },
    /// The sender's own seat: army and ready flag. A `team` other than the seat's works like
    /// [`ClientMsg::SwitchTeam`].
    UpdateSlot {
        player_id: u8,
        #[serde(default)]
        faction_code: Option<String>,
        #[serde(default)]
        team: Option<u8>,
        #[serde(default)]
        ready: Option<bool>,
    },
    /// Move to the other team, into an open seat or in exchange with a CPU player. The seat
    /// number (`player_id`) and the rejoin token stay; the claimed start does not, and an army
    /// of the wrong side becomes one of the right side.
    SwitchTeam,
    /// Call off the start that [`MatchLobbyConfig::launch_countdown_ms`] is counting down to.
    /// Every player may; without a countdown it does nothing.
    CancelStart,
    /// Team Pick: claim start `spot_index` (from 0) on the sender's side of the map. Refused
    /// when a teammate holds it; claiming the one you hold gives it up.
    ClaimStartSpot {
        spot_index: usize,
    },
    /// The commanders and Intel Bulletins the sender brings ([`LobbySlot::commanders`]).
    SetLoadout {
        commanders: Vec<u32>,
        bulletins: Vec<u32>,
    },
    /// With `team_only` the host passes the line on to the sender's team alone.
    Chat {
        text: String,
        #[serde(default)]
        team_only: bool,
    },
    /// `player_id` is the sender's lobby seat ([`ServerMsg::Welcome`]), not the sim player:
    /// the host checks it against the connection and translates it.
    SubmitCommands {
        player_id: u8,
        commands: Vec<SimCommand>,
    },
    /// The hash of the sender's world before the orders of `tick`, for a tick the host sent a
    /// [`TickBundle::host_state_hash`] with.
    StateHash {
        tick: u64,
        hash: u64,
    },
    /// Send me the host's world: mine is wrong. Answered with [`ResyncMsg::ResyncSnapshot`].
    RequestResync,
    /// The world of a [`ResyncMsg::ResyncSnapshot`] is loaded and hashes to `state_hash` here,
    /// before its catch-up.
    ResyncAck {
        tick: u64,
        state_hash: u64,
    },
    Ping {
        seq: u32,
    },
}

/// Messages the host writes to clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome {
        assigned_player_id: u8,
        rejoin_token: String,
        lobby: MatchLobbyConfig,
    },
    LobbyUpdated {
        lobby: MatchLobbyConfig,
    },
    MatchStarted {
        lobby: MatchLobbyConfig,
    },
    TickAdvance(TickBundle),
    /// Full deterministic replay so a returning human can catch the live stream.
    RejoinCatchup {
        assigned_player_id: u8,
        rejoin_token: String,
        lobby: MatchLobbyConfig,
        current_tick: u64,
        #[serde(default)]
        expected_state_hash: Option<u64>,
        history: Vec<TickBundle>,
    },
    Chat {
        sender: String,
        text: String,
        #[serde(default)]
        team_only: bool,
    },
    PlayerStatus {
        player_id: u8,
        name: String,
        connected: bool,
    },
    Pong {
        seq: u32,
    },
    /// A refusal, in words. When it refuses the player (rather than one of their orders) the
    /// host closes the connection after it; [`crate::RejectKind`] sorts the reasons.
    Error {
        message: String,
    },
    /// The host has opened this match as a room on a server and closes this lobby: `room` is the
    /// [`ServerRoomCode`](crate::ServerRoomCode) the player goes on to. Sent by
    /// [`NetHost::lead_to_server`](crate::NetHost::lead_to_server), in the lobby and to a guest on
    /// the host's own build only; an older one hangs up on it.
    MovedToServer {
        room: String,
    },
}

/// Messages the host writes to clients whose match is no longer its own, and to those who wait
/// for them ([`crate::NetClient::poll_resync`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ResyncMsg {
    /// The worlds of `players` (lobby seats, called `names`) are not the host's any more since
    /// `tick` at the latest. Sent to everybody, and the match waits until
    /// [`ResyncMsg::DesyncResolved`]. Whoever is named asks for the host's world with
    /// [`ClientMsg::RequestResync`].
    DesyncAlert {
        tick: u64,
        players: Vec<u8>,
        names: Vec<String>,
    },
    /// The host's world before the orders of `tick`, and the ticks from there on: throw the old
    /// world and its waiting ticks away, load this one, answer [`ClientMsg::ResyncAck`] and play
    /// `catch_up`.
    ResyncSnapshot {
        tick: u64,
        state_hash: u64,
        #[serde(with = "crate::session_proto::b64")]
        snapshot_bytes: Vec<u8>,
        #[serde(default)]
        catch_up: Vec<TickBundle>,
    },
    /// Everybody plays the same match again, and it goes on.
    DesyncResolved {
        tick: u64,
    },
}

/// One framed JSON payload. Clients send [`NetMessage::Client`]; the host sends [`NetMessage::Server`]
/// and [`NetMessage::Resync`].
/// Milestone 40 session servers and peers ([`crate::GameServer`], [`crate::GamePeer`]) speak
/// [`NetMessage::Session`] in both directions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant, reason = "wire envelope, built once per frame and serialized straight away")]
pub enum NetMessage {
    Client(ClientMsg),
    Server(ServerMsg),
    Resync(ResyncMsg),
    Session(crate::session_proto::NetMsg),
    /// Milestone 78: match browser, automatch queue and ladder ([`crate::matchmaker`]).
    Directory(crate::directory::DirectoryMsg),
}

pub(crate) fn to_payload(msg: &NetMessage) -> anyhow::Result<Vec<u8>> {
    let bytes = serde_json::to_vec(msg)?;
    if bytes.len() > MAX_FRAME_BYTES {
        anyhow::bail!(
            "message is {} bytes; limit is {MAX_FRAME_BYTES}",
            bytes.len()
        );
    }
    Ok(bytes)
}

pub(crate) fn from_payload(bytes: &[u8]) -> anyhow::Result<NetMessage> {
    if bytes.len() > MAX_FRAME_BYTES {
        anyhow::bail!("payload exceeds 16 MiB");
    }
    Ok(serde_json::from_slice(bytes)?)
}

/// Encoded size of a value in a JSON frame, without building the frame.
pub(crate) fn json_len<T: Serialize + ?Sized>(value: &T) -> usize {
    struct Count(usize);
    impl Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

/// Encoded size of `commands`, or `None` when they would not reach a peer unchanged. JSON has
/// no infinity or NaN: `1e300` parses into an infinite `f32`, which is written back as `null`
/// and makes the whole tick unreadable (or different) on every other machine.
pub(crate) fn wire_size(commands: &Vec<SimCommand>) -> Option<usize> {
    let bytes = serde_json::to_vec(commands).ok()?;
    let back: Vec<SimCommand> = serde_json::from_slice(&bytes).ok()?;
    (back == *commands).then_some(bytes.len())
}

pub(crate) fn write_frame(mut w: impl Write, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "frame exceeds 16 MiB",
        ));
    }
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "frame length does not fit in u32"))?;
    w.write_all(&len.to_be_bytes())?;
    w.write_all(payload)?;
    w.flush()?;
    Ok(())
}

/// Incremental decoder for a TCP byte stream. Bytes stay buffered until a full frame arrives.
#[derive(Debug)]
pub(crate) struct FrameBuf {
    buf: Vec<u8>,
    limit: usize,
}

/// Largest frame a host accepts from a connection it does not know yet (and the matchmaker
/// from anyone): hellos and queries are tiny.
pub(crate) const MAX_STRANGER_FRAME_BYTES: usize = 64 * 1024;

/// A connection that has sent no complete message by now is closed.
pub(crate) const FIRST_FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

impl FrameBuf {
    pub(crate) fn new() -> Self {
        Self::with_limit(MAX_FRAME_BYTES)
    }

    /// A decoder that refuses frames above `limit` bytes.
    pub(crate) fn with_limit(limit: usize) -> Self {
        Self {
            buf: Vec::with_capacity(256),
            limit: limit.min(MAX_FRAME_BYTES),
        }
    }

    pub(crate) fn set_limit(&mut self, limit: usize) {
        self.limit = limit.min(MAX_FRAME_BYTES);
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// `Ok(None)` when the next header or body is still incomplete.
    pub(crate) fn pop(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        if self.buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
        if len > self.limit {
            self.buf.clear();
            anyhow::bail!("frame length {len} exceeds {} bytes", self.limit);
        }
        let total = 4 + len;
        if self.buf.len() < total {
            return Ok(None);
        }
        let rest = self.buf.split_off(total);
        let mut taken = std::mem::replace(&mut self.buf, rest);
        let body = taken.split_off(4);
        Ok(Some(body))
    }
}

pub(crate) fn is_transient_io(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

/// Read one socket chunk.
///
/// `Ok(None)` is a clean EOF. `Ok(Some([]))` is a timeout or `WouldBlock` so the caller can
/// re-check its stop flag. A length above [`MAX_FRAME_BYTES`] is an error.
pub(crate) fn pump(
    stream: &mut impl Read,
    dec: &mut FrameBuf,
) -> anyhow::Result<Option<Vec<Vec<u8>>>> {
    let mut tmp = [0u8; 8192];
    match stream.read(&mut tmp) {
        Ok(0) => Ok(None),
        Ok(n) => {
            dec.push(&tmp[..n]);
            let mut frames = Vec::new();
            while let Some(frame) = dec.pop()? {
                frames.push(frame);
            }
            Ok(Some(frames))
        }
        Err(err) if is_transient_io(&err) => Ok(Some(Vec::new())),
        Err(err) => Err(err.into()),
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    use poz2_vfs::{AppliedMod, ModVersion};

    use super::*;
    use crate::{HostEvent, NetClient, NetHost};

    fn mods(list: &[(&str, u32)]) -> ModSet {
        let applied: Vec<AppliedMod> = list
            .iter()
            .map(|(id, major)| AppliedMod {
                id: id.to_string(),
                version: ModVersion { major: *major, minor: 0, patch: 0 },
                content_hash: format!("content of {id} {major}"),
            })
            .collect();
        ModSet::of(&applied)
    }

    fn lobby(mods: ModSet) -> MatchLobbyConfig {
        let slot = |player_id: u8, controller: SlotController| LobbySlot {
            player_id,
            team: player_id % 2,
            faction_code: if player_id.is_multiple_of(2) { "soviet" } else { "german" }.into(),
            controller,
            ready: false,
            ai_level: 10,
            client_version: String::new(),
            ai_persona: String::new(),
            commanders: Vec::new(),
            bulletins: Vec::new(),
        };
        let mut lobby = MatchLobbyConfig {
            match_id: 1,
            map_path: "2p_test".into(),
            seed: 1,
            slots: vec![
                slot(1, SlotController::Human { name: "Host".into(), connected: true }),
                slot(2, SlotController::Empty),
                slot(3, SlotController::Empty),
            ],
            started: false,
            rules: poz2_sim::MatchRules::default(),
            host_release: None,
            active_mods: Vec::new(),
            mod_set_hash: String::new(),
            stats_hash: String::new(),
            start_picks: Vec::new(),
            map_sides_randomized: false,
            swap_map_sides: false,
            launch_countdown_ms: None,
            tuning_mods: Default::default(),
        };
        lobby.set_mods(mods);
        lobby
    }

    fn join(host: &NetHost, mods: ModSet, token: Option<String>) -> NetClient {
        let addr = host.local_addr().unwrap().to_string();
        NetClient::connect_with_mods(&addr, "Bob", token, mods).unwrap()
    }

    fn first_answer(client: &NetClient) -> ServerMsg {
        let start = Instant::now();
        loop {
            let answer = client
                .poll_messages()
                .into_iter()
                .find(|m| !matches!(m, ServerMsg::Pong { .. }));
            if let Some(msg) = answer {
                return msg;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "the host never answered");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn refusal(client: &NetClient) -> String {
        match first_answer(client) {
            ServerMsg::Error { message } => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_joiner_with_the_same_mods_sees_the_hosts_list() {
        let set = mods(&[("fast-frontline", 1), ("big-guns", 2)]);
        let host = NetHost::bind("127.0.0.1:0", lobby(set.clone())).unwrap();
        let ServerMsg::Welcome { lobby, .. } = first_answer(&join(&host, set.clone(), None)) else {
            panic!("expected a welcome");
        };
        assert_eq!(lobby.active_mods, ["fast-frontline@1.0.0", "big-guns@2.0.0"]);
        assert_eq!(lobby.mod_set(), set);
    }

    #[test]
    fn other_mods_versions_or_orders_are_refused_and_both_sides_named() {
        let set = mods(&[("fast-frontline", 1), ("big-guns", 2)]);
        let host = NetHost::bind("127.0.0.1:0", lobby(set.clone())).unwrap();
        for (local, named) in [
            (ModSet::default(), "Vanilla (no mods)"),
            (mods(&[("fast-frontline", 1), ("big-guns", 3)]), "fast-frontline@1.0.0 > big-guns@3.0.0"),
            (mods(&[("big-guns", 2), ("fast-frontline", 1)]), "big-guns@2.0.0 > fast-frontline@1.0.0"),
        ] {
            let message = refusal(&join(&host, local.clone(), None));
            assert!(message.contains("the host runs fast-frontline@1.0.0 > big-guns@2.0.0 (set "), "{message}");
            assert!(message.contains(&set.mod_set_hash[..8]), "{message}");
            assert!(message.contains(&format!("you run {named}")), "{message}");
            assert!(message.contains(local.mod_set_hash.get(..8).unwrap_or("")), "{message}");
        }
        assert_eq!(host.lobby().slots[1].controller, SlotController::Empty, "nobody was seated");

        let vanilla = NetHost::bind("127.0.0.1:0", lobby(ModSet::default())).unwrap();
        let message = refusal(&join(&vanilla, set, None));
        assert!(message.contains("the host runs Vanilla (no mods)"), "{message}");
        assert!(message.contains("turn your mods off"), "{message}");
    }

    #[test]
    fn a_rejoin_needs_the_mods_of_the_match_too() {
        let set = mods(&[("fast-frontline", 1)]);
        let host = NetHost::bind("127.0.0.1:0", lobby(set.clone())).unwrap();
        let client = join(&host, set.clone(), None);
        let ServerMsg::Welcome { rejoin_token, .. } = first_answer(&client) else {
            panic!("expected a welcome");
        };
        host.start_match().unwrap();
        drop(client);
        let message = refusal(&join(&host, ModSet::default(), Some(rejoin_token.clone())));
        assert!(message.starts_with("mod mismatch"), "{message}");
        let back = join(&host, set, Some(rejoin_token));
        assert!(matches!(first_answer(&back), ServerMsg::RejoinCatchup { .. }));
    }

    #[test]
    fn the_host_changes_mods_only_while_nobody_has_joined() {
        let host = NetHost::bind("127.0.0.1:0", lobby(ModSet::default())).unwrap();
        let set = mods(&[("fast-frontline", 1)]);
        host.set_mods(set.clone()).unwrap();
        assert!(host.poll_events().contains(&HostEvent::LobbyUpdated));
        assert_eq!(host.lobby().mod_set(), set);
        let client = join(&host, set.clone(), None);
        assert!(matches!(first_answer(&client), ServerMsg::Welcome { .. }));
        assert!(host.set_mods(ModSet::default()).unwrap_err().contains("have joined"));
        assert_eq!(host.lobby().mod_set(), set);
        host.set_mods(set).unwrap();
    }

    fn big_pop() -> TuningMods {
        let patch = poz2_vfs::ModTuningPatch { popcap_override: Some(150.0), ..Default::default() };
        TuningMods::new(["Big Pop 2.1.0".to_string()], patch)
    }

    /// Mods of the host's own list change its stats. A guest without them was told of a mismatch
    /// and not what it came from.
    #[test]
    fn a_refusal_over_stats_names_the_mods_behind_them() {
        let host = NetHost::bind("127.0.0.1:0", lobby(ModSet::default())).unwrap();
        host.set_stats_hash("b".repeat(64)).unwrap();
        host.set_tuning_mods(big_pop()).unwrap();
        let addr = host.local_addr().unwrap().to_string();
        let dial = |hash: &str| NetClient::connect_with_setup(&addr, "Bob", None, ModSet::default(), hash.repeat(64)).unwrap();
        let why = refusal(&dial("a"));
        assert!(why.contains("stats mismatch") && why.contains("The host plays with these mods: Big Pop 2.1.0."), "{why}");
        assert_eq!(crate::RejectKind::of(&why), crate::RejectKind::SetupMismatch);
        let guest = dial("b");
        let ServerMsg::Welcome { lobby, .. } = first_answer(&guest) else { panic!("expected a welcome") };
        assert_eq!(lobby.tuning_mods, big_pop());
        assert!(host.set_tuning_mods(TuningMods::default()).unwrap_err().contains("have joined"));
        host.set_tuning_mods(big_pop()).unwrap();
        assert_eq!(host.lobby().tuning_mods, big_pop());
    }

    #[test]
    fn the_hosts_mods_are_told_briefly_and_older_peers_send_none() {
        let mut patch = poz2_vfs::ModTuningPatch { popcap_override: Some(150.0), ..Default::default() };
        patch.units.insert("riflemen".into(), Default::default());
        let long = "x\n".repeat(500);
        let told = TuningMods::new(std::iter::repeat_n(long, 40), patch.clone());
        assert_eq!(told.names.len(), TuningMods::MAX_NAMES);
        assert_eq!(told.names[0], "x".repeat(TuningMods::MAX_NAME_CHARS));
        assert_eq!(told.patch, Some(poz2_vfs::ModTuningPatch { units: Default::default(), ..patch }));
        // Nothing that applies to the whole match, or that JSON cannot carry.
        let endless = poz2_vfs::ModTuningPatch { damage_mult: Some(f64::INFINITY), ..Default::default() };
        for patch in [Default::default(), endless] {
            assert_eq!(TuningMods::new([], patch), TuningMods::default());
        }

        let mut modded = lobby(ModSet::default());
        let older = serde_json::to_value(&modded).unwrap();
        assert!(older.get("tuning_mods").is_none());
        assert_eq!(serde_json::from_value::<MatchLobbyConfig>(older).unwrap(), modded);
        modded.tuning_mods = told;
        let sent = serde_json::to_vec(&modded).unwrap();
        assert_eq!(serde_json::from_slice::<MatchLobbyConfig>(&sent).unwrap(), modded);
    }

    /// Every change of a seat goes out to everybody, and a guest could make thousands a second.
    #[test]
    fn one_guest_cannot_flood_the_others() {
        use crate::server::{UNITS_AT_ONCE, UNITS_PER_SEC};
        let host = NetHost::bind("127.0.0.1:0", lobby(ModSet::default())).unwrap();
        let victim = join(&host, ModSet::default(), None);
        first_answer(&victim);
        let pest = join(&host, ModSet::default(), None);
        let ServerMsg::Welcome { assigned_player_id: player_id, .. } = first_answer(&pest) else { panic!("no seat") };
        let start = Instant::now();
        let flood = std::thread::spawn(move || {
            let ready = |n: u32| ClientMsg::UpdateSlot { player_id, faction_code: None, team: None, ready: Some(n.is_multiple_of(2)) };
            let _ = (0..3_000).try_for_each(|n| pest.send(ready(n)));
            pest
        });
        std::thread::sleep(Duration::from_secs(1));
        let heard = victim.poll_messages();
        let lobbies = heard.iter().filter(|msg| matches!(msg, ServerMsg::LobbyUpdated { .. })).count();
        let earned = UNITS_AT_ONCE + (start.elapsed().as_secs_f64() * f64::from(UNITS_PER_SEC)).ceil() as u32;
        assert!(lobbies > 0 && lobbies <= earned as usize / 100 + 3, "{lobbies} lobbies");
        let closing = Instant::now();
        drop(host);
        assert!(closing.elapsed() < Duration::from_secs(5), "a closing host waits for no pest");
        drop(flood.join().unwrap());
    }

    /// A vanilla peer puts nothing new on the wire, and reads messages without the fields.
    #[test]
    fn vanilla_messages_are_the_ones_older_builds_speak() {
        let vanilla = serde_json::to_value(lobby(ModSet::default())).unwrap();
        assert!(vanilla.get("active_mods").is_none() && vanilla.get("mod_set_hash").is_none());
        let back: MatchLobbyConfig = serde_json::from_value(vanilla).unwrap();
        assert!(back.mod_set().is_vanilla());

        let old = r#"{"Hello":{"player_name":"Old","client_version":"0.88.0+abc"}}"#;
        let ClientMsg::Hello { active_mods, mod_set_hash, .. } = serde_json::from_str(old).unwrap() else {
            panic!("expected a hello");
        };
        assert!(ModSet { active_mods, mod_set_hash }.is_vanilla());
        let host = NetHost::bind("127.0.0.1:0", lobby(ModSet::default())).unwrap();
        assert!(matches!(first_answer(&join(&host, ModSet::default(), None)), ServerMsg::Welcome { .. }));
    }

    /// A host from before mod sync welcomes everyone; the modded client leaves by itself.
    #[test]
    fn a_modded_client_leaves_a_host_that_cannot_compare_mods() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let old_host = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let welcome = NetMessage::Server(ServerMsg::Welcome {
                assigned_player_id: 2,
                rejoin_token: "t".into(),
                lobby: lobby(ModSet::default()),
            });
            write_frame(&mut sock, &to_payload(&welcome).unwrap()).unwrap();
            // Returns once the client has hung up.
            let _ = io::copy(&mut sock, &mut io::sink());
        });
        let client = NetClient::connect_with_mods(&addr, "Bob", None, mods(&[("fast-frontline", 1)])).unwrap();
        let message = refusal(&client);
        assert!(message.contains("the host runs Vanilla") && message.contains("fast-frontline@1.0.0"), "{message}");
        old_host.join().unwrap();
    }

    #[test]
    fn names_from_another_machine_are_cut_to_plain_text() {
        let set = ModSet {
            active_mods: (0..9).map(|i| format!("m{i}\n\u{202e}{}", "x".repeat(500))).collect(),
            mod_set_hash: "ab".repeat(400),
        };
        let text = set.describe();
        assert!(text.is_ascii() && !text.contains('\n') && text.len() < 600, "{text}");
        assert!(text.contains("3 more (set abababab)"), "{text}");
    }
}
