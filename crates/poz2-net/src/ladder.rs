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
//! which army on which map, for how long, who won and what it did to everyone's Elo.
//!
//! **Whose rows.** A row belongs to the player who proved a key ([`LadderEntry::pubkey_hex`]),
//! whatever they are called: several players may share a name, and a rating stays with its player
//! when they take another one. Players without a key have their rows under the bare name, as
//! everybody had before v0.99. [`LadderStore::settle`] gives those old rows to the player who
//! holds the name. Both files hold player names as typed and public keys, which stay on the
//! server, and nothing else about anybody.
//!
//! Two numbers must not be mixed up. A **position** is a place on a board: 1 is the player with
//! the highest Elo there. A **rank** is a level from 1 to 20 that depends on the Elo alone, and
//! many players can share one.
//!
//! [`rank_from_elo`] maps Elo onto the retail rank levels: **1** is a newcomer's bar and
//! **20** the top of the ladder.
//!
//! A player's **global Elo** ([`LadderStore::global_elo_for`]) is the average of their rows by
//! games played, leaning on their imported CoH2 standing until ten games are in. A first game
//! with another army, in another queue or in a new party starts from it.

use std::cmp::Ordering;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use poz2_version::{format_tag, same_name, split_tag, tag_is_of};
use serde::{Deserialize, Serialize};

use crate::draft::TeamSize;
use crate::elo::{ELO_K, ELO_START};
use crate::identity::{IdentityRecord, IdentityStore, name_key};

/// File name inside the server data folder.
pub const LADDER_FILE: &str = "ladder.json";

/// Elo at (and below) which a player shows Rank 1.
pub const RANK_FLOOR_ELO: f64 = 760.0;
/// Elo gained per rank level above [`RANK_FLOOR_ELO`].
pub const RANK_STEP_ELO: f64 = 60.0;
/// Highest rank level.
pub const MAX_RANK_LEVEL: u8 = 20;

/// What leaving a matched room before the start costs. It is the only consequence: nobody has to
/// wait before queueing again.
pub const DODGE_ELO_PENALTY: f64 = 15.0;
/// No dodge takes a rating below this.
pub const DODGE_ELO_FLOOR: f64 = 100.0;

/// Where a fresh row or party may start: global Elo inside these bounds.
pub const SEED_ELO_MIN: f64 = 700.0;
pub const SEED_ELO_MAX: f64 = 1850.0;

/// Games after which a player's own results alone make their global Elo.
const SETTLED_GAMES: u32 = 10;

/// The chance (0 to 1) that the side with the mean rating `avg_elo_a` beats `avg_elo_b`.
pub fn team_win_probability(avg_elo_a: f64, avg_elo_b: f64) -> f64 {
    1.0 / (1.0 + 10f64.powf((avg_elo_b - avg_elo_a) / 400.0))
}

/// CoH2-style rank level 1..=20 for `elo`: level 1 up to 760 Elo, one level per 60 Elo
/// above it, and level 20 from 1,900. A fresh 1,000 Elo record shows Rank 5.
pub fn rank_from_elo(elo: f64) -> u8 {
    if !elo.is_finite() || elo <= RANK_FLOOR_ELO {
        return 1;
    }
    let level = 1.0 + ((elo - RANK_FLOOR_ELO) / RANK_STEP_ELO).floor();
    (level as u8).clamp(1, MAX_RANK_LEVEL)
}

/// The retail names of the twenty rank levels, the lowest first (UCS 11035034 to 11035053).
pub const RANK_TITLES: [&str; MAX_RANK_LEVEL as usize] = [
    "Private",
    "Senior Private",
    "Corporal",
    "Senior Corporal",
    "Junior Sergeant",
    "Sergeant",
    "Senior Sergeant",
    "Master Sergeant",
    "Sergeant Major",
    "Warrant Officer",
    "Senior Warrant Officer",
    "Junior Lieutenant",
    "Lieutenant",
    "Senior Lieutenant",
    "Captain",
    "Senior Captain",
    "Major",
    "Lieutenant Colonel",
    "Colonel",
    "Brigadier General",
];

/// The rank title shown under the badge. A level outside 1 to 20 takes the nearest one's.
pub fn rank_title(level: u8) -> &'static str {
    RANK_TITLES[usize::from(level.clamp(1, MAX_RANK_LEVEL) - 1)]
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

/// Whose ratings are meant: those of the player with this key, or what stands under a bare name.
/// A `&str` is a bare name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rated<'a> {
    pub name: &'a str,
    /// The key the player proved.
    pub pubkey_hex: Option<&'a str>,
}

impl<'a> Rated<'a> {
    pub fn new(name: &'a str, pubkey_hex: Option<&'a str>) -> Self {
        Self { name, pubkey_hex }
    }

    /// One text for one player: the key, or without one the name in lower case.
    pub fn id(&self) -> String {
        self.pubkey_hex.map_or_else(|| name_key(self.name), |key| key.trim().to_ascii_lowercase())
    }
}

impl<'a> From<&'a str> for Rated<'a> {
    fn from(name: &'a str) -> Self {
        Self { name, pubkey_hex: None }
    }
}

impl<'a> From<&'a String> for Rated<'a> {
    fn from(name: &'a String) -> Self {
        Self { name, pubkey_hex: None }
    }
}

/// One ladder row's key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LadderKey {
    pub name: String,
    pub faction: String,
    pub mode: TeamSize,
    /// The player's key. With one the name does not matter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pubkey_hex: Option<String>,
}

impl LadderKey {
    /// The row under a bare name.
    pub fn new(name: &str, faction: &str, mode: TeamSize) -> Self {
        Self::of(name, faction, mode)
    }

    pub fn of<'a>(who: impl Into<Rated<'a>>, faction: &str, mode: TeamSize) -> Self {
        let who = who.into();
        Self {
            name: who.name.trim().to_string(),
            faction: normalize_faction(faction).unwrap_or_else(|| faction.trim().to_ascii_lowercase()),
            mode,
            pubkey_hex: who.pubkey_hex.map(|key| key.trim().to_ascii_lowercase()),
        }
    }

    fn who(&self) -> Rated<'_> {
        Rated::new(&self.name, self.pubkey_hex.as_deref())
    }

    /// `player|faction|mode`, where the store keeps the row.
    fn row(&self) -> String {
        format!("{}|{}|{}", self.who().id(), self.faction, self.mode.label())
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
    /// The key of the player the row belongs to. Rows of players without one, and those from
    /// before v0.99 whose name nobody holds, belong to the bare name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pubkey_hex: Option<String>,
}

impl LadderEntry {
    fn fresh(key: &LadderKey, elo: f64) -> Self {
        Self {
            name: key.name.clone(),
            faction: key.faction.clone(),
            mode: key.mode,
            elo,
            wins: 0,
            losses: 0,
            streak: 0,
            peak_elo: elo,
            pubkey_hex: key.pubkey_hex.clone(),
        }
    }

