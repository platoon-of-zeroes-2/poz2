//! Milestone 78 (BUG-442): the persistent automatch ladder and CoH2-style **Rank 1-20**.
//!
//! Every player has one record per army and per queue (`Ann` playing OKW 1v1 and `Ann`
//! playing Soviets 2v2 are two ladder rows), like the retail leaderboards. A record keeps
//! the Elo, wins, losses and streak. The table lives in `ladder.json` in the server's data
//! folder (`/var/lib/poz2` on the Linux deploy); every write goes to a temporary file that
//! is flushed and renamed over the old one, so a crash never leaves half a ladder and no
//! database has to be set up.
//!
//! Beside it, [`MatchHistory`] keeps the latest results in `match_history.json`: who played
//! which army on which map, for how long, who won and what it did to everyone's Elo. Both
//! files hold player names as typed and nothing else about anybody.
//!
//! [`rank_from_elo`] maps Elo onto the retail rank levels: **1** is a newcomer's bar and
//! **20** the top of the ladder.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::draft::TeamSize;
use crate::elo::{ELO_K, ELO_START};

/// File name inside the server data folder.
pub const LADDER_FILE: &str = "ladder.json";

/// Elo at (and below) which a player shows Rank 1.
pub const RANK_FLOOR_ELO: f64 = 760.0;
/// Elo gained per rank level above [`RANK_FLOOR_ELO`].
pub const RANK_STEP_ELO: f64 = 60.0;
/// Highest rank level.
pub const MAX_RANK_LEVEL: u8 = 20;

/// CoH2-style rank level 1..=20 for `elo`: level 1 up to 760 Elo, one level per 60 Elo
/// above it, and level 20 from 1,900. A fresh 1,000 Elo record shows Rank 5.
pub fn rank_from_elo(elo: f64) -> u8 {
    if !elo.is_finite() || elo <= RANK_FLOOR_ELO {
        return 1;
    }
    let level = 1.0 + ((elo - RANK_FLOOR_ELO) / RANK_STEP_ELO).floor();
    (level as u8).clamp(1, MAX_RANK_LEVEL)
}

/// Short rank title shown under the badge.
pub fn rank_title(level: u8) -> &'static str {
    match level {
        0..=3 => "Recruit",
        4..=7 => "Private",
        8..=10 => "Corporal",
        11..=13 => "Sergeant",
        14..=16 => "Lieutenant",
        17..=18 => "Captain",
        19 => "Major",
        _ => "Colonel",
    }
}

/// The five retail armies and the side each fights on.
pub const LADDER_FACTIONS: [&str; 5] = ["soviet", "german", "aef", "west_german", "british"];

/// `soviet`, `aef` and `british` are Allies; `german` and `west_german` are Axis.
pub fn faction_is_allied(code: &str) -> Option<bool> {
    match normalize_faction(code)?.as_str() {
        "soviet" | "aef" | "british" => Some(true),
        "german" | "west_german" => Some(false),
        _ => None,
    }
}

/// The ladder code of a faction name or alias (`"USF"`, `"okw"`, `"Wehrmacht"`, ...).
pub fn normalize_faction(text: &str) -> Option<String> {
    let t = text.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    let code = match t.as_str() {
        "soviet" | "soviets" | "sov" | "red_army" => "soviet",
        "german" | "wehrmacht" | "ostheer" | "wehr" | "ost" => "german",
        "aef" | "usf" | "us_forces" | "us" | "american" | "americans" => "aef",
        "west_german" | "okw" | "oberkommando_west" => "west_german",
        "british" | "uk" | "ukf" | "brits" | "uk_forces" => "british",
        _ => return None,
    };
    Some(code.to_string())
}

/// The army's display name.
pub fn faction_label(code: &str) -> &'static str {
    match normalize_faction(code).as_deref() {
        Some("soviet") => "Soviet",
        Some("german") => "Wehrmacht",
        Some("aef") => "USF",
        Some("west_german") => "OKW",
        Some("british") => "British",
        _ => "Unknown",
    }
}

