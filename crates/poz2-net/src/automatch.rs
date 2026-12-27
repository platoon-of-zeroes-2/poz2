//! Milestone 78 (BUG-442): the CoH2-style automatch queue, IO-free.
//!
//! A player picks a queue (1v1 to 4v4), an army and up to [`MAX_VETOES_PER_PLAYER`] maps of
//! that queue's ranked pool to strike, then waits. [`AutomatchQueue::try_match`] pairs the
//! longest-waiting player first: teammates on the same side and opponents on the other side
//! whose ladder Elo lies within a search range that starts at
//! [`AutomatchConfig::base_range`] and widens the longer the anchor waits. Teams are always
//! Allies against Axis unless the server opts into a mirror fallback for players who have
//! waited [`AutomatchConfig::mirror_after_ms`]. The map is drawn from the queue's pool
//! without any map a matched player struck (if every map is struck, the least-struck one).
//!
//! Friends queue as a party ([`PartyBook`]): two to four players who found each other with a
//! short code. The queue only ever places a party as a whole, so its players are always on one
//! team, and players who queued alone fill the places it leaves. A party plays a little better
//! than the mean of its ratings, so it is matched as if it had
//! [`AutomatchConfig::party_bonus`] more Elo per friend; the ladder itself knows nothing of
//! that.
//!
//! A search against the AI ([`AutomatchRequest::vs_ai`]) never meets the others: players of one
//! side who want the same level play together, and once their team is full, or the first of them
//! has waited [`AutomatchConfig::vs_ai_fill_ms`], the AI takes every place left.
//!
//! Players whose match was called off by somebody else come back to the front
//! ([`AutomatchQueue::requeue`]).
//!
//! The matchmaker ([`crate::matchmaker`]) owns the sockets and the clock; this core only
//! takes `now_ms` and connection ids, so every rule is unit-testable without timing races.

use std::collections::BTreeMap;

use poz2_sim::AiLevel;
use serde::{Deserialize, Serialize};

use crate::draft::{MAX_VETOES_PER_PLAYER, TeamSize, ranked_map_pool, splitmix64};
use crate::ladder::{faction_is_allied, normalize_faction};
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
        }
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
    /// How long a team against the AI waits for more players.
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

/// A player waiting in a queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedPlayer {
    pub conn: u64,
    pub name: String,
    pub mode: TeamSize,
    /// Normalized ladder faction code.
    pub faction: String,
    pub allied: bool,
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
    /// Searching for a match against the AI of this level.
    #[serde(default)]
    pub ai_difficulty: Option<u8>,
    /// Do not wait for more players against the AI.
    #[serde(default)]
    pub launch_now: bool,
    /// See [`AutomatchConfig::priority_boost_ms`].
    #[serde(default)]
    pub priority_ms: u64,
}

impl QueuedPlayer {
    /// Whose turn it is: the lowest first.
    fn turn(&self) -> (i64, u64) {
        (self.since_ms as i64 - self.priority_ms as i64, self.conn)
    }

    /// Whether the two can share a match: the same build and the same stats.
    fn plays_like(&self, other: &QueuedPlayer) -> bool {
        poz2_version::builds_match(&self.client_version, &other.client_version) && self.stats_hash == other.stats_hash
    }
}

/// Where a waiting player stands.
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

/// Two teams the queue put together.
#[derive(Debug, Clone, PartialEq)]
pub struct AutomatchPairing {
    pub mode: TeamSize,
    pub map: String,
    pub seed: u64,
    /// Team 0 (Allies in a regular match) and team 1 (Axis). Against the AI the players are
    /// team 0, whichever side they fight on, and team 1 is empty.
    pub teams: [Vec<QueuedPlayer>; 2],
    /// The level of the AI that takes every place left.
    pub ai_difficulty: Option<u8>,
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
        self.waiting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Players waiting per queue for other players.
    pub fn counts(&self) -> BTreeMap<TeamSize, u32> {
        let mut out = BTreeMap::new();
        for p in self.waiting.iter().filter(|p| p.ai_difficulty.is_none()) {
            *out.entry(p.mode).or_insert(0) += 1;
        }
        out
    }