    pub fn who(&self) -> Rated<'_> {
        Rated::new(&self.name, self.pubkey_hex.as_deref())
    }

    fn key(&self) -> LadderKey {
        LadderKey::of(self.who(), &self.faction, self.mode)
    }

    /// Take in another row of the same player, army and queue: the rating with more games behind it
    /// counts, and no game is lost.
    fn merge(&mut self, other: Self) {
        let (wins, losses, peak) = (self.wins + other.wins, self.losses + other.losses, self.peak_elo.max(other.peak_elo));
        if other.games() > self.games() {
            (self.elo, self.streak) = (other.elo, other.streak);
        }
        (self.wins, self.losses, self.peak_elo) = (wins, losses, peak);
    }

    pub fn games(&self) -> u32 {
        self.wins + self.losses
    }

    pub fn rank(&self) -> u8 {
        rank_from_elo(self.elo)
    }
}

/// The record of players who queued together as one party.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamRecord {
    /// Names in alphabetical order.
    pub members: Vec<String>,
    pub mode: TeamSize,
    pub elo: f64,
    #[serde(default)]
    pub wins: u32,
    #[serde(default)]
    pub losses: u32,
    /// The members' keys in the order of [`Self::members`], `None` for one without. Empty when
    /// nobody has one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Option<String>>,
}

impl TeamRecord {
    fn new(party: &[Rated], mode: TeamSize, elo: f64) -> Self {
        let mut team = Self { members: Vec::new(), mode, elo, wins: 0, losses: 0, keys: Vec::new() };
        team.set_members(party.iter().map(|who| (who.name.trim().to_string(), who.pubkey_hex.map(str::to_string))).collect());
        team
    }

    fn set_members(&mut self, mut party: Vec<(String, Option<String>)>) {
        party.sort_by_cached_key(|(name, key)| (name.to_lowercase(), key.clone()));
        (self.members, self.keys) = party.into_iter().unzip();
        if self.keys.iter().all(Option::is_none) {
            self.keys.clear();
        }
    }

    fn who(&self) -> impl Iterator<Item = Rated<'_>> {
        let keys = self.keys.iter().map(Option::as_deref).chain(std::iter::repeat(None));
        self.members.iter().zip(keys).map(|(name, key)| Rated::new(name, key))
    }

    fn is(&self, party: &[Rated], mode: TeamSize) -> bool {
        let ids = |who: &mut dyn Iterator<Item = Rated>| -> BTreeSet<String> { who.map(|w| w.id()).collect() };
        self.mode == mode
            && self.members.len() == party.len()
            && ids(&mut self.who()) == ids(&mut party.iter().copied())
    }

    pub fn has<'a>(&self, who: impl Into<Rated<'a>>) -> bool {
        let id = who.into().id();
        self.who().any(|member| member.id() == id)
    }

    /// `Ann + Bo (2v2)`.
    pub fn label(&self) -> String {
        let members: Vec<(&str, Option<&str>)> = self.who().map(|who| (who.name, who.pubkey_hex)).collect();
        format!("{} ({})", poz2_version::tell_apart(&members).join(" + "), self.mode.label())
    }
}

/// One player of a finished rated match, as [`LadderStore::apply_rated`] takes them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RatedPlayer {
    pub name: String,
    pub faction: String,
    /// The party they queued in; players with the same number were in one.
    pub party: Option<u8>,
    /// Elo from their CoH2 standings, for a player who linked Steam.
    pub imported_elo: Option<f64>,
    /// The key they proved.
    pub pubkey_hex: Option<String>,
}

impl RatedPlayer {
    pub fn who(&self) -> Rated<'_> {
        Rated::new(&self.name, self.pubkey_hex.as_deref())
    }
}

/// What a lobby, the match room and the loading screen show about a player. It never holds an
/// address, a Steam id or a key.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerCard {
    pub name: String,
    /// They proved the key that holds this name.
    pub verified: bool,
    pub steam_linked: bool,
    /// Two capital letters, or `None` when the server does not know.
    pub country_code: Option<String>,
    /// Which premade party of this match they are in, counted from 1.
    pub party_tag: Option<u8>,
    /// Across all armies and queues.
    pub global_elo: f64,
    /// In this queue.
    pub mode_elo: f64,
    /// [`rank_from_elo`] of [`Self::mode_elo`].
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    pub streak: i32,
    /// Highest rank level over all their rows.
    pub best_rank: u8,
    /// The queue of that rank (`"2v2"`), empty before the first game.
    pub best_mode: String,
    /// Their best premade team, see [`TeamRecord::label`].
    pub best_team: Option<String>,
    /// Their rank level in CoH2, for a player who linked Steam.
    pub coh2_imported_rank: Option<u8>,
    /// 1-based place on the board the card is about: this queue's, of one army or of all of them
    /// (then the best of their armies). `None` before the first game there.
    pub position: Option<u32>,
    /// Their best place on any board of one queue and army, as [`LadderStore::best_standing`]
    /// finds it. The army is left out: in a match room it would hint at the one they play.
    pub best_position: Option<u32>,
    /// The queue of that place (`"2v2"`), empty before the first game.
    pub best_position_mode: String,
    /// The public player ID ([`poz2_version::player_id_from_pubkey`]) of a player who proved a key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player_id: Option<String>,
    /// The four digits after `Name#` ([`poz2_version::discriminator_from_player_id`]). Show them
    /// where somebody else in sight has the same name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discriminator: Option<String>,
    /// The other players the question could have meant, as `Name#1234`: it named nobody in
    /// particular, and this card is that of the first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub namesakes: Vec<String>,
}

/// A row of a leaderboard or a rank lookup, as the wire carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LadderStanding {
    /// 1-based place, 1 for the highest Elo, on the board the row was asked from: the whole
    /// queue's ([`LadderStore::leaderboard`] of all armies, [`LadderStore::search`]) or that of
    /// this queue and army ([`LadderStore::leaderboard`] of one, [`LadderStore::standings_of`]).
    /// Not to be confused with [`Self::rank`].
    pub position: u32,
    /// Ready to show, and to ask about the player with: `Name#1234` where the matchmaker has more
    /// than one player of that name to show, the receiver's own rows excepted.
    pub name: String,
    pub faction: String,
    pub mode: TeamSize,
    pub elo: f64,
    /// The level 1..=20, [`rank_from_elo`] of [`Self::elo`]. Higher is better.
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    pub streak: i32,
}

/// `#1` for the first place of a board.
pub fn position_label(position: u32) -> String {
    format!("#{position}")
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
    #[serde(default)]
    teams: Vec<TeamRecord>,
}

fn ladder_schema() -> String {
    "poz2.ladder.v1".to_string()
}

