//! The `.oc2rec` replay file: the match settings, who played, and every command in the order
//! the sim applied it.
//!
//! The layout is the client's (pretty JSON, format version 1): a file from the client reads
//! here and a file written here loads in the client, which skips the optional extras
//! (`player_names`, `winner`, `build`). The command stream is written **last**, so a write cut
//! short by a crash or a full disk costs only the end of the match.
//!
//! [`Oc2Replay::from_bytes`] is strict. [`recover`] salvages a damaged file up to the last
//! tick whose commands are all known. Neither panics on any input.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::Path;

use poz2_map::ScenarioMap;
use poz2_sim::{
    ArmyStatsDb, Faction, MatchRules, MatchSetup, PlayerId, SIM_TICK_HZ, SimCommand, SimWorld,
    TeamId,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The newest `.oc2rec` format this build reads, and the one it writes.
pub const OC2REC_VERSION: u32 = 1;
/// Largest `.oc2rec` this build opens. A long 4v4 is a few MiB.
pub const MAX_OC2REC_BYTES: u64 = 256 * 1024 * 1024;
/// Longest match a replay may claim: a day of game time. A damaged or hostile tick count
/// would otherwise keep playback stepping for ever.
pub const MAX_REPLAY_TICKS: u64 = SIM_TICK_HZ as u64 * 60 * 60 * 24;
/// Seats in the largest match (4v4).
const MAX_PLAYERS: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum Oc2RecError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("the replay is larger than {MAX_OC2REC_BYTES} bytes")]
    TooLarge,
    #[error("replay format {found} is newer than this build reads ({OC2REC_VERSION})")]
    NewerFormat { found: u32 },
    /// The bytes are not a complete replay. [`recover`] may still save part of it.
    #[error("the replay file is damaged: {0}")]
    Damaged(String),
    /// The file parses, but it cannot describe a match.
    #[error("the replay is not a valid match: {0}")]
    Invalid(String),
    #[error("the replay cannot be saved: {0}")]
    Encode(String),
}

/// The seed and roster, as the file stores them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplaySetup {
    pub seed: u64,
    pub players: Vec<(TeamId, Faction)>,
}

impl From<&MatchSetup> for ReplaySetup {
    fn from(setup: &MatchSetup) -> Self {
        Self {
            seed: setup.seed,
            players: setup.players.clone(),
        }
    }
}

impl ReplaySetup {
    pub fn to_setup(&self) -> MatchSetup {
        MatchSetup {
            seed: self.seed,
            players: self.players.clone(),
        }
    }
}

/// `(tick, player, command)`: applied at `tick`, before that tick's step.
pub type RecordedCommand = (u64, PlayerId, SimCommand);
/// One seat's loadout: `(player, retail commanders, retail bulletins)`.
pub type PlayerLoadout = (PlayerId, [Option<u32>; 3], [Option<u32>; 3]);

/// A recorded POZ2 match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Oc2Replay {
    pub version: u32,
    pub name: String,
    pub is_autosave: bool,
    pub timestamp_unix: u64,
    pub map_path: String,
    pub map_name: String,
    pub setup: ReplaySetup,
    pub local_player_id: PlayerId,
    pub total_ticks: u64,
    /// The build that recorded the match (`poz2_version::wire_version`), empty when unknown.
    /// Another build's sim may play the same commands differently.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub build: String,
    /// Display names by seat; empty when unknown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub player_names: Vec<String>,
    /// The winning team; `None` for a match that was left, or when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner: Option<TeamId>,
    #[serde(default)]
    pub player_loadouts: Vec<PlayerLoadout>,
    #[serde(default)]
    pub rules: MatchRules,
    #[serde(default)]
    pub computer_players: Vec<PlayerId>,
    /// In tick order. Keep this field last (see the module docs).
    pub commands: Vec<RecordedCommand>,
}

#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

/// A replay with the note of what its stats hash to in front. Readers that do not know the
/// note skip it.
#[derive(Serialize)]
struct Stamped<'a> {
    #[serde(skip_serializing_if = "str::is_empty")]
    stats_hash: &'a str,
    #[serde(flatten)]
    replay: &'a Oc2Replay,
}

/// How far into a file the note is looked for: it is the first thing in one.
const STAMP_BYTES: u64 = 4096;

/// What the stats a match was recorded with hash to ([`Oc2Replay::write_stamped`]); empty when
/// the file at `path` does not say.
pub fn read_stats_hash(path: &Path) -> String {
    let mut head = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(STAMP_BYTES).read_to_end(&mut head));
    if read.is_err() {
        return String::new();
    }
    Scan::run(&head).field(&head, "stats_hash").unwrap_or_default()
}