    /// Join (or re-join with new choices). `elo` is the player's ladder Elo for that army
    /// and queue. Unknown armies, too many strikes or maps outside the pool are refused.
    pub fn enqueue(&mut self, conn: u64, req: AutomatchRequest, elo: f64, now_ms: u64) -> Result<QueueStatus, String> {
        let ticket = self.ticket(conn, req, elo, now_ms, None)?;
        // One ticket per connection and per name.
        self.cancel(conn);
        self.drop_name(&ticket.name)?;
        self.waiting.push(ticket);
        self.status(conn, now_ms).ok_or_else(|| "queue error".into())
    }

    /// Queue a whole party, `(connection, request, ladder Elo)` per member. Either all of
    /// them get in or none.
    pub fn enqueue_party(
        &mut self,
        code: &str,
        members: Vec<(u64, AutomatchRequest, f64)>,
        now_ms: u64,
    ) -> Result<(), String> {
        let tickets = members
            .into_iter()
            .map(|(conn, req, elo)| self.ticket(conn, req, elo, now_ms, Some(code.to_string())))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(first) = tickets.first() else {
            return Err("the party is empty".into());
        };
        if tickets.len() > first.mode.per_team() {
            return Err(format!("{} players do not fit into one {} team", tickets.len(), first.mode.label()));
        }
        if tickets.iter().any(|t| t.mode != first.mode || t.allied != first.allied) {
            return Err("a party fights on one side: all Allies or all Axis".into());
        }
        if tickets.iter().any(|t| !t.plays_like(first)) {
            return Err("the party's players run different POZ2 builds or unit stats".into());
        }
        for ticket in &tickets {
            self.cancel(ticket.conn);
        }
        for ticket in &tickets {
            self.drop_name(&ticket.name)?;
        }
        self.waiting.extend(tickets);
        Ok(())
    }

    /// Put players back whose match was called off through no fault of theirs, all of `tickets`
    /// or none. They keep the time they waited and come first.
    pub fn requeue(&mut self, mut tickets: Vec<QueuedPlayer>) -> Result<(), String> {
        for ticket in &tickets {
            if self.is_queued(ticket.conn) {
                return Err("searching again already".into());
            }
            if self.waiting.iter().any(|p| p.name.eq_ignore_ascii_case(&ticket.name)) {
                return Err(format!("somebody called {} is waiting already", ticket.name));
            }
        }
        for ticket in &mut tickets {
            ticket.priority_ms = self.cfg.priority_boost_ms;
        }
        self.waiting.extend(tickets);
        Ok(())
    }

