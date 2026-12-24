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
//! The matchmaker ([`crate::matchmaker`]) owns the sockets and the clock; this core only
//! takes `now_ms` and connection ids, so every rule is unit-testable without timing races.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::draft::{MAX_VETOES_PER_PLAYER, TeamSize, ranked_map_pool, splitmix64};
use crate::ladder::{faction_is_allied, normalize_faction};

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
}

impl Default for AutomatchConfig {
    fn default() -> Self {
        Self {
            base_range: 150.0,
            widen_per_sec: 10.0,
            max_range: 800.0,
            mirror_after_ms: None,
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
    /// Team 0 (Allies in a regular match) and team 1 (Axis).
    pub teams: [Vec<QueuedPlayer>; 2],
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

    pub fn mean_elo(&self, team: usize) -> f64 {
        mean(self.teams[team].iter().map(|p| p.elo))
    }
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0usize), |(s, n), v| (s + v, n + 1));
    if n == 0 { 0.0 } else { sum / n as f64 }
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

    /// Players waiting per queue.
    pub fn counts(&self) -> BTreeMap<TeamSize, u32> {
        let mut out = BTreeMap::new();
        for p in &self.waiting {
            *out.entry(p.mode).or_insert(0) += 1;
        }
        out
    }

    /// Join (or re-join with new choices). `elo` is the player's ladder Elo for that army
    /// and queue. Unknown armies, too many strikes or maps outside the pool are refused.
    pub fn enqueue(&mut self, conn: u64, req: AutomatchRequest, elo: f64, now_ms: u64) -> Result<QueueStatus, String> {
        let name: String = req.name.trim().chars().take(32).collect();
        if name.is_empty() {
            return Err("pick a player name before queueing".into());
        }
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
        // One ticket per connection and per name.
        self.waiting
            .retain(|p| p.conn != conn && !p.name.eq_ignore_ascii_case(&name));
        self.waiting.push(QueuedPlayer {
            conn,
            name,
            mode: req.mode,
            faction,
            allied,
            vetoes,
            elo,
            since_ms: now_ms,
            client_version: req.client_version,
        });
        self.status(conn, now_ms).ok_or_else(|| "queue error".into())
    }

    /// Leave the queue. `true` if the connection was waiting.
    pub fn cancel(&mut self, conn: u64) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|p| p.conn != conn);
        before != self.waiting.len()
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
        let mut same: Vec<&QueuedPlayer> = self.waiting.iter().filter(|p| p.mode == me.mode).collect();
        same.sort_by_key(|p| (p.since_ms, p.conn));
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
            while let Some(pairing) = self.match_one(mode, now_ms) {
                let gone: Vec<u64> = pairing.teams.iter().flatten().map(|p| p.conn).collect();
                self.waiting.retain(|p| !gone.contains(&p.conn));
                out.push(pairing);
            }
        }
        out
    }

    fn match_one(&mut self, mode: TeamSize, now_ms: u64) -> Option<AutomatchPairing> {
        let n = mode.per_team();
        let mut queue: Vec<QueuedPlayer> = self.waiting.iter().filter(|p| p.mode == mode).cloned().collect();
        if queue.len() < 2 * n {
            return None;
        }
        queue.sort_by_key(|p| (p.since_ms, p.conn));
        for anchor in &queue {
            let waited = now_ms.saturating_sub(anchor.since_ms);
            let range = self.search_range(waited);
            let near = |p: &&QueuedPlayer| {
                p.conn != anchor.conn
                    && poz2_version::builds_match(&p.client_version, &anchor.client_version)
                    && (p.elo - anchor.elo).abs() <= range
            };
            let by_closeness = |mut v: Vec<QueuedPlayer>| {
                v.sort_by(|a, b| {
                    (a.elo - anchor.elo)
                        .abs()
                        .total_cmp(&(b.elo - anchor.elo).abs())
                        .then(a.since_ms.cmp(&b.since_ms))
                });
                v
            };
            // Regular: Allies against Axis.
            let mates = by_closeness(queue.iter().filter(near).filter(|p| p.allied == anchor.allied).cloned().collect());
            let foes = by_closeness(queue.iter().filter(near).filter(|p| p.allied != anchor.allied).cloned().collect());
            if mates.len() >= n - 1 && foes.len() >= n {
                let mut own = vec![anchor.clone()];
                own.extend(mates.into_iter().take(n - 1));
                let other: Vec<QueuedPlayer> = foes.into_iter().take(n).collect();
                if (mean(own.iter().map(|p| p.elo)) - mean(other.iter().map(|p| p.elo))).abs() <= range {
                    let teams = if anchor.allied { [own, other] } else { [other, own] };
                    return Some(self.finish_pairing(mode, teams));
                }
            }
            // Mirror fallback for long waits, when the server allows it.
            if self.cfg.mirror_after_ms.is_some_and(|after| waited >= after) {
                let mut pick = vec![anchor.clone()];
                pick.extend(by_closeness(queue.iter().filter(near).cloned().collect()).into_iter().take(2 * n - 1));
                if pick.len() == 2 * n {
                    pick.sort_by(|a, b| b.elo.total_cmp(&a.elo));
                    let mut teams: [Vec<QueuedPlayer>; 2] = [Vec::new(), Vec::new()];
                    // Snake split (A B B A ...) keeps the means close.
                    for (i, p) in pick.into_iter().enumerate() {
                        let team = if (i / 2) % 2 == 0 { i % 2 } else { 1 - i % 2 };
                        teams[team].push(p);
                    }
                    let allied = |t: &Vec<QueuedPlayer>| t.iter().filter(|p| p.allied).count();
                    if allied(&teams[1]) > allied(&teams[0]) {
                        teams.swap(0, 1);
                    }
                    return Some(self.finish_pairing(mode, teams));
                }
            }
        }
        None
    }

    fn finish_pairing(&mut self, mode: TeamSize, teams: [Vec<QueuedPlayer>; 2]) -> AutomatchPairing {
        self.rng = splitmix64(self.rng);
        let seed = self.rng;
        let vetoes: Vec<&String> = teams.iter().flatten().flat_map(|p| p.vetoes.iter()).collect();
        let map = pick_unvetoed_map(mode, &vetoes, seed);
        AutomatchPairing { mode, map, seed, teams }
    }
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
}