impl Oc2Replay {
    /// Match length in whole seconds of game time.
    pub fn duration_secs(&self) -> u64 {
        self.total_ticks / u64::from(SIM_TICK_HZ)
    }

    /// The file's bytes. Fails, instead of writing a file nobody can open, when the replay is
    /// invalid or a command does not survive JSON (a NaN coordinate becomes `null`).
    pub fn to_bytes(&self) -> Result<Vec<u8>, Oc2RecError> {
        self.to_bytes_stamped("")
    }

    /// [`Self::to_bytes`] with a note of what the stats of the match hash to, for
    /// [`read_stats_hash`]. The same commands play differently with other stats.
    pub fn to_bytes_stamped(&self, stats_hash: &str) -> Result<Vec<u8>, Oc2RecError> {
        self.validate()?;
        let encode = |e: serde_json::Error| Oc2RecError::Encode(e.to_string());
        let stamped = Stamped { stats_hash, replay: self };
        let bytes = serde_json::to_vec_pretty(&stamped).map_err(encode)?;
        let back: Self = serde_json::from_slice(&bytes).map_err(encode)?;
        if back != *self {
            return Err(Oc2RecError::Encode(
                "a command changes when it is written".into(),
            ));
        }
        Ok(bytes)
    }

    /// Parse a complete file.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Oc2RecError> {
        // The version first: a newer format may not parse as this one at all.
        if let Ok(VersionOnly { version }) = serde_json::from_slice(bytes) {
            check_version(version)?;
        }
        let mut replay: Self =
            serde_json::from_slice(bytes).map_err(|e| Oc2RecError::Damaged(e.to_string()))?;
        replay.validate()?;
        replay.fix_viewer();
        Ok(replay)
    }

    /// Check everything playback relies on.
    pub fn validate(&self) -> Result<(), Oc2RecError> {
        check_version(self.version)?;
        self.validate_settings().map_err(Oc2RecError::Invalid)?;
        check_commands(&self.commands, self.setup.players.len(), self.total_ticks)
            .map_err(Oc2RecError::Invalid)
    }

    fn validate_settings(&self) -> Result<(), String> {
        let seats = self.setup.players.len();
        if seats == 0 || seats > MAX_PLAYERS {
            return Err(format!("{seats} players"));
        }
        if let Some((team, _)) = self.setup.players.iter().find(|(team, _)| *team > 1) {
            return Err(format!("team {team} does not exist"));
        }
        if self.total_ticks > MAX_REPLAY_TICKS {
            return Err(format!("{} ticks long", self.total_ticks));
        }
        if self.player_names.len() > seats {
            return Err("more names than players".into());
        }
        if self.winner.is_some_and(|team| team > 1) {
            return Err("the winning team does not exist".into());
        }
        let mut listed = self
            .player_loadouts
            .iter()
            .map(|l| l.0)
            .chain(self.computer_players.iter().copied());
        if let Some(pid) = listed.find(|pid| usize::from(*pid) >= seats) {
            return Err(format!("player {pid} is not in the match"));
        }
        Ok(())
    }

    /// The seat only picks whose view opens first, so a bad one is no reason to refuse.
    fn fix_viewer(&mut self) {
        if usize::from(self.local_player_id) >= self.setup.players.len() {
            self.local_player_id = 0;
        }
    }

    /// The world at tick 0 under the recorded rules. The caller still equips
    /// [`Self::player_loadouts`], whose ids resolve through the client's own tables.
    pub fn start_world(&self, map: ScenarioMap, stats: ArmyStatsDb) -> SimWorld {
        let mut world =
            SimWorld::from_map_with_rules(map, stats, &self.setup.to_setup(), &self.rules);
        world.set_computer_players(self.computer_players.iter().copied());
        world
    }

    /// Save so that a crash leaves the old file or the new one, never half of one.
    pub fn write(&self, path: &Path) -> Result<(), Oc2RecError> {
        self.write_stamped(path, "")
    }

    /// [`Self::write`] with the note of [`Self::to_bytes_stamped`].
    pub fn write_stamped(&self, path: &Path, stats_hash: &str) -> Result<(), Oc2RecError> {
        let bytes = self.to_bytes_stamped(stats_hash)?;
        let mut tmp_name = path
            .file_name()
            .ok_or_else(|| Oc2RecError::Encode("no file name".into()))?
            .to_os_string();
        tmp_name.push(format!(".{}.tmp", std::process::id()));
        let tmp = path.with_file_name(tmp_name);
        let written = std::fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(&bytes).and_then(|()| f.sync_all()))
            .and_then(|()| std::fs::rename(&tmp, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(written?)
    }

    /// Read a complete file.
    pub fn read(path: &Path) -> Result<Self, Oc2RecError> {
        Self::from_bytes(&read_limited(path)?)
    }

    /// Read a file, salvaging what a damaged one still holds.
    pub fn read_or_recover(path: &Path) -> Result<(Self, Option<Recovery>), Oc2RecError> {
        let bytes = read_limited(path)?;
        match Self::from_bytes(&bytes) {
            Ok(replay) => Ok((replay, None)),
            Err(e @ Oc2RecError::NewerFormat { .. }) => Err(e),
            Err(_) => recover(&bytes).map(|(replay, report)| (replay, Some(report))),
        }
    }
}