/// The automatch ladder, optionally backed by a JSON file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LadderStore {
    path: Option<PathBuf>,
    /// By [`LadderKey::row`].
    entries: BTreeMap<String, LadderEntry>,
    teams: Vec<TeamRecord>,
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
        let file = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => LadderFile::default(),
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        let mut store = Self { path: Some(path), entries: BTreeMap::new(), teams: file.teams };
        for mut entry in file.entries.into_values() {
            entry.pubkey_hex = entry.pubkey_hex.map(|key| key.trim().to_ascii_lowercase());
            store.put(entry);
        }
        Ok(store)
    }

    fn put(&mut self, entry: LadderEntry) {
        match self.entries.entry(entry.key().row()) {
            Entry::Vacant(row) => {
                row.insert(entry);
            }
            Entry::Occupied(mut row) => row.get_mut().merge(entry),
        }
    }

    /// The keys that own rows.
    fn owners(&self) -> BTreeSet<String> {
        self.entries.values().filter_map(|e| e.pubkey_hex.clone()).collect()
    }

    /// Bring the rows in line with the book of players:
    ///
    /// - A row under a bare name goes to the player who holds the name, if they have no row of
    ///   their own yet: it is from before rows had owners, or from before they had a key. Of
    ///   several holders it is the first of [`IdentityStore::holders_of`], the one who had the name
    ///   to themself while a name could have only one.
    /// - The rows of a key that was replaced go to the new one ([`IdentityStore::successor_of`]).
    /// - Rows show the name their player holds now.
    ///
    /// Nothing is dropped, and doing it again changes nothing. Saves when something changed, and
    /// says whether it did. `history` is brought in line first and by the same rules.
    pub fn settle(&mut self, book: &IdentityStore, history: &mut MatchHistory) -> anyhow::Result<bool> {
        let owners = self.owners();
        let heir = |key: &str| book.successor_of(key).unwrap_or(key).to_string();
        let taken: BTreeSet<String> = owners.iter().map(|key| heir(key)).collect();
        let owner = |who: Rated| -> Option<String> {
            match who.pubkey_hex {
                Some(key) => Some(heir(key)),
                None => book.holders_of(who.name).next().map(|r| r.pubkey_hex.to_ascii_lowercase()).filter(|k| !taken.contains(k)),
            }
        };
        history.settle(owner)?;
        let shown = |name: &str, key: Option<&str>| -> String {
            let held = key.and_then(|key| book.get(key)).map(IdentityRecord::claimed_name).filter(|held| !held.is_empty());
            held.unwrap_or(name).to_string()
        };
        let (rows, teams) = (self.entries.clone(), self.teams.clone());
        for mut entry in std::mem::take(&mut self.entries).into_values() {
            entry.pubkey_hex = owner(entry.who());
            entry.name = shown(&entry.name, entry.pubkey_hex.as_deref());
            self.put(entry);
        }
        for mut team in std::mem::take(&mut self.teams) {
            let party = team.who().map(|who| (who.name, owner(who)));
            let party = party.map(|(name, key)| (shown(name, key.as_deref()), key)).collect();
            team.set_members(party);
            let members: Vec<Rated> = team.who().collect();
            match self.teams.iter_mut().find(|other| other.is(&members, team.mode)) {
                Some(same) => {
                    if team.wins + team.losses > same.wins + same.losses {
                        same.elo = team.elo;
                    }
                    (same.wins, same.losses) = (same.wins + team.wins, same.losses + team.losses);
                }
                None => self.teams.push(team),
            }
        }
        let changed = self.entries != rows || self.teams != teams;
        if changed {
            self.save()?;
        }
        Ok(changed)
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
        self.entries.get(&key.row())
    }

    /// Elo for `key`, [`ELO_START`] for a player with no games yet.
    pub fn elo(&self, key: &LadderKey) -> f64 {
        self.entry(key).map_or(ELO_START, |e| e.elo)
    }

    /// Every row of `who`, those without a finished game included.
    fn rows_of<'a>(&'a self, who: Rated) -> impl Iterator<Item = &'a LadderEntry> + use<'a> {
        // The map is sorted by its keys, which start with the player.
        let id = who.id();
        let prefix = format!("{id}|");
        let near = self.entries.range(prefix.clone()..).take_while(move |(key, _)| key.starts_with(&prefix));
        // A name may have a | in it.
        near.map(|(_, e)| e).filter(move |e| e.who().id() == id)
    }

    /// Everybody whose rows are under `name`, those without a finished game included.
    pub(crate) fn players_called<'a>(&'a self, name: &str) -> impl Iterator<Item = Rated<'a>> + use<'a> {
        let name = name_key(name);
        self.entries.values().filter(move |e| name_key(&e.name) == name).map(LadderEntry::who)
    }

    /// Everybody on a board.
    pub(crate) fn players(&self) -> impl Iterator<Item = Rated<'_>> {
        self.entries.values().filter(|e| e.games() > 0).map(LadderEntry::who)
    }

    /// One rating for the whole player: their rows' average, each weighing as much as it has
    /// games. With fewer than ten games the missing ones count as `imported_elo` (from CoH2),
    /// or [`ELO_START`] without it.
    pub fn global_elo_for<'a>(&self, who: impl Into<Rated<'a>>, imported_elo: Option<f64>) -> f64 {
        let (games, sum) = self
            .rows_of(who.into())
            .fold((0, 0.0), |(games, sum), e| (games + e.games(), sum + e.elo * f64::from(e.games())));
        let missing = SETTLED_GAMES.saturating_sub(games);
        let base = imported_elo.filter(|elo| elo.is_finite()).unwrap_or(ELO_START);
        (sum + base * f64::from(missing)) / f64::from(games + missing)
    }

    /// Where a new row or a new party member of this player starts.
    fn seed_elo(&self, who: Rated, imported_elo: Option<f64>) -> f64 {
        self.global_elo_for(who, imported_elo).clamp(SEED_ELO_MIN, SEED_ELO_MAX)
    }

    /// The rating `key` plays its next game with: the row's Elo, or the global Elo (between
    /// [`SEED_ELO_MIN`] and [`SEED_ELO_MAX`]) for an army or queue they have not played yet.
    pub fn seeded_elo(&self, key: &LadderKey, imported_elo: Option<f64>) -> f64 {
        self.entry(key).map_or_else(|| self.seed_elo(key.who(), imported_elo), |e| e.elo)
    }

    /// The record of a party in `mode`, whatever the order of its members.
    pub fn team<'a, W: Into<Rated<'a>> + Copy>(&self, members: &[W], mode: TeamSize) -> Option<&TeamRecord> {
        let members: Vec<Rated> = members.iter().map(|&who| who.into()).collect();
        self.teams.iter().find(|t| t.is(&members, mode))
    }

    /// [`Self::apply_rated`] for players without parties or imported standings.
    pub fn apply_result(
        &mut self,
        mode: TeamSize,
        teams: [&[(String, String)]; 2],
        winning_team: u8,
    ) -> anyhow::Result<Vec<LadderChange>> {
        let [a, b] = teams.map(|side| -> Vec<RatedPlayer> {
            side.iter()
                .map(|(name, faction)| RatedPlayer { name: name.clone(), faction: faction.clone(), ..Default::default() })
                .collect()
        });
        self.apply_rated(mode, [&a, &b], winning_team)
    }

    /// Apply one finished match: team Elo with K = 24 (each side's expected score from its
    /// mean rating, every player on a side moving by the same amount), the same for the
    /// records of the parties in it, then save.
    pub fn apply_rated(
        &mut self,
        mode: TeamSize,
        teams: [&[RatedPlayer]; 2],
        winning_team: u8,
    ) -> anyhow::Result<Vec<LadderChange>> {
        let rated = teams.map(|side| -> Vec<(LadderKey, f64)> {
            side.iter()
                .map(|p| {
                    let key = LadderKey::of(p.who(), &p.faction, mode);
                    let elo = self.seeded_elo(&key, p.imported_elo);
                    (key, elo)
                })
                .collect()
        });
        let means = [&rated[0], &rated[1]].map(|side| {
            if side.is_empty() { ELO_START } else { side.iter().map(|(_, elo)| elo).sum::<f64>() / side.len() as f64 }
        });
        // New parties start from their members' global Elo before this match.
        for (team, side) in teams.iter().enumerate() {
            let won = usize::from(winning_team) == team;
            let mut parties: BTreeMap<u8, Vec<&RatedPlayer>> = BTreeMap::new();
            for player in *side {
                if let Some(party) = player.party {
                    parties.entry(party).or_default().push(player);
                }
            }
            for party in parties.values().filter(|party| party.len() > 1) {
                let members: Vec<Rated> = party.iter().map(|p| p.who()).collect();
                let at = self.teams.iter().position(|t| t.is(&members, mode)).unwrap_or_else(|| {
                    let sum: f64 = party.iter().map(|p| self.global_elo_for(p.who(), p.imported_elo)).sum();
                    let elo = (sum / party.len() as f64).clamp(SEED_ELO_MIN, SEED_ELO_MAX);
                    self.teams.push(TeamRecord::new(&members, mode, elo));
                    self.teams.len() - 1
                });
                let record = &mut self.teams[at];
                record.set_members(members.iter().map(|w| (w.name.trim().to_string(), w.pubkey_hex.map(str::to_string))).collect());
                let expected = team_win_probability(record.elo, means[1 - team]);
                record.elo = (record.elo + ELO_K * (f64::from(u8::from(won)) - expected)).max(0.0);
                if won {
                    record.wins += 1;
                } else {
                    record.losses += 1;
                }
            }
        }
        let mut changes = Vec::new();
        for (team, side) in rated.iter().enumerate() {
            let won = usize::from(winning_team) == team;
            let expected = team_win_probability(means[team], means[1 - team]);
            let delta = ELO_K * (f64::from(u8::from(won)) - expected);
            for (key, old_elo) in side {
                let entry = self.entries.entry(key.row()).or_insert_with(|| LadderEntry::fresh(key, *old_elo));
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

    /// Take [`DODGE_ELO_PENALTY`] from the row of a player who left a matched room, never below
    /// [`DODGE_ELO_FLOOR`], and save. No game is counted. Returns the Elo before and after.
    pub fn apply_dodge_penalty(&mut self, key: &LadderKey, imported_elo: Option<f64>) -> anyhow::Result<(f64, f64)> {
        let old = self.seeded_elo(key, imported_elo);
        // A row already under the floor stays where it is.
        let new = (old - DODGE_ELO_PENALTY).max(DODGE_ELO_FLOOR).min(old);
        self.entries.entry(key.row()).or_insert_with(|| LadderEntry::fresh(key, old)).elo = new;
        self.save()?;
        Ok((old, new))
    }

    /// The card of `who` in `mode`: one army's row, or all their armies together. `identity`
    /// is the book's record of a player who proved the key that holds the name.
    pub fn player_card<'a>(
        &self,
        who: impl Into<Rated<'a>>,
        mode: TeamSize,
        faction: Option<&str>,
        identity: Option<&IdentityRecord>,
    ) -> PlayerCard {
        let who = who.into();
        let player_id = who.pubkey_hex.and_then(poz2_version::player_id_from_pubkey);
        let imported = identity.and_then(|i| i.coh2_imported_elo);
        let global_elo = self.global_elo_for(who, imported);
        let faction = faction.and_then(normalize_faction);
        let rows: Vec<&LadderEntry> = self
            .rows_of(who)
            .filter(|e| e.mode == mode && faction.as_deref().is_none_or(|f| e.faction == f))
            .collect();
        // A row without games (after a dodge) counts for something only among its like.
        let games: u32 = rows.iter().map(|e| e.games()).sum();
        let weight = |e: &LadderEntry| if games == 0 { 1.0 } else { f64::from(e.games()) };
        let weights: f64 = rows.iter().map(|e| weight(e)).sum();
        let mode_elo = if rows.is_empty() {
            global_elo.clamp(SEED_ELO_MIN, SEED_ELO_MAX)
        } else {
            rows.iter().map(|e| e.elo * weight(e)).sum::<f64>() / weights
        };
        let best = self.rows_of(who).filter(|e| e.games() > 0).max_by(|a, b| a.elo.total_cmp(&b.elo));
        let rank = rank_from_elo(mode_elo);
        let played = rows.iter().filter(|e| e.games() > 0);
        let best_standing = self.best_standing(who);
        PlayerCard {
            name: who.name.trim().to_string(),
            verified: identity.is_some(),
            steam_linked: identity.is_some_and(IdentityRecord::steam_linked),
            country_code: identity.and_then(|i| i.country_code.clone()),
            party_tag: None,
            global_elo,
            mode_elo,
            rank,
            wins: rows.iter().map(|e| e.wins).sum(),
            losses: rows.iter().map(|e| e.losses).sum(),
            streak: rows.iter().max_by_key(|e| e.games()).map_or(0, |e| e.streak),
            best_rank: best.map_or(rank, |e| e.rank()),
            best_mode: best.map(|e| e.mode.label().to_string()).unwrap_or_default(),
            best_team: self
                .teams
                .iter()
                .filter(|t| t.has(who))
                .max_by(|a, b| a.elo.total_cmp(&b.elo))
                .map(TeamRecord::label),
            coh2_imported_rank: identity.and_then(|i| i.coh2_imported_rank),
            position: played.map(|e| self.place(e, faction.as_deref())).min(),
            best_position: best_standing.as_ref().map(|s| s.position),
            best_position_mode: best_standing.map(|s| s.mode.label().to_string()).unwrap_or_default(),
            discriminator: player_id.as_deref().and_then(poz2_version::discriminator_from_player_id),
            player_id,
            namesakes: Vec::new(),
        }
    }

    /// Everybody who finished a game in `mode`, with one army or (`None`) any.
    fn board<'a>(&'a self, mode: TeamSize, faction: Option<&'a str>) -> impl Iterator<Item = &'a LadderEntry> {
        self.entries.values().filter(move |e| e.mode == mode && e.games() > 0 && faction.is_none_or(|f| e.faction == f))
    }

    /// The place of `entry` on its queue's board, of one army or (`None`) of all.
    fn place(&self, entry: &LadderEntry, faction: Option<&str>) -> u32 {
        self.board(entry.mode, faction).filter(|other| board_order(other, entry).is_lt()).count() as u32 + 1
    }

    /// 1-based place of `key` on the board of its queue and army. `None` before the first game.
    pub fn position(&self, key: &LadderKey) -> Option<u32> {
        self.entry(key).filter(|e| e.games() > 0).map(|e| self.place(e, Some(&e.faction)))
    }

    /// The row with which `who` stands highest on the board of its queue and army. Of equal
    /// places, the one with the higher Elo.
    pub fn best_standing<'a>(&self, who: impl Into<Rated<'a>>) -> Option<LadderStanding> {
        // Best Elo first, and `min_by_key` keeps the first of equals.
        self.standings_of(who).into_iter().min_by_key(|row| row.position)
    }

    /// Whether `who` has any row here.
    pub fn knows<'a>(&self, who: impl Into<Rated<'a>>) -> bool {
        self.rows_of(who.into()).next().is_some()
    }

    /// The board for `mode` (and one army, or all), best first; ties by more wins, then name.
    pub fn leaderboard(&self, mode: TeamSize, faction: Option<&str>, limit: usize) -> Vec<LadderStanding> {
        self.places(mode, faction).into_iter().take(limit).map(|(at, e)| standing(at, e)).collect()
    }

    /// The rows of [`Self::leaderboard`] with their places, and whose they are.
    pub(crate) fn places(&self, mode: TeamSize, faction: Option<&str>) -> Vec<(u32, &LadderEntry)> {
        let faction = faction.and_then(normalize_faction);
        let of_army = |e: &&LadderEntry| faction.as_deref().is_none_or(|f| e.faction == f);
        let mut rows: Vec<&LadderEntry> = self.board(mode, None).filter(of_army).collect();
        rows.sort_by(|a, b| board_order(a, b));
        (1..).zip(rows).collect()
    }

    /// Every row `who` holds, best Elo first, each with its place on its own board.
    pub fn standings_of<'a>(&self, who: impl Into<Rated<'a>>) -> Vec<LadderStanding> {
        let mut mine: Vec<LadderStanding> = self
            .rows_of(who.into())
            .filter(|e| e.games() > 0)
            .map(|e| standing(self.place(e, Some(&e.faction)), e))
            .collect();
        mine.sort_by(|a, b| b.elo.total_cmp(&a.elo));
        mine
    }

    /// Write the file atomically: temporary file, flush to disk, rename over the old one.
    pub fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        // The file keys rows by name, as it always has, and older servers and tools look for that.
        // Of players who share one, whoever has no public key gets it, else the row with the most
        // games; the others have their public key in its place.
        let mut rows: Vec<(&String, &LadderEntry)> = self.entries.iter().collect();
        rows.sort_by_key(|(_, e)| (e.pubkey_hex.is_some(), std::cmp::Reverse(e.games())));
        let mut entries = BTreeMap::new();
        for (row, entry) in rows {
            match entries.entry(entry.key().file_key()) {
                Entry::Vacant(free) => {
                    free.insert(entry.clone());
                }
                Entry::Occupied(_) => {
                    entries.insert(row.clone(), entry.clone());
                }
            }
        }
        let body = serde_json::to_vec_pretty(&LadderFile {
            schema: ladder_schema(),
            entries,
            teams: self.teams.clone(),
        })?;
        write_atomic(path, &body)
    }

    /// Players on `mode`'s board (every army) whose name contains `name`, with their places. With a
    /// whole tag (`Ann#1234`) only the player it belongs to, if they are on the board.
    pub fn search(&self, mode: TeamSize, name: &str, limit: usize) -> Vec<LadderStanding> {
        self.found(mode, name).into_iter().take(limit).map(|(at, e)| standing(at, e)).collect()
    }

    /// The rows of [`Self::search`], and whose they are.
    pub(crate) fn found(&self, mode: TeamSize, text: &str) -> Vec<(u32, &LadderEntry)> {
        let needle = name_key(text);
        if needle.is_empty() {
            return Vec::new();
        }
        let board = self.places(mode, None);
        if let Some((name, tag)) = split_tag(text) {
            let is_theirs = |e: &LadderEntry| {
                same_name(&e.name, name) && e.pubkey_hex.as_deref().is_some_and(|key| tag_is_of(&tag, key))
            };
            let tagged: Vec<_> = board.iter().copied().filter(|(_, e)| is_theirs(e)).collect();
            if !tagged.is_empty() {
                return tagged;
            }
        }
        // Somebody may still be typing the tag.
        let tagged = |e: &LadderEntry| {
            let key = e.pubkey_hex.as_deref().filter(|_| needle.contains('#'));
            key.is_some_and(|key| format_tag(&e.name, key).to_lowercase().contains(&needle))
        };
        board.into_iter().filter(|(_, e)| e.name.to_lowercase().contains(&needle) || tagged(e)).collect()
    }
}

