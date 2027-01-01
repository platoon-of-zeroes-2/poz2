//! Milestone 78 (BUG-442): the CoH2-style automatch queue, IO-free.
//!
//! A player picks a queue (1v1 to 4v4), an army and up to [`MAX_VETOES_PER_PLAYER`] maps of
//! that queue's ranked pool to strike, then waits. [`AutomatchQueue::try_match`] pairs the
//! longest-waiting player first: teammates on the same side and opponents on the other side
//! whose ladder Elo lies within a search range that starts at
//! [`AutomatchConfig::base_range`] and widens the longer the anchor waits. Teams are always
//! Allies against Axis unless the server opts into a mirror fallback for players who have
//! waited [`AutomatchConfig::mirror_after_ms`]. The map is drawn from the queue's pool
//! without any map a matched player struck for that queue ([`SearchOptions::mode_vetoes`]). If
//! every map is struck it is the least-struck one: a veto never keeps a match from being made.
//!
//! Friends queue as a party ([`PartyBook`]): two to four players who found each other with a
//! short code. The queue only ever places a party as a whole, so its players are always on one
//! team, and players who queued alone fill the places it leaves. A party may search for both sides
//! ([`PartyBook::set_both_sides`]): every member then names an Allied and an Axis army, the party
//! waits once on each side, and the first match takes both entries out. A party plays a little better
//! than the mean of its ratings, so it is matched as if it had
//! [`AutomatchConfig::party_bonus`] more Elo per friend; the ladder itself knows nothing of
//! that.
//!
//! Issue #113: for either side a search may name several armies
//! ([`AutomatchSearch::allied_pool`], [`AutomatchSearch::axis_pool`]). Such an entry is matched by
//! the mean of their ratings, and which of them the player gets is drawn when the match is made.
//!
//! A search against the AI ([`AutomatchRequest::vs_ai`]) never meets the others: players of one
//! side who would take the same level ([`AiLevels`]) play together, and once their team is full, or the first of them
//! has waited [`AutomatchConfig::vs_ai_fill_ms`], the AI takes every place left.
//!
//! Players whose match was called off by somebody else come back to the front
//! ([`AutomatchQueue::requeue`]).
//!
//! One search may cover several queues, one army of each side and the AI at once
//! ([`AutomatchSearch`]). Each combination is an entry ([`QueuedPlayer`]) of its own, with the
//! Elo of that army and queue. The entries of one connection stand and fall together: the first
//! that makes a match takes all of them out ([`AutomatchPairing::tickets`]), and so does leaving.
//! A key, a name and a connection each hold one search, so nobody can meet themselves.
//! [`AutomatchQueue::pulse`] tells how many players wait where.
//!
//! The matchmaker ([`crate::matchmaker`]) owns the sockets and the clock; this core only
//! takes `now_ms` and connection ids, so every rule is unit-testable without timing races.

use std::collections::{BTreeMap, BTreeSet};

use poz2_sim::AiLevel;
use poz2_version::{same_name, split_tag, tag_is_of, tell_apart};
use serde::{Deserialize, Serialize};

use crate::ai_brackets::{AiBrackets, AiLevels};
use crate::draft::{MAX_VETOES_PER_PLAYER, TeamSize, ranked_map_pool, splitmix64};
use crate::ladder::{LADDER_FACTIONS, Rated, faction_is_allied, normalize_faction};
use crate::stats_check::clean_hash;

/// What a player asks the queue for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomatchRequest {
    pub name: String,
    pub mode: TeamSize,
    /// Ladder faction code or alias (`soviet`, `german`, `aef`/`USF`, `west_german`/`OKW`,
    /// `british`).
    pub faction: String,
    /// Scenario stems of the queue's ranked pool to strike (at most three).
    #[serde(default)]
    pub vetoes: Vec<String>,
    /// [`poz2_version::wire_version`] of the client; only equal builds are matched.
    #[serde(default)]
    pub client_version: String,
    /// The hash of the client's stats
    /// ([`ArmyStatsDb::content_hash`](poz2_sim::ArmyStatsDb::content_hash)); only equal stats
    /// are matched. Clients from before v0.92 send none.
    #[serde(default)]
    pub stats_hash: String,
    /// The player's key. The matchmaker goes by the one this connection proved
    /// ([`crate::DirectoryMsg::AuthProof`]) and ignores any other.
    #[serde(default)]
    pub pubkey_hex: Option<String>,
    /// Play with others of the same side against the AI. No ladder row changes.
    #[serde(default)]
    pub vs_ai: bool,
    /// The AI's level, 1..=20.
    #[serde(default = "default_ai_difficulty")]
    pub ai_difficulty: u8,
    /// The armies to draw from when there are several, [`AutomatchRequest::faction`] among them.
    /// The matchmaker fills this in from [`AutomatchSearch::allied_pool`] or
    /// [`AutomatchSearch::axis_pool`]; it is never on the wire.
    #[serde(skip)]
    pub pool: Vec<PoolArmy>,
    /// The levels the player would take, from [`SearchOptions::ai_levels`] in the same way. Empty:
    /// `ai_difficulty`.
    #[serde(skip)]
    pub ai_levels: AiLevels,
}

/// One of the armies a player may be given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PoolArmy {
    /// Normalized ladder faction code.
    pub faction: String,
    /// The player's ladder Elo with it in the queue searched. Without one, the entry's own counts.
    #[serde(default)]
    pub elo: Option<f64>,
}

/// The armies of `pool` on the side of `army`, each once and in ladder order, and the one that
/// speaks for them to whoever asks for a single one: `army`, if it is among them. Names nobody
/// knows and armies of the other side are left out. Without at least two armies to choose from there
/// is no pool.
fn side_pool(army: &str, pool: &[String]) -> (String, Vec<String>) {
    let Some(allied) = faction_is_allied(army) else {
        return (army.to_string(), Vec::new());
    };
    let named: BTreeSet<String> = pool.iter().filter_map(|text| normalize_faction(text)).collect();
    let mut armies: Vec<String> = LADDER_FACTIONS
        .into_iter()
        .filter(|code| faction_is_allied(code) == Some(allied) && named.contains(*code))
        .map(str::to_string)
        .collect();
    let first = match normalize_faction(army) {
        Some(code) if armies.is_empty() || armies.contains(&code) => army.to_string(),
        _ => armies.first().cloned().unwrap_or_else(|| army.to_string()),
    };
    if armies.len() < 2 {
        armies.clear();
    }
    (first, armies)
}

fn default_ai_difficulty() -> u8 {
    AiLevel::DEFAULT
}

impl Default for AutomatchRequest {
    fn default() -> Self {
        Self {
            name: String::new(),
            mode: TeamSize::OneVOne,
            faction: String::new(),
            vetoes: Vec::new(),
            client_version: String::new(),
            stats_hash: String::new(),
            pubkey_hex: None,
            vs_ai: false,
            ai_difficulty: default_ai_difficulty(),
            pool: Vec::new(),
            ai_levels: AiLevels::NONE,
        }
    }
}

/// A search in several queues, on both sides, and against the AI, all at once. On the wire it is
/// an [`AutomatchRequest`] with more fields; without them it means the same.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AutomatchSearch {
    /// Its `mode` and `faction` are the first choice: what [`QueueStatus`] reports on.
    #[serde(flatten)]
    pub request: AutomatchRequest,
    /// Queues to search beside [`AutomatchRequest::mode`].
    #[serde(default)]
    pub extra_modes: Vec<TeamSize>,
    /// At most one Allied and one Axis army, in any order. Empty: [`AutomatchRequest::faction`].
    #[serde(default)]
    pub side_factions: Vec<String>,
    /// Beside the search for players: once it has gone on for
    /// [`AutomatchConfig::vs_ai_fill_ms`], or on [`crate::DirectoryMsg::LaunchVsAi`], take a match
    /// against the AI of this level. Without effect when [`AutomatchRequest::vs_ai`] is set.
    #[serde(default)]
    pub also_vs_ai: Option<u8>,
    /// Issue #113: the Allied armies the player would take. When the match is made and they fight
    /// for the Allies, they get one of these, each as likely as the next. It narrows nothing by
    /// itself: the sides searched are those of [`AutomatchRequest::faction`] and
    /// [`Self::side_factions`], which also say what a server from before v0.99.2 gives the player.
    /// Empty, or without an Allied army in it: the one named there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allied_pool: Vec<String>,
    /// The same for the Axis.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axis_pool: Vec<String>,
}

/// What a search asks for beyond its queues and armies. It travels beside an [`AutomatchSearch`]
/// ([`crate::DirectoryMsg::SearchAutomatchWith`]) or a party's search
/// ([`crate::DirectoryMsg::PartySearchWith`]); left out, every field means what older clients get.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchOptions {
    /// Map vetoes per queue, at most [`MAX_VETOES_PER_PLAYER`] each. A queue without an entry
    /// goes by [`AutomatchRequest::vetoes`]; one with an empty entry strikes nothing.
    #[serde(default)]
    pub mode_vetoes: Vec<(TeamSize, Vec<String>)>,
    /// Whether the match may be watched. One player who says no is enough to keep it off the
    /// Watch Live list and to turn spectators away.
    #[serde(default = "default_true")]
    pub allow_spectators: bool,
    /// Issue #116: for a search against the AI, the levels to draw from, as a server of v0.99.2
    /// takes them: the brackets that are in [`Self::ai_level_mask`] from end to end. Read only
    /// where there is no mask. Empty: the one level of [`AutomatchRequest::ai_difficulty`] or
    /// [`AutomatchSearch::also_vs_ai`], which is also what a server from before v0.99.2 goes by.
    #[serde(default, skip_serializing_if = "AiBrackets::is_empty")]
    pub ai_brackets: AiBrackets,
    /// The same levels one by one, since v0.99.3. [`Self::with_ai_levels`] says both.
    #[serde(default, skip_serializing_if = "AiLevels::is_empty")]
    pub ai_level_mask: AiLevels,
}

fn default_true() -> bool {
    true
}

/// The levels one by one, or from a build of v0.99.2 its brackets.
fn said_levels(mask: AiLevels, brackets: AiBrackets) -> AiLevels {
    if mask.is_empty() { brackets.into() } else { mask }
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            mode_vetoes: Vec::new(),
            allow_spectators: true,
            ai_brackets: AiBrackets::NONE,
            ai_level_mask: AiLevels::NONE,
        }
    }
}

impl SearchOptions {
    /// With these levels to draw the AI's from, said to servers of every version. The one level
    /// beside the options is [`AiLevels::stand_in`].
    pub fn with_ai_levels(self, levels: AiLevels) -> Self {
        Self { ai_brackets: levels.whole_brackets(), ai_level_mask: levels, ..self }
    }

    /// The levels to draw from, whichever version named them. Empty: the one level said elsewhere.
    pub fn ai_levels(&self) -> AiLevels {
        said_levels(self.ai_level_mask, self.ai_brackets)
    }

    /// The vetoes chosen for `mode` alone, checked against its pool. `None` without an entry.
    fn vetoes_for(&self, mode: TeamSize) -> Result<Option<Vec<String>>, String> {
        let mut entries = self.mode_vetoes.iter().filter(|(of, _)| *of == mode).peekable();
        if entries.peek().is_none() {
            return Ok(None);
        }
        clean_vetoes(mode, entries.flat_map(|(_, maps)| maps)).map(Some)
    }
}

/// `maps` as the queue `mode` keeps them: each once, all of its pool, no more than one player may
/// strike.
fn clean_vetoes<'a>(mode: TeamSize, maps: impl IntoIterator<Item = &'a String>) -> Result<Vec<String>, String> {
    let pool = ranked_map_pool(mode);
    let mut vetoes: Vec<String> = Vec::new();
    for map in maps {
        let map = map.trim().to_ascii_lowercase();
        if !pool.contains(&map) {
            return Err(format!("{map} is not in the {} map pool", mode.label()));
        }
        if !vetoes.contains(&map) {
            vetoes.push(map);
        }
    }
    if vetoes.len() > MAX_VETOES_PER_PLAYER {
        return Err(format!("at most {MAX_VETOES_PER_PLAYER} map vetoes for {}", mode.label()));
    }
    Ok(vetoes)
}

impl From<AutomatchRequest> for AutomatchSearch {
    fn from(request: AutomatchRequest) -> Self {
        Self { request, ..Default::default() }
    }
}

impl AutomatchSearch {
    /// Whether an [`AutomatchRequest`] cannot say the same.
    pub fn is_plain(&self) -> bool {
        self.extra_modes.is_empty()
            && self.side_factions.is_empty()
            && self.also_vs_ai.is_none()
            && self.allied_pool.is_empty()
            && self.axis_pool.is_empty()
    }

    /// Every queue searched, the first choice first.
    pub fn modes(&self) -> Vec<TeamSize> {
        let mut modes = vec![self.request.mode];
        for mode in &self.extra_modes {
            if !modes.contains(mode) {
                modes.push(*mode);
            }
        }
        modes
    }

    /// The army for each side searched, the first choice first.
    pub fn factions(&self) -> Result<Vec<String>, String> {
        if self.side_factions.is_empty() {
            return Ok(vec![self.request.faction.clone()]);
        }
        let mut armies: Vec<String> = Vec::new();
        for text in &self.side_factions {
            let army = normalize_faction(text).ok_or_else(|| format!("unknown army '{text}'"))?;
            if armies.contains(&army) {
                continue;
            }
            if armies.iter().any(|a| faction_is_allied(a) == faction_is_allied(&army)) {
                return Err("pick at most one Allied and one Axis army".into());
            }
            armies.push(army);
        }
        // The army named in `faction` leads if it is one of them.
        let first = normalize_faction(&self.request.faction);
        armies.sort_by_key(|army| Some(army) != first.as_ref());
        Ok(armies)
    }

    /// The pool for the side of `army`, as [`side_pool`] reads it.
    fn pool_beside(&self, army: &str) -> (String, Vec<String>) {
        let allied = faction_is_allied(army) == Some(true);
        side_pool(army, if allied { &self.allied_pool } else { &self.axis_pool })
    }

    /// One plain request per queue and side, for [`AutomatchQueue::enqueue_options`]. Each map
    /// veto goes to the queues whose pool has that map.
    pub fn options(&self) -> Result<Vec<AutomatchRequest>, String> {
        self.options_with(&SearchOptions::default())
    }

    /// [`Self::options`], with the queues of [`SearchOptions::mode_vetoes`] going by their own
    /// vetoes. A list for a queue that is not searched is checked like the others and not used.
    pub fn options_with(&self, extra: &SearchOptions) -> Result<Vec<AutomatchRequest>, String> {
        let mut own_vetoes = BTreeMap::new();
        for mode in TeamSize::AUTOMATCH {
            if let Some(vetoes) = extra.vetoes_for(mode)? {
                own_vetoes.insert(mode, vetoes);
            }
        }
        let (modes, factions) = (self.modes(), self.factions()?);
        let pools: Vec<Vec<String>> = modes.iter().map(|mode| ranked_map_pool(*mode)).collect();
        let vetoes: Vec<String> = self.request.vetoes.iter().map(|v| v.trim().to_ascii_lowercase()).collect();
        if let Some(stray) = vetoes.iter().find(|v| !pools.iter().any(|pool| pool.contains(v))) {
            let queues: Vec<&str> = modes.iter().map(|mode| mode.label()).collect();
            return Err(format!("{stray} is not in the {} map pool", queues.join(" or ")));
        }
        let mut out = Vec::new();
        for (mode, pool) in modes.iter().zip(&pools) {
            let shared = || vetoes.iter().filter(|v| pool.contains(v)).cloned().collect();
            let struck = own_vetoes.remove(mode).unwrap_or_else(shared);
            for army in &factions {
                let (faction, pool) = self.pool_beside(army);
                out.push(AutomatchRequest {
                    mode: *mode,
                    faction,
                    vetoes: struck.clone(),
                    pool: pool.into_iter().map(|faction| PoolArmy { faction, elo: None }).collect(),
                    ai_levels: extra.ai_levels(),
                    ..self.request.clone()
                });
            }
        }
        if let Some(level) = self.also_vs_ai.filter(|_| !self.request.vs_ai) {
            let against_ai = |r: &AutomatchRequest| AutomatchRequest { vs_ai: true, ai_difficulty: level, ..r.clone() };
            out.extend(out.iter().map(against_ai).collect::<Vec<_>>());
        }
        Ok(out)
    }
}

/// Matching knobs.
#[derive(Debug, Clone, PartialEq)]
pub struct AutomatchConfig {
    /// Elo either side of the anchor accepted at once.
    pub base_range: f64,
    /// Elo the range widens by per second the anchor waits.
    pub widen_per_sec: f64,
    /// The range never grows past this.
    pub max_range: f64,
    /// After this long in the queue a player may be matched against their own side
    /// (Allies vs Allies or Axis vs Axis). `None` (the default) keeps Allies vs Axis.
    pub mirror_after_ms: Option<u64>,
    /// Elo a party is matched above its mean for every member after the first.
    pub party_bonus: f64,
    /// Whoever comes back after another player's dodge is served as if they had waited this
    /// much longer. It does not widen their search.
    pub priority_boost_ms: u64,
    /// How long a team against the AI waits for more players, and how long
    /// [`AutomatchSearch::also_vs_ai`] waits for a match against players.
    pub vs_ai_fill_ms: u64,
}

impl Default for AutomatchConfig {
    fn default() -> Self {
        Self {
            base_range: 150.0,
            widen_per_sec: 10.0,
            max_range: 800.0,
            mirror_after_ms: None,
            party_bonus: 25.0,
            priority_boost_ms: 600_000,
            vs_ai_fill_ms: 20_000,
        }
    }
}