    /// Move `conn`, and the party it queued with, to the front.
    pub fn prioritize(&mut self, conn: u64) {
        let boost = self.cfg.priority_boost_ms;
        self.with_group(conn, |p| p.priority_ms = boost);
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

    /// Withdraw the ticket of whoever queued alone as `name`. A stranger who picks the name of
    /// a waiting party's member does not take the party out of the queue.
    fn drop_name(&mut self, name: &str) -> Result<(), String> {
        let same = |p: &QueuedPlayer| p.name.eq_ignore_ascii_case(name);
        if self.waiting.iter().any(|p| same(p) && p.party.is_some()) {
            return Err(format!("somebody called {name} is waiting with a party already"));
        }
        self.waiting.retain(|p| !same(p));
        Ok(())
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
        let pool = ranked_map_pool(req.mode);
        let mut vetoes: Vec<String> = Vec::new();
        for v in req.vetoes {
            let v = v.trim().to_ascii_lowercase();
            if !pool.contains(&v) {
                return Err(format!("{v} is not in the {} map pool", req.mode.label()));
            }
            if !vetoes.contains(&v) {
                vetoes.push(v);
            }
        }
        if vetoes.len() > MAX_VETOES_PER_PLAYER {
            return Err(format!("at most {MAX_VETOES_PER_PLAYER} map vetoes"));
        }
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
            ai_difficulty: req.vs_ai.then(|| AiLevel::new(req.ai_difficulty).get()),
            launch_now: false,
            priority_ms: 0,
        })
    }

    /// Leave the queue, with the whole party if the player queued with one. `true` if the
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
        self.waiting.iter().map(|p| p.conn).collect()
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

    /// Form every match the queues allow now, oldest waiting players first.
    pub fn try_match(&mut self, now_ms: u64) -> Vec<AutomatchPairing> {
        let mut out = Vec::new();
        for mode in TeamSize::AUTOMATCH {
            while let Some(pairing) = self.match_one(mode, now_ms).or_else(|| self.match_vs_ai(mode, now_ms)) {
                let gone: Vec<u64> = pairing.teams.iter().flatten().map(|p| p.conn).collect();
                self.waiting.retain(|p| !gone.contains(&p.conn));
                out.push(pairing);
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
            if let Some(mut own) = closest_fit(&mates, free, anchor.elo)
                && let Some(other) = closest_fit(&foes, n, anchor.elo)
            {
                own.insert(0, anchor);
                if (team_elo(&own) - team_elo(&other)).abs() <= range {
                    let (own, other) = (players_of(&own), players_of(&other));
                    let teams = if allied { [own, other] } else { [other, own] };
                    return Some(self.finish_pairing(mode, teams));
                }
            }
            // Mirror fallback for long waits, when the server allows it.
            if self.cfg.mirror_after_ms.is_some_and(|after| waited >= after)
                && let Some(teams) = mirror_teams(anchor, &near, n, range)
            {
                return Some(self.finish_pairing(mode, teams));
            }
        }
        None
    }

    /// A team that is ready to meet the AI: full, or done waiting.
    fn match_vs_ai(&mut self, mode: TeamSize, now_ms: u64) -> Option<AutomatchPairing> {
        let mut queue: Vec<QueuedPlayer> =
            self.waiting.iter().filter(|p| p.mode == mode && p.ai_difficulty.is_some()).cloned().collect();
        queue.sort_by_key(QueuedPlayer::turn);
        let groups = self.groups(queue);
        let team = groups.iter().enumerate().find_map(|(at, anchor)| {
            let first = anchor.first();
            let mut team = anchor.players.clone();
            for group in groups.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, g)| g) {
                let other = group.first();
                if other.ai_difficulty == first.ai_difficulty
                    && other.allied == first.allied
                    && other.plays_like(first)
                    && team.len() + group.players.len() <= mode.per_team()
                {
                    team.extend(group.players.iter().cloned());
                }
            }
            let done_waiting = first.launch_now || now_ms.saturating_sub(first.since_ms) >= self.cfg.vs_ai_fill_ms;
            (team.len() == mode.per_team() || done_waiting).then_some(team)
        })?;
        let ai_difficulty = team[0].ai_difficulty;
        let pairing = self.finish_pairing(mode, [team, Vec::new()]);
        Some(AutomatchPairing { ai_difficulty, ..pairing })
    }

    /// `queue` (longest wait first) as the groups that must stay together.
    fn groups(&self, queue: Vec<QueuedPlayer>) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for p in queue {
            match groups.iter_mut().find(|g| p.party.is_some() && g.first().party == p.party) {
                Some(group) => group.players.push(p),
                None => groups.push(Group { players: vec![p], elo: 0.0 }),
            }
        }
        for group in &mut groups {
            group.elo =
                mean(group.players.iter().map(|p| p.elo)) + self.cfg.party_bonus * (group.players.len() - 1) as f64;
        }
        groups
    }

    fn finish_pairing(&mut self, mode: TeamSize, teams: [Vec<QueuedPlayer>; 2]) -> AutomatchPairing {
        self.rng = splitmix64(self.rng);
        let seed = self.rng;
        let vetoes: Vec<&String> = teams.iter().flatten().flat_map(|p| p.vetoes.iter()).collect();
        let map = pick_unvetoed_map(mode, &vetoes, seed);
        AutomatchPairing { mode, map, seed, teams, ai_difficulty: None }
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
}

