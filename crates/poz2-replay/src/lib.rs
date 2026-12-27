//! Clean-room parser for Company of Heroes 2 `.rec` replay files.
//!
//! Decodes the match header, scenario VFS path (`DATA:SDSC`), players & factions (`FOLD:INFO`),
//! 8 Hz tick command stream (build orders, constructions, moves, retreats, abilities with PBGIDs
//! and 3D world coordinates), and chat messages.
//!
//! POZ2's own replays live in [`oc2rec`] (the `.oc2rec` file) and [`scrub`] (moving through
//! one in both directions, and playing on from any point). [`highlights`] finds the moments
//! of one that are worth jumping to, and [`fair_play`] the orders in one that the fog of war
//! should not have allowed.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use poz2_rgd::{RgdFile, RgdValue};
use poz2_vfs::Vfs;
use serde::Serialize;

pub mod fair_play;
pub mod highlights;
pub mod oc2rec;
pub mod scrub;

/// Largest `.rec` read. Retail files are a few MiB.
const MAX_REC_BYTES: u64 = 256 * 1024 * 1024;
/// A day of 8 Hz ticks. A higher tick id is a damaged packet, not a long match.
const MAX_REC_TICKS: u32 = 8 * 60 * 60 * 24;
/// More roster entries than any lobby (8 players and observers) can hold.
const MAX_REC_PLAYERS: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid CoH2 replay: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, ReplayError>;