/// A player waiting in a queue: one queue and side of their search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedPlayer {
    pub conn: u64,
    pub name: String,
    pub mode: TeamSize,
    /// Normalized ladder faction code.
    pub faction: String,
    pub allied: bool,
    /// The maps the player strikes in this queue.
    pub vetoes: Vec<String>,
    /// Ladder Elo for this army and queue when the player joined.
    pub elo: f64,
    pub since_ms: u64,
    pub client_version: String,
    #[serde(default)]
    pub stats_hash: String,
    /// Code of the party the player queued with.
    #[serde(default)]
    pub party: Option<String>,
    /// The key the player proved.
    #[serde(default)]
    pub pubkey_hex: Option<String>,
    /// The armies one of which the player gets when the match is made ([`AutomatchQueue::try_match`]).
    /// Empty when `faction` is the only one. Then `elo` is the mean of theirs.
    #[serde(default)]
    pub pool: Vec<PoolArmy>,
    /// Searching for a match against the AI, of this level or another of `ai_levels`.
    #[serde(default)]
    pub ai_difficulty: Option<u8>,
    /// The levels of the AI the player would take. None for an entry that looks for players.
    #[serde(default)]
    pub ai_levels: AiLevels,
    /// Do not wait for more players against the AI.
    #[serde(default)]
    pub launch_now: bool,
    /// See [`AutomatchConfig::priority_boost_ms`].
    #[serde(default)]
    pub priority_ms: u64,
    /// The same search also looks for players ([`AutomatchSearch::also_vs_ai`]): this entry
    /// against the AI does not count before this time. `0` for every other entry.
    #[serde(default)]
    pub ai_opens_ms: u64,
    /// See [`SearchOptions::allow_spectators`].
    #[serde(default = "default_true")]
    pub allow_spectators: bool,
}

impl QueuedPlayer {
    /// Whose turn it is: the lowest first.
    fn turn(&self) -> (i64, u64) {
        (self.since_ms as i64 - self.priority_ms as i64, self.conn)
    }

    /// Whose ratings they play for.
    pub fn who(&self) -> Rated<'_> {
        Rated::new(&self.name, self.pubkey_hex.as_deref())
    }

    /// Whether `other` is this player: the same proven key, whatever the names. Where one of them
    /// has proved none, the name decides.
    fn is_player(&self, other: &QueuedPlayer) -> bool {
        match (&self.pubkey_hex, &other.pubkey_hex) {
            (Some(mine), Some(theirs)) => mine.eq_ignore_ascii_case(theirs),
            _ => same_name(&self.name, &other.name),
        }
    }

    /// Give the player one of the armies in their pool, drawn with the seed of the match.
    fn draw_army(&mut self, seed: u64) {
        if self.pool.is_empty() {
            return;
        }
        let at = splitmix64(seed ^ splitmix64(self.conn ^ 0x00F4_C710)) % self.pool.len() as u64;
        let army = self.pool.swap_remove(at as usize);
        self.pool.clear();
        self.elo = army.elo.unwrap_or(self.elo);
        self.faction = army.faction;
    }

    /// Whether the two can share a match: the same build and the same stats.
    fn plays_like(&self, other: &QueuedPlayer) -> bool {
        poz2_version::builds_match(&self.client_version, &other.client_version) && self.stats_hash == other.stats_hash
    }
}

/// Where a waiting player stands in the queue of their first choice. [`SearchStatus`] has the
/// whole search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueStatus {
    pub mode: TeamSize,
    pub faction: String,
    /// 1-based place in this queue by waiting time.
    pub position: u32,
    /// Players waiting in this queue.
    pub queued: u32,
    pub waited_ms: u64,
    /// Elo either side currently accepted.
    pub search_range: f64,
}

/// Everything a waiting player searches for.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchStatus {
    /// Smallest first.
    #[serde(default)]
    pub active_modes: Vec<TeamSize>,
    /// Ladder codes ([`crate::faction_label`]), the first choice first.
    #[serde(default)]
    pub active_factions: Vec<String>,
    /// The level of the AI the player would also, or only, play against.
    #[serde(default)]
    pub vs_ai: Option<u8>,
    /// The brackets that level is drawn from ([`SearchOptions::ai_brackets`]).
    #[serde(default, skip_serializing_if = "AiBrackets::is_empty")]
    pub ai_brackets: AiBrackets,
    /// The levels it is drawn from ([`SearchOptions::ai_level_mask`]).
    #[serde(default, skip_serializing_if = "AiLevels::is_empty")]
    pub ai_level_mask: AiLevels,
}

impl SearchStatus {
    /// The levels of the AI searched for, as exactly as the server says. Empty without the AI.
    pub fn ai_levels(&self) -> AiLevels {
        let said = said_levels(self.ai_level_mask, self.ai_brackets);
        match self.vs_ai {
            None => AiLevels::NONE,
            Some(level) if said.is_empty() => AiLevels::only(level),
            Some(_) => said,
        }
    }
}

/// How many players wait for other players in one queue, by the sides they would take. Nobody is
/// counted twice here: `allied + axis + flex` players wait in this queue. Whoever searches several
/// queues is in the count of each, so the queues' totals do not add up to a number of players.
///
/// Searches against the AI are left out ([`AutomatchSearch::also_vs_ai`] still counts, for its
/// search for players). So is any word on ratings, builds and stats, which may keep two of the
/// players counted from meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ModeQueueCount {
    pub mode: TeamSize,
    /// Allies only.
    pub allied: u32,
    /// Axis only.
    pub axis: u32,
    /// Either side.
    #[serde(default)]
    pub flex: u32,
}

impl ModeQueueCount {
    pub fn total(&self) -> u32 {
        self.allied + self.axis + self.flex
    }
}

/// Two teams the queue put together.
#[derive(Debug, Clone, PartialEq)]
pub struct AutomatchPairing {
    pub mode: TeamSize,
    pub map: String,
    pub seed: u64,
    /// Team 0 (Allies in a regular match) and team 1 (Axis). Against the AI the players are
    /// team 0, whichever side they fight on, and team 1 is empty. Everybody has the one army they
    /// play here.
    pub teams: [Vec<QueuedPlayer>; 2],
    /// The level of the AI that takes every place left.
    pub ai_difficulty: Option<u8>,
    /// Every entry the matched players had, those of this match included: all have left the
    /// queues, and [`AutomatchQueue::requeue`] takes them back. They still have their whole pools.
    pub tickets: Vec<QueuedPlayer>,
}

impl AutomatchPairing {
    /// `(name, faction)` per team, as [`crate::LadderStore::apply_result`] takes them.
    pub fn roster(&self) -> [Vec<(String, String)>; 2] {
        std::array::from_fn(|t| {
            self.teams[t]
                .iter()
                .map(|p| (p.name.clone(), p.faction.clone()))
                .collect()
        })
    }

    /// `0` for a team of AIs.
    pub fn mean_elo(&self, team: usize) -> f64 {
        mean(self.teams[team].iter().map(|p| p.elo))
    }

    pub fn players(&self) -> impl Iterator<Item = &QueuedPlayer> {
        self.teams.iter().flatten()
    }

    /// Whether nobody in it minds being watched ([`SearchOptions::allow_spectators`]).
    pub fn allows_spectators(&self) -> bool {
        self.players().all(|p| p.allow_spectators)
    }

    /// The parties in this match, numbered from 1.
    pub fn party_tags(&self) -> BTreeMap<String, u8> {
        let mut tags = BTreeMap::new();
        for code in self.players().filter_map(|p| p.party.clone()) {
            let next = tags.len() as u8 + 1;
            tags.entry(code).or_insert(next);
        }
        tags
    }
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0usize), |(s, n), v| (s + v, n + 1));
    if n == 0 { 0.0 } else { sum / n as f64 }
}

/// Players the queue places together: a party, or one player alone.
#[derive(Debug, Clone)]
struct Group {
    players: Vec<QueuedPlayer>,
    /// Mean Elo, with the party bonus.
    elo: f64,
}

impl Group {
    fn first(&self) -> &QueuedPlayer {
        &self.players[0]
    }

    /// Whose group it is. Two groups with one id are the same people, on different sides.
    fn id(&self) -> u64 {
        self.first().conn
    }
}

/// Mean Elo of a team made of `groups`, party bonuses included.
fn team_elo(groups: &[&Group]) -> f64 {
    mean(groups.iter().flat_map(|g| g.players.iter().map(|_| g.elo)))
}

/// The groups that fill exactly `slots` places and are closest to `elo` in all. Earlier
/// groups win ties.
fn closest_fit<'a>(groups: &[&'a Group], slots: usize, elo: f64) -> Option<Vec<&'a Group>> {
    let mut best: Vec<Option<(f64, Vec<&'a Group>)>> = vec![None; slots + 1];
    best[0] = Some((0.0, Vec::new()));
    for &group in groups {
        let size = group.players.len();
        let cost = (group.elo - elo).abs() * size as f64;
        for filled in (size..=slots).rev() {
            let Some((before, picked)) = &best[filled - size] else {
                continue;
            };
            let total = before + cost;
            if best[filled].as_ref().is_none_or(|(old, _)| total < *old) {
                let mut picked = picked.clone();
                picked.push(group);
                best[filled] = Some((total, picked));
            }
        }
    }
    best.pop().flatten().map(|(_, picked)| picked)
}

/// Groups for the `free` places beside an anchor, out of `mates`, and for the `n` places against
/// it, out of `foes`, closest to `elo` in all. Whoever is in both lists plays on one side only.
fn fit_teams<'a>(
    mates: &[&'a Group],
    foes: &[&'a Group],
    free: usize,
    n: usize,
    elo: f64,
) -> Option<(Vec<&'a Group>, Vec<&'a Group>)> {
    let (own, other) = (closest_fit(mates, free, elo)?, closest_fit(foes, n, elo)?);
    if !own.iter().any(|g| other.iter().any(|o| o.id() == g.id())) {
        return Some((own, other));
    }
    // The best teams share somebody: fill both together.
    let mut people: Vec<[Option<&Group>; 2]> = Vec::new();
    let mut at: BTreeMap<u64, usize> = BTreeMap::new();
    for (side, groups) in [mates, foes].into_iter().enumerate() {
        for &group in groups {
            let i = *at.entry(group.id()).or_insert_with(|| {
                people.push([None, None]);
                people.len() - 1
            });
            people[i][side] = Some(group);
        }
    }
    // `best[a][b]` fills `a` places of the own team and `b` of the other.
    type Fit<'a> = Option<(f64, [Vec<&'a Group>; 2])>;
    let mut best: Vec<Vec<Fit>> = vec![vec![None; n + 1]; free + 1];
    best[0][0] = Some((0.0, [Vec::new(), Vec::new()]));
    for sides in people {
        for a in (0..=free).rev() {
            for b in (0..=n).rev() {
                for (side, group) in sides.iter().enumerate() {
                    let Some(group) = *group else { continue };
                    let size = group.players.len();
                    let (from_a, from_b) = if side == 0 { (a.checked_sub(size), Some(b)) } else { (Some(a), b.checked_sub(size)) };
                    let (Some(from_a), Some(from_b)) = (from_a, from_b) else { continue };
                    let Some((before, picked)) = &best[from_a][from_b] else { continue };
                    let total = before + (group.elo - elo).abs() * size as f64;
                    if best[a][b].as_ref().is_none_or(|(old, _)| total < *old) {
                        let mut picked = picked.clone();
                        picked[side].push(group);
                        best[a][b] = Some((total, picked));
                    }
                }
            }
        }
    }
    best.pop()?.pop()?.map(|(_, [own, other])| (own, other))
}

fn players_of(groups: &[&Group]) -> Vec<QueuedPlayer> {
    groups.iter().flat_map(|g| g.players.iter().cloned()).collect()
}

/// Every automatch queue on one server.
#[derive(Debug, Clone)]
pub struct AutomatchQueue {
    cfg: AutomatchConfig,
    waiting: Vec<QueuedPlayer>,
    rng: u64,
}

impl AutomatchQueue {
    pub fn new(cfg: AutomatchConfig, seed: u64) -> Self {
        Self {
            cfg,
            waiting: Vec::new(),
            rng: splitmix64(seed ^ 0xA070_3A7C),
        }
    }

    pub fn config(&self) -> &AutomatchConfig {
        &self.cfg
    }

