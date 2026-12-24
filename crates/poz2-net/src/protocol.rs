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
}

/// [`LobbySlot::ai_level`] of a seat nobody set: [`poz2_sim::AiLevel::DEFAULT`].
pub fn default_ai_level() -> u8 {
    poz2_sim::AiLevel::DEFAULT
}

/// Authoritative lobby shared with every connected client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    },
    UpdateSlot {
        player_id: u8,
        #[serde(default)]
        faction_code: Option<String>,
        #[serde(default)]
        team: Option<u8>,
        #[serde(default)]
        ready: Option<bool>,
    },
    Chat {
        text: String,
    },
    /// `player_id` is the sender's lobby seat ([`ServerMsg::Welcome`]), not the sim player:
    /// the host checks it against the connection and translates it.
    SubmitCommands {
        player_id: u8,
        commands: Vec<SimCommand>,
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
    },
    PlayerStatus {
        player_id: u8,
        name: String,
        connected: bool,
    },
    Pong {
        seq: u32,
    },
    Error {
        message: String,
    },
}

/// One framed JSON payload. Clients send [`NetMessage::Client`]; the host sends [`NetMessage::Server`].
/// Milestone 40 session servers and peers ([`crate::GameServer`], [`crate::GamePeer`]) speak
/// [`NetMessage::Session`] in both directions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant, reason = "wire envelope, built once per frame and serialized straight away")]
pub enum NetMessage {
    Client(ClientMsg),
    Server(ServerMsg),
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