impl PartyView {
    pub fn is_leader(&self) -> bool {
        self.you == 0
    }
}

#[derive(Debug, Clone)]
struct Member {
    conn: u64,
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
}

impl Party {
    /// What keeps the party from queueing. The leader is ready by asking.
    fn blocked(&self) -> Option<String> {
        if self.members.len() < 2 {
            return Some("Invite a friend with the party code.".into());
        }
        if self.members.len() > self.mode.per_team() {
            return Some(format!("The party is too big for {}.", self.mode.label()));
        }
        let allied = |m: &Member| faction_is_allied(&m.seen.faction);
        if let Some(odd) = self.members[1..].iter().find(|m| allied(m) != allied(&self.members[0])) {
            return Some(format!(
                "{} and {} are on different sides. Pick all Allies or all Axis.",
                self.members[0].seen.name, odd.seen.name
            ));
        }
        let waiting: Vec<&str> =
            self.members[1..].iter().filter(|m| !m.seen.ready).map(|m| m.seen.name.as_str()).collect();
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

    pub fn view_for(&self, conn: u64) -> Option<PartyView> {
        self.parties.iter().find_map(|(code, party)| {
            let you = party.members.iter().position(|m| m.conn == conn)?;
            Some(PartyView {
                code: code.clone(),
                mode: party.mode,
                members: party.members.iter().map(|m| m.seen.clone()).collect(),
                you,
                queued: party.queued,
                blocked: party.blocked(),
            })
        })
    }

    /// Open a party and return its code.
    pub fn create(
        &mut self,
        conn: u64,
        name: &str,
        mode: TeamSize,
        faction: &str,
        client_version: &str,
        stats_hash: &str,
    ) -> Result<String, String> {
        if self.code_of(conn).is_some() {
            return Err("leave your party first".into());
        }
        if mode.per_team() < 2 {
            return Err("a party plays 2v2, 3v3 or 4v4".into());
        }
        let leader = member(conn, name, faction, client_version, stats_hash)?;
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
        self.parties.insert(code.clone(), Party { mode, members: vec![leader], queued: false });
        Ok(code)
    }

    /// Join the party `code` stands for. It moves to a bigger queue when it needs the room.
    pub fn join(
        &mut self,
        conn: u64,
        code: &str,
        name: &str,
        faction: &str,
        client_version: &str,
        stats_hash: &str,
    ) -> Result<String, String> {
        if self.code_of(conn).is_some() {
            return Err("leave your party first".into());
        }
        let newcomer = member(conn, name, faction, client_version, stats_hash)?;
        let code = normalize_party_code(code).ok_or("that is not a party code")?;
        let party = self.parties.get_mut(&code).ok_or("no party has that code; ask for a new one")?;
        if party.queued {
            return Err("that party is in the queue; ask its leader to stop searching".into());
        }
        if party.members.len() >= MAX_PARTY {
            return Err("that party is full".into());
        }
        if party.members.iter().any(|m| m.seen.name.eq_ignore_ascii_case(&newcomer.seen.name)) {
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

    /// Leader: send a member away. Returns their connection.
    pub fn kick(&mut self, conn: u64, name: &str) -> Result<u64, String> {
        let (_, party) = self.led_by(conn)?;
        let gone = party.members[1..]
            .iter()
            .find(|m| m.seen.name.eq_ignore_ascii_case(name.trim()))
            .map(|m| m.conn)
            .ok_or("nobody by that name is in the party")?;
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

    /// Pick the sender's army. The ready check starts over for them.
    pub fn set_faction(&mut self, conn: u64, faction: &str) -> Result<(), String> {
        let faction = normalize_faction(faction).ok_or_else(|| format!("unknown army '{faction}'"))?;
        let (party, me) = self.member_mut(conn)?;
        if party.queued {
            return Err(IN_QUEUE.into());
        }
        let me = &mut party.members[me].seen;
        me.ready &= me.faction == faction;
        me.faction = faction;
        Ok(())
    }

    /// Answer the ready check. Taking it back stops the search.
    pub fn set_ready(&mut self, conn: u64, ready: bool) -> Result<(), String> {
        let (party, me) = self.member_mut(conn)?;
        party.members[me].seen.ready = ready;
        party.queued &= ready;
        Ok(())
    }

    /// Leader: what [`AutomatchQueue::enqueue_party`] needs, without the ratings. The map
    /// vetoes are the leader's.
    pub fn tickets(&mut self, conn: u64, vetoes: &[String]) -> Result<(String, Vec<(u64, AutomatchRequest)>), String> {
        let (code, party) = self.led_by(conn)?;
        if party.queued {
            return Err(IN_QUEUE.into());
        }
        if let Some(why) = party.blocked() {
            return Err(why);
        }
        let mode = party.mode;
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
            (m.conn, request)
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

fn member(conn: u64, name: &str, faction: &str, client_version: &str, stats_hash: &str) -> Result<Member, String> {
    Ok(Member {
        conn,
        client_version: client_version.to_string(),
        stats_hash: clean_hash(stats_hash),
        seen: PartyMember {
            name: player_name(name)?,
            faction: normalize_faction(faction).ok_or_else(|| format!("unknown army '{faction}'"))?,
            ready: false,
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

    #[test]
    fn a_party_forms_checks_ready_and_passes_on_its_lead() {
        let mut book = PartyBook::new(3);
        let code = book.create(1, " Ann ", TeamSize::TwoVTwo, "USF", "1", "").unwrap();
        assert_eq!(normalize_party_code(&format!(" {}-{} ", &code[..3], code[3..].to_lowercase())), Some(code.clone()));
        assert!(book.create(1, "Ann", TeamSize::TwoVTwo, "USF", "1", "").is_err(), "one party each");
        assert!(book.create(9, "Zed", TeamSize::OneVOne, "USF", "1", "").is_err());
        assert!(book.join(2, "ZZZZZZ", "Bob", "soviet", "1", "").is_err());
        assert!(book.join(2, &code, "ann", "soviet", "1", "").is_err(), "names are unique");
        assert!(book.join(2, &code, "Bob", "soviet", "2", "").is_err(), "one build");
        book.join(2, &code, "Bob", "okw", "1", "").unwrap();

        assert!(book.tickets(2, &[]).is_err(), "only the leader");
        assert!(book.tickets(1, &[]).unwrap_err().contains("different sides"));
        book.set_faction(2, "soviet").unwrap();
        assert!(book.tickets(1, &[]).unwrap_err().contains("Waiting for Bob"));
        book.set_ready(2, true).unwrap();
        let (_, tickets) = book.tickets(1, &["x".into()]).unwrap();
        assert_eq!(tickets.iter().map(|(c, r)| (*c, r.faction.as_str(), r.vetoes.len())).collect::<Vec<_>>(), [(1, "aef", 1), (2, "soviet", 0)]);
        book.set_queued(&code, true, false);
        assert!(book.join(3, &code, "Cid", "soviet", "1", "").is_err() && book.set_faction(1, "british").is_err());
        book.set_ready(2, false).unwrap();
        assert!(!book.view_for(1).unwrap().queued, "a member who is not ready stops the search");

        // A third and fourth friend need a bigger queue; a fifth finds no room.
        book.join(3, &code, "Cid", "soviet", "1", "").unwrap();
        assert_eq!(book.view_for(3).unwrap().mode, TeamSize::ThreeVThree);
        book.join(4, &code, "Dee", "soviet", "1", "").unwrap();
        assert!(book.join(5, &code, "Eve", "soviet", "1", "").is_err());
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
}