    /// Players waiting in all queues.
    pub fn len(&self) -> usize {
        self.conns().len()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Players waiting per queue for other players.
    pub fn counts(&self) -> BTreeMap<TeamSize, u32> {
        self.pulse().into_iter().filter(|q| q.total() > 0).map(|q| (q.mode, q.total())).collect()
    }

    /// Who waits where, a row for each of the four queues, the empty ones too.
    pub fn pulse(&self) -> Vec<ModeQueueCount> {
        // Per queue and player: would they play Allies, would they play Axis.
        let mut sides: BTreeMap<(TeamSize, u64), [bool; 2]> = BTreeMap::new();
        for p in self.waiting.iter().filter(|p| p.ai_difficulty.is_none()) {
            sides.entry((p.mode, p.conn)).or_default()[usize::from(!p.allied)] = true;
        }
        let count = |mode, wanted| sides.iter().filter(|((m, _), s)| *m == mode && **s == wanted).count() as u32;
        let row = |mode| ModeQueueCount {
            mode,
            allied: count(mode, [true, false]),
            axis: count(mode, [false, true]),
            flex: count(mode, [true, true]),
        };
        TeamSize::AUTOMATCH.map(row).to_vec()
    }

    /// Join (or re-join with new choices). `elo` is the player's ladder Elo for that army
    /// and queue. Unknown armies, too many strikes or maps outside the pool are refused.
    pub fn enqueue(&mut self, conn: u64, req: AutomatchRequest, elo: f64, now_ms: u64) -> Result<QueueStatus, String> {
        self.enqueue_options(conn, vec![(req, elo)], now_ms)
    }

    /// Join with every option of one search ([`AutomatchSearch::options`]), each with the ladder
    /// Elo of its army and queue. Either all of them get in or none.
    pub fn enqueue_options(
        &mut self,
        conn: u64,
        options: Vec<(AutomatchRequest, f64)>,
        now_ms: u64,
    ) -> Result<QueueStatus, String> {
        let tickets = self.tickets(options.into_iter().map(|(req, elo)| (conn, req, elo)).collect(), now_ms, None)?;
        // One search per connection and per player.
        self.cancel(conn);
        self.drop_rival(&tickets[0])?;
        self.waiting.extend(tickets);
        self.status(conn, now_ms).ok_or_else(|| "queue error".into())
    }

    /// Queue a whole party, `(connection, request, ladder Elo)` per member, or several of a member
    /// who searches in several queues or on both sides; all members search the same queues for the
    /// same sides. Either all of them get in or none.
    pub fn enqueue_party(
        &mut self,
        code: &str,
        members: Vec<(u64, AutomatchRequest, f64)>,
        now_ms: u64,
    ) -> Result<(), String> {
        let tickets = self.tickets(members, now_ms, Some(code))?;
        let first = &tickets[0];
        let conns: BTreeSet<u64> = tickets.iter().map(|t| t.conn).collect();
        if let Some(small) = tickets.iter().find(|t| conns.len() > t.mode.per_team()) {
            return Err(format!("{} players do not fit into one {} team", conns.len(), small.mode.label()));
        }
        let sides = |conn: u64| -> BTreeSet<bool> {
            tickets.iter().filter(|t| t.conn == conn).map(|t| t.allied).collect()
        };
        if conns.iter().any(|conn| sides(*conn) != sides(first.conn)) {
            return Err("a party fights on one side: all Allies, all Axis, or everybody ready for both".into());
        }
        let queues = |conn: u64| -> BTreeSet<(TeamSize, u32, bool)> {
            tickets.iter().filter(|t| t.conn == conn).map(|t| (t.mode, u32::from(t.ai_levels), t.allied)).collect()
        };
        if conns.iter().any(|conn| queues(*conn) != queues(first.conn)) {
            return Err("a party searches in the same queues".into());
        }
        if tickets.iter().any(|t| !t.plays_like(first)) {
            return Err("the party's players run different POZ2 builds or unit stats".into());
        }
        for conn in conns {
            self.cancel(conn);
        }
        for ticket in &tickets {
            self.drop_rival(ticket)?;
        }
        self.waiting.extend(tickets);
        Ok(())
    }

    /// Put players back whose match was called off through no fault of theirs, all of `tickets`
    /// ([`AutomatchPairing::tickets`]) or none. They keep the time they waited and come first.
    pub fn requeue(&mut self, mut tickets: Vec<QueuedPlayer>) -> Result<(), String> {
        for ticket in &tickets {
            if self.is_queued(ticket.conn) {
                return Err("searching again already".into());
            }
            if self.waiting.iter().any(|p| p.is_player(ticket)) {
                return Err(format!("somebody called {} is waiting already", ticket.name));
            }
        }
        for ticket in &mut tickets {
            ticket.priority_ms = self.cfg.priority_boost_ms;
        }
        self.waiting.extend(tickets);
        Ok(())
    }

    /// After [`Self::requeue`]: a search that would also take the AI looks for players first
    /// again, for as long as at its start.
    pub fn restart_ai_wait(&mut self, conn: u64, now_ms: u64) {
        let opens = now_ms.saturating_add(self.cfg.vs_ai_fill_ms);
        self.with_group(conn, |p| {
            if p.ai_opens_ms > 0 {
                p.ai_opens_ms = opens;
            }
        });
    }

    /// Move `conn`, and the party it queued with, to the front.
    pub fn prioritize(&mut self, conn: u64) {
        let boost = self.cfg.priority_boost_ms;
        self.with_group(conn, |p| p.priority_ms = boost);
    }

    /// `conn`, and the party it queued with, will not be watched in this search
    /// ([`SearchOptions::allow_spectators`]).
    pub fn forbid_spectators(&mut self, conn: u64) {
        self.with_group(conn, |p| p.allow_spectators = false);
    }

    /// Start `conn`'s match against the AI without waiting for more players. `false` when it is
    /// not searching for one.
    pub fn launch_vs_ai(&mut self, conn: u64) -> bool {
        let searching = self.waiting.iter().any(|p| p.conn == conn && p.ai_difficulty.is_some());
        if searching {
            self.with_group(conn, |p| p.launch_now = true);
        }
        searching
    }

    fn with_group(&mut self, conn: u64, change: impl Fn(&mut QueuedPlayer)) {
        let party = self.waiting.iter().find(|p| p.conn == conn).and_then(|p| p.party.clone());
        self.waiting
            .iter_mut()
            .filter(|p| p.conn == conn || (party.is_some() && p.party == party))
            .for_each(change);
    }

    /// Withdraw the search of the player of `ticket` ([`QueuedPlayer::is_player`]), if they queued
    /// alone. A stranger who picks the name of a waiting party's member does not take the party out
    /// of the queue.
    fn drop_rival(&mut self, ticket: &QueuedPlayer) -> Result<(), String> {
        if let Some(rival) = self.waiting.iter().find(|p| p.is_player(ticket) && p.party.is_some()) {
            return Err(format!("somebody called {} is waiting with a party already", rival.name));
        }
        self.waiting.retain(|p| !p.is_player(ticket));
        Ok(())
    }

    /// The entries for `(connection, request, ladder Elo)` each, at least one.
    fn tickets(
        &self,
        options: Vec<(u64, AutomatchRequest, f64)>,
        now_ms: u64,
        party: Option<&str>,
    ) -> Result<Vec<QueuedPlayer>, String> {
        let mut tickets = options
            .into_iter()
            .map(|(conn, req, elo)| self.ticket(conn, req, elo, now_ms, party.map(str::to_string)))
            .collect::<Result<Vec<_>, _>>()?;
        if tickets.is_empty() {
            return Err("nobody searches for anything".into());
        }
        let mut seen = BTreeSet::new();
        if !tickets.iter().all(|t| seen.insert((t.conn, t.mode, t.allied, t.ai_difficulty.is_some()))) {
            return Err("pick one army per side".into());
        }
        if tickets.iter().any(|t| t.ai_difficulty.is_none()) {
            for ticket in tickets.iter_mut().filter(|t| t.ai_difficulty.is_some()) {
                // At least 1: 0 says that nothing else is searched for.
                ticket.ai_opens_ms = now_ms.saturating_add(self.cfg.vs_ai_fill_ms).max(1);
            }
        }
        Ok(tickets)
    }

    fn ticket(
        &self,
        conn: u64,
        req: AutomatchRequest,
        elo: f64,
        now_ms: u64,
        party: Option<String>,
    ) -> Result<QueuedPlayer, String> {
        let name = player_name(&req.name)?;
        let faction = normalize_faction(&req.faction).ok_or_else(|| format!("unknown army '{}'", req.faction))?;
        let allied = faction_is_allied(&faction).unwrap_or(true);
        let vetoes = clean_vetoes(req.mode, &req.vetoes)?;
        let ai_levels = if req.ai_levels.is_empty() { AiLevels::only(req.ai_difficulty) } else { req.ai_levels };
        Ok(QueuedPlayer {
            conn,
            name,
            mode: req.mode,
            faction,
            allied,
            vetoes,
            elo,
            since_ms: now_ms,
            client_version: req.client_version,
            stats_hash: clean_hash(&req.stats_hash),
            party,
            pubkey_hex: req.pubkey_hex,
            pool: req.pool,
            ai_difficulty: req.vs_ai.then(|| AiLevel::new(req.ai_difficulty).get()),
            ai_levels: if req.vs_ai { ai_levels } else { AiLevels::NONE },
            launch_now: false,
            priority_ms: 0,
            ai_opens_ms: 0,
            allow_spectators: true,
        })
    }

    /// Leave every queue, with the whole party if the player queued with one. `true` if the
    /// connection was waiting.
    pub fn cancel(&mut self, conn: u64) -> bool {
        let Some(me) = self.waiting.iter().find(|p| p.conn == conn) else {
            return false;
        };
        let party = me.party.clone();
        self.waiting.retain(|p| p.conn != conn && (party.is_none() || p.party != party));
        true
    }

    pub fn is_queued(&self, conn: u64) -> bool {
        self.waiting.iter().any(|p| p.conn == conn)
    }

    /// Connections waiting right now.
    pub fn conns(&self) -> Vec<u64> {
        self.waiting.iter().map(|p| p.conn).collect::<BTreeSet<_>>().into_iter().collect()
    }

    pub fn search_range(&self, waited_ms: u64) -> f64 {
        (self.cfg.base_range + self.cfg.widen_per_sec * waited_ms as f64 / 1000.0).min(self.cfg.max_range)
    }

    pub fn status(&self, conn: u64, now_ms: u64) -> Option<QueueStatus> {
        let me = self.waiting.iter().find(|p| p.conn == conn)?;
        let mut same: Vec<&QueuedPlayer> = self
            .waiting
            .iter()
            .filter(|p| p.mode == me.mode && p.ai_difficulty.is_some() == me.ai_difficulty.is_some())
            .collect();
        same.sort_by_key(|p| p.turn());
        // The two sides of one player stand next to each other.
        same.dedup_by_key(|p| p.conn);
        let position = same.iter().position(|p| p.conn == conn).map_or(0, |i| i + 1) as u32;
        let waited_ms = now_ms.saturating_sub(me.since_ms);
        Some(QueueStatus {
            mode: me.mode,
            faction: me.faction.clone(),
            position,
            queued: same.len() as u32,
            waited_ms,
            search_range: self.search_range(waited_ms),
        })
    }

    /// Everything `conn` searches for.
    pub fn search_status(&self, conn: u64) -> Option<SearchStatus> {
        let mut status = SearchStatus::default();
        for p in self.waiting.iter().filter(|p| p.conn == conn) {
            if !status.active_modes.contains(&p.mode) {
                status.active_modes.push(p.mode);
            }
            for army in std::iter::once(&p.faction).chain(p.pool.iter().map(|army| &army.faction)) {
                if !status.active_factions.contains(army) {
                    status.active_factions.push(army.clone());
                }
            }
            status.vs_ai = status.vs_ai.or(p.ai_difficulty);
            if status.ai_level_mask.is_empty() {
                status.ai_level_mask = p.ai_levels;
            }
        }
        status.ai_brackets = status.ai_level_mask.whole_brackets();
        status.active_modes.sort();
        (!status.active_modes.is_empty()).then_some(status)
    }

    /// Form every match the queues allow now, oldest waiting players first. Whoever is matched
    /// leaves every queue they waited in before the next match is made.
    pub fn try_match(&mut self, now_ms: u64) -> Vec<AutomatchPairing> {
        let mut out = Vec::new();
        // Matches between players come first: some of them would also take the AI.
        for against_ai in [false, true] {
            for mode in TeamSize::AUTOMATCH {
                while let Some(mut pairing) =
                    if against_ai { self.match_vs_ai(mode, now_ms) } else { self.match_one(mode, now_ms) }
                {
                    let matched: BTreeSet<u64> = pairing.players().map(|p| p.conn).collect();
                    (pairing.tickets, self.waiting) =
                        std::mem::take(&mut self.waiting).into_iter().partition(|p| matched.contains(&p.conn));
                    out.push(pairing);
                }
            }
        }
        out
    }

    fn match_one(&mut self, mode: TeamSize, now_ms: u64) -> Option<AutomatchPairing> {
        let n = mode.per_team();
        let mut queue: Vec<QueuedPlayer> =
            self.waiting.iter().filter(|p| p.mode == mode && p.ai_difficulty.is_none()).cloned().collect();
        if queue.len() < 2 * n {
            return None;
        }
        queue.sort_by_key(QueuedPlayer::turn);
        let groups = self.groups(queue);
        for (at, anchor) in groups.iter().enumerate() {
            let waited = now_ms.saturating_sub(anchor.first().since_ms);
            let range = self.search_range(waited);
            let mut near: Vec<&Group> = groups
                .iter()
                .enumerate()
                .filter(|&(i, g)| {
                    i != at
                        && g.id() != anchor.id()
                        && g.first().plays_like(anchor.first())
                        && (g.elo - anchor.elo).abs() <= range
                })
                .map(|(_, g)| g)
                .collect();
            // Stable: whoever waited longer stays in front of an equal.
            near.sort_by(|a, b| (a.elo - anchor.elo).abs().total_cmp(&(b.elo - anchor.elo).abs()));
            let Some(free) = n.checked_sub(anchor.players.len()) else {
                continue;
            };
            let allied = anchor.first().allied;
            // Regular: Allies against Axis.
            let (mates, foes): (Vec<&Group>, Vec<&Group>) = near.iter().partition(|g| g.first().allied == allied);
            if let Some((mut own, other)) = fit_teams(&mates, &foes, free, n, anchor.elo) {
                own.insert(0, anchor);
                if (team_elo(&own) - team_elo(&other)).abs() <= range {
                    let (own, other) = (players_of(&own), players_of(&other));
                    let teams = if allied { [own, other] } else { [other, own] };
                    return Some(self.finish_pairing(mode, teams));
                }
            }
            // Mirror fallback for long waits, when the server allows it.
            if self.cfg.mirror_after_ms.is_some_and(|after| waited >= after) {
                // Whoever would play both sides comes once, with the closer army.
                let mut seen = BTreeSet::new();
                near.retain(|g| seen.insert(g.id()));
                if let Some(teams) = mirror_teams(anchor, &near, n, range) {
                    return Some(self.finish_pairing(mode, teams));
                }
            }
        }
        None
    }

    /// A team that is ready to meet the AI: full, or done waiting.
    fn match_vs_ai(&mut self, mode: TeamSize, now_ms: u64) -> Option<AutomatchPairing> {
        let open = |p: &QueuedPlayer| p.ai_difficulty.is_some() && (p.launch_now || now_ms >= p.ai_opens_ms);
        let mut queue: Vec<QueuedPlayer> = self.waiting.iter().filter(|p| p.mode == mode && open(p)).cloned().collect();
        queue.sort_by_key(QueuedPlayer::turn);
        let groups = self.groups(queue);
        let (team, levels) = groups.iter().enumerate().find_map(|(at, anchor)| {
            let first = anchor.first();
            // What everybody in the team would take. Whoever joins may narrow it, never empty it.
            let mut levels = first.ai_levels;
            let mut team = anchor.players.clone();
            for group in groups.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, g)| g) {
                let other = group.first();
                if !levels.common(other.ai_levels).is_empty()
                    && other.allied == first.allied
                    && other.plays_like(first)
                    && team.len() + group.players.len() <= mode.per_team()
                {
                    levels = levels.common(other.ai_levels);
                    team.extend(group.players.iter().cloned());
                }
            }
            let done_waiting = first.launch_now || now_ms.saturating_sub(first.since_ms) >= self.cfg.vs_ai_fill_ms;
            (team.len() == mode.per_team() || done_waiting).then_some((team, levels))
        })?;
        let pairing = self.finish_pairing(mode, [team, Vec::new()]);
        let ai_difficulty = levels.draw(pairing.seed);
        Some(AutomatchPairing { ai_difficulty, ..pairing })
    }

    /// `queue` (longest wait first) as the groups that must stay together, one per side.
    fn groups(&self, queue: Vec<QueuedPlayer>) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for p in queue {
            let same = |g: &Group| p.party.is_some() && g.first().party == p.party && g.first().allied == p.allied;
            match groups.iter_mut().find(|g| same(g)) {
                Some(group) => group.players.push(p),
                None => groups.push(Group { players: vec![p], elo: 0.0 }),
            }
        }
        for group in &mut groups {
            group.elo =
                mean(group.players.iter().map(|p| p.elo)) + self.cfg.party_bonus * (group.players.len() - 1) as f64;
        }
        // Issue #63: whoever plays either side has a group for each, one after the other. A coin
        // says which is tried first, not the order in which the client named its armies. It
        // falls anew with every match made, not with every look at the queue.
        for at in 1..groups.len() {
            let id = groups[at].id();
            if groups[at - 1].id() == id && splitmix64(self.rng ^ splitmix64(id)) >> 63 == 1 {
                groups.swap(at - 1, at);
            }
        }
        groups
    }

    fn finish_pairing(&mut self, mode: TeamSize, mut teams: [Vec<QueuedPlayer>; 2]) -> AutomatchPairing {
        self.rng = splitmix64(self.rng);
        let seed = self.rng;
        teams.iter_mut().flatten().for_each(|p| p.draw_army(seed));
        let vetoes: Vec<&String> = teams.iter().flatten().flat_map(|p| p.vetoes.iter()).collect();
        let map = pick_unvetoed_map(mode, &vetoes, seed);
        AutomatchPairing { mode, map, seed, teams, ai_difficulty: None, tickets: Vec::new() }
    }
}

/// Two teams of `n` round `anchor` without regard to sides.
fn mirror_teams(anchor: &Group, near: &[&Group], n: usize, range: f64) -> Option<[Vec<QueuedPlayer>; 2]> {
    let mut teams: [Vec<QueuedPlayer>; 2] = [Vec::new(), Vec::new()];
    let picked: Vec<&Group> = std::iter::once(anchor).chain(near.iter().copied()).take(2 * n).collect();
    if picked.len() == 2 * n && picked.iter().all(|g| g.players.len() == 1) {
        let mut pick = players_of(&picked);
        pick.sort_by(|a, b| b.elo.total_cmp(&a.elo));
        // Snake split (A B B A ...) keeps the means close.
        for (i, p) in pick.into_iter().enumerate() {
            let team = if (i / 2) % 2 == 0 { i % 2 } else { 1 - i % 2 };
            teams[team].push(p);
        }
    } else {
        // Parties cannot be split: fill the anchor's team, then the other one.
        let mut own = closest_fit(near, n.checked_sub(anchor.players.len())?, anchor.elo)?;
        let rest: Vec<&Group> = near.iter().copied().filter(|g| !own.iter().any(|o| std::ptr::eq(*o, *g))).collect();
        let other = closest_fit(&rest, n, anchor.elo)?;
        own.insert(0, anchor);
        if (team_elo(&own) - team_elo(&other)).abs() > range {
            return None;
        }
        teams = [players_of(&own), players_of(&other)];
    }
    let allied = |t: &Vec<QueuedPlayer>| t.iter().filter(|p| p.allied).count();
    if allied(&teams[1]) > allied(&teams[0]) {
        teams.swap(0, 1);
    }
    Some(teams)
}

/// A player's name as the queues, the parties and the ladder use it.
pub(crate) fn player_name(text: &str) -> Result<String, String> {
    let name: String = text.trim().chars().filter(|c| !c.is_control()).take(32).collect();
    if name.is_empty() { Err("pick a player name before queueing".into()) } else { Ok(name) }
}

// ---------------------------------------------------------------------------------------
// Parties
// ---------------------------------------------------------------------------------------

/// Most players in a party: a whole 4v4 team.
pub const MAX_PARTY: usize = 4;

/// Characters of a party code.
pub const PARTY_CODE_LEN: usize = 6;

/// What party codes are made of: nothing that reads like something else.
pub(crate) const PARTY_CODE_CHARS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// A party code as somebody typed or pasted it (`" k7m-2qx "` is `K7M2QX`), or `None` when it
/// cannot be one.
pub fn normalize_party_code(text: &str) -> Option<String> {
    let code: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .take(PARTY_CODE_LEN + 1)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (code.len() == PARTY_CODE_LEN && code.bytes().all(|b| PARTY_CODE_CHARS.contains(&b))).then_some(code)
}

/// One member as the party sees them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyMember {
    pub name: String,
    /// Normalized ladder faction code.
    pub faction: String,
    pub ready: bool,
    /// The army for the other side ([`PartyView::both_sides`]), a normalized ladder code too.
    #[serde(default)]
    pub alt_faction: Option<String>,
    /// Issue #113: the armies the member may be given on the side of `faction`, that one included.
    /// Empty when it is the only one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pool: Vec<String>,
    /// The same on the side of `alt_faction`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alt_pool: Vec<String>,
}

/// A party as one of its members sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyView {
    pub code: String,
    pub mode: TeamSize,
    /// The first one leads.
    pub members: Vec<PartyMember>,
    /// The receiver's place in `members`.
    pub you: usize,
    pub queued: bool,
    /// What still keeps the leader from queueing.
    #[serde(default)]
    pub blocked: Option<String>,
    /// The party searches for Allies and Axis at once. Every member then needs a
    /// [`PartyMember::alt_faction`].
    #[serde(default)]
    pub both_sides: bool,
}

impl PartyView {
    pub fn is_leader(&self) -> bool {
        self.you == 0
    }
}

/// What a party has to know about somebody who gets into one through an invitation
/// ([`crate::DirectoryMsg::InviteToParty`], [`crate::DirectoryMsg::RespondPartyInvite`]): what
/// [`crate::DirectoryMsg::PartyCreate`] and [`crate::DirectoryMsg::PartyJoin`] carry. The game should fill all of it
/// in; without a name or an army the matchmaker takes the verified name and an army of the party's side.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PartyProfile {
    #[serde(default)]
    pub name: String,
    /// The queue of a party that is opened by the invitation; at least 2v2.
    #[serde(default)]
    pub mode: TeamSize,
    #[serde(default)]
    pub faction: String,
    /// As in [`AutomatchRequest::client_version`] and [`AutomatchRequest::stats_hash`]: a party plays
    /// on one build with the same stats.
    #[serde(default)]
    pub client_version: String,
    #[serde(default)]
    pub stats_hash: String,
}