fn read_limited(path: &Path) -> Result<Vec<u8>, Oc2RecError> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_OC2REC_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_OC2REC_BYTES {
        return Err(Oc2RecError::TooLarge);
    }
    Ok(bytes)
}

fn check_version(version: u32) -> Result<(), Oc2RecError> {
    if version > OC2REC_VERSION {
        return Err(Oc2RecError::NewerFormat { found: version });
    }
    Ok(())
}

/// Commands must be in tick order, given by seated players, and inside the match.
pub(crate) fn check_commands(
    commands: &[RecordedCommand],
    seats: usize,
    total_ticks: u64,
) -> Result<(), String> {
    let mut last = 0;
    for (i, (tick, pid, _)) in commands.iter().enumerate() {
        if *tick < last {
            return Err(format!("command {i} (tick {tick}) comes after tick {last}"));
        }
        if usize::from(*pid) >= seats {
            return Err(format!("command {i} is from player {pid} of {seats}"));
        }
        if *tick > total_ticks {
            return Err(format!(
                "command {i} is at tick {tick} of a {total_ticks}-tick match"
            ));
        }
        last = *tick;
    }
    Ok(())
}

/// What [`recover`] had to give up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    /// The match length the file recorded, when that was still readable. The recovered
    /// replay's own `total_ticks` is the last tick it can reproduce.
    pub recorded_ticks: Option<u64>,
    /// Settings that may have been cut off and now hold their defaults. Client files store
    /// these after the commands; playback may drift from the real match when it used others.
    pub lost_settings: Vec<&'static str>,
}

/// Salvage a truncated or partly garbled file.
///
/// Every command before the first unreadable one is kept except those of the last tick seen,
/// since that tick may have had more. The result plays bit-exactly up to its `total_ticks`.
pub fn recover(bytes: &[u8]) -> Result<(Oc2Replay, Recovery), Oc2RecError> {
    let scan = Scan::run(bytes);
    let damaged = |what: &str| Oc2RecError::Damaged(format!("{what} cannot be read"));
    let version: u32 = scan
        .field(bytes, "version")
        .ok_or_else(|| damaged("the format version"))?;
    check_version(version)?;
    let setup: ReplaySetup = scan
        .field(bytes, "setup")
        .ok_or_else(|| damaged("the player list"))?;
    let map_path: String = scan
        .field(bytes, "map_path")
        .ok_or_else(|| damaged("the map"))?;

    let recorded_ticks: Option<u64> = scan
        .field(bytes, "total_ticks")
        .filter(|t| *t <= MAX_REPLAY_TICKS);
    let limit = recorded_ticks.unwrap_or(MAX_REPLAY_TICKS);
    let mut commands: Vec<RecordedCommand> = Vec::new();
    let mut intact = scan.commands_closed;
    for range in &scan.commands {
        let last = commands.last().map_or(0, |c| c.0);
        match serde_json::from_slice::<RecordedCommand>(&bytes[range.clone()]) {
            Ok(c) if c.0 >= last && c.0 <= limit && usize::from(c.1) < setup.players.len() => {
                commands.push(c);
            }
            _ => {
                intact = false;
                break;
            }
        }
    }
    let total_ticks = match recorded_ticks {
        Some(total) if intact => total,
        _ => {
            intact = false;
            let last = commands.last().map_or(0, |c| c.0);
            commands.retain(|c| c.0 < last);
            last
        }
    };
    if total_ticks == 0 {
        return Err(damaged("any of the match"));
    }

    let mut lost_settings = Vec::new();
    // A missing setting is only a loss when the file stopped early: old files never had them.
    let mut note = |name: &'static str, found: bool| {
        if !found && (!scan.closed || scan.fields.contains_key(name)) {
            lost_settings.push(name);
        }
    };
    let player_loadouts = scan.field(bytes, "player_loadouts");
    note("player_loadouts", player_loadouts.is_some());
    let rules = scan.field(bytes, "rules");
    note("rules", rules.is_some());
    let computer_players = scan.field(bytes, "computer_players");
    note("computer_players", computer_players.is_some());

    let mut replay = Oc2Replay {
        version,
        name: scan.field(bytes, "name").unwrap_or_default(),
        is_autosave: scan.field(bytes, "is_autosave").unwrap_or_default(),
        timestamp_unix: scan.field(bytes, "timestamp_unix").unwrap_or_default(),
        map_path,
        map_name: scan.field(bytes, "map_name").unwrap_or_default(),
        setup,
        local_player_id: scan.field(bytes, "local_player_id").unwrap_or_default(),
        total_ticks,
        build: scan.field(bytes, "build").unwrap_or_default(),
        player_names: scan.field(bytes, "player_names").unwrap_or_default(),
        // A replay cut short does not reach the ending.
        winner: scan
            .field::<Option<TeamId>>(bytes, "winner")
            .flatten()
            .filter(|_| intact),
        player_loadouts: player_loadouts.unwrap_or_default(),
        rules: rules.unwrap_or_default(),
        computer_players: computer_players.unwrap_or_default(),
        commands,
    };
    replay.validate()?;
    replay.fix_viewer();
    Ok((
        replay,
        Recovery {
            recorded_ticks,
            lost_settings,
        },
    ))
}