/// Replace `path` with `body` so that a crash leaves either the old file or the new one:
/// temporary file, flush to disk, rename.
pub(crate) fn write_atomic(path: &Path, body: &[u8]) -> anyhow::Result<()> {
    write_atomic_through(path, &path.with_extension("json.tmp"), body)
}

/// [`write_atomic`] by way of the temporary file `tmp`, which must be in the same folder. A file
/// that two programs write needs a different one for each.
pub(crate) fn write_atomic_through(path: &Path, tmp: &Path, body: &[u8]) -> anyhow::Result<()> {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let mut file = fs::File::create(tmp).with_context(|| format!("write {}", tmp.display()))?;
    file.write_all(body)?;
    file.sync_all().with_context(|| format!("flush {}", tmp.display()))?;
    drop(file);
    fs::rename(tmp, path).with_context(|| format!("replace {}", path.display()))?;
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
    matches: VecDeque<KeptMatch>,
}

/// A result as the file has it. What goes to clients is the record alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct KeptMatch {
    #[serde(flatten)]
    record: MatchRecord,
    /// The keys of [`MatchRecord::players`], in their order; `None` for one without. Empty when
    /// nobody had one and in results from before v0.99.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    player_keys: Vec<Option<String>>,
}

impl KeptMatch {
    fn who(&self) -> impl Iterator<Item = Rated<'_>> {
        let keys = self.player_keys.iter().map(Option::as_deref).chain(std::iter::repeat(None));
        self.record.players.iter().zip(keys).map(|(p, key)| Rated::new(&p.name, key))
    }

    fn set_keys(&mut self, keys: Vec<Option<String>>) {
        self.player_keys = if keys.iter().all(Option::is_none) { Vec::new() } else { keys };
    }
}