#[derive(Debug, Clone)]
struct Member {
    conn: u64,
    /// The key they proved.
    pubkey_hex: Option<String>,
    client_version: String,
    stats_hash: String,
    seen: PartyMember,
}

#[derive(Debug, Clone)]
struct Party {
    mode: TeamSize,
    /// In the order they joined; the first one leads.
    members: Vec<Member>,
    queued: bool,
    both_sides: bool,
}

impl Party {
    /// What to call the members in front of each other: `Name#1234` where two share a name.
    fn names(&self) -> Vec<String> {
        let members: Vec<_> = self.members.iter().map(|m| (m.seen.name.as_str(), m.pubkey_hex.as_deref())).collect();
        tell_apart(&members)
    }

    /// What keeps the party from queueing. The leader is ready by asking.
    fn blocked(&self) -> Option<String> {
        if self.members.len() < 2 {
            return Some("Invite a friend with the party code.".into());
        }
        if self.members.len() > self.mode.per_team() {
            return Some(format!("The party is too big for {}.", self.mode.label()));
        }
        let names = self.names();
        let members = || self.members.iter().zip(&names);
        let allied = |m: &Member| faction_is_allied(&m.seen.faction);
        if self.both_sides {
            if let Some((m, name)) = members().find(|(m, _)| m.seen.alt_faction.is_none()) {
                let missing = if allied(m) == Some(true) { "an Axis" } else { "an Allied" };
                return Some(format!("{name} has not picked {missing} army."));
            }
        } else if let Some((_, odd)) = members().find(|(m, _)| allied(m) != allied(&self.members[0])) {
            return Some(format!("{} and {odd} are on different sides. Pick all Allies or all Axis.", names[0]));
        }
        let waiting: Vec<&str> = members().skip(1).filter(|(m, _)| !m.seen.ready).map(|(_, name)| name.as_str()).collect();
        (!waiting.is_empty()).then(|| format!("Waiting for {}.", waiting.join(", ")))
    }
}

/// Every party on one server.
#[derive(Debug, Clone)]
pub struct PartyBook {
    parties: BTreeMap<String, Party>,
    rng: u64,
}

const NO_PARTY: &str = "you are in no party";
const LEADER_ONLY: &str = "only the party leader can do that";
const IN_QUEUE: &str = "the party is in the queue";

impl PartyBook {
    pub fn new(seed: u64) -> Self {
        Self { parties: BTreeMap::new(), rng: splitmix64(seed ^ 0x9A27_11E5) }
    }

    /// Code of the party `conn` is in.
    pub fn code_of(&self, conn: u64) -> Option<String> {
        let mine = |party: &Party| party.members.iter().any(|m| m.conn == conn);
        self.parties.iter().find(|(_, party)| mine(party)).map(|(code, _)| code.clone())
    }

    /// Connections of the party's members, the leader's first.
    pub fn conns(&self, code: &str) -> Vec<u64> {
        self.parties.get(code).map(|p| p.members.iter().map(|m| m.conn).collect()).unwrap_or_default()
    }

    /// How many players are in the party, and whether it is in the queue.
    pub fn state_of(&self, code: &str) -> Option<(usize, bool)> {
        self.parties.get(code).map(|party| (party.members.len(), party.queued))
    }

    pub fn view_for(&self, conn: u64) -> Option<PartyView> {
        self.parties.iter().find_map(|(code, party)| {
            let you = party.members.iter().position(|m| m.conn == conn)?;
            Some(PartyView {
                code: code.clone(),
                mode: party.mode,
                members: party.members.iter().zip(party.names()).map(|(m, name)| PartyMember { name, ..m.seen.clone() }).collect(),
                you,
                queued: party.queued,
                blocked: party.blocked(),
                both_sides: party.both_sides,
            })
        })
    }

    /// Open a party for `who`, who proved the key `pubkey_hex`, and return its code.
    pub fn create(&mut self, conn: u64, who: &PartyProfile, pubkey_hex: Option<&str>) -> Result<String, String> {
        if self.code_of(conn).is_some() {
            return Err("leave your party first".into());
        }
        if who.mode.per_team() < 2 {
            return Err("a party plays 2v2, 3v3 or 4v4".into());
        }
        let leader = member(conn, who, pubkey_hex)?;
        let code = loop {
            let code: String = (0..PARTY_CODE_LEN)
                .map(|_| {
                    self.rng = splitmix64(self.rng);
                    char::from(PARTY_CODE_CHARS[(self.rng % PARTY_CODE_CHARS.len() as u64) as usize])
                })
                .collect();
            if !self.parties.contains_key(&code) {
                break code;
            }
        };
        self.parties.insert(code.clone(), Party { mode: who.mode, members: vec![leader], queued: false, both_sides: false });
        Ok(code)
    }

    /// Join the party `code` stands for. It moves to a bigger queue when it needs the room. Two
    /// members may have one name if both proved a key.
    pub fn join(
        &mut self,
        conn: u64,
        code: &str,
        who: &PartyProfile,
        pubkey_hex: Option<&str>,
    ) -> Result<String, String> {
        if self.code_of(conn).is_some() {
            return Err("leave your party first".into());
        }
        let newcomer = member(conn, who, pubkey_hex)?;
        let client_version = &who.client_version;
        let code = normalize_party_code(code).ok_or("that is not a party code")?;
        let party = self.parties.get_mut(&code).ok_or("no party has that code; ask for a new one")?;
        if party.queued {
            return Err("that party is in the queue; ask its leader to stop searching".into());
        }
        if party.members.len() >= MAX_PARTY {
            return Err("that party is full".into());
        }
        let is_newcomer = |m: &Member| match (&m.pubkey_hex, &newcomer.pubkey_hex) {
            (Some(theirs), Some(key)) => theirs == key,
            _ => same_name(&m.seen.name, &newcomer.seen.name),
        };
        if party.members.iter().any(is_newcomer) {
            return Err(format!("somebody called {} is in that party already", newcomer.seen.name));
        }
        if !poz2_version::builds_match(&party.members[0].client_version, client_version) {
            return Err(format!(
                "that party plays on {}, you on {}",
                poz2_version::display_wire(&party.members[0].client_version),
                poz2_version::display_wire(client_version)
            ));
        }
        if party.members[0].stats_hash != newcomer.stats_hash {
            return Err("that party plays with other unit stats than you: verify your CoH2 installs in Steam, or use \
                        the same local edits"
                .into());
        }
        party.members.push(newcomer);
        if party.members.len() > party.mode.per_team() {
            let size = party.members.len();
            party.mode = TeamSize::AUTOMATCH.into_iter().find(|m| m.per_team() >= size).unwrap_or(party.mode);
        }
        Ok(code)
    }

    /// Take `conn` out of its party (whoever joined next leads it on) and out of the queue
    /// with it. Returns the code of the party left behind; an empty one is gone.
    pub fn leave(&mut self, conn: u64) -> Option<String> {
        let code = self.code_of(conn)?;
        let party = self.parties.get_mut(&code)?;
        party.members.retain(|m| m.conn != conn);
        party.queued = false;
        if party.members.is_empty() {
            self.parties.remove(&code);
        }
        Some(code)
    }

    /// Leader: close the party. Returns everybody who was in it.
    pub fn disband(&mut self, conn: u64) -> Result<Vec<u64>, String> {
        let (code, _) = self.led_by(conn)?;
        let conns = self.conns(&code);
        self.parties.remove(&code);
        Ok(conns)
    }

    /// Leader: send a member away, by the name or with the tag (`Ann#1234`). Returns their
    /// connection.
    pub fn kick(&mut self, conn: u64, name: &str) -> Result<u64, String> {
        let (_, party) = self.led_by(conn)?;
        let names = party.names();
        let others = || party.members.iter().zip(&names).skip(1);
        let tagged = split_tag(name).and_then(|(bare, tag)| {
            let is_theirs = |m: &Member| {
                same_name(&m.seen.name, bare) && m.pubkey_hex.as_deref().is_some_and(|key| tag_is_of(&tag, key))
            };
            others().find(|(m, _)| is_theirs(m)).map(|(m, _)| m.conn)
        });
        let called: Vec<(u64, &str)> =
            others().filter(|(m, _)| same_name(&m.seen.name, name)).map(|(m, shown)| (m.conn, shown.as_str())).collect();
        let gone = match (tagged, &called[..]) {
            (Some(conn), _) => conn,
            (None, [(conn, _)]) => *conn,
            (None, []) => return Err("nobody by that name is in the party".into()),
            _ => {
                let names: Vec<&str> = called.iter().map(|(_, name)| *name).collect();
                return Err(format!("several members are called {}: say which one, {}", name.trim(), names.join(" or ")));
            }
        };
        self.leave(gone);
        Ok(gone)
    }

    /// Leader: pick the queue.
    pub fn set_mode(&mut self, conn: u64, mode: TeamSize) -> Result<(), String> {
        let (_, party) = self.led_by(conn)?;
        if party.queued {
            return Err(IN_QUEUE.into());
        }
        if mode.per_team() < party.members.len().max(2) {
            return Err(format!("the party does not fit into one {} team", mode.label()));
        }
        party.mode = mode;
        Ok(())
    }

    /// Leader: search for both sides at once, or for one. Everybody agreed to the other way, so
    /// the ready check starts over.
    pub fn set_both_sides(&mut self, conn: u64, both_sides: bool) -> Result<(), String> {
        let (_, party) = self.led_by(conn)?;
        if party.queued {
            return Err(IN_QUEUE.into());
        }
        if party.both_sides != both_sides {
            party.both_sides = both_sides;
            for m in &mut party.members {
                m.seen.ready = false;
            }
        }
        Ok(())
    }

    /// Pick the sender's army for the side their [`PartyMember::faction`] is not on, or none, and
    /// the `pool` of that side ([`PartyMember::alt_pool`]).
    pub fn set_alt_faction(&mut self, conn: u64, faction: Option<&str>, pool: &[String]) -> Result<(), String> {
        let faction = faction
            .map(|text| normalize_faction(text).ok_or_else(|| format!("unknown army '{text}'")))
            .transpose()?;
        let (party, me) = self.member_mut(conn)?;
        if party.queued {
            return Err(IN_QUEUE.into());
        }
        let both_sides = party.both_sides;
        let me = &mut party.members[me].seen;
        if faction.as_ref().is_some_and(|f| faction_is_allied(f) == faction_is_allied(&me.faction)) {
            return Err("pick one Allied and one Axis army".into());
        }
        let (faction, pool) = match faction {
            Some(army) => {
                let (army, pool) = side_pool(&army, pool);
                (Some(army), pool)
            }
            None => (None, Vec::new()),
        };
        me.ready &= !both_sides || (me.alt_faction == faction && me.alt_pool == pool);
        me.alt_faction = faction;
        me.alt_pool = pool;
        Ok(())
    }

    /// Pick the sender's army and the `pool` of its side ([`PartyMember::pool`]). The ready check
    /// starts over for them. Whoever has an army for the other side too and moves over to that side
    /// keeps what they had for the side they left.
    pub fn set_faction(&mut self, conn: u64, faction: &str, pool: &[String]) -> Result<(), String> {
        let faction = normalize_faction(faction).ok_or_else(|| format!("unknown army '{faction}'"))?;
        let (party, me) = self.member_mut(conn)?;
        if party.queued {
            return Err(IN_QUEUE.into());
        }
        let me = &mut party.members[me].seen;
        let (faction, pool) = side_pool(&faction, pool);
        me.ready &= me.faction == faction && me.pool == pool;
        let old = (std::mem::replace(&mut me.faction, faction), std::mem::replace(&mut me.pool, pool));
        let same_side = |a: &str, b: &str| faction_is_allied(a) == faction_is_allied(b);
        if me.alt_faction.as_ref().is_some_and(|alt| same_side(alt, &me.faction)) {
            (me.alt_faction, me.alt_pool) = (Some(old.0), old.1);
        }
        Ok(())
    }

    /// Answer the ready check. Taking it back stops the search.
    pub fn set_ready(&mut self, conn: u64, ready: bool) -> Result<(), String> {
        let (party, me) = self.member_mut(conn)?;
        party.members[me].seen.ready = ready;
        party.queued &= ready;
        Ok(())
    }

    /// Leader: what [`AutomatchQueue::enqueue_party`] needs, without the ratings: every member's
    /// search in the party's own queue, with [`AutomatchSearch::side_factions`] when it is for
    /// both sides. The map vetoes are the leader's.
    pub fn tickets(&mut self, conn: u64, vetoes: &[String]) -> Result<(String, Vec<(u64, AutomatchSearch)>), String> {
        let (code, party) = self.led_by(conn)?;
        if party.queued {
            return Err(IN_QUEUE.into());
        }
        if let Some(why) = party.blocked() {
            return Err(why);
        }
        let (mode, both_sides) = (party.mode, party.both_sides);
        let tickets = party.members.iter().enumerate().map(|(i, m)| {
            let request = AutomatchRequest {
                name: m.seen.name.clone(),
                mode,
                faction: m.seen.faction.clone(),
                vetoes: if i == 0 { vetoes.to_vec() } else { Vec::new() },
                client_version: m.client_version.clone(),
                stats_hash: m.stats_hash.clone(),
                ..Default::default()
            };
            let alt = m.seen.alt_faction.iter().filter(|_| both_sides);
            let side_factions = alt.flat_map(|alt| [m.seen.faction.clone(), alt.clone()]).collect();
            let (mut allied_pool, mut axis_pool) = (m.seen.pool.clone(), m.seen.alt_pool.clone());
            if faction_is_allied(&m.seen.faction) != Some(true) {
                std::mem::swap(&mut allied_pool, &mut axis_pool);
            }
            (m.conn, AutomatchSearch { request, side_factions, allied_pool, axis_pool, ..Default::default() })
        });
        Ok((code, tickets.collect()))
    }

    /// The party has gone into the queue or come out of it. After a match everybody has to
    /// be ready again.
    pub fn set_queued(&mut self, code: &str, queued: bool, ask_again: bool) {
        if let Some(party) = self.parties.get_mut(code) {
            party.queued = queued;
            for m in &mut party.members {
                m.seen.ready &= !ask_again;
            }
        }
    }

    /// The whole party goes back to searching after a match that did not take place. `false`
    /// when it is no longer made of exactly `conns`.
    pub fn resume_search(&mut self, code: &str, conns: &[u64]) -> bool {
        let Some(party) = self.parties.get_mut(code) else {
            return false;
        };
        let same = party.members.len() == conns.len() && party.members.iter().all(|m| conns.contains(&m.conn));
        if !same || party.queued {
            return false;
        }
        party.queued = true;
        for m in &mut party.members {
            m.seen.ready = true;
        }
        true
    }

    pub fn leads(&self, conn: u64) -> bool {
        self.parties.values().any(|p| p.members.first().is_some_and(|m| m.conn == conn))
    }

    fn member_mut(&mut self, conn: u64) -> Result<(&mut Party, usize), String> {
        self.parties
            .values_mut()
            .find_map(|party| {
                let me = party.members.iter().position(|m| m.conn == conn)?;
                Some((party, me))
            })
            .ok_or_else(|| NO_PARTY.to_string())
    }

    fn led_by(&mut self, conn: u64) -> Result<(String, &mut Party), String> {
        let code = self.code_of(conn).ok_or(NO_PARTY)?;
        match self.parties.get_mut(&code) {
            Some(party) if party.members[0].conn == conn => Ok((code, party)),
            _ => Err(LEADER_ONLY.into()),
        }
    }
}

fn member(conn: u64, who: &PartyProfile, pubkey_hex: Option<&str>) -> Result<Member, String> {
    Ok(Member {
        conn,
        pubkey_hex: pubkey_hex.map(str::to_ascii_lowercase),
        client_version: who.client_version.clone(),
        stats_hash: clean_hash(&who.stats_hash),
        seen: PartyMember {
            name: player_name(&who.name)?,
            faction: normalize_faction(&who.faction).ok_or_else(|| format!("unknown army '{}'", who.faction))?,
            ready: false,
            alt_faction: None,
            pool: Vec::new(),
            alt_pool: Vec::new(),
        },
    })
}