/// One ladder row's key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LadderKey {
    pub name: String,
    pub faction: String,
    pub mode: TeamSize,
}

impl LadderKey {
    pub fn new(name: &str, faction: &str, mode: TeamSize) -> Self {
        Self {
            name: name.trim().to_string(),
            faction: normalize_faction(faction).unwrap_or_else(|| faction.trim().to_ascii_lowercase()),
            mode,
        }
    }

    /// `name|faction|mode`, the JSON object key. Names are compared without case.
    fn file_key(&self) -> String {
        format!("{}|{}|{}", self.name.to_lowercase(), self.faction, self.mode.label())
    }
}

/// One player's record for one army in one queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LadderEntry {
    /// Display name as last seen.
    pub name: String,
    pub faction: String,
    pub mode: TeamSize,
    pub elo: f64,
    pub wins: u32,
    pub losses: u32,
    /// Positive: wins in a row; negative: losses in a row.
    #[serde(default)]
    pub streak: i32,
    /// Highest Elo reached.
    #[serde(default)]
    pub peak_elo: f64,
}

impl LadderEntry {
    fn fresh(key: &LadderKey) -> Self {
        Self {
            name: key.name.clone(),
            faction: key.faction.clone(),
            mode: key.mode,
            elo: ELO_START,
            wins: 0,
            losses: 0,
            streak: 0,
            peak_elo: ELO_START,
        }
    }

    pub fn games(&self) -> u32 {
        self.wins + self.losses
    }

    pub fn rank(&self) -> u8 {
        rank_from_elo(self.elo)
    }
}

/// A row of a leaderboard or a rank lookup, as the wire carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LadderStanding {
    /// 1-based place on this queue and army's board.
    pub position: u32,
    pub name: String,
    pub faction: String,
    pub mode: TeamSize,
    pub elo: f64,
    /// [`rank_from_elo`] of [`Self::elo`].
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    pub streak: i32,
}

/// What one finished automatch did to a player's row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LadderChange {
    pub name: String,
    pub faction: String,
    pub mode: TeamSize,
    pub old_elo: f64,
    pub new_elo: f64,
    pub old_rank: u8,
    pub new_rank: u8,
    pub won: bool,
    pub wins: u32,
    pub losses: u32,
}

impl LadderChange {
    pub fn delta(&self) -> f64 {
        self.new_elo - self.old_elo
    }
}

#[derive(Default, Serialize, Deserialize)]
struct LadderFile {
    #[serde(default = "ladder_schema")]
    schema: String,
    #[serde(default)]
    entries: BTreeMap<String, LadderEntry>,
}

fn ladder_schema() -> String {
    "poz2.ladder.v1".to_string()
}

/// The automatch ladder, optionally backed by a JSON file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LadderStore {
    path: Option<PathBuf>,
    entries: BTreeMap<String, LadderEntry>,
}

impl LadderStore {
    /// No file: tests and client-side previews.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// `<dir>/ladder.json`.
    pub fn load_in(dir: &Path) -> anyhow::Result<Self> {
        Self::load(dir.join(LADDER_FILE))
    }