/// The latest automatch results, optionally backed by a JSON file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchHistory {
    path: Option<PathBuf>,
    /// Oldest first.
    matches: VecDeque<KeptMatch>,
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

    /// Keep a `record` of players without keys, and save.
    pub fn push(&mut self, record: MatchRecord) -> anyhow::Result<()> {
        self.push_with_keys(record, Vec::new())
    }

    /// Keep `record`, whose players proved `keys` (in their order), and save.
    pub fn push_with_keys(&mut self, record: MatchRecord, keys: Vec<Option<String>>) -> anyhow::Result<()> {
        let mut kept = KeptMatch { record, player_keys: Vec::new() };
        kept.set_keys(keys);
        self.matches.push_back(kept);
        while self.matches.len() > HISTORY_KEEP {
            self.matches.pop_front();
        }
        self.save()
    }

    fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = HistoryFile { schema: "poz2.match_history.v1".into(), matches: self.matches.clone() };
        write_atomic(path, &serde_json::to_vec(&file)?)
    }

    /// Give every player the key `owner` finds for them, and save if that changed anything.
    fn settle(&mut self, owner: impl Fn(Rated) -> Option<String>) -> anyhow::Result<()> {
        let mut changed = false;
        for kept in &mut self.matches {
            let keys: Vec<Option<String>> = kept.who().map(&owner).collect();
            let before = std::mem::take(&mut kept.player_keys);
            kept.set_keys(keys);
            changed |= kept.player_keys != before;
        }
        if changed { self.save() } else { Ok(()) }
    }

    /// The latest results, newest first, of one player (exact name, any case) or queue. Everybody
    /// of that name counts.
    pub fn recent(&self, name: Option<&str>, mode: Option<TeamSize>, limit: usize) -> Vec<MatchRecord> {
        self.latest(|m| name.is_none_or(|name| m.record.player(name).is_some()), mode, limit).map(|m| m.record.clone()).collect()
    }

    /// The latest results, newest first, of these players or (`None`) everybody, each with the keys
    /// of its players.
    pub(crate) fn recent_of(
        &self,
        ids: Option<&BTreeSet<String>>,
        mode: Option<TeamSize>,
        limit: usize,
    ) -> Vec<(MatchRecord, Vec<Option<String>>)> {
        let theirs = |m: &KeptMatch| ids.is_none_or(|ids| m.who().any(|who| ids.contains(&who.id())));
        let keys = |m: &KeptMatch| m.who().map(|who| who.pubkey_hex.map(str::to_string)).collect();
        self.latest(theirs, mode, limit).map(|m| (m.record.clone(), keys(m))).collect()
    }

    fn latest(
        &self,
        wanted: impl Fn(&KeptMatch) -> bool,
        mode: Option<TeamSize>,
        limit: usize,
    ) -> impl Iterator<Item = &KeptMatch> {
        let of_mode = self.matches.iter().rev().filter(move |m| mode.is_none_or(|mode| m.record.mode == mode));
        of_mode.filter(move |m| wanted(m)).take(limit)
    }
}