/// A map of `mode`'s ranked pool that nobody struck, drawn with `seed`; when every map is
/// struck, one of the least-struck maps.
pub fn pick_unvetoed_map(mode: TeamSize, vetoes: &[&String], seed: u64) -> String {
    let pool = ranked_map_pool(mode);
    let strikes = |m: &String| vetoes.iter().filter(|v| **v == m).count();
    let fewest = pool.iter().map(strikes).min().unwrap_or(0);
    let open: Vec<&String> = pool.iter().filter(|m| strikes(m) == fewest).collect();
    open.get((splitmix64(seed) % open.len().max(1) as u64) as usize)
        .map(|m| (*m).clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(name: &str, mode: TeamSize, faction: &str, vetoes: &[&str]) -> AutomatchRequest {
        AutomatchRequest {
            name: name.into(),
            mode,
            faction: faction.into(),
            vetoes: vetoes.iter().map(|v| v.to_string()).collect(),
            client_version: "0.78.0".into(),
            ..Default::default()
        }
    }

    #[test]
    fn m78_two_1v1_players_meet_on_an_unvetoed_map() {
        let pool = ranked_map_pool(TeamSize::OneVOne);
        assert!(pool.len() >= 7, "the 1v1 pool has room for six strikes");
        for seed in 0..40 {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), seed);
            q.enqueue(1, req("Ann", TeamSize::OneVOne, "soviet", &[&pool[0], &pool[1], &pool[2]]), 1000.0, 0)
                .unwrap();
            assert!(q.try_match(10).is_empty(), "one player alone waits");
            q.enqueue(2, req("Bo", TeamSize::OneVOne, "OKW", &[&pool[3], &pool[4], &pool[5]]), 1040.0, 100)
                .unwrap();
            let pairs = q.try_match(200);
            assert_eq!(pairs.len(), 1);
            let p = &pairs[0];
            assert!(pool.contains(&p.map));
            assert!(!pool[..6].contains(&p.map), "seed {seed}: {} was struck", p.map);
            assert_eq!(p.teams[0][0].name, "Ann", "Allies are team 0");
            assert_eq!(p.teams[1][0].faction, "west_german");
            assert!(q.is_empty());
        }
    }

    #[test]
    fn m78_allies_never_meet_allies_unless_the_server_allows_mirrors() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 7);
        q.enqueue(1, req("A", TeamSize::OneVOne, "soviet", &[]), 1000.0, 0).unwrap();
        q.enqueue(2, req("B", TeamSize::OneVOne, "british", &[]), 1000.0, 0).unwrap();
        assert!(q.try_match(600_000).is_empty());
        let cfg = AutomatchConfig {
            mirror_after_ms: Some(60_000),
            ..AutomatchConfig::default()
        };
        let mut q = AutomatchQueue::new(cfg, 7);
        q.enqueue(1, req("A", TeamSize::OneVOne, "soviet", &[]), 1000.0, 0).unwrap();
        q.enqueue(2, req("B", TeamSize::OneVOne, "british", &[]), 1000.0, 0).unwrap();
        assert!(q.try_match(30_000).is_empty(), "too early for the fallback");
        assert_eq!(q.try_match(61_000).len(), 1);
    }

    #[test]
    fn m78_elo_range_widens_with_waiting() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        q.enqueue(1, req("Pro", TeamSize::OneVOne, "german", &[]), 1600.0, 0).unwrap();
        q.enqueue(2, req("New", TeamSize::OneVOne, "aef", &[]), 1000.0, 0).unwrap();
        assert!(q.try_match(1_000).is_empty(), "600 Elo apart: not at once");
        let status = q.status(1, 1_000).unwrap();
        assert_eq!((status.position, status.queued), (1, 2));
        assert!(status.search_range < 600.0);
        assert_eq!(q.try_match(46_000).len(), 1, "after 45 s the range reaches 600");
    }

    #[test]
    fn m78_closest_elo_opponent_wins_and_2v2_teams_split_by_side() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 3);
        q.enqueue(1, req("A", TeamSize::OneVOne, "soviet", &[]), 1200.0, 0).unwrap();
        q.enqueue(2, req("Far", TeamSize::OneVOne, "german", &[]), 1090.0, 1).unwrap();
        q.enqueue(3, req("Near", TeamSize::OneVOne, "german", &[]), 1190.0, 2).unwrap();
        let p = q.try_match(10);
        assert_eq!(p[0].teams[1][0].name, "Near");

        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 3);
        for (conn, (name, faction)) in [("a", "soviet"), ("b", "german"), ("c", "aef"), ("d", "okw")].into_iter().enumerate() {
            q.enqueue(conn as u64, req(name, TeamSize::TwoVTwo, faction, &[]), 1000.0, conn as u64).unwrap();
        }
        let p = q.try_match(10);
        assert_eq!(p.len(), 1);
        assert!(p[0].teams[0].iter().all(|x| x.allied));
        assert!(p[0].teams[1].iter().all(|x| !x.allied));
        assert_eq!(p[0].roster()[0].len(), 2);
    }

    #[test]
    fn m78_queue_refuses_bad_requests_and_cancels() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 0);
        assert!(q.enqueue(1, req("A", TeamSize::OneVOne, "martians", &[]), 1000.0, 0).is_err());
        assert!(q.enqueue(1, req("", TeamSize::OneVOne, "soviet", &[]), 1000.0, 0).is_err());
        assert!(q.enqueue(1, req("A", TeamSize::OneVOne, "soviet", &["8p_la_gleize"]), 1000.0, 0).is_err());
        let pool = ranked_map_pool(TeamSize::OneVOne);
        let four: Vec<&str> = pool.iter().take(4).map(String::as_str).collect();
        assert!(q.enqueue(1, req("A", TeamSize::OneVOne, "soviet", &four), 1000.0, 0).is_err());
        q.enqueue(1, req("A", TeamSize::OneVOne, "soviet", &[]), 1000.0, 0).unwrap();
        // Re-queueing replaces the ticket.
        q.enqueue(1, req("A", TeamSize::TwoVTwo, "soviet", &[]), 1000.0, 5).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q.counts().get(&TeamSize::TwoVTwo), Some(&1));
        assert!(q.cancel(1));
        assert!(!q.cancel(1));
        // Different builds are never matched together.
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 0);
        q.enqueue(1, req("A", TeamSize::OneVOne, "soviet", &[]), 1000.0, 0).unwrap();
        let mut other = req("B", TeamSize::OneVOne, "german", &[]);
        other.client_version = "0.77.0".into();
        q.enqueue(2, other, 1000.0, 0).unwrap();
        assert!(q.try_match(10).is_empty());
    }

    #[test]
    fn m78_all_maps_struck_falls_back_to_the_least_struck() {
        let pool = ranked_map_pool(TeamSize::OneVOne);
        let mut vetoes: Vec<&String> = pool.iter().collect();
        vetoes.push(&pool[0]);
        let map = pick_unvetoed_map(TeamSize::OneVOne, &vetoes, 9);
        assert!(pool.contains(&map) && map != pool[0]);
    }

    #[test]
    fn a_full_4v4_forms_even_when_the_vetoes_cover_the_whole_pool() {
        let pool = ranked_map_pool(FourVFour);
        assert!(pool.len() <= 8 * MAX_VETOES_PER_PLAYER, "eight players can strike all of it");
        for seed in 0..20 {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), seed);
            let mut strikes: BTreeMap<String, usize> = pool.iter().map(|map| (map.clone(), 0)).collect();
            for conn in 0..8 {
                let own: Vec<String> = (0..3).map(|i| pool[(conn * 3 + i) % pool.len()].clone()).collect();
                own.iter().for_each(|map| *strikes.get_mut(map).unwrap() += 1);
                let name = format!("p{conn}");
                let search = wide(&name, &[FourVFour], &[if conn % 2 == 0 { "soviet" } else { "okw" }]);
                let extra = SearchOptions { mode_vetoes: vec![(FourVFour, own)], ..Default::default() };
                let options = search.options_with(&extra).unwrap().into_iter().map(|r| (r, 1000.0)).collect();
                q.enqueue_options(conn as u64, options, 0).unwrap();
            }
            let fewest = *strikes.values().min().unwrap();
            assert!(fewest > 0, "every map is struck");
            let made = q.try_match(1);
            assert_eq!((made.len(), made[0].players().count()), (1, 8));
            assert_eq!(strikes[&made[0].map], fewest, "seed {seed}");
        }
    }

    #[test]
    fn each_queue_goes_by_its_own_vetoes() {
        let (small, big) = (ranked_map_pool(OneVOne), ranked_map_pool(FourVFour));
        let mut search = wide("Ann", &[OneVOne, FourVFour, TwoVTwo], &["soviet"]);
        search.request.vetoes = vec![small[0].clone()];
        search.also_vs_ai = Some(3);
        let extra = SearchOptions {
            mode_vetoes: vec![
                (OneVOne, vec![format!(" {} ", small[1].to_uppercase()), small[1].clone(), small[2].clone()]),
                (FourVFour, big[..3].to_vec()),
                (ThreeVThree, Vec::new()),
            ],
            ..Default::default()
        };
        for option in search.options_with(&extra).unwrap() {
            let wanted = match option.mode {
                OneVOne => small[1..3].to_vec(),
                FourVFour => big[..3].to_vec(),
                // No entry: the list older clients send.
                _ => search.request.vetoes.iter().filter(|v| ranked_map_pool(option.mode).contains(v)).cloned().collect(),
            };
            assert_eq!(option.vetoes, wanted, "{:?}, AI {}", option.mode, option.vs_ai);
        }
        // An empty entry strikes nothing, whatever the older list says.
        let none = SearchOptions { mode_vetoes: vec![(OneVOne, Vec::new())], ..Default::default() };
        assert!(search.options_with(&none).unwrap()[0].vetoes.is_empty());
        assert_eq!(search.options_with(&SearchOptions::default()), search.options());

        for (mode, maps, why) in [
            (OneVOne, small[..4].to_vec(), "at most 3 map vetoes for 1v1"),
            (TwoVTwo, vec!["8p_la_gleize".to_string()], "not in the 2v2 map pool"),
            (ThreeVThree, vec!["nowhere".to_string()], "not in the 3v3 map pool"),
        ] {
            let bad = SearchOptions { mode_vetoes: vec![(mode, maps)], ..Default::default() };
            assert!(search.options_with(&bad).unwrap_err().contains(why), "{why}");
        }
        // Two lists for one queue are one list.
        let split = SearchOptions {
            mode_vetoes: vec![(OneVOne, small[..2].to_vec()), (OneVOne, small[2..4].to_vec())],
            ..Default::default()
        };
        assert!(search.options_with(&split).is_err());
    }

    #[test]
    fn one_player_who_will_not_be_watched_decides_for_the_match() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        party(&mut q, "P", 1, TwoVTwo, &["soviet", "aef"], 1000.0, 0);
        q.enqueue(5, req("X", TwoVTwo, "okw", &[]), 1000.0, 0).unwrap();
        q.enqueue(6, req("Y", TwoVTwo, "okw", &[]), 1000.0, 0).unwrap();
        let mut open = q.clone();
        assert!(open.try_match(1)[0].allows_spectators());
        q.forbid_spectators(1);
        let made = q.try_match(1).remove(0);
        assert!(!made.allows_spectators());
        assert_eq!(made.players().filter(|p| !p.allow_spectators).count(), 2, "the party, nobody else");
        // Whoever comes back after a dodge has not changed their mind.
        q.requeue(made.tickets.iter().filter(|t| t.party.is_some()).cloned().collect()).unwrap();
        assert!(q.waiting.iter().all(|p| !p.allow_spectators));

        let mut old = serde_json::to_value(&made.tickets[0]).unwrap();
        old.as_object_mut().unwrap().remove("allow_spectators");
        assert!(serde_json::from_value::<QueuedPlayer>(old).unwrap().allow_spectators);
    }

    fn party(q: &mut AutomatchQueue, code: &str, first: u64, mode: TeamSize, armies: &[&str], elo: f64, now: u64) {
        let members = armies
            .iter()
            .enumerate()
            .map(|(i, army)| (first + i as u64, req(&format!("{code}{i}"), mode, army, &[]), elo))
            .collect();
        q.enqueue_party(code, members, now).unwrap();
    }

    /// The team each member of `code` is on.
    fn sides(p: &AutomatchPairing, code: &str) -> Vec<usize> {
        let on = |t: usize| p.teams[t].iter().filter(|x| x.party.as_deref() == Some(code)).map(move |_| t);
        on(0).chain(on(1)).collect()
    }

    #[test]
    fn a_party_always_shares_a_team_whoever_else_is_waiting() {
        for (mode, size) in [(TeamSize::TwoVTwo, 2), (TeamSize::ThreeVThree, 2), (TeamSize::FourVFour, 3), (TeamSize::FourVFour, 4)] {
            for seed in 0..60u64 {
                let mut q = AutomatchQueue::new(AutomatchConfig::default(), seed);
                let mut roll = seed;
                let mut next = move || {
                    roll = splitmix64(roll);
                    roll
                };
                let allied = seed % 2 == 0;
                let armies = if allied { ["soviet", "aef", "british", "soviet"] } else { ["german", "okw", "german", "okw"] };
                party(&mut q, "P", 100, mode, &armies[..size], 900.0 + (next() % 200) as f64, 5);
                // With the party, exactly enough for two matches; in any order, rated all over
                // the place.
                let n = mode.per_team();
                for conn in 0..(4 * n - size) as u64 {
                    let army = if (conn < 2 * n as u64) == allied { "german" } else { "soviet" };
                    let elo = 900.0 + (next() % 200) as f64;
                    q.enqueue(conn, req(&format!("s{conn}"), mode, army, &[]), elo, next() % 10).unwrap();
                }
                let made = q.try_match(60_000);
                let with: Vec<&AutomatchPairing> = made.iter().filter(|p| !sides(p, "P").is_empty()).collect();
                assert_eq!(with.len(), 1, "{mode:?} seed {seed}: the party found one match");
                assert_eq!(sides(with[0], "P"), vec![usize::from(!allied); size], "{mode:?} seed {seed}");
                for p in &made {
                    assert_eq!(p.teams.each_ref().map(Vec::len), [mode.per_team(); 2]);
                }
            }
        }
    }

    #[test]
    fn two_parties_meet_and_solo_players_fill_the_gaps() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        party(&mut q, "A", 10, TeamSize::FourVFour, &["soviet", "aef", "british"], 1000.0, 0);
        party(&mut q, "B", 20, TeamSize::FourVFour, &["okw", "german", "okw", "german"], 1000.0, 1);
        assert!(q.try_match(5).is_empty(), "a place is still free");
        q.enqueue(1, req("Solo", TeamSize::FourVFour, "british", &[]), 1000.0, 2).unwrap();
        let made = q.try_match(5);
        assert_eq!(made.len(), 1);
        assert_eq!((sides(&made[0], "A"), sides(&made[0], "B")), (vec![0; 3], vec![1; 4]));
        assert!(q.is_empty());

        // Three and three cannot make a team of four between them.
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        party(&mut q, "A", 10, TeamSize::FourVFour, &["soviet"; 3], 1000.0, 0);
        party(&mut q, "C", 30, TeamSize::FourVFour, &["soviet"; 3], 1000.0, 0);
        party(&mut q, "B", 20, TeamSize::FourVFour, &["okw"; 4], 1000.0, 1);
        assert!(q.try_match(600_000).is_empty());
    }

    #[test]
    fn a_party_is_matched_a_little_above_its_mean() {
        // Four friends at 1000 are worth 1075: closer to the team at 1080 than the one at 990.
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        party(&mut q, "A", 10, TeamSize::FourVFour, &["soviet"; 4], 1000.0, 0);
        for i in 0..4u64 {
            q.enqueue(50 + i, req(&format!("low{i}"), TeamSize::FourVFour, "german", &[]), 990.0, 1).unwrap();
            q.enqueue(60 + i, req(&format!("high{i}"), TeamSize::FourVFour, "german", &[]), 1080.0, 2).unwrap();
        }
        let made = q.try_match(5);
        assert_eq!(made[0].teams[1][0].elo, 1080.0);
        assert_eq!(made[0].mean_elo(0), 1000.0, "the ladder sees the plain mean");
    }

    #[test]
    fn a_mirror_match_keeps_parties_whole_too() {
        let cfg = AutomatchConfig { mirror_after_ms: Some(1_000), ..AutomatchConfig::default() };
        let mut q = AutomatchQueue::new(cfg, 1);
        party(&mut q, "A", 10, TeamSize::TwoVTwo, &["soviet", "aef"], 1000.0, 0);
        q.enqueue(1, req("x", TeamSize::TwoVTwo, "british", &[]), 1000.0, 0).unwrap();
        q.enqueue(2, req("y", TeamSize::TwoVTwo, "soviet", &[]), 1000.0, 0).unwrap();
        assert!(q.try_match(500).is_empty());
        let made = q.try_match(2_000);
        let sides = sides(&made[0], "A");
        assert_eq!(sides[0], sides[1]);
    }

    fn vs_ai(name: &str, mode: TeamSize, faction: &str, level: u8) -> AutomatchRequest {
        AutomatchRequest { vs_ai: true, ai_difficulty: level, ..req(name, mode, faction, &[]) }
    }

    #[test]
    fn players_against_the_ai_team_up_by_side_and_level() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        q.enqueue(1, vs_ai("A", TeamSize::OneVOne, "okw", 99), 1000.0, 0).unwrap();
        let made = q.try_match(0);
        assert_eq!((made.len(), made[0].ai_difficulty), (1, Some(20)), "1v1 starts at once, at a level there is");
        assert!(made[0].teams[1].is_empty() && made[0].teams[0][0].name == "A");

        q.enqueue(1, vs_ai("A", TeamSize::TwoVTwo, "soviet", 5), 1000.0, 0).unwrap();
        q.enqueue(2, vs_ai("B", TeamSize::TwoVTwo, "german", 5), 1000.0, 0).unwrap();
        q.enqueue(3, vs_ai("C", TeamSize::TwoVTwo, "aef", 6), 1000.0, 0).unwrap();
        q.enqueue(4, req("D", TeamSize::TwoVTwo, "aef", &[]), 1000.0, 0).unwrap();
        assert!(q.try_match(1).is_empty(), "another side, another level, another queue");
        assert_eq!(q.counts().get(&TeamSize::TwoVTwo), Some(&1), "only D waits for players");
        assert_eq!(q.status(1, 1).unwrap().queued, 3);
        q.enqueue(5, vs_ai("E", TeamSize::TwoVTwo, "british", 5), 1000.0, 1).unwrap();
        let made = q.try_match(2);
        let names: Vec<&str> = made[0].players().map(|p| p.name.as_str()).collect();
        assert_eq!((made.len(), names), (1, vec!["A", "E"]));

        // Alone, one starts with AI teammates: after the wait, or on request.
        assert!(q.launch_vs_ai(3) && !q.launch_vs_ai(4));
        assert_eq!(q.try_match(3)[0].teams[0][0].name, "C");
        let fill = q.config().vs_ai_fill_ms;
        assert!(q.try_match(fill - 1).is_empty());
        assert_eq!(q.try_match(fill)[0].teams[0][0].name, "B");
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn whoever_was_let_down_comes_first_but_searches_no_wider() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        q.enqueue(1, req("Ann", TeamSize::OneVOne, "soviet", &[]), 1000.0, 90_000).unwrap();
        q.enqueue(2, req("Bob", TeamSize::OneVOne, "okw", &[]), 1000.0, 90_000).unwrap();
        let ann = q.try_match(90_000).remove(0).teams[0].clone();
        q.enqueue(3, req("Old", TeamSize::OneVOne, "aef", &[]), 1000.0, 50_000).unwrap();
        q.requeue(ann.clone()).unwrap();
        assert!(q.requeue(ann).is_err(), "once is enough");
        let status = q.status(1, 100_000).unwrap();
        assert_eq!((status.position, status.waited_ms), (1, 10_000));
        q.enqueue(4, req("Cid", TeamSize::OneVOne, "german", &[]), 1000.0, 100_000).unwrap();
        assert_eq!(q.try_match(100_000)[0].teams[0][0].name, "Ann");
        // Somebody who left the server meanwhile gets it with a new ticket.
        q.enqueue(5, req("Dee", TeamSize::OneVOne, "aef", &[]), 1000.0, 100_000).unwrap();
        q.prioritize(5);
        assert_eq!(q.status(5, 100_000).unwrap().position, 1);
    }

    #[test]
    fn a_party_leaves_the_queue_whole_and_strangers_cannot_take_it_out() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        party(&mut q, "A", 10, TeamSize::TwoVTwo, &["soviet", "aef"], 1000.0, 0);
        assert!(q.enqueue(1, req("a0", TeamSize::OneVOne, "soviet", &[]), 1000.0, 0).is_err());
        assert_eq!(q.len(), 2);
        assert!(q.cancel(11));
        assert!(q.is_empty(), "both are out");
        for (armies, mode) in [(["soviet", "okw"], TeamSize::TwoVTwo), (["soviet", "aef"], TeamSize::OneVOne)] {
            let members = armies.iter().enumerate().map(|(i, a)| (i as u64, req(&format!("p{i}"), mode, a, &[]), 1000.0));
            assert!(q.enqueue_party("A", members.collect(), 0).is_err());
            assert!(q.is_empty(), "all or none");
        }
    }

    use TeamSize::{FourVFour, OneVOne, ThreeVThree, TwoVTwo};

    fn wide(name: &str, modes: &[TeamSize], armies: &[&str]) -> AutomatchSearch {
        AutomatchSearch {
            request: req(name, modes[0], armies[0], &[]),
            extra_modes: modes[1..].to_vec(),
            side_factions: armies.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        }
    }

    /// Queue `search` with one rating for all of it.
    fn join(q: &mut AutomatchQueue, conn: u64, search: &AutomatchSearch, elo: f64, now: u64) -> QueueStatus {
        let options = search.options().unwrap().into_iter().map(|r| (r, elo)).collect();
        q.enqueue_options(conn, options, now).unwrap()
    }

    fn count(mode: TeamSize, allied: u32, axis: u32, flex: u32) -> ModeQueueCount {
        ModeQueueCount { mode, allied, axis, flex }
    }

    #[test]
    fn a_search_spells_out_its_queues_and_armies() {
        let mut search = wide("Ann", &[TwoVTwo, OneVOne, TwoVTwo], &["OKW", "usf", "west_german"]);
        search.request.faction = "aef".into();
        let own = ranked_map_pool(OneVOne).into_iter().find(|m| !ranked_map_pool(TwoVTwo).contains(m)).unwrap();
        search.request.vetoes = vec![format!(" {} ", own.to_uppercase())];
        let options = search.options().unwrap();
        let seen: Vec<_> = options.iter().map(|r| (r.mode, r.faction.as_str(), r.vetoes.len(), r.vs_ai)).collect();
        assert_eq!(
            seen,
            [(TwoVTwo, "aef", 0, false), (TwoVTwo, "west_german", 0, false), (OneVOne, "aef", 1, false), (OneVOne, "west_german", 1, false)],
            "each once, the first choice first, a veto where the map is"
        );
        if let Some(map) = ranked_map_pool(TwoVTwo).into_iter().find(|m| ranked_map_pool(ThreeVThree).contains(m)) {
            let mut both = wide("Ann", &[TwoVTwo, ThreeVThree], &["aef"]);
            both.request.vetoes = vec![map];
            assert!(both.options().unwrap().iter().all(|r| r.vetoes.len() == 1), "a shared map is struck in both");
        }
        assert!(wide("Ann", &[OneVOne], &["soviet", "british"]).options().unwrap_err().contains("one Allied"));
        assert!(wide("Ann", &[OneVOne], &["soviet", "martians"]).options().is_err());
        search.request.vetoes = vec!["8p_la_gleize".into()];
        assert!(search.options().unwrap_err().contains("2v2 or 1v1"));
        let ai = AutomatchSearch { also_vs_ai: Some(4), ..wide("Ann", &[OneVOne, FourVFour], &["soviet"]) }.options().unwrap();
        assert_eq!(ai.iter().filter(|r| r.vs_ai && r.ai_difficulty == 4).count(), 2);
        let mut only = AutomatchSearch { also_vs_ai: Some(4), ..vs_ai("Ann", OneVOne, "soviet", 9).into() };
        assert_eq!(only.options().unwrap().len(), 1, "it is against the AI already");
        only.also_vs_ai = None;
        assert_eq!(only.options().unwrap(), [only.request]);
    }

    /// Issue #63: two players who would play either side get the Allies half of the time each,
    /// however they list their armies; whoever wants one army gets it.
    #[test]
    fn issue63_a_coin_gives_out_the_sides_nobody_asked_for() {
        for armies in [["soviet", "german"], ["german", "soviet"]] {
            let first_is_allied = (0..2000u64)
                .filter(|&seed| {
                    let mut q = AutomatchQueue::new(AutomatchConfig::default(), seed);
                    join(&mut q, 1, &wide("Ann", &[OneVOne], &armies), 1000.0, 0);
                    join(&mut q, 2, &wide("Bo", &[OneVOne], &armies), 1000.0, 0);
                    let pair = q.try_match(1).remove(0);
                    assert!(pair.teams[0][0].allied && !pair.teams[1][0].allied);
                    pair.teams[0][0].conn == 1
                })
                .count();
            assert!((900..1100).contains(&first_is_allied), "{armies:?}: {first_is_allied} of 2000");
        }
        for seed in 0..64 {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), seed);
            join(&mut q, 1, &wide("Ann", &[OneVOne], &["german", "soviet"]), 1000.0, 0);
            join(&mut q, 2, &wide("Bo", &[OneVOne], &["soviet"]), 1000.0, 0);
            assert_eq!(q.try_match(1).remove(0).teams[0][0].conn, 2, "Bo asked for the Soviets");
        }
    }

    #[test]
    fn the_first_match_takes_a_player_out_of_every_queue() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        let status = join(&mut q, 1, &wide("Ann", &[OneVOne, TwoVTwo, FourVFour], &["soviet", "german"]), 1000.0, 0);
        assert_eq!((status.mode, status.faction.as_str(), status.position, status.queued), (OneVOne, "soviet", 1, 1));
        assert_eq!((q.len(), q.conns(), q.waiting.len()), (1, vec![1], 6), "one player with six entries");
        let search = q.search_status(1).unwrap();
        assert_eq!((search.active_modes, search.active_factions), (vec![OneVOne, TwoVTwo, FourVFour], vec!["soviet".into(), "german".into()]));
        assert!(q.try_match(3_600_000).is_empty(), "nobody meets themselves");

        // Everybody could play everything; still each player is in one match.
        for conn in 2..=5 {
            join(&mut q, conn, &wide(&format!("p{conn}"), &[TwoVTwo, OneVOne], &["okw", "aef"]), 1000.0, conn);
        }
        let made = q.try_match(10);
        let mut matched: Vec<u64> = made.iter().flat_map(|p| p.players().map(|x| x.conn)).collect();
        matched.sort();
        assert_eq!((made.len(), matched), (2, vec![1, 2, 3, 4]));
        assert_eq!(made[0].tickets.len(), 6 + 4, "what they had is handed back");
        assert_eq!((q.conns(), q.waiting.len()), (vec![5], 4));
        assert!(q.cancel(5) && q.is_empty() && !q.is_queued(5) && q.search_status(5).is_none());
    }

    #[test]
    fn each_queue_and_army_goes_by_its_own_elo() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        let elo = |r: &AutomatchRequest| match (r.mode, r.faction.as_str()) {
            (OneVOne, "soviet") => 1000.0,
            (OneVOne, _) => 1500.0,
            _ => 2000.0,
        };
        let options = wide("Ann", &[OneVOne, TwoVTwo], &["soviet", "german"]).options().unwrap();
        q.enqueue_options(1, options.into_iter().map(|r| (r.clone(), elo(&r))).collect(), 0).unwrap();
        q.enqueue(2, req("Bo", OneVOne, "german", &[]), 1450.0, 0).unwrap();
        assert!(q.try_match(1).is_empty(), "Ann is no match for Bo as Soviet");
        q.enqueue(3, req("Cid", OneVOne, "british", &[]), 1450.0, 0).unwrap();
        // Ann as Wehrmacht or Bo: both suit Cid.
        let p = q.try_match(1).remove(0);
        assert_eq!(p.teams[0][0].name, "Cid");
        q.cancel(1);
        q.cancel(2);
        let options = wide("Ann", &[OneVOne], &["soviet", "german"]).options().unwrap();
        q.enqueue_options(1, options.into_iter().map(|r| (r.clone(), elo(&r))).collect(), 0).unwrap();
        q.enqueue(3, req("Cid", OneVOne, "british", &[]), 1450.0, 0).unwrap();
        let p = q.try_match(1).remove(0);
        assert_eq!((p.teams[1][0].faction.as_str(), p.teams[1][0].elo), ("german", 1500.0));
    }

    #[test]
    fn one_person_has_one_search_whatever_they_call_themselves() {
        let mirror = AutomatchConfig { mirror_after_ms: Some(0), ..AutomatchConfig::default() };
        let key = |search: AutomatchSearch, key: &str| -> AutomatchSearch {
            AutomatchSearch { request: AutomatchRequest { pubkey_hex: Some(key.into()), ..search.request.clone() }, ..search }
        };
        let mut q = AutomatchQueue::new(mirror, 1);
        join(&mut q, 1, &key(wide("Ann", &[OneVOne, TwoVTwo], &["soviet", "german"]), "ab"), 1000.0, 0);
        assert!(q.try_match(600_000).is_empty(), "not in a mirror match either");
        join(&mut q, 2, &key(wide("Other", &[OneVOne], &["german"]), "AB"), 1000.0, 0);
        assert_eq!(q.conns(), [2], "the newest search of a key counts");
        join(&mut q, 3, &wide("OTHER", &[TwoVTwo], &["german"]), 1000.0, 0);
        assert_eq!(q.conns(), [3], "and that of a name");

        // Two flexible players make a mirror match no smaller: 2v2 needs four people.
        join(&mut q, 4, &wide("Bo", &[TwoVTwo], &["german", "soviet"]), 1000.0, 0);
        join(&mut q, 5, &wide("Cid", &[TwoVTwo], &["german", "aef"]), 1000.0, 0);
        assert!(q.try_match(600_000).is_empty());
        party(&mut q, "P", 10, FourVFour, &["soviet", "aef"], 1000.0, 0);
        let rival = key(wide("P0", &[OneVOne], &["soviet"]), "cd").options().unwrap().remove(0);
        assert!(q.enqueue(6, rival, 1000.0, 0).is_err(), "not out of a party");
    }

    #[test]
    fn a_player_for_either_side_goes_where_they_are_needed() {
        // Flex is closest to Ann, but only with Flex on the other side is there a match.
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        q.enqueue(1, req("Ann", TwoVTwo, "soviet", &[]), 1000.0, 0).unwrap();
        q.enqueue(2, req("Mate", TwoVTwo, "aef", &[]), 1060.0, 1).unwrap();
        join(&mut q, 3, &wide("Flex", &[TwoVTwo], &["soviet", "german"]), 1000.0, 2);
        q.enqueue(4, req("Foe", TwoVTwo, "okw", &[]), 1050.0, 3).unwrap();
        let made = q.try_match(5);
        let names = |t: usize| made[0].teams[t].iter().map(|p| p.name.as_str()).collect::<BTreeSet<_>>();
        assert_eq!((names(0), names(1)), (["Ann", "Mate"].into(), ["Flex", "Foe"].into()));

        // Whoever is waiting: a match is made exactly when there can be one.
        let mut roll = 7u64;
        let mut next = |n: u64| {
            roll = splitmix64(roll);
            roll % n
        };
        for round in 0..400 {
            let mode = [OneVOne, TwoVTwo, ThreeVThree, FourVFour][next(4) as usize];
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), round);
            let mut people = [0usize; 3];
            for conn in 0..next(12) {
                let kind = next(3) as usize;
                people[kind] += 1;
                let armies: &[&str] = [&["soviet"][..], &["okw"], &["german", "british"]][kind];
                join(&mut q, conn, &wide(&format!("p{conn}"), &[mode], armies), 1000.0 + next(100) as f64, next(5));
            }
            let (n, [allied, axis, flex]) = (mode.per_team(), people);
            let row = q.pulse().into_iter().find(|c| c.mode == mode).unwrap();
            assert_eq!(row, count(mode, allied as u32, axis as u32, flex as u32));
            assert_eq!(row.total() as usize, q.len());
            let possible = n.saturating_sub(allied) + n.saturating_sub(axis) <= flex;
            let made = q.try_match(60_000);
            assert_eq!(!made.is_empty(), possible, "round {round}: {mode:?} with {people:?}");
            let conns: Vec<u64> = made.iter().flat_map(|p| p.players().map(|x| x.conn)).collect();
            assert_eq!(conns.iter().collect::<BTreeSet<_>>().len(), conns.len(), "nobody plays twice");
            for p in &made {
                assert_eq!(p.teams.each_ref().map(Vec::len), [n; 2]);
                assert!(p.teams[0].iter().all(|x| x.allied) && p.teams[1].iter().all(|x| !x.allied));
            }
        }
    }

    #[test]
    fn the_pulse_counts_people_by_the_sides_they_would_take() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        assert_eq!(q.pulse(), TeamSize::AUTOMATCH.map(|m| count(m, 0, 0, 0)));
        assert!(q.counts().is_empty());
        join(&mut q, 1, &wide("Ann", &[ThreeVThree, FourVFour], &["soviet", "german"]), 1000.0, 0);
        join(&mut q, 2, &wide("Bo", &[ThreeVThree], &["okw"]), 1000.0, 0);
        party(&mut q, "P", 10, FourVFour, &["soviet", "aef"], 1000.0, 0);
        q.enqueue(3, vs_ai("Cid", FourVFour, "soviet", 5), 1000.0, 0).unwrap();
        join(&mut q, 4, &AutomatchSearch { also_vs_ai: Some(5), ..wide("Dee", &[FourVFour], &["okw"]) }, 1000.0, 0);
        assert_eq!(
            q.pulse(),
            [count(OneVOne, 0, 0, 0), count(TwoVTwo, 0, 0, 0), count(ThreeVThree, 0, 1, 1), count(FourVFour, 2, 1, 1)]
        );
        assert_eq!(q.counts(), [(ThreeVThree, 2), (FourVFour, 4)].into());
        assert_eq!(q.status(1, 0).unwrap().queued, 2);
    }

    #[test]
    fn a_party_searches_in_several_queues_as_one() {
        let members = |modes: &[&[TeamSize]], armies: &[&str]| -> Vec<(u64, AutomatchRequest, f64)> {
            let all = modes.iter().zip(armies).enumerate();
            all.flat_map(|(i, (modes, army))| {
                let options = wide(&format!("P{i}"), modes, &[army]).options().unwrap();
                options.into_iter().map(move |r| (10 + i as u64, r, 1000.0))
            })
            .collect()
        };
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        let (both, small): (&[TeamSize], &[TeamSize]) = (&[TwoVTwo, ThreeVThree], &[TwoVTwo, OneVOne]);
        for (bad, why) in [
            (members(&[both, &[TwoVTwo]], &["soviet", "aef"]), "same queues"),
            (members(&[small, small], &["soviet", "aef"]), "do not fit"),
            (members(&[both, both], &["soviet", "okw"]), "one side"),
        ] {
            assert!(q.enqueue_party("P", bad, 0).unwrap_err().contains(why), "{why}");
            assert!(q.is_empty(), "all or none");
        }
        q.enqueue_party("P", members(&[both, both], &["soviet", "aef"]), 0).unwrap();
        assert_eq!((q.len(), q.search_status(11).unwrap().active_modes), (2, both.to_vec()));
        for conn in 1..=4 {
            q.enqueue(conn, req(&format!("s{conn}"), ThreeVThree, if conn < 4 { "okw" } else { "british" }, &[]), 1000.0, 1).unwrap();
        }
        let made = q.try_match(5);
        assert_eq!((made.len(), made[0].mode, sides(&made[0], "P")), (1, ThreeVThree, vec![0, 0]));
        assert!(q.is_empty(), "the party is out of 2v2 too");
        q.requeue(made[0].tickets.iter().filter(|t| t.party.is_some()).cloned().collect()).unwrap();
        assert_eq!(q.search_status(10).unwrap().active_modes, both);
        assert!(q.cancel(11) && q.is_empty(), "one member's cancel ends all of it");
    }

    /// A 2v2 party of two who play either side, `(Allied army, Axis army)` each.
    fn flexible_party(q: &mut AutomatchQueue, modes: &[TeamSize], armies: &[(&str, &str)], now: u64) {
        let members = armies.iter().enumerate().flat_map(|(i, (allied, axis))| {
            let options = wide(&format!("P{i}"), modes, &[allied, axis]).options().unwrap();
            options.into_iter().map(move |r| (10 + i as u64, r, 1000.0))
        });
        q.enqueue_party("P", members.collect(), now).unwrap();
    }

    #[test]
    fn a_party_on_both_sides_plays_whichever_pops_first() {
        for (foes, team, armies) in [("okw", 0, ["soviet", "aef"]), ("british", 1, ["german", "west_german"])] {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
            flexible_party(&mut q, &[TwoVTwo], &[("soviet", "german"), ("aef", "okw")], 0);
            assert_eq!((q.len(), q.waiting.len()), (2, 4), "two players, an entry each per side");
            let row = q.pulse().into_iter().find(|r| r.mode == TwoVTwo).unwrap();
            assert_eq!((row.allied, row.axis, row.flex), (0, 0, 2));
            assert!(q.try_match(1).is_empty(), "it never meets itself");
            q.enqueue(1, req("s1", TwoVTwo, foes, &[]), 1000.0, 1).unwrap();
            assert!(q.try_match(2).is_empty(), "nor is it split to fill the other team");
            q.enqueue(2, req("s2", TwoVTwo, foes, &[]), 1000.0, 2).unwrap();
            let made = q.try_match(3);
            assert_eq!(made.len(), 1);
            assert_eq!(sides(&made[0], "P"), [team, team]);
            let played: Vec<&str> = made[0].teams[team].iter().map(|p| p.faction.as_str()).collect();
            assert_eq!(played, armies, "everybody with their army of that side");
            assert!(q.is_empty(), "the search for the other side is over");
            assert_eq!(made[0].tickets.iter().filter(|t| t.party.is_some()).count(), 4);

            // The match falls through: the party is back on both sides.
            q.requeue(made[0].tickets.iter().filter(|t| t.party.is_some()).cloned().collect()).unwrap();
            assert_eq!(q.search_status(10).unwrap().active_factions.len(), 2);
            let others = if team == 0 { "soviet" } else { "german" };
            for conn in 3..=4 {
                q.enqueue(conn, req(&format!("s{conn}"), TwoVTwo, others, &[]), 1000.0, 4).unwrap();
            }
            assert_eq!(sides(&q.try_match(5)[0], "P"), [1 - team; 2]);
            assert!(q.is_empty());
        }
    }

    /// Only one match comes of it when both sides could pop in the same tick, or in two queues.
    #[test]
    fn a_party_on_both_sides_is_matched_once() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        flexible_party(&mut q, &[TwoVTwo, ThreeVThree], &[("soviet", "german"), ("aef", "okw")], 0);
        assert_eq!(q.waiting.len(), 8);
        for (conn, army) in [(1, "okw"), (2, "german"), (3, "soviet"), (4, "aef")] {
            q.enqueue(conn, req(&format!("s{conn}"), TwoVTwo, army, &[]), 1000.0, 1).unwrap();
        }
        let made = q.try_match(2);
        assert_eq!(made.iter().filter(|m| !sides(m, "P").is_empty()).count(), 1);
        assert_eq!((made.len(), q.len()), (1, 2), "the two left over have nobody to play");
        assert!(q.waiting.iter().all(|p| p.party.is_none()));
    }

    #[test]
    fn two_parties_on_both_sides_meet_and_one_member_ends_the_search() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        flexible_party(&mut q, &[TwoVTwo], &[("soviet", "german"), ("aef", "okw")], 0);
        assert!(q.cancel(11) && q.is_empty(), "both sides, both members");
        flexible_party(&mut q, &[TwoVTwo], &[("soviet", "german"), ("aef", "okw")], 0);
        let other = [(20, "british", "okw"), (21, "soviet", "german")].into_iter().flat_map(|(conn, allied, axis)| {
            let options = wide(&format!("Q{conn}"), &[TwoVTwo], &[allied, axis]).options().unwrap();
            options.into_iter().map(move |r| (conn, r, 1000.0))
        });
        q.enqueue_party("Q", other.collect(), 0).unwrap();
        let made = q.try_match(1);
        assert_eq!(made.len(), 1);
        let (p, other) = (sides(&made[0], "P"), sides(&made[0], "Q"));
        assert!(p[0] == p[1] && other[0] == other[1] && p[0] != other[0]);
        assert!(made[0].teams[0].iter().all(|x| x.allied) && made[0].teams[1].iter().all(|x| !x.allied));
        assert!(q.is_empty());
    }

    #[test]
    fn a_party_on_both_sides_needs_everybody_on_both() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        let mut members = Vec::new();
        for (conn, armies) in [(10, &["soviet", "german"][..]), (11, &["aef"][..])] {
            let options = wide(&format!("P{conn}"), &[TwoVTwo], armies).options().unwrap();
            members.extend(options.into_iter().map(|r| (conn, r, 1000.0)));
        }
        assert!(q.enqueue_party("P", members, 0).unwrap_err().contains("one side"));
        assert!(q.is_empty());
    }

    fn profile(name: &str, mode: TeamSize, faction: &str, version: &str) -> PartyProfile {
        PartyProfile {
            name: name.into(),
            mode,
            faction: faction.into(),
            client_version: version.into(),
            stats_hash: String::new(),
        }
    }

    #[test]
    fn players_of_one_name_search_side_by_side() {
        let with_key = |army: &str, key: &str| AutomatchRequest { pubkey_hex: Some(key.into()), ..req("Ann", OneVOne, army, &[]) };
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        q.enqueue(1, with_key("soviet", "ab"), 1000.0, 0).unwrap();
        q.enqueue(2, with_key("german", "cd"), 1000.0, 0).unwrap();
        assert_eq!(q.conns().len(), 2, "two players, two searches");
        let made = q.try_match(1).remove(0);
        assert!(made.players().all(|p| p.name == "Ann"), "they can even meet");
        q.requeue(made.tickets).unwrap();
        // The same player from another place still has one search.
        q.enqueue(3, with_key("soviet", "AB"), 1000.0, 0).unwrap();
        assert_eq!(q.conns().into_iter().collect::<BTreeSet<_>>(), [2, 3].into());
    }

    #[test]
    fn a_party_takes_two_players_of_one_name_and_tells_them_apart() {
        let key = |n: u8| format!("{n:02x}").repeat(32);
        let tag = |n: u8| poz2_version::format_tag("Ann", &key(n));
        let ann = profile("Ann", TeamSize::ThreeVThree, "soviet", "1");
        let mut book = PartyBook::new(3);
        let code = book.create(1, &ann, Some(&key(1))).unwrap();
        assert!(book.join(2, &code, &ann, None).is_err(), "nobody without a key");
        assert!(book.join(2, &code, &ann, Some(&key(1).to_uppercase())).is_err(), "nor the leader once more");
        book.join(2, &code, &ann, Some(&key(2))).unwrap();
        let names = |book: &PartyBook| -> Vec<String> {
            book.view_for(1).unwrap().members.into_iter().map(|m| m.name).collect()
        };
        assert_eq!(names(&book), [tag(1), tag(2)]);
        assert_eq!(book.view_for(1).unwrap().blocked, Some(format!("Waiting for {}.", tag(2))));
        book.set_ready(2, true).unwrap();
        let (_, tickets) = book.tickets(1, &[]).unwrap();
        assert!(tickets.iter().all(|(_, s)| s.request.name == "Ann"), "they play under their name");

        book.join(3, &code, &ann, Some(&key(3))).unwrap();
        let why = book.kick(1, "ann").unwrap_err();
        assert!(why.contains(&tag(2)) && why.contains(&tag(3)) && !why.contains(&tag(1)), "{why}");
        assert_eq!(book.kick(1, &format!(" {} ", tag(3).to_uppercase())), Ok(3));
        assert_eq!(book.kick(1, "Ann"), Ok(2), "the leader cannot mean themself");
        assert_eq!(names(&book), ["Ann"], "alone, no tag is needed");
    }

    #[test]
    fn a_party_book_keeps_an_army_for_each_side() {
        let mut book = PartyBook::new(3);
        let code = book.create(1, &profile("Ann", TeamSize::TwoVTwo, "soviet", "1"), None).unwrap();
        // They would be on different sides, but for the search on both.
        book.join(2, &code, &profile("Bob", TeamSize::TwoVTwo, "okw", "1"), None).unwrap();
        book.set_ready(2, true).unwrap();
        assert!(book.set_both_sides(2, true).is_err(), "only the leader");
        book.set_both_sides(1, true).unwrap();
        let view = book.view_for(2).unwrap();
        assert!(view.both_sides && !view.members[1].ready, "Bob agreed to something else");
        assert!(view.blocked.unwrap().contains("Ann has not picked an Axis army"));
        assert!(book.set_alt_faction(1, Some("aef"), &[]).is_err(), "the same side");
        assert!(book.set_alt_faction(1, Some("martians"), &[]).is_err());
        book.set_alt_faction(1, Some("Ostheer"), &[]).unwrap();
        assert!(book.view_for(1).unwrap().blocked.unwrap().contains("Bob has not picked an Allied army"));
        book.set_alt_faction(2, Some("USF"), &[]).unwrap();
        assert!(book.tickets(1, &[]).unwrap_err().contains("Waiting for Bob"));
        book.set_ready(2, true).unwrap();
        let (_, tickets) = book.tickets(1, &[]).unwrap();
        let armies: Vec<Vec<String>> = tickets.iter().map(|(_, s)| s.factions().unwrap()).collect();
        assert_eq!(armies, [["soviet", "german"], ["west_german", "aef"]], "the first choice first");

        // Another army for the other side is something else to agree to, and one that is on the
        // other side trades places.
        book.set_alt_faction(2, Some("british"), &[]).unwrap();
        assert!(!book.view_for(2).unwrap().members[1].ready);
        book.set_faction(2, "aef", &[]).unwrap();
        let bob = book.view_for(2).unwrap().members[1].clone();
        assert_eq!((bob.faction.as_str(), bob.alt_faction.as_deref()), ("aef", Some("west_german")));

        book.set_queued(&code, true, false);
        assert!(book.set_alt_faction(2, None, &[]).is_err() && book.set_both_sides(1, false).is_err());
        book.set_queued(&code, false, true);
        book.set_both_sides(1, false).unwrap();
        book.set_ready(2, true).unwrap();
        let (_, tickets) = book.tickets(1, &[]).unwrap();
        assert!(tickets.iter().all(|(_, s)| s.is_plain()), "one side: the armies kept aside do not count");
    }

    #[test]
    fn what_older_clients_say_of_a_party_still_reads() {
        let old = r#"{"code":"K7M2QX","mode":"TwoVTwo","members":[{"name":"Ann","faction":"soviet","ready":true}],"you":0,"queued":false}"#;
        let view: PartyView = serde_json::from_str(old).unwrap();
        assert!(!view.both_sides && view.members[0].alt_faction.is_none());
    }

    #[test]
    fn the_ai_steps_in_only_when_no_player_comes() {
        let fill = AutomatchConfig::default().vs_ai_fill_ms;
        let search = |name: &str| AutomatchSearch { also_vs_ai: Some(8), ..wide(name, &[OneVOne, TwoVTwo], &["soviet", "okw"]) };
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 1);
        join(&mut q, 1, &search("Ann"), 1000.0, 0);
        assert_eq!(q.search_status(1).unwrap().vs_ai, Some(8));
        assert!(q.try_match(fill - 1).is_empty(), "even a 1v1 waits for a player first");
        let made = q.try_match(fill);
        assert_eq!((made.len(), made[0].ai_difficulty, made[0].mode), (1, Some(8), OneVOne));
        assert!(q.is_empty(), "no longer looking for players");

        // At the same moment, a player goes before the AI, in any queue.
        join(&mut q, 1, &search("Ann"), 1000.0, 0);
        for (conn, army) in [(2, "aef"), (3, "okw"), (4, "okw")] {
            q.enqueue(conn, req(&format!("s{conn}"), TwoVTwo, army, &[]), 1000.0, 0).unwrap();
        }
        let made = q.try_match(fill);
        assert_eq!((made.len(), made[0].ai_difficulty, made[0].mode), (1, None, TwoVTwo));

        // Called off long after: back to every queue, and the AI waits its turn again.
        q.requeue(made[0].tickets.iter().filter(|t| t.conn == 1).cloned().collect()).unwrap();
        q.restart_ai_wait(1, 90_000);
        assert_eq!(q.search_status(1).unwrap().active_modes, [OneVOne, TwoVTwo]);
        assert!(q.try_match(90_000 + fill - 1).is_empty());
        assert!(q.launch_vs_ai(1));
        assert_eq!(q.try_match(90_001)[0].ai_difficulty, Some(8), "or at once, on request");

        // Whoever wants only the AI does not pull a player out of the search for players.
        q.enqueue(5, vs_ai("Eve", TwoVTwo, "soviet", 8), 1000.0, 0).unwrap();
        join(&mut q, 1, &search("Ann"), 1000.0, 5_000);
        assert_eq!(q.try_match(fill)[0].players().count(), 1);
    }

    #[test]
    fn a_party_forms_checks_ready_and_passes_on_its_lead() {
        let mut book = PartyBook::new(3);
        let code = book.create(1, &profile(" Ann ", TeamSize::TwoVTwo, "USF", "1"), None).unwrap();
        assert_eq!(normalize_party_code(&format!(" {}-{} ", &code[..3], code[3..].to_lowercase())), Some(code.clone()));
        assert!(book.create(1, &profile("Ann", TeamSize::TwoVTwo, "USF", "1"), None).is_err(), "one party each");
        assert!(book.create(9, &profile("Zed", TeamSize::OneVOne, "USF", "1"), None).is_err());
        assert!(book.join(2, "ZZZZZZ", &profile("Bob", TeamSize::TwoVTwo, "soviet", "1"), None).is_err());
        assert!(book.join(2, &code, &profile("ann", TeamSize::TwoVTwo, "soviet", "1"), None).is_err(), "without keys nothing tells them apart");
        assert!(book.join(2, &code, &profile("Bob", TeamSize::TwoVTwo, "soviet", "2"), None).is_err(), "one build");
        book.join(2, &code, &profile("Bob", TeamSize::TwoVTwo, "okw", "1"), None).unwrap();

        assert!(book.tickets(2, &[]).is_err(), "only the leader");
        assert!(book.tickets(1, &[]).unwrap_err().contains("different sides"));
        book.set_faction(2, "soviet", &[]).unwrap();
        assert!(book.tickets(1, &[]).unwrap_err().contains("Waiting for Bob"));
        book.set_ready(2, true).unwrap();
        let (_, tickets) = book.tickets(1, &["x".into()]).unwrap();
        assert_eq!(tickets.iter().map(|(c, s)| (*c, s.request.faction.as_str(), s.request.vetoes.len())).collect::<Vec<_>>(), [(1, "aef", 1), (2, "soviet", 0)]);
        book.set_queued(&code, true, false);
        assert!(book.join(3, &code, &profile("Cid", TeamSize::TwoVTwo, "soviet", "1"), None).is_err() && book.set_faction(1, "british", &[]).is_err());
        book.set_ready(2, false).unwrap();
        assert!(!book.view_for(1).unwrap().queued, "a member who is not ready stops the search");

        // A third and fourth friend need a bigger queue; a fifth finds no room.
        book.join(3, &code, &profile("Cid", TeamSize::TwoVTwo, "soviet", "1"), None).unwrap();
        assert_eq!(book.view_for(3).unwrap().mode, TeamSize::ThreeVThree);
        book.join(4, &code, &profile("Dee", TeamSize::TwoVTwo, "soviet", "1"), None).unwrap();
        assert!(book.join(5, &code, &profile("Eve", TeamSize::TwoVTwo, "soviet", "1"), None).is_err());
        assert!(book.set_mode(1, TeamSize::TwoVTwo).is_err());
        assert!(book.kick(2, "Cid").is_err());
        assert_eq!(book.kick(1, "cid"), Ok(3));

        book.set_queued(&code, false, true);
        assert!(!book.resume_search(&code, &[1, 2]), "somebody is new or gone");
        assert!(book.resume_search(&code, &[4, 2, 1]));
        let view = book.view_for(1).unwrap();
        assert!(view.queued && view.members.iter().all(|m| m.ready));
        book.set_queued(&code, false, true);

        assert_eq!(book.leave(1), Some(code.clone()));
        let view = book.view_for(2).unwrap();
        assert!(view.is_leader() && view.members.len() == 2);
        assert_eq!(book.disband(2), Ok(vec![2, 4]));
        assert_eq!(book.view_for(4), None);
        assert_eq!(book.leave(4), None);
    }

    fn codes(armies: &[&str]) -> Vec<String> {
        armies.iter().map(|a| a.to_string()).collect()
    }

    /// A 1v1 search for both sides with these pools, its first armies named the old way too.
    fn pooled(name: &str, allied: &[&str], axis: &[&str]) -> AutomatchSearch {
        let named: Vec<&str> = allied.iter().take(1).chain(axis.iter().take(1)).copied().collect();
        AutomatchSearch { allied_pool: codes(allied), axis_pool: codes(axis), ..wide(name, &[OneVOne], &named) }
    }

    #[test]
    fn issue113_what_a_pool_means() {
        let drawn = |army: &str, pool: &[&str]| side_pool(army, &codes(pool));
        // Names as players write them, each army once, in ladder order.
        assert_eq!(drawn("aef", &["UKF", "USF", "aef"]), ("aef".into(), codes(&["aef", "british"])));
        // Nothing to choose from: as if there were no pool.
        for pool in [&[][..], &["soviet"], &["martians"], &["german", "okw"], &["soviet", "german"]] {
            assert_eq!(drawn("soviet", pool), ("soviet".into(), Vec::new()), "{pool:?}");
        }
        // The pool has the last word about the army that speaks for it.
        assert_eq!(drawn("soviet", &["british"]), ("british".into(), Vec::new()));
        assert_eq!(drawn("soviet", &["british", "aef"]), ("aef".into(), codes(&["aef", "british"])));
        assert_eq!(drawn("martians", &["british", "aef"]), ("martians".into(), Vec::new()));

        // A pool opens no side by itself.
        let mut search = pooled("Ann", &["soviet", "british"], &["german", "okw"]);
        assert!(!search.is_plain());
        let sides = |s: &AutomatchSearch| -> Vec<(String, usize)> {
            s.options().unwrap().into_iter().map(|r| (r.faction, r.pool.len())).collect()
        };
        assert_eq!(sides(&search), [("soviet".into(), 2), ("german".into(), 2)]);
        search.side_factions.clear();
        assert_eq!(sides(&search), [("soviet".into(), 2)]);
    }

    /// The fields older builds do not know are left out when they say nothing, and the older ones
    /// always say enough to play.
    #[test]
    fn issue113_older_builds_read_a_pooled_search_and_theirs_still_reads() {
        #[derive(Deserialize)]
        struct OldSearch {
            #[serde(flatten)]
            request: AutomatchRequest,
            side_factions: Vec<String>,
        }
        let search = pooled("Ann", &["aef", "british"], &["west_german", "german"]);
        let wire = serde_json::to_string(&search).unwrap();
        let old: OldSearch = serde_json::from_str(&wire).unwrap();
        assert_eq!((old.request.faction.as_str(), old.side_factions), ("aef", codes(&["aef", "west_german"])));
        assert_eq!(serde_json::from_str::<AutomatchSearch>(&wire).unwrap(), search);

        let plain = serde_json::to_string(&wide("Ann", &[OneVOne], &["soviet"])).unwrap();
        let member = PartyMember { name: "Ann".into(), faction: "aef".into(), ready: false, alt_faction: None, pool: Vec::new(), alt_pool: Vec::new() };
        let member = serde_json::to_string(&member).unwrap();
        let options = serde_json::to_string(&SearchOptions::default()).unwrap();
        for text in [&plain, &member, &options] {
            assert!(!text.contains("pool") && !text.contains("brackets"), "{text}");
        }
        assert!(serde_json::from_str::<AutomatchSearch>(&plain).unwrap().allied_pool.is_empty());
        let old = r#"{"name":"Ann","faction":"aef","ready":true,"alt_faction":"german"}"#;
        assert!(serde_json::from_str::<PartyMember>(old).unwrap().pool.is_empty());
        let old = r#"{"mode_vetoes":[],"allow_spectators":true}"#;
        assert_eq!(serde_json::from_str::<SearchOptions>(old).unwrap(), SearchOptions::default());
    }

    #[test]
    fn issue113_every_army_of_a_pool_comes_up_as_often() {
        let all = pooled("Ann", &["soviet", "aef", "british"], &["german", "west_german"]);
        let mut seen: BTreeMap<String, u32> = BTreeMap::new();
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 5);
        for _ in 0..3_000 {
            join(&mut q, 1, &all, 1000.0, 0);
            join(&mut q, 2, &AutomatchSearch { request: req("Bob", OneVOne, "aef", &[]), ..all.clone() }, 1000.0, 0);
            let made = q.try_match(0).remove(0);
            for (team, allied) in [(0, true), (1, false)] {
                let p = &made.teams[team][0];
                assert!(p.allied == allied && faction_is_allied(&p.faction) == Some(allied), "{}", p.faction);
                assert!(p.pool.is_empty(), "one army is left");
                *seen.entry(p.faction.clone()).or_default() += 1;
            }
            assert!(made.tickets.iter().all(|t| t.pool.len() >= 2), "{:?}", made.tickets);
        }
        assert_eq!(seen.len(), 5, "{seen:?}");
        for (army, n) in seen {
            let wanted = if faction_is_allied(&army) == Some(true) { 850..1150 } else { 1350..1650 };
            assert!(wanted.contains(&n), "{army}: {n}");
        }
    }

    /// The same server seed gives the same armies, and two players do not share one draw.
    #[test]
    fn issue113_the_draw_follows_the_seed_of_the_match() {
        let armies = |seed: u64| {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), seed);
            let allied = AutomatchSearch { extra_modes: Vec::new(), ..pooled("x", &["soviet", "aef", "british"], &[]) };
            for conn in 0..4u64 {
                let request = AutomatchRequest { mode: TwoVTwo, vs_ai: true, ..req(&format!("p{conn}"), TwoVTwo, "soviet", &[]) };
                join(&mut q, conn, &AutomatchSearch { request, ..allied.clone() }, 1000.0, 0);
            }
            let made = q.try_match(0);
            made.iter().flat_map(|m| m.teams[0].iter().map(|p| p.faction.clone())).collect::<Vec<_>>()
        };
        assert_eq!(armies(11), armies(11));
        assert!((0..20).any(|seed| armies(seed)[0] != armies(seed)[1]));
    }

    /// The mean of the pool finds the opponents, the rating of the army drawn counts afterwards.
    #[test]
    fn issue113_a_pool_is_matched_by_its_mean() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 5);
        let mut option = pooled("Ann", &["soviet", "british"], &[]).options().unwrap().remove(0);
        option.pool[0].elo = Some(1000.0);
        option.pool[1].elo = Some(1400.0);
        q.enqueue(1, option, 1200.0, 0).unwrap();
        q.enqueue(2, req("Low", OneVOne, "german", &[]), 1000.0, 0).unwrap();
        assert!(q.try_match(0).is_empty(), "200 away from the mean");
        q.enqueue(3, req("Mid", OneVOne, "german", &[]), 1200.0, 0).unwrap();
        let made = q.try_match(0).remove(0);
        let ann = &made.teams[0][0];
        assert_eq!(made.teams[1][0].name, "Mid");
        assert_eq!(ann.elo, if ann.faction == "soviet" { 1000.0 } else { 1400.0 });
        assert_eq!(made.mean_elo(0), ann.elo);

        // Called off: the whole pool is back.
        q.requeue(made.tickets.iter().filter(|t| t.conn == 1).cloned().collect()).unwrap();
        assert_eq!(q.search_status(1).unwrap().active_factions, ["soviet", "british"]);
    }

    #[test]
    fn issue113_each_member_of_a_party_has_a_pool_of_their_own() {
        let mut book = PartyBook::new(4);
        let code = book.create(1, &profile("Ann", TwoVTwo, "soviet", "0.78.0"), None).unwrap();
        book.join(2, &code, &profile("Bob", TwoVTwo, "okw", "0.78.0"), None).unwrap();
        book.set_both_sides(1, true).unwrap();
        book.set_faction(1, "soviet", &codes(&["soviet", "british", "german"])).unwrap();
        book.set_alt_faction(1, Some("german"), &[]).unwrap();
        book.set_faction(2, "okw", &codes(&["okw", "german"])).unwrap();
        book.set_alt_faction(2, Some("aef"), &codes(&["soviet", "aef", "british"])).unwrap();
        book.set_ready(2, true).unwrap();
        // The same again changes nothing, another pool asks again.
        book.set_faction(2, "west_german", &codes(&["german", "west_german"])).unwrap();
        assert!(book.view_for(1).unwrap().members[1].ready);
        book.set_alt_faction(2, Some("aef"), &codes(&["aef", "british"])).unwrap();
        assert!(!book.view_for(1).unwrap().members[1].ready);
        book.set_ready(2, true).unwrap();
        let view = book.view_for(1).unwrap();
        assert_eq!(view.members[0].pool, ["soviet", "british"]);
        assert_eq!((view.members[1].pool.len(), view.members[1].alt_pool.len()), (2, 2));

        let (_, tickets) = book.tickets(1, &[]).unwrap();
        assert_eq!((&tickets[1].1.allied_pool, &tickets[1].1.axis_pool), (&codes(&["aef", "british"]), &codes(&["german", "west_german"])));
        let (mut anns, mut bobs, mut odd) = (BTreeSet::new(), BTreeSet::new(), 0);
        for seed in 0..40 {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), seed);
            let members = tickets.iter().flat_map(|(conn, s)| s.options().unwrap().into_iter().map(|r| (*conn, r, 1000.0)));
            q.enqueue_party(&code, members.collect(), 0).unwrap();
            party(&mut q, "Z", 10, TwoVTwo, &["german", "german"], 1000.0, 0);
            let made = q.try_match(0).remove(0);
            assert_eq!(sides(&made, &code), [0, 0]);
            let army = |conn: u64| made.players().find(|p| p.conn == conn).unwrap().faction.clone();
            odd += usize::from(army(1) != army(2));
            anns.insert(army(1));
            bobs.insert(army(2));
        }
        assert_eq!((anns, bobs), (BTreeSet::from(["soviet".into(), "british".into()]), BTreeSet::from(["aef".into(), "british".into()])));
        assert!(odd > 0);

        // Moving over to the other side takes the pools along.
        book.set_faction(2, "aef", &[]).unwrap();
        let bob = book.view_for(2).unwrap().members[1].clone();
        assert!((bob.faction.as_str(), bob.pool.len()) == ("aef", 0) && bob.alt_faction.as_deref() == Some("west_german") && bob.alt_pool.len() == 2);
    }

    /// Issue #116: a search against the AI for these brackets, and for `level` with older servers.
    fn bracketed(name: &str, mode: TeamSize, bits: u8, level: u8) -> AutomatchRequest {
        AutomatchRequest { ai_levels: AiBrackets::from(bits).into(), ..vs_ai(name, mode, "soviet", level) }
    }

    /// The same for any levels.
    fn ranked(name: &str, mode: TeamSize, levels: AiLevels) -> AutomatchRequest {
        AutomatchRequest { ai_levels: levels, ..vs_ai(name, mode, "soviet", levels.stand_in()) }
    }

    #[test]
    fn issue116_the_level_is_drawn_from_what_the_whole_team_would_take() {
        let mut q = AutomatchQueue::new(AutomatchConfig::default(), 2);
        let mut seen = BTreeSet::new();
        for _ in 0..300 {
            q.enqueue(1, bracketed("Ann", OneVOne, 0b1100, 13), 1000.0, 0).unwrap();
            seen.insert(q.try_match(0)[0].ai_difficulty.unwrap());
        }
        assert_eq!(seen, (11..=20).collect(), "every level of both brackets");

        // Ann takes 6 to 15, Bob 11 to 20, Cid from an older build only 12.
        for _ in 0..50 {
            q.enqueue(1, bracketed("Ann", ThreeVThree, 0b0110, 8), 1000.0, 0).unwrap();
            q.enqueue(2, bracketed("Bob", ThreeVThree, 0b1100, 13), 1000.0, 1).unwrap();
            q.enqueue(4, vs_ai("Low", ThreeVThree, "soviet", 3), 1000.0, 2).unwrap();
            assert!(q.try_match(3).is_empty());
            q.enqueue(3, vs_ai("Cid", ThreeVThree, "soviet", 12), 1000.0, 3).unwrap();
            let made = q.try_match(4).remove(0);
            assert_eq!((made.teams[0].len(), made.ai_difficulty), (3, Some(12)));
        }
        // Nothing in common: everybody waits for somebody else.
        q = AutomatchQueue::new(AutomatchConfig::default(), 2);
        q.enqueue(1, bracketed("Ann", TwoVTwo, 0b0001, 3), 1000.0, 0).unwrap();
        q.enqueue(2, bracketed("Bob", TwoVTwo, 0b0010, 8), 1000.0, 0).unwrap();
        assert!(q.try_match(0).is_empty());
        assert_eq!(q.search_status(1).unwrap().ai_brackets, AiBrackets::from(1));
    }

    #[test]
    fn issue116_a_rank_by_itself_is_the_rank_that_is_fought() {
        let drawn = |levels: AiLevels| -> BTreeSet<u8> {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), 7);
            let mut once = || {
                q.enqueue(1, ranked("Ann", OneVOne, levels), 1000.0, 0).unwrap();
                q.try_match(0)[0].ai_difficulty.unwrap()
            };
            (0..300).map(|_| once()).collect()
        };
        assert_eq!(drawn(AiLevels::only(20)), BTreeSet::from([20]));
        assert_eq!(drawn(AiLevels::span(18, 20)), (18..=20).collect());
        assert_eq!(drawn(AiLevels::bracket(0).with(AiLevels::only(20))), BTreeSet::from([1, 2, 3, 4, 5, 20]));

        // Somebody who takes 18 to 20 plays rank 20 with whoever wants that one, and nobody below.
        for _ in 0..50 {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), 2);
            q.enqueue(1, ranked("Ann", ThreeVThree, AiLevels::span(18, 20)), 1000.0, 0).unwrap();
            q.enqueue(2, ranked("Low", ThreeVThree, AiLevels::span(16, 17)), 1000.0, 1).unwrap();
            q.enqueue(3, ranked("Bob", ThreeVThree, AiLevels::only(20)), 1000.0, 2).unwrap();
            assert!(q.try_match(3).is_empty());
            q.enqueue(4, bracketed("Cid", ThreeVThree, 0b1000, 18), 1000.0, 3).unwrap();
            let made = q.try_match(4).remove(0);
            let names: BTreeSet<&str> = made.teams[0].iter().map(|p| p.name.as_str()).collect();
            assert_eq!((names, made.ai_difficulty), (BTreeSet::from(["Ann", "Bob", "Cid"]), Some(20)));
        }
    }

    /// What v0.99.2 knew of a search and of what the server says about it.
    #[derive(Debug, Serialize, Deserialize)]
    struct Options0992 {
        #[serde(default)]
        mode_vetoes: Vec<(TeamSize, Vec<String>)>,
        #[serde(default = "default_true")]
        allow_spectators: bool,
        #[serde(default, skip_serializing_if = "AiBrackets::is_empty")]
        ai_brackets: AiBrackets,
    }

    #[test]
    fn issue116_older_builds_and_this_one_read_each_others_ranks() {
        let asked = |levels: AiLevels| SearchOptions::default().with_ai_levels(levels);
        let old = |options: &SearchOptions| -> Options0992 {
            serde_json::from_str(&serde_json::to_string(options).unwrap()).unwrap()
        };
        // To an old server: whole brackets where there are some, else the one level beside them.
        for (levels, brackets, level) in [
            (AiLevels::only(20), 0, 20),
            (AiLevels::span(18, 20), 0, 19),
            (AiLevels::bracket(0).with(AiLevels::span(18, 20)), 0b0001, 4),
            (AiLevels::span(11, 20), 0b1100, 15),
        ] {
            let options = asked(levels);
            assert_eq!((old(&options).ai_brackets, levels.stand_in()), (AiBrackets::from(brackets), level), "{levels:?}");
            let back: SearchOptions = serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
            assert_eq!((back.ai_levels(), &back), (levels, &options));
        }
        // From an old client: its brackets, or the level of its request.
        let text = r#"{"mode_vetoes":[],"allow_spectators":true,"ai_brackets":12}"#;
        let options: SearchOptions = serde_json::from_str(text).unwrap();
        assert_eq!(options.ai_levels(), AiLevels::span(11, 20));
        let search = AutomatchSearch::from(vs_ai("Ann", OneVOne, "soviet", 17));
        for (options, levels) in [(options, AiLevels::span(11, 20)), (SearchOptions::default(), AiLevels::only(17))] {
            let mut q = AutomatchQueue::new(AutomatchConfig::default(), 2);
            let option = search.options_with(&options).unwrap().remove(0);
            q.enqueue(1, option, 1000.0, 0).unwrap();
            let status = q.search_status(1).unwrap();
            assert_eq!((status.ai_levels(), status.vs_ai), (levels, Some(17)));
        }
        // Bits of levels there are not say nothing, and the brackets count.
        let odd: SearchOptions = serde_json::from_str(r#"{"ai_brackets":1,"ai_level_mask":1048576}"#).unwrap();
        assert_eq!(odd.ai_levels(), AiLevels::bracket(0));
        assert!(!serde_json::to_string(&SearchOptions::default()).unwrap().contains("mask"));

        // An old server's word on the search: brackets, one level, or no AI at all.
        let said = |text: &str| serde_json::from_str::<SearchStatus>(text).unwrap().ai_levels();
        assert_eq!(said(r#"{"vs_ai":13,"ai_brackets":12}"#), AiLevels::span(11, 20));
        assert_eq!(said(r#"{"vs_ai":20}"#), AiLevels::only(20));
        assert!(said("{}").is_empty());
    }

    #[test]
    fn issue116_the_brackets_reach_only_the_search_against_the_ai() {
        let search = AutomatchSearch { also_vs_ai: Some(8), ..wide("Ann", &[OneVOne], &["soviet"]) };
        let extra = SearchOptions::default().with_ai_levels(AiLevels::bracket(1));
        let options = search.options_with(&extra).unwrap();
        let mut q = AutomatchQueue::new(AutomatchConfig { vs_ai_fill_ms: 1_000, ..Default::default() }, 3);
        q.enqueue_options(1, options.into_iter().map(|r| (r, 1000.0)).collect(), 0).unwrap();
        let for_players: Vec<_> = q.waiting.iter().map(|p| (p.ai_difficulty.is_some(), p.ai_levels.is_empty())).collect();
        assert_eq!(for_players, [(false, true), (true, false)]);
        assert!((6..=10).contains(&q.try_match(1_000)[0].ai_difficulty.unwrap()));
    }
}