/// Where the complete top-level fields and complete `commands` entries of a JSON object lie,
/// as far as its structure can be followed.
#[derive(Default)]
struct Scan {
    fields: HashMap<String, Range<usize>>,
    commands: Vec<Range<usize>>,
    /// The `commands` array reached its `]`.
    commands_closed: bool,
    /// The whole object reached its `}`.
    closed: bool,
}

impl Scan {
    fn field<T: DeserializeOwned>(&self, bytes: &[u8], name: &str) -> Option<T> {
        serde_json::from_slice(&bytes[self.fields.get(name)?.clone()]).ok()
    }

    fn run(bytes: &[u8]) -> Self {
        let mut scan = Self::default();
        let mut open: Vec<u8> = Vec::new();
        let mut key: Option<String> = None;
        let mut value_start = 0;
        let mut entry_start = 0;
        let mut i = 0;
        while let Some(&b) = bytes.get(i) {
            let in_commands =
                open.len() == 2 && open[1] == b'[' && key.as_deref() == Some("commands");
            match b {
                b'"' => {
                    let Some(end) = string_end(bytes, i) else {
                        return scan;
                    };
                    if open.len() == 1 && key.is_none() {
                        key = serde_json::from_slice(&bytes[i..end]).ok();
                        value_start = end;
                    }
                    i = end;
                    continue;
                }
                b':' if open.len() == 1 => value_start = i + 1,
                b'{' | b'[' => {
                    if open.is_empty() && b != b'{' {
                        return scan;
                    }
                    open.push(b);
                    if open.len() == 2 {
                        entry_start = i + 1;
                    }
                }
                b',' if open.len() == 1 => {
                    if let Some(name) = key.take() {
                        scan.fields.entry(name).or_insert(value_start..i);
                    }
                }
                b',' if in_commands => {
                    scan.commands.push(entry_start..i);
                    entry_start = i + 1;
                }
                b'}' | b']' => {
                    let opener = if b == b'}' { b'{' } else { b'[' };
                    if in_commands && b == b']' {
                        if !bytes[entry_start..i].iter().all(u8::is_ascii_whitespace) {
                            scan.commands.push(entry_start..i);
                        }
                        scan.commands_closed = true;
                    }
                    if open.pop() != Some(opener) {
                        return scan;
                    }
                    if open.is_empty() {
                        if let Some(name) = key.take() {
                            scan.fields.entry(name).or_insert(value_start..i);
                        }
                        scan.closed = true;
                        return scan;
                    }
                }
                b',' | b':' | b' ' | b'\t' | b'\r' | b'\n' => {}
                // Numbers, `true`, `false`, `null`.
                b'0'..=b'9' | b'a'..=b'z' | b'E' | b'+' | b'-' | b'.' => {}
                // Not JSON: a block of zeroes from a lost write, for example.
                _ => return scan,
            }
            i += 1;
        }
        scan
    }
}

/// The index just past the string that opens at `start`, or `None` if it never closes.
fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    loop {
        match *bytes.get(i)? {
            b'"' => return Some(i + 1),
            b'\\' => i += 2,
            0..=0x1f => return None,
            _ => i += 1,
        }
    }
}