#[derive(Debug, Clone, Serialize)]
pub struct ReplayPlayer {
    pub slot_index: usize,
    pub name: String,
    pub team: u32,
    pub faction: String,
    pub total_actions: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayChatMessage {
    pub tick: u32,
    pub sender: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ReplayCommandKind {
    BuildSquad,
    ConstructBuilding,
    Move,
    Other(u8),
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayCommand {
    pub tick: u32,
    pub player_id: u32,
    pub opcode: u8,
    pub kind: ReplayCommandKind,
    pub pbgid: Option<u32>,
    pub world_pos: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayFile {
    pub version: u32,
    pub timestamp: String,
    pub map_vfs_path: String,
    pub players: Vec<ReplayPlayer>,
    pub total_ticks: u32,
    pub duration_secs: f32,
    pub commands: Vec<ReplayCommand>,
    pub chat: Vec<ReplayChatMessage>,
    pub opcode_counts: HashMap<u8, u32>,
}

impl ReplayFile {
    pub fn from_file(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_REC_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_REC_BYTES {
            return Err(ReplayError::Invalid("file too large".into()));
        }
        Self::parse(&bytes)
    }

    /// Parse a `.rec`. A file cut off inside the command stream gives the commands up to the
    /// cut; one cut off inside the header is an error.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 128 {
            return Err(ReplayError::Invalid("file too small".into()));
        }
        let magic_pos = find_bytes(data, b"COH2_REC")
            .ok_or_else(|| ReplayError::Invalid("missing COH2_REC magic".into()))?;
        let version = if magic_pos >= 4 {
            u32::from_le_bytes(data[magic_pos - 4..magic_pos].try_into().unwrap())
        } else {
            0
        };

        // Past the magic and before the first chunky lies the timestamp.
        let time_start = magic_pos + 8;
        let c1 = find_bytes(&data[time_start..], b"Relic Chunky")
            .map(|rel| time_start + rel)
            .ok_or_else(|| ReplayError::Invalid("missing first Relic Chunky header".into()))?;
        let timestamp = decode_utf16le_nul(&data[time_start..c1]);

        let c2 = find_bytes(&data[c1 + 12..], b"Relic Chunky")
            .map(|rel| c1 + 12 + rel)
            .ok_or_else(|| ReplayError::Invalid("missing second Relic Chunky header".into()))?;

        // Walk top-level chunks in Chunky #2 (DATA:SDSC + FOLD:INFO) to find exact stream start!
        let (map_vfs_path, players, stream_start) = parse_header_chunky(data, c2)?;

        let mut pos = stream_start;
        let mut total_ticks = 0u32;
        let mut commands = Vec::new();
        let mut chat = Vec::new();
        let mut opcode_counts: HashMap<u8, u32> = HashMap::new();
        let mut player_actions: HashMap<u32, u32> = HashMap::new();

        while let (Some(ptype), Some(plen)) = (read_u32(data, pos), read_u32(data, pos + 4)) {
            pos += 8;
            let Some(body) = slice_at(data, pos, plen) else {
                break;
            };
            pos += body.len();

            match ptype {
                0 => {
                    if body.len() >= 13 {
                        let tick_id = u32::from_le_bytes(body[1..5].try_into().unwrap());
                        if tick_id > MAX_REC_TICKS {
                            break;
                        }
                        total_ticks = total_ticks.max(tick_id);
                        let n_bundles = u32::from_le_bytes(body[9..13].try_into().unwrap()) as usize;
                        let mut bp = 13usize;
                        for _ in 0..n_bundles {
                            let (Some(b_player), Some(b_len)) =
                                (read_u32(body, bp), read_u32(body, bp + 8))
                            else {
                                break;
                            };
                            bp += 12;
                            let Some(bundle) = slice_at(body, bp, b_len) else {
                                break;
                            };
                            bp += bundle.len();
                            parse_command_bundle(
                                tick_id,
                                b_player,
                                bundle,
                                &mut commands,
                                &mut opcode_counts,
                                &mut player_actions,
                            );
                        }
                    }
                }
                1 => {
                    if let Some(msg) = parse_chat_packet(total_ticks, body) {
                        chat.push(msg);
                    }
                }
                _ => {}
            }
        }

        let mut players = players;
        for (idx, pl) in players.iter_mut().enumerate() {
            pl.total_actions = player_actions
                .get(&(idx as u32 + 1))
                .copied()
                .unwrap_or(0);
        }

        Ok(Self {
            version,
            timestamp,
            map_vfs_path,
            players,
            total_ticks,
            duration_secs: total_ticks as f32 / 8.0,
            commands,
            chat,
            opcode_counts,
        })
    }
}

fn parse_header_chunky(data: &[u8], start: usize) -> Result<(String, Vec<ReplayPlayer>, usize)> {
    if start + 36 > data.len() {
        return Err(ReplayError::Invalid("truncated header chunky".into()));
    }
    let ver = u32::from_le_bytes(data[start + 16..start + 20].try_into().unwrap());
    let hlen = if ver == 3 { 36 } else { 24 };
    let mut pos = start + hlen;
    let mut map_vfs_path = String::new();
    let mut players = Vec::new();

    while pos + 28 <= data.len() {
        let kind = &data[pos..pos + 4];
        if kind != b"FOLD" && kind != b"DATA" {
            break;
        }
        let cid = &data[pos + 4..pos + 8];
        let clen = u32::from_le_bytes(data[pos + 12..pos + 16].try_into().unwrap());
        let nlen = u32::from_le_bytes(data[pos + 16..pos + 20].try_into().unwrap());
        // Stopping quietly here would read the rest of the header as commands.
        let (name, body) = slice_at(data, pos + 28, nlen)
            .and_then(|name| Some((name, slice_at(data, pos + 28 + name.len(), clen)?)))
            .ok_or_else(|| ReplayError::Invalid("truncated header chunk".into()))?;

        if kind == b"DATA" && cid == b"SDSC" {
            if let Some(m) = extract_ascii_prefixed(body, b"DATA:scenarios\\")
                .or_else(|| extract_ascii_prefixed(body, b"data:scenarios\\"))
            {
                map_vfs_path = m;
            }
        } else if kind == b"FOLD" && cid == b"INFO" {
            // Find inner DATA:DATA chunk holding player structs
            if let Some(rel) = find_bytes(body, b"DATADATA")
                && let (Some(ilen), Some(inlen)) =
                    (read_u32(body, rel + 12), read_u32(body, rel + 16))
                && let Some(inner_name) = slice_at(body, rel + 28, inlen)
                && let Some(inner) = slice_at(body, rel + 28 + inner_name.len(), ilen)
            {
                players = extract_players_from_info(inner);
            }
        }

        pos += 28 + name.len() + body.len();
    }

    Ok((map_vfs_path, players, pos))
}

fn extract_players_from_info(buf: &[u8]) -> Vec<ReplayPlayer> {
    // Each player entry embeds: u32 name_chars, [u16; name_chars], u32 team, u32 faction_len, [u8; faction_len]
    // where faction is one of the 5 CoH2 factions ("soviet", "german", "aef", "british", "west_german").
    const FACTIONS: &[&[u8]] = &[
        b"soviet",
        b"german",
        b"west_german",
        b"aef",
        b"british",
    ];

    let mut found: Vec<(usize, ReplayPlayer)> = Vec::new();
    for &fac in FACTIONS {
        let mut search = 0usize;
        while let Some(rel) = find_bytes(&buf[search..], fac) {
            let fpos = search + rel;
            search = fpos + fac.len();
            // Verify length prefix right before faction string!
            if fpos < 12 {
                continue;
            }
            let flen = u32::from_le_bytes(buf[fpos - 4..fpos].try_into().unwrap()) as usize;
            if flen != fac.len() {
                continue;
            }
            let team = u32::from_le_bytes(buf[fpos - 8..fpos - 4].try_into().unwrap());
            if team > 8 {
                continue;
            }
            // Walk backward to locate the length-prefixed UTF-16LE player name right before `team`
            let name_end = fpos - 8;
            let mut player_name = String::new();
            for nchars in 1..=48usize {
                let byte_len = nchars * 2;
                if name_end < byte_len + 4 {
                    break;
                }
                let start = name_end - byte_len;
                let decl_len = u32::from_le_bytes(buf[start - 4..start].try_into().unwrap()) as usize;
                if decl_len == nchars {
                    let s = decode_utf16le_exact(&buf[start..name_end]);
                    if !s.is_empty() && s.chars().all(|c| !c.is_control()) {
                        player_name = s;
                        break;
                    }
                }
            }
            if !player_name.is_empty() {
                found.push((
                    fpos,
                    ReplayPlayer {
                        slot_index: 0,
                        name: player_name,
                        team,
                        faction: String::from_utf8_lossy(fac).into_owned(),
                        total_actions: 0,
                    },
                ));
            }
        }
    }

    found.sort_by_key(|(pos, _)| *pos);
    let mut out = Vec::new();
    for (_, mut pl) in found {
        if out.len() == MAX_REC_PLAYERS {
            break;
        }
        if !out
            .iter()
            .any(|p: &ReplayPlayer| p.name == pl.name && p.faction == pl.faction)
        {
            pl.slot_index = out.len();
            out.push(pl);
        }
    }
    out
}

fn parse_command_bundle(
    tick: u32,
    player_id: u32,
    bundle: &[u8],
    out: &mut Vec<ReplayCommand>,
    opcode_counts: &mut HashMap<u8, u32>,
    player_actions: &mut HashMap<u32, u32>,
) {
    if bundle.len() < 4 {
        return;
    }
    let op = bundle[3];
    *opcode_counts.entry(op).or_insert(0) += 1;

    // Skip camera/heartbeat opcodes (0x68, 0x69) from APM & tactical command log
    if op == 0x68 || op == 0x69 {
        return;
    }
    *player_actions.entry(player_id).or_insert(0) += 1;

    match op {
        0x03 if bundle.len() >= 20 => {
            let pbgid = u32::from_le_bytes(bundle[16..20].try_into().unwrap());
            out.push(ReplayCommand {
                tick,
                player_id,
                opcode: op,
                kind: ReplayCommandKind::BuildSquad,
                pbgid: Some(pbgid),
                world_pos: None,
            });
        }
        0x4f if bundle.len() >= 32 => {
            let pbgid = u32::from_le_bytes(bundle[16..20].try_into().unwrap());
            let x = f32::from_le_bytes(bundle[20..24].try_into().unwrap());
            let y = f32::from_le_bytes(bundle[24..28].try_into().unwrap());
            let z = f32::from_le_bytes(bundle[28..32].try_into().unwrap());
            let world_pos = if x.is_finite() && y.is_finite() && z.is_finite() {
                Some([x, y, z])
            } else {
                None
            };
            out.push(ReplayCommand {
                tick,
                player_id,
                opcode: op,
                kind: ReplayCommandKind::ConstructBuilding,
                pbgid: Some(pbgid),
                world_pos,
            });
        }
        0x26 if bundle.len() >= 28 => {
            let x = f32::from_le_bytes(bundle[16..20].try_into().unwrap());
            let y = f32::from_le_bytes(bundle[20..24].try_into().unwrap());
            let z = f32::from_le_bytes(bundle[24..28].try_into().unwrap());
            let world_pos = if x.is_finite() && y.is_finite() && z.is_finite() && x.abs() < 2000.0 {
                Some([x, y, z])
            } else {
                None
            };
            out.push(ReplayCommand {
                tick,
                player_id,
                opcode: op,
                kind: ReplayCommandKind::Move,
                pbgid: None,
                world_pos,
            });
        }
        _ => {}
    }
}

fn parse_chat_packet(tick: u32, body: &[u8]) -> Option<ReplayChatMessage> {
    if body.len() < 20 {
        return None;
    }
    let mut pos = 12usize;
    if pos + 4 > body.len() {
        return None;
    }
    let slen = u32::from_le_bytes(body[pos..pos + 4].try_into().ok()?) as usize;
    pos += 4;
    if slen > 128 || pos + slen * 2 + 4 > body.len() {
        return None;
    }
    let sender = decode_utf16le_exact(&body[pos..pos + slen * 2]);
    pos += slen * 2;
    let mlen = u32::from_le_bytes(body[pos..pos + 4].try_into().ok()?) as usize;
    pos += 4;
    if mlen > 512 || pos + mlen * 2 > body.len() {
        return None;
    }
    let message = decode_utf16le_exact(&body[pos..pos + mlen * 2]);
    if sender.is_empty() && message.is_empty() {
        return None;
    }
    Some(ReplayChatMessage {
        tick,
        sender,
        message,
    })
}

/// Fast index mapping CoH2 `pbgid` (from `.rec` commands) -> human-readable blueprint stem from `AttribArchive.sga`,
/// separated by CoH2's distinct `sbps` (squads) and `ebps` (entities/buildings) PBGID namespaces!
pub struct PbgidIndex {
    pub sbps: HashMap<u32, String>,
    pub ebps: HashMap<u32, String>,
}

impl PbgidIndex {
    pub fn build_from_vfs(vfs: &Vfs) -> Self {
        let pbgid_hash = poz2_rgd::rgd_key_hash("pbgid");
        let mut sbps = HashMap::new();
        let mut ebps = HashMap::new();
        for entry in vfs.iter() {
            let p = &entry.vfs_path;
            if !p.ends_with(".rgd") {
                continue;
            }
            let is_sbps = p.starts_with("attrib/sbps/");
            let is_ebps = p.starts_with("attrib/ebps/races/");
            if !is_sbps && !is_ebps {
                continue;
            }
            if let Ok(bytes) = vfs.read(p)
                && let Ok(rgd) = RgdFile::parse(&bytes)
                    && let Some(RgdValue::Int(id)) = rgd.root.get_by_hash(pbgid_hash) {
                        let stem = p
                            .rsplit('/')
                            .next()
                            .unwrap_or(p)
                            .trim_end_matches(".rgd")
                            .to_string();
                        if is_sbps {
                            sbps.entry(*id as u32).or_insert(stem);
                        } else {
                            ebps.entry(*id as u32).or_insert(stem);
                        }
                    }
        }
        Self { sbps, ebps }
    }

    pub fn resolve(&self, kind: ReplayCommandKind, pbgid: u32) -> Option<&str> {
        match kind {
            ReplayCommandKind::BuildSquad => self.sbps.get(&pbgid).map(String::as_str),
            ReplayCommandKind::ConstructBuilding => self.ebps.get(&pbgid).map(String::as_str),
            _ => self
                .sbps
                .get(&pbgid)
                .or_else(|| self.ebps.get(&pbgid))
                .map(String::as_str),
        }
    }
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_le_bytes(*bytes))
}

/// `len` bytes from `at`, or `None` when they are not all there. The lengths come from the
/// file, so the sum may not even fit a `usize` on a 32-bit build.
fn slice_at(data: &[u8], at: usize, len: u32) -> Option<&[u8]> {
    let end = at.checked_add(usize::try_from(len).ok()?)?;
    data.get(at..end)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_ascii_prefixed(buf: &[u8], prefix: &[u8]) -> Option<String> {
    let start = find_bytes(buf, prefix)?;
    if start >= 4 {
        let declared = slice_at(buf, start, read_u32(buf, start - 4)?);
        if let Some(text) = declared.filter(|text| text.len() >= prefix.len()) {
            return Some(String::from_utf8_lossy(text).into_owned());
        }
    }
    let mut end = start;
    while end < buf.len() && buf[end].is_ascii_graphic() {
        end += 1;
    }
    Some(String::from_utf8_lossy(&buf[start..end]).into_owned())
}

fn decode_utf16le_nul(bytes: &[u8]) -> String {
    let mut u16s = Vec::new();
    for pair in bytes.as_chunks::<2>().0 {
        let v = u16::from_le_bytes([pair[0], pair[1]]);
        if v == 0 {
            break;
        }
        u16s.push(v);
    }
    String::from_utf16_lossy(&u16s)
}

fn decode_utf16le_exact(bytes: &[u8]) -> String {
    let u16s: Vec<u16> = bytes
        .as_chunks::<2>().0.iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    String::from_utf16_lossy(&u16s)
}