/// The order of a board: the higher Elo, then more wins, then the name. The army decides between
/// two rows of one player, so that no two rows share a place.
fn board_order(a: &LadderEntry, b: &LadderEntry) -> Ordering {
    b.elo
        .total_cmp(&a.elo)
        .then(b.wins.cmp(&a.wins))
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.faction.cmp(&b.faction))
        // Two players of one name.
        .then_with(|| a.pubkey_hex.cmp(&b.pubkey_hex))
}

pub(crate) fn standing(position: u32, e: &LadderEntry) -> LadderStanding {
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
    }

    #[test]
    fn every_rank_level_has_its_retail_title() {
        let titles: Vec<&str> = (1..=MAX_RANK_LEVEL).map(rank_title).collect();
        assert_eq!(titles, RANK_TITLES);
        for (level, title) in [
            (1, "Private"),
            (5, "Junior Sergeant"),
            (10, "Warrant Officer"),
            (15, "Captain"),
            (20, "Brigadier General"),
        ] {
            assert_eq!(rank_title(level), title);
        }
        assert_eq!((rank_title(0), rank_title(99)), ("Private", "Brigadier General"));
        let mut once = titles.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), 20, "no two levels share a title");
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
    fn a_position_is_one_place_for_one_row_on_every_board() {
        let mut ladder = LadderStore::in_memory();
        let mut add = |name: &str, faction: &str, mode, elo, wins| {
            let key = LadderKey::new(name, faction, mode);
            ladder.entries.insert(key.row(), LadderEntry { wins, ..LadderEntry::fresh(&key, elo) });
        };
        // Equal Elo: more wins, then the name.
        add("Cid", "soviet", TeamSize::OneVOne, 1200.0, 3);
        add("bo", "soviet", TeamSize::OneVOne, 1200.0, 3);
        add("Ann", "soviet", TeamSize::OneVOne, 1200.0, 9);
        add("Ann", "german", TeamSize::OneVOne, 1300.0, 1);
        add("Dee", "german", TeamSize::OneVOne, 1400.0, 1);
        add("Eve", "soviet", TeamSize::OneVOne, 1900.0, 0);
        add("Cid", "okw", TeamSize::TwoVTwo, 800.0, 1);
        let places = |rows: Vec<LadderStanding>| rows.into_iter().map(|r| (r.position, r.name)).collect::<Vec<_>>();
        let named = |rows: &[(u32, &str)]| rows.iter().map(|(at, name)| (*at, name.to_string())).collect::<Vec<_>>();
        let soviet = ladder.leaderboard(TeamSize::OneVOne, Some("soviet"), 10);
        for row in &soviet {
            let alone = ladder.standings_of(&row.name).into_iter().find(|r| (r.mode, &r.faction) == (row.mode, &row.faction));
            assert_eq!(alone.as_ref(), Some(row), "a lookup and the board agree");
            assert_eq!(ladder.position(&LadderKey::new(&row.name, "soviet", row.mode)), Some(row.position));
        }
        assert_eq!(places(soviet), named(&[(1, "Ann"), (2, "bo"), (3, "Cid")]), "nobody shares a place");
        let all = ladder.leaderboard(TeamSize::OneVOne, None, 10);
        assert_eq!(places(all), named(&[(1, "Dee"), (2, "Ann"), (3, "Ann"), (4, "bo"), (5, "Cid")]));
        assert_eq!(ladder.position(&LadderKey::new("Eve", "soviet", TeamSize::OneVOne)), None, "no game yet");

        // Ann leads the Soviets, and is second on the Wehrmacht's board with more Elo.
        let best = ladder.best_standing("ann").unwrap();
        assert_eq!((best.position, best.faction.as_str()), (1, "soviet"));
        assert_eq!(ladder.best_standing("Eve"), None);
        let card = |name, faction| ladder.player_card(name, TeamSize::OneVOne, faction, None);
        assert_eq!((card("Ann", None).position, card("Ann", Some("okw")).position), (Some(2), None));
        assert_eq!((card("Cid", Some("soviet")).position, card("Cid", None).position), (Some(3), Some(5)));
        let cid = card("Cid", None);
        assert_eq!((cid.best_position, cid.best_position_mode.as_str(), cid.rank), (Some(1), "2v2", 8));
        assert_eq!((card("Eve", None).position, card("Eve", None).best_position), (None, None));
        assert_eq!(position_label(1), "#1");
        let old: PlayerCard = serde_json::from_str(r#"{"name":"Ann","rank":8}"#).unwrap();
        assert_eq!((old.position, old.best_position), (None, None));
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

    fn play(ladder: &mut LadderStore, mode: TeamSize, winner: (&str, &str), loser: (&str, &str)) {
        ladder.apply_result(mode, [&[pair(winner.0, winner.1)], &[pair(loser.0, loser.1)]], 0).unwrap();
    }

    #[test]
    fn the_global_elo_weighs_rows_by_games_and_seeds_new_ones() {
        let mut ladder = LadderStore::in_memory();
        assert_eq!(ladder.global_elo_for("Ann", None), ELO_START);
        assert_eq!(ladder.global_elo_for("Ann", Some(1400.0)), 1400.0);
        assert_eq!(ladder.global_elo_for("Ann", Some(f64::NAN)), ELO_START);
        let soviet = LadderKey::new("Ann", "soviet", TeamSize::OneVOne);
        assert_eq!(ladder.seeded_elo(&soviet, Some(5000.0)), SEED_ELO_MAX);
        assert_eq!(ladder.seeded_elo(&soviet, Some(10.0)), SEED_ELO_MIN);
        for _ in 0..4 {
            play(&mut ladder, TeamSize::OneVOne, ("Ann", "soviet"), ("Bo", "german"));
        }
        let elo = ladder.elo(&soviet);
        let blended = (elo * 4.0 + 1400.0 * 6.0) / 10.0;
        assert!((ladder.global_elo_for("ANN", Some(1400.0)) - blended).abs() < 1e-9);
        // Another queue starts from it, and the ten games of both rows then stand alone.
        let usf = LadderKey::new("Ann", "usf", TeamSize::TwoVTwo);
        assert!((ladder.seeded_elo(&usf, Some(1400.0)) - blended).abs() < 1e-9);
        for _ in 0..8 {
            play(&mut ladder, TeamSize::TwoVTwo, ("Bo", "german"), ("Ann", "usf"));
        }
        let expected = (elo * 4.0 + ladder.elo(&usf) * 8.0) / 12.0;
        assert!((ladder.global_elo_for("Ann", Some(1400.0)) - expected).abs() < 1e-9);
        // A name that only starts the same is somebody else.
        assert_eq!(ladder.global_elo_for("An", None), ELO_START);

        assert!((team_win_probability(1000.0, 1000.0) - 0.5).abs() < 1e-12);
        assert!((team_win_probability(1400.0, 1000.0) - 10.0 / 11.0).abs() < 1e-12);
    }

    #[test]
    fn a_dodge_costs_15_elo_down_to_the_floor_and_no_game() {
        let mut ladder = LadderStore::in_memory();
        let key = LadderKey::new("Ann", "soviet", TeamSize::OneVOne);
        assert_eq!(ladder.apply_dodge_penalty(&key, None).unwrap(), (1000.0, 985.0));
        assert_eq!(ladder.elo(&key), 985.0);
        assert_eq!(ladder.entry(&key).unwrap().games(), 0);
        assert!(ladder.leaderboard(TeamSize::OneVOne, None, 10).is_empty());
        for _ in 0..100 {
            ladder.apply_dodge_penalty(&key, None).unwrap();
        }
        assert_eq!(ladder.elo(&key), DODGE_ELO_FLOOR);
        ladder.entries.get_mut(&key.row()).unwrap().elo = 40.0;
        assert_eq!(ladder.apply_dodge_penalty(&key, None).unwrap(), (40.0, 40.0), "a penalty never helps");
    }

    #[test]
    fn a_party_has_its_own_record_and_the_card_names_the_best() {
        let dir = std::env::temp_dir().join(format!("poz2-ladder-teams-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut ladder = LadderStore::load_in(&dir).unwrap();
        let player = |name: &str, faction: &str, party, imported_elo| RatedPlayer {
            name: name.into(),
            faction: faction.into(),
            party,
            imported_elo,
            pubkey_hex: None,
        };
        let friends = [player("bo", "usf", Some(1), None), player("Ann", "soviet", Some(1), Some(1400.0))];
        let strangers = [player("Cid", "okw", None, None), player("Dan", "german", None, None)];
        ladder.apply_rated(TeamSize::TwoVTwo, [&friends, &strangers], 0).unwrap();
        ladder.apply_rated(TeamSize::TwoVTwo, [&strangers, &friends], 0).unwrap();
        let team = ladder.team(&["ANN", "Bo"], TeamSize::TwoVTwo).unwrap();
        assert_eq!((team.wins, team.losses, team.members.as_slice()), (1, 1, &["Ann".to_string(), "bo".into()][..]));
        assert!(team.elo < 1200.0 && team.elo > 1150.0, "seeded from 1200, the mean of both: {}", team.elo);
        assert_eq!(ladder.teams.len(), 1, "strangers are no team");
        assert_eq!(LadderStore::load_in(&dir).unwrap(), ladder);

        let id = IdentityRecord {
            steam_id: Some("7656".into()),
            coh2_imported_rank: Some(15),
            coh2_imported_elo: Some(1400.0),
            country_code: Some("SE".into()),
            ..Default::default()
        };
        play(&mut ladder, TeamSize::TwoVTwo, ("Ann", "british"), ("Cid", "okw"));
        let card = ladder.player_card("Ann", TeamSize::TwoVTwo, None, Some(&id));
        assert_eq!((card.wins, card.losses), (2, 1));
        assert_eq!(card.best_team.as_deref(), Some("Ann + bo (2v2)"));
        assert_eq!((card.best_mode.as_str(), card.coh2_imported_rank), ("2v2", Some(15)));
        assert!(card.verified && card.steam_linked && card.country_code.as_deref() == Some("SE"));
        assert!(!serde_json::to_string(&card).unwrap().contains("7656"), "no Steam id on a card");
        let one = ladder.player_card("ann", TeamSize::TwoVTwo, Some("UKF"), None);
        assert_eq!((one.wins, one.losses, one.streak, one.verified), (1, 0, 1, false));
        assert_eq!(ladder.player_card("Zed", TeamSize::OneVOne, None, None).rank, rank_from_elo(ELO_START));
        assert!(ladder.knows("cid") && !ladder.knows("Zed"));
        // Ladders written before parties had records still load.
        let mut old: serde_json::Value = serde_json::from_slice(&fs::read(dir.join(LADDER_FILE)).unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("teams");
        fs::write(dir.join(LADDER_FILE), old.to_string()).unwrap();
        assert!(LadderStore::load_in(&dir).unwrap().team(&["Ann", "bo"], TeamSize::TwoVTwo).is_none());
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

    /// The public key of player `n`, and a book in which they hold `names`, linked to Steam from
    /// `linked` on.
    fn book(names: &[&str], linked: usize) -> (Vec<String>, IdentityStore) {
        let keys: Vec<String> =
            names.iter().map(|_| crate::identity::PlayerIdentity::generate().unwrap().pubkey_hex()).collect();
        let players: serde_json::Map<String, serde_json::Value> = keys
            .iter()
            .zip(names)
            .enumerate()
            .map(|(n, (key, name))| {
                let steam = (n >= linked).then(|| n.to_string());
                let record = serde_json::json!({
                    "pubkey_hex": key, "display_name": name, "steam_id": steam, "linked_at_epoch_secs": n,
                });
                (key.clone(), record)
            })
            .collect();
        (keys, reread(players))
    }

    fn reread(players: serde_json::Map<String, serde_json::Value>) -> IdentityStore {
        static BOOKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = BOOKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("poz2-ladder-book-{}-{n}.json", std::process::id()));
        fs::write(&path, serde_json::json!({ "players": players }).to_string()).unwrap();
        let book = IdentityStore::load(&path).unwrap();
        fs::remove_file(path).unwrap();
        book
    }

    fn rated(name: &str, key: Option<&str>, faction: &str) -> RatedPlayer {
        RatedPlayer {
            name: name.into(),
            faction: faction.into(),
            pubkey_hex: key.map(str::to_string),
            ..RatedPlayer::default()
        }
    }

    /// Whose rows these are and what is in them. The file may round an Elo in its last digit.
    fn rows_in(ladder: &LadderStore) -> Vec<(String, String, u32, u32, i64)> {
        let rows = ladder.entries.iter();
        rows.map(|(row, e)| (row.clone(), e.name.clone(), e.wins, e.losses, (e.elo * 1e6).round() as i64)).collect()
    }

    const OLD_LADDER: &str = r#"{ "schema": "poz2.ladder.v1", "entries": {
        "ann|soviet|1v1": { "name": "Ann", "faction": "soviet", "mode": "OneVOne", "elo": 1210.5, "wins": 9, "losses": 2, "streak": 3 },
        "ann|okw|1v1": { "name": "ANN", "faction": "west_german", "mode": "OneVOne", "elo": 990.0, "wins": 0, "losses": 1, "streak": -1 },
        "bo|soviet|1v1": { "name": "Bo", "faction": "soviet", "mode": "OneVOne", "elo": 1000.0, "wins": 1, "losses": 1, "streak": 1 }
      }, "teams": [ { "members": ["Ann", "Bo"], "mode": "TwoVTwo", "elo": 1050.0, "wins": 4, "losses": 1 } ] }"#;

    #[test]
    fn a_ladder_of_before_v0_99_goes_to_the_holders_of_its_names() {
        let dir = std::env::temp_dir().join(format!("poz2-ladder-old-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(LADDER_FILE), OLD_LADDER.replace("poz2.ladder.v1", &ladder_schema())).unwrap();
        let mut old = serde_json::to_value(record(1, TeamSize::OneVOne, ["Ann", "Bo"])).unwrap();
        old["note"] = 1.into();
        fs::write(dir.join(HISTORY_FILE), serde_json::json!({ "schema": "", "matches": [old] }).to_string()).unwrap();

        let mut history = MatchHistory::load_in(&dir).unwrap();
        let mut ladder = LadderStore::load_in(&dir).unwrap();
        assert_eq!((ladder.len(), ladder.standings_of("ann").len()), (3, 2), "nobody has a key: as it was");
        // Two hold the name. The first one was linked before names could be shared.
        let (keys, book) = book(&["Ann", "Ann"], 0);
        assert!(ladder.settle(&book, &mut history).unwrap());
        let [first, second] = [&keys[0], &keys[1]].map(|key| Rated::new("Ann", Some(key)));
        assert_eq!(ladder.standings_of(first).iter().map(|r| r.elo).collect::<Vec<_>>(), [1210.5, 990.0]);
        assert!(ladder.standings_of("Ann").is_empty() && !ladder.knows(second));
        assert_eq!(ladder.standings_of("Bo").len(), 1, "nobody holds this name");
        assert_eq!(ladder.team(&[first, "bo".into()], TeamSize::TwoVTwo).unwrap().wins, 4);
        assert_eq!(history.recent_of(Some(&[first.id()].into()), None, 9).len(), 1);
        assert!(history.recent_of(Some(&[second.id()].into()), None, 9).is_empty());
        assert!(!ladder.settle(&book, &mut history).unwrap(), "once is enough");

        // The file has the keys it had, so an older server finds every row; and nothing was lost.
        let file: serde_json::Value = serde_json::from_slice(&fs::read(dir.join(LADDER_FILE)).unwrap()).unwrap();
        let rows: Vec<&String> = file["entries"].as_object().unwrap().keys().collect();
        assert_eq!(rows, ["ann|soviet|1v1", "ann|west_german|1v1", "bo|soviet|1v1"]);
        assert_eq!(rows_in(&LadderStore::load_in(&dir).unwrap()), rows_in(&ladder));
        assert_eq!(MatchHistory::load_in(&dir).unwrap(), history);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn players_of_one_name_have_their_own_rows() {
        let dir = std::env::temp_dir().join(format!("poz2-ladder-shared-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut ladder = LadderStore::load_in(&dir).unwrap();
        let mut history = MatchHistory::in_memory();
        let (keys, book) = book(&["Ann", "ann"], 2);
        let [one, two] = [("Ann", &keys[0]), ("ann", &keys[1])].map(|(name, key)| Rated::new(name, Some(key)));
        let [a, b] = [one, two].map(|who| rated(who.name, who.pubkey_hex, "soviet"));
        for winner in [0, 0, 1] {
            ladder.apply_rated(TeamSize::OneVOne, [std::slice::from_ref(&a), std::slice::from_ref(&b)], winner).unwrap();
        }
        let score = |ladder: &LadderStore, who| {
            let row = &ladder.standings_of(who)[0];
            (row.wins, row.losses)
        };
        assert_eq!((score(&ladder, one), score(&ladder, two)), ((2, 1), (1, 2)));
        assert!(!ladder.settle(&book, &mut history).unwrap());
        // Without a key it is a third player, whose penalty is nobody else's.
        ladder.apply_dodge_penalty(&LadderKey::new("Ann", "soviet", TeamSize::OneVOne), None).unwrap();
        assert_eq!((score(&ladder, one), ladder.len()), ((2, 1), 3));
        assert_eq!(rows_in(&LadderStore::load_in(&dir).unwrap()), rows_in(&ladder), "all three are in the file");

        let names = |text: &str| -> Vec<String> {
            ladder.search(TeamSize::OneVOne, text, 9).iter().map(|row| row.name.clone()).collect()
        };
        let tag = format_tag("aNN", &keys[1]);
        assert_eq!(names("Ann").len(), 2);
        assert_eq!(names(&format!(" {tag} ")), ["ann"], "a tag means one player");
        assert_eq!(names(&format!("Ann#{}", poz2_version::player_id_from_pubkey(&keys[0]).unwrap())), ["Ann"]);
        assert!(names(&tag[..tag.len() - 1]).contains(&"ann".to_string()), "still typing");
        assert!(names("Bo#1234").is_empty());
        // Their cards say who is who.
        let card = |who| ladder.player_card(who, TeamSize::OneVOne, None, None);
        assert_eq!((card(one).wins, card(two).wins), (2, 1));
        assert_eq!(card(two).discriminator, poz2_version::discriminator_from_pubkey(&keys[1]));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_card_reads_the_same_with_and_without_the_newer_fields() {
        let old: PlayerCard = serde_json::from_str(r#"{ "name": "Ann", "verified": true, "wins": 3 }"#).unwrap();
        assert_eq!((old.wins, &old.player_id, &old.discriminator, old.namesakes.len()), (3, &None, &None, 0));
        let wire = serde_json::to_string(&old).unwrap();
        assert!(!wire.contains("player_id") && !wire.contains("namesakes"), "a player without a key looks as before: {wire}");
    }

    #[test]
    fn a_rating_stays_with_its_player() {
        let (keys, _) = book(&["Ann", "Bo"], 2);
        let mut ladder = LadderStore::in_memory();
        let mut history = MatchHistory::in_memory();
        let of = |name: &str, n: usize| rated(name, Some(&keys[n]), "soviet");
        ladder.apply_rated(TeamSize::OneVOne, [&[of("Ann", 0)], &[of("Bo", 1)]], 0).unwrap();
        let record_of = |name: &str, steam: Option<&str>, revoked: bool| {
            serde_json::json!({ "display_name": name, "steam_id": steam, "revoked": revoked })
        };
        let holds = |records: [serde_json::Value; 2]| {
            let with_key = keys.iter().zip(records).map(|(key, mut record)| {
                record["pubkey_hex"] = key.as_str().into();
                (key.clone(), record)
            });
            reread(with_key.collect())
        };
        // A new name takes the row along, and whoever takes the old name starts afresh.
        let book = holds([record_of("Zoe", None, false), record_of("Ann", None, false)]);
        ladder.settle(&book, &mut history).unwrap();
        let row = |n: usize| ladder.standings_of(Rated::new("", Some(&keys[n]))).remove(0);
        assert_eq!((row(0).name, row(0).wins, row(1).name, row(1).wins), ("Zoe".into(), 1, "Ann".into(), 0));
        assert!(!ladder.knows("Ann"));

        // A key that was replaced hands its rows on; games under both add up.
        let book = holds([record_of("Zoe", Some("7"), true), record_of("Zoe", Some("7"), false)]);
        let elo = ladder.standings_of(Rated::new("", Some(&keys[0])))[0].elo;
        ladder.settle(&book, &mut history).unwrap();
        let heir = Rated::new("Zoe", Some(&keys[1]));
        let rows = ladder.standings_of(heir);
        assert_eq!((ladder.len(), rows[0].wins, rows[0].losses), (1, 1, 1));
        assert!(rows[0].elo <= elo && !ladder.knows(Rated::new("Zoe", Some(&keys[0]))));
    }
}