    /// Read `path` (a missing file is an empty ladder).
    pub fn load(path: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let path = path.into();
        let entries = match fs::read(&path) {
            Ok(bytes) => {
                let file: LadderFile = serde_json::from_slice(&bytes)
                    .with_context(|| format!("parse {}", path.display()))?;
                file.entries
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        Ok(Self {
            path: Some(path),
            entries,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entry(&self, key: &LadderKey) -> Option<&LadderEntry> {
        self.entries.get(&key.file_key())
    }

    /// Elo for `key`, [`ELO_START`] for a player with no games yet.
    pub fn elo(&self, key: &LadderKey) -> f64 {
        self.entry(key).map_or(ELO_START, |e| e.elo)
    }

    /// Apply one finished match: team Elo with K = 24 (each side's expected score from its
    /// mean rating, every player on a side moving by the same amount), then save.
    pub fn apply_result(
        &mut self,
        mode: TeamSize,
        teams: [&[(String, String)]; 2],
        winning_team: u8,
    ) -> anyhow::Result<Vec<LadderChange>> {
        let keys: [Vec<LadderKey>; 2] = std::array::from_fn(|t| {
            teams[t]
                .iter()
                .map(|(name, faction)| LadderKey::new(name, faction, mode))
                .collect()
        });
        let mean = |side: &[LadderKey]| -> f64 {
            if side.is_empty() {
                ELO_START
            } else {
                side.iter().map(|k| self.elo(k)).sum::<f64>() / side.len() as f64
            }
        };
        let means = [mean(&keys[0]), mean(&keys[1])];
        let mut changes = Vec::new();
        for (team, side) in keys.iter().enumerate() {
            let other = means[1 - team];
            let expected = 1.0 / (1.0 + 10f64.powf((other - means[team]) / 400.0));
            let won = winning_team as usize == team;
            let score = if won { 1.0 } else { 0.0 };
            let delta = ELO_K * (score - expected);
            for key in side {
                let entry = self
                    .entries
                    .entry(key.file_key())
                    .or_insert_with(|| LadderEntry::fresh(key));
                entry.name = key.name.clone();
                let old_elo = entry.elo;
                let old_rank = rank_from_elo(old_elo);
                entry.elo = (old_elo + delta).max(0.0);
                entry.peak_elo = entry.peak_elo.max(entry.elo);
                if won {
                    entry.wins += 1;
                    entry.streak = entry.streak.max(0) + 1;
                } else {
                    entry.losses += 1;
                    entry.streak = entry.streak.min(0) - 1;
                }
                changes.push(LadderChange {
                    name: entry.name.clone(),
                    faction: entry.faction.clone(),
                    mode,
                    old_elo,
                    new_elo: entry.elo,
                    old_rank,
                    new_rank: rank_from_elo(entry.elo),
                    won,
                    wins: entry.wins,
                    losses: entry.losses,
                });
            }
        }
        self.save()?;
        Ok(changes)
    }

    /// The board for `mode` (and one army, or all), best first; ties by more wins, then name.
    pub fn leaderboard(&self, mode: TeamSize, faction: Option<&str>, limit: usize) -> Vec<LadderStanding> {
        let faction = faction.and_then(normalize_faction);
        let mut rows: Vec<&LadderEntry> = self
            .entries
            .values()
            .filter(|e| e.mode == mode && e.games() > 0)
            .filter(|e| faction.as_deref().is_none_or(|f| e.faction == f))
            .collect();
        rows.sort_by(|a, b| {
            b.elo
                .total_cmp(&a.elo)
                .then(b.wins.cmp(&a.wins))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        rows.into_iter()
            .take(limit)
            .enumerate()
            .map(|(i, e)| standing(i as u32 + 1, e))
            .collect()
    }

    /// Every row `name` holds, best Elo first, each with its place on its own board.
    pub fn standings_of(&self, name: &str) -> Vec<LadderStanding> {
        let lower = name.trim().to_lowercase();
        let mut mine: Vec<LadderStanding> = self
            .entries
            .values()
            .filter(|e| e.name.to_lowercase() == lower && e.games() > 0)
            .map(|e| {
                let place = self
                    .entries
                    .values()
                    .filter(|o| o.mode == e.mode && o.faction == e.faction && o.games() > 0 && o.elo > e.elo)
                    .count() as u32
                    + 1;
                standing(place, e)
            })
            .collect();
        mine.sort_by(|a, b| b.elo.total_cmp(&a.elo));
        mine
    }

    /// Write the file atomically: temporary file, flush to disk, rename over the old one.
    pub fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let body = serde_json::to_vec_pretty(&LadderFile {
            schema: ladder_schema(),
            entries: self.entries.clone(),
        })?;
        write_atomic(path, &body)
    }

    /// Players on `mode`'s board (every army) whose name contains `name`, with their places.
    pub fn search(&self, mode: TeamSize, name: &str, limit: usize) -> Vec<LadderStanding> {
        let needle = name.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let board = self.leaderboard(mode, None, usize::MAX);
        board.into_iter().filter(|row| row.name.to_lowercase().contains(&needle)).take(limit).collect()
    }
}

/// Replace `path` with `body` so that a crash leaves either the old file or the new one:
/// temporary file, flush to disk, rename.
pub(crate) fn write_atomic(path: &Path, body: &[u8]) -> anyhow::Result<()> {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp).with_context(|| format!("write {}", tmp.display()))?;
    file.write_all(body)?;
    file.sync_all().with_context(|| format!("flush {}", tmp.display()))?;
    drop(file);
    fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
    #[cfg(unix)]
    if let Some(dir) = dir {
        // The rename itself is safe on disk only once the folder is.
        let _ = fs::File::open(dir).and_then(|dir| dir.sync_all());
    }
    Ok(())
}

/// File name inside the server data folder.
pub const HISTORY_FILE: &str = "match_history.json";
/// Results kept; the oldest go first.
pub const HISTORY_KEEP: usize = 1_000;

/// One player of a finished automatch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchPlayer {
    pub name: String,
    pub faction: String,
    /// `0` or `1`.
    pub team: u8,
    pub old_elo: f64,
    pub new_elo: f64,
    /// Queued in a party.
    #[serde(default)]
    pub party: bool,
}

/// One finished automatch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchRecord {
    /// The session's id in hex.
    pub id: String,
    pub mode: TeamSize,
    /// Scenario stem.
    pub map: String,
    pub duration_secs: u32,
    pub winning_team: u8,
    /// When it ended, in seconds since 1970 (UTC).
    pub ended_unix: u64,
    /// Team 0 first.
    pub players: Vec<MatchPlayer>,
}

impl MatchRecord {
    pub fn player(&self, name: &str) -> Option<&MatchPlayer> {
        let lower = name.trim().to_lowercase();
        self.players.iter().find(|p| p.name.to_lowercase() == lower)
    }
}

#[derive(Serialize, Deserialize)]
struct HistoryFile {
    schema: String,
    #[serde(default)]
    matches: VecDeque<MatchRecord>,
}

/// The latest automatch results, optionally backed by a JSON file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchHistory {
    path: Option<PathBuf>,
    /// Oldest first.
    matches: VecDeque<MatchRecord>,
}

impl MatchHistory {
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// `<dir>/match_history.json` (a missing file is an empty history).
    pub fn load_in(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join(HISTORY_FILE);
        let matches = match fs::read(&path) {
            Ok(bytes) => {
                let file: HistoryFile =
                    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?;
                file.matches
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => VecDeque::new(),
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        Ok(Self { path: Some(path), matches })
    }

    pub fn len(&self) -> usize {
        self.matches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    /// Keep `record` and save.
    pub fn push(&mut self, record: MatchRecord) -> anyhow::Result<()> {
        self.matches.push_back(record);
        while self.matches.len() > HISTORY_KEEP {
            self.matches.pop_front();
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = HistoryFile { schema: "poz2.match_history.v1".into(), matches: self.matches.clone() };
        write_atomic(path, &serde_json::to_vec(&file)?)
    }

    /// The latest results, newest first, of one player (exact name, any case) or queue.
    pub fn recent(&self, name: Option<&str>, mode: Option<TeamSize>, limit: usize) -> Vec<MatchRecord> {
        self.matches
            .iter()
            .rev()
            .filter(|m| mode.is_none_or(|mode| m.mode == mode))
            .filter(|m| name.is_none_or(|name| m.player(name).is_some()))
            .take(limit)
            .cloned()
            .collect()
    }
}

fn standing(position: u32, e: &LadderEntry) -> LadderStanding {
    LadderStanding {
        position,
        name: e.name.clone(),
        faction: e.faction.clone(),
        mode: e.mode,
        elo: e.elo,
        rank: e.rank(),
        wins: e.wins,
        losses: e.losses,
        streak: e.streak,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(name: &str, faction: &str) -> (String, String) {
        (name.to_string(), faction.to_string())
    }

    #[test]
    fn m78_rank_from_elo_spans_1_to_20() {
        assert_eq!(rank_from_elo(0.0), 1);
        assert_eq!(rank_from_elo(760.0), 1);
        assert_eq!(rank_from_elo(820.0), 2);
        assert_eq!(rank_from_elo(ELO_START), 5);
        assert_eq!(rank_from_elo(1_900.0), 20);
        assert_eq!(rank_from_elo(3_000.0), 20);
        assert_eq!(rank_from_elo(f64::NAN), 1);
        let mut last = 1;
        for elo in (0..2_500).step_by(5) {
            let r = rank_from_elo(f64::from(elo));
            assert!((1..=20).contains(&r));
            assert!(r >= last, "rank never drops as Elo rises");
            last = r;
        }
        assert_eq!(rank_title(1), "Recruit");
        assert_eq!(rank_title(20), "Colonel");
    }

    #[test]
    fn m78_faction_aliases_and_sides() {
        assert_eq!(normalize_faction("USF").as_deref(), Some("aef"));
        assert_eq!(normalize_faction("OKW").as_deref(), Some("west_german"));
        assert_eq!(normalize_faction("Wehrmacht").as_deref(), Some("german"));
        assert_eq!(faction_is_allied("british"), Some(true));
        assert_eq!(faction_is_allied("west_german"), Some(false));
        assert_eq!(faction_is_allied("martians"), None);
        assert_eq!(faction_label("aef"), "USF");
        for code in LADDER_FACTIONS {
            assert!(faction_is_allied(code).is_some(), "{code}");
        }
    }

    #[test]
    fn m78_ladder_is_per_faction_and_mode_and_zero_sum() {
        let mut ladder = LadderStore::in_memory();
        let changes = ladder
            .apply_result(TeamSize::OneVOne, [&[pair("Ann", "soviet")], &[pair("Bo", "german")]], 0)
            .unwrap();
        assert_eq!(changes.len(), 2);
        let sum: f64 = changes.iter().map(LadderChange::delta).sum();
        assert!(sum.abs() < 1e-9, "zero-sum: {sum}");
        assert!((changes[0].delta() - ELO_K / 2.0).abs() < 1e-9);
        // Another army or another queue is another row.
        assert_eq!(ladder.elo(&LadderKey::new("ann", "okw", TeamSize::OneVOne)), ELO_START);
        assert_eq!(ladder.elo(&LadderKey::new("ann", "soviet", TeamSize::TwoVTwo)), ELO_START);
        let ann = ladder.entry(&LadderKey::new("ANN", "Soviet", TeamSize::OneVOne)).unwrap();
        assert_eq!((ann.wins, ann.losses, ann.streak), (1, 0, 1));
        let board = ladder.leaderboard(TeamSize::OneVOne, None, 10);
        assert_eq!(board[0].name, "Ann");
        assert_eq!(board[0].position, 1);
        assert_eq!(board[1].name, "Bo");
        assert_eq!(ladder.leaderboard(TeamSize::OneVOne, Some("german"), 10).len(), 1);
        // Standings are places on the player's own army board (Bo is the only Wehrmacht row).
        assert_eq!(ladder.standings_of("bo")[0].position, 1);
    }

    #[test]
    fn m78_ladder_save_is_atomic_and_reloads() {
        let dir = std::env::temp_dir().join(format!("poz2-m78-ladder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut ladder = LadderStore::load_in(&dir).unwrap();
        assert!(ladder.is_empty());
        for _ in 0..3 {
            ladder
                .apply_result(TeamSize::TwoVTwo, [&[pair("a", "aef"), pair("b", "british")], &[pair("c", "okw"), pair("d", "german")]], 1)
                .unwrap();
        }
        assert!(!dir.join("ladder.json.tmp").exists(), "no temporary file is left behind");
        let back = LadderStore::load_in(&dir).unwrap();
        assert_eq!(back, ladder);
        let c = back.entry(&LadderKey::new("c", "west_german", TeamSize::TwoVTwo)).unwrap();
        assert_eq!((c.wins, c.losses, c.streak), (3, 0, 3));
        assert!(c.elo > ELO_START && c.peak_elo >= c.elo);
        let _ = fs::remove_dir_all(&dir);
    }

    fn record(id: usize, mode: TeamSize, names: [&str; 2]) -> MatchRecord {
        let player = |team: u8| MatchPlayer {
            name: names[usize::from(team)].into(),
            faction: ["soviet", "german"][usize::from(team)].into(),
            team,
            old_elo: 1000.0,
            new_elo: if team == 0 { 1012.0 } else { 988.0 },
            party: false,
        };
        MatchRecord {
            id: format!("{id:016x}"),
            mode,
            map: "2p_test".into(),
            duration_secs: 1234,
            winning_team: 0,
            ended_unix: 1_700_000_000 + id as u64,
            players: vec![player(0), player(1)],
        }
    }

    #[test]
    fn match_history_survives_a_restart_and_forgets_the_oldest() {
        let dir = std::env::temp_dir().join(format!("poz2-match-history-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut history = MatchHistory::load_in(&dir).unwrap();
        history.push(record(1, TeamSize::OneVOne, ["Ann", "Bo"])).unwrap();
        history.push(record(2, TeamSize::TwoVTwo, ["Cid", "ann"])).unwrap();
        history.push(record(3, TeamSize::OneVOne, ["Cid", "Bo"])).unwrap();
        assert!(!dir.join("match_history.json.tmp").exists());
        let back = MatchHistory::load_in(&dir).unwrap();
        assert_eq!(back, history);
        let ids = |name, mode, limit| -> Vec<String> {
            back.recent(name, mode, limit).iter().map(|m| m.id[15..].to_string()).collect()
        };
        assert_eq!(ids(None, None, 10), ["3", "2", "1"]);
        assert_eq!(ids(None, None, 1), ["3"]);
        assert_eq!(ids(Some("ANN"), None, 10), ["2", "1"]);
        assert_eq!(ids(Some("ann"), Some(TeamSize::OneVOne), 10), ["1"]);
        let mut full = MatchHistory::in_memory();
        for i in 0..HISTORY_KEEP + 5 {
            full.push(record(i, TeamSize::OneVOne, ["a", "b"])).unwrap();
        }
        assert_eq!(full.len(), HISTORY_KEEP);
        assert_eq!(full.recent(None, None, 1)[0].ended_unix, 1_700_000_000 + HISTORY_KEEP as u64 + 4);
        // A broken file is reported, not overwritten.
        fs::write(dir.join(HISTORY_FILE), "{").unwrap();
        assert!(MatchHistory::load_in(&dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_search_finds_part_of_a_name_with_its_place_on_the_board() {
        let mut ladder = LadderStore::in_memory();
        for (winner, loser) in [("Ann", "Bo"), ("Ann", "Joanna"), ("Joanna", "Bo")] {
            ladder
                .apply_result(TeamSize::OneVOne, [&[pair(winner, "soviet")], &[pair(loser, "german")]], 0)
                .unwrap();
        }
        let found = ladder.search(TeamSize::OneVOne, " ANN ", 10);
        assert!(found.iter().all(|r| r.name == "Ann" || r.name == "Joanna"));
        assert_eq!(found[0].name, "Ann");
        assert_eq!(found[0].position, 1);
        assert_eq!(ladder.search(TeamSize::OneVOne, "ann", 1).len(), 1);
        assert!(ladder.search(TeamSize::TwoVTwo, "ann", 10).is_empty());
        assert!(ladder.search(TeamSize::OneVOne, "  ", 10).is_empty());
    }
}
