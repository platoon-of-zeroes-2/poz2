//! Ranked-rotation team and map draft for 2v2, 3v3 and 4v4 lobbies.
//!
//! Pure and deterministic: a [`DraftState`] built from the same players and seed and fed the
//! same [`DraftAction`]s ends in the same teams and map on every machine, so a failover host
//! can carry it on.
//!
//! * [`DraftMode::RollUntilReady`] rolls Elo-balanced teams (random teams when nobody has a
//!   rating) and a map nobody vetoed; anyone may re-roll, everyone readies up, and the lobby
//!   host may swap any two players across teams at any time.
//! * [`DraftMode::CaptainsDraft`] makes the two highest-rated players captains; the lower-rated
//!   captain picks first in a snake (`1-2-1` for 3v3, `1-2-2-1` for 4v4), then the captains
//!   strike maps alternately until one is left. Host swaps stay allowed until launch.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;
use poz2_sim::PlayerId;
use serde::{Deserialize, Serialize};

/// Vetoes each player may spend on the ranked pool.
pub const MAX_VETOES_PER_PLAYER: usize = 3;
/// Rating assumed for players without a private Elo entry when others have one.
pub const DEFAULT_DRAFT_ELO: f64 = 1000.0;
/// Re-rolls choose among partitions whose Elo gap is within this of the best one.
pub const BALANCE_TOLERANCE: f64 = 100.0;

/// Team size of a ranked-rotation lobby.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum TeamSize {
    /// Milestone 78: the 1v1 automatch queue (ranked rotation drafts start at 2v2).
    #[default]
    OneVOne,
    TwoVTwo,
    ThreeVThree,
    FourVFour,
}

impl TeamSize {
    /// The ranked-rotation draft and dedicated-lobby sizes.
    pub const ALL: [TeamSize; 3] = [Self::TwoVTwo, Self::ThreeVThree, Self::FourVFour];
    /// Milestone 78: every automatch queue, 1v1 to 4v4.
    pub const AUTOMATCH: [TeamSize; 4] = [Self::OneVOne, Self::TwoVTwo, Self::ThreeVThree, Self::FourVFour];

    pub fn per_team(self) -> usize {
        match self {
            Self::OneVOne => 1,
            Self::TwoVTwo => 2,
            Self::ThreeVThree => 3,
            Self::FourVFour => 4,
        }
    }

    /// Player seats in the lobby (both teams).
    pub fn seats(self) -> usize {
        self.per_team() * 2
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OneVOne => "1v1",
            Self::TwoVTwo => "2v2",
            Self::ThreeVThree => "3v3",
            Self::FourVFour => "4v4",
        }
    }

    /// `"1v1"` to `"4v4"`, any case.
    pub fn parse(text: &str) -> Option<Self> {
        Self::AUTOMATCH
            .into_iter()
            .find(|size| size.label().eq_ignore_ascii_case(text.trim()))
    }

    fn lineup_bit(self) -> u8 {
        match self {
            Self::OneVOne => 1,
            Self::TwoVTwo => 2,
            Self::ThreeVThree => 4,
            Self::FourVFour => 8,
        }
    }
}

/// The curated retail ranked-rotation pool for `size` (scenario stems, catalog order).
pub fn ranked_map_pool(size: TeamSize) -> Vec<String> {
    RETAIL_AUTOMATCH_LINEUP
        .iter()
        .filter(|(_, mask)| mask & size.lineup_bit() != 0)
        .map(|(stem, _)| (*stem).to_string())
        .collect()
}

/// How teams and map are chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DraftMode {
    RollUntilReady,
    CaptainsDraft,
}

/// Where the draft stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DraftPhase {
    /// `RollUntilReady`: teams and map rolled; ready, re-roll, veto or swap.
    Rolling,
    /// `CaptainsDraft`: captains snake-pick teammates.
    Picking,
    /// `CaptainsDraft`: captains strike maps until one remains.
    MapVeto,
    /// `CaptainsDraft`: teams and map fixed; ready check (host swaps still allowed).
    Ready,
    /// Everyone is ready; launch.
    Complete,
}

/// One drafted player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftPlayer {
    pub player_id: PlayerId,
    pub name: String,
    /// Private server rating, if the player has one.
    #[serde(default)]
    pub elo: Option<f64>,
}

/// One draft step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DraftAction {
    /// Mark the actor ready (or not). Everyone ready completes the draft.
    Ready { ready: bool },
    /// `RollUntilReady`: roll new teams and a new map; clears ready flags.
    ReRoll,
    /// `RollUntilReady`: spend one of the actor's vetoes. `CaptainsDraft` (map phase): the
    /// captain whose turn it is strikes this map.
    Veto { map: String },
    /// `CaptainsDraft`: the captain whose turn it is takes this player.
    Pick { player_id: PlayerId },
    /// Lobby host only: swap two players on opposite teams.
    Swap { a: PlayerId, b: PlayerId },
}

/// Why a draft action was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftError {
    WrongPlayerCount { need: usize, got: usize },
    WrongPhase,
    NotYourTurn,
    NotHost,
    UnknownPlayer(PlayerId),
    UnknownMap(String),
    AlreadyPicked(PlayerId),
    VetoLimit,
    SameTeam,
    WrongMode,
}

impl fmt::Display for DraftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongPlayerCount { need, got } => {
                write!(f, "draft needs {need} players, lobby has {got}")
            }
            Self::WrongPhase => write!(f, "not allowed in this draft phase"),
            Self::NotYourTurn => write!(f, "not your turn"),
            Self::NotHost => write!(f, "only the lobby host may do that"),
            Self::UnknownPlayer(id) => write!(f, "player {id} is not in this draft"),
            Self::UnknownMap(map) => write!(f, "{map} is not in the ranked pool"),
            Self::AlreadyPicked(id) => write!(f, "player {id} is already on a team"),
            Self::VetoLimit => write!(f, "no vetoes left ({MAX_VETOES_PER_PLAYER} max)"),
            Self::SameTeam => write!(f, "those players are on the same team"),
            Self::WrongMode => write!(f, "not available in this draft mode"),
        }
    }
}

impl std::error::Error for DraftError {}

/// Final teams and map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftOutcome {
    pub teams: [Vec<PlayerId>; 2],
    pub map: String,
}

/// Deterministic draft state machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftState {
    pub mode: DraftMode,
    pub size: TeamSize,
    pub phase: DraftPhase,
    pub players: Vec<DraftPlayer>,
    pub teams: [Vec<PlayerId>; 2],
    /// `RollUntilReady`: the whole ranked pool. `CaptainsDraft`: maps not yet struck.
    pub pool: Vec<String>,
    pub map: Option<String>,
    pub vetoes: BTreeMap<PlayerId, Vec<String>>,
    pub ready: BTreeSet<PlayerId>,
    /// `CaptainsDraft`: `[team 0 captain, team 1 captain]`; team 0 picks first.
    pub captains: Option<[PlayerId; 2]>,
    /// `CaptainsDraft`: picking team per pick, e.g. `[0, 1, 1, 0, 0, 1]` for 4v4.
    pub pick_order: Vec<u8>,
    pub pick_index: usize,
    /// `CaptainsDraft`: team whose captain strikes the next map.
    pub veto_turn: u8,
    pub rolls: u32,
    rng: u64,
}

impl DraftState {
    /// Start a draft. `players` must fill every seat of `size`.
    pub fn new(
        mode: DraftMode,
        size: TeamSize,
        mut players: Vec<DraftPlayer>,
        seed: u64,
    ) -> Result<Self, DraftError> {
        if players.len() != size.seats() {
            return Err(DraftError::WrongPlayerCount {
                need: size.seats(),
                got: players.len(),
            });
        }
        players.sort_by_key(|p| p.player_id);
        let mut state = Self {
            mode,
            size,
            phase: DraftPhase::Rolling,
            players,
            teams: [Vec::new(), Vec::new()],
            pool: ranked_map_pool(size),
            map: None,
            vetoes: BTreeMap::new(),
            ready: BTreeSet::new(),
            captains: None,
            pick_order: Vec::new(),
            pick_index: 0,
            veto_turn: 1,
            rolls: 0,
            rng: seed ^ 0xD1B5_4A32_D192_ED03,
        };
        match mode {
            DraftMode::RollUntilReady => {
                state.roll_teams();
                state.roll_map();
            }
            DraftMode::CaptainsDraft => state.seat_captains(),
        }
        Ok(state)
    }

    pub fn is_complete(&self) -> bool {
        self.phase == DraftPhase::Complete
    }

    /// Teams and map once the draft is complete.
    pub fn outcome(&self) -> Option<DraftOutcome> {
        if !self.is_complete() {
            return None;
        }
        Some(DraftOutcome {
            teams: self.teams.clone(),
            map: self.map.clone()?,
        })
    }

    /// Mean rating of `team` (players without a rating count as [`DEFAULT_DRAFT_ELO`]).
    pub fn team_elo(&self, team: usize) -> f64 {
        let ids = &self.teams[team];
        if ids.is_empty() {
            return 0.0;
        }
        ids.iter().map(|id| self.rating(*id)).sum::<f64>() / ids.len() as f64
    }

    /// Players nobody has picked yet (`CaptainsDraft`).
    pub fn unpicked(&self) -> Vec<PlayerId> {
        self.players
            .iter()
            .map(|p| p.player_id)
            .filter(|id| !self.teams[0].contains(id) && !self.teams[1].contains(id))
            .collect()
    }

    /// Apply one action from `actor`. `is_host` grants host-only actions.
    pub fn apply(
        &mut self,
        actor: PlayerId,
        is_host: bool,
        action: DraftAction,
    ) -> Result<(), DraftError> {
        if !self.players.iter().any(|p| p.player_id == actor) {
            return Err(DraftError::UnknownPlayer(actor));
        }
        if self.phase == DraftPhase::Complete {
            return Err(DraftError::WrongPhase);
        }
        match action {
            DraftAction::Ready { ready } => self.set_ready(actor, ready),
            DraftAction::ReRoll => {
                if self.mode != DraftMode::RollUntilReady {
                    return Err(DraftError::WrongMode);
                }
                self.roll_teams();
                self.roll_map();
                self.ready.clear();
                Ok(())
            }
            DraftAction::Veto { map } => self.veto(actor, map),
            DraftAction::Pick { player_id } => self.pick(actor, player_id),
            DraftAction::Swap { a, b } => {
                if !is_host {
                    return Err(DraftError::NotHost);
                }
                if matches!(self.phase, DraftPhase::Picking) {
                    return Err(DraftError::WrongPhase);
                }
                swap_players(&mut self.teams, a, b)?;
                self.ready.clear();
                Ok(())
            }
        }
    }

    fn set_ready(&mut self, actor: PlayerId, ready: bool) -> Result<(), DraftError> {
        if !matches!(self.phase, DraftPhase::Rolling | DraftPhase::Ready) {
            return Err(DraftError::WrongPhase);
        }
        if ready {
            self.ready.insert(actor);
        } else {
            self.ready.remove(&actor);
        }
        if self.ready.len() == self.players.len() && self.map.is_some() {
            self.phase = DraftPhase::Complete;
        }
        Ok(())
    }

    fn veto(&mut self, actor: PlayerId, map: String) -> Result<(), DraftError> {
        match self.mode {
            DraftMode::RollUntilReady => {
                if !self.pool.contains(&map) {
                    return Err(DraftError::UnknownMap(map));
                }
                let used = self.vetoes.entry(actor).or_default();
                if used.contains(&map) {
                    return Ok(());
                }
                if used.len() >= MAX_VETOES_PER_PLAYER {
                    return Err(DraftError::VetoLimit);
                }
                used.push(map.clone());
                if self.map.as_deref() == Some(map.as_str()) {
                    self.roll_map();
                    self.ready.clear();
                }
                Ok(())
            }
            DraftMode::CaptainsDraft => {
                if self.phase != DraftPhase::MapVeto {
                    return Err(DraftError::WrongPhase);
                }
                let captains = self.captains.ok_or(DraftError::WrongMode)?;
                if captains[usize::from(self.veto_turn)] != actor {
                    return Err(DraftError::NotYourTurn);
                }
                let Some(index) = self.pool.iter().position(|m| *m == map) else {
                    return Err(DraftError::UnknownMap(map));
                };
                self.pool.remove(index);
                self.vetoes.entry(actor).or_default().push(map);
                self.veto_turn ^= 1;
                if self.pool.len() == 1 {
                    self.map = Some(self.pool[0].clone());
                    self.phase = DraftPhase::Ready;
                }
                Ok(())
            }
        }
    }

    fn pick(&mut self, actor: PlayerId, target: PlayerId) -> Result<(), DraftError> {
        if self.mode != DraftMode::CaptainsDraft {
            return Err(DraftError::WrongMode);
        }
        if self.phase != DraftPhase::Picking {
            return Err(DraftError::WrongPhase);
        }
        let captains = self.captains.ok_or(DraftError::WrongMode)?;
        let team = usize::from(*self.pick_order.get(self.pick_index).ok_or(DraftError::WrongPhase)?);
        if captains[team] != actor {
            return Err(DraftError::NotYourTurn);
        }
        if !self.players.iter().any(|p| p.player_id == target) {
            return Err(DraftError::UnknownPlayer(target));
        }
        if self.teams.iter().any(|t| t.contains(&target)) {
            return Err(DraftError::AlreadyPicked(target));
        }
        self.teams[team].push(target);
        self.pick_index += 1;
        // The last player left goes to whoever owns the last pick.
        let left = self.unpicked();
        if left.len() == 1 && self.pick_index + 1 == self.pick_order.len() {
            let last = usize::from(self.pick_order[self.pick_index]);
            self.teams[last].push(left[0]);
            self.pick_index += 1;
        }
        if self.pick_index >= self.pick_order.len() {
            self.phase = DraftPhase::MapVeto;
            // The captain who picked second strikes first.
            self.veto_turn = 1;
        }
        Ok(())
    }

    fn rating(&self, id: PlayerId) -> f64 {
        self.players
            .iter()
            .find(|p| p.player_id == id)
            .and_then(|p| p.elo)
            .unwrap_or(DEFAULT_DRAFT_ELO)
    }

    fn any_rated(&self) -> bool {
        self.players.iter().any(|p| p.elo.is_some())
    }

    fn next(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        splitmix64(self.rng)
    }

    fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        (self.next() % n as u64) as usize
    }

    fn roll_teams(&mut self) {
        self.rolls += 1;
        let per_team = self.size.per_team();
        let ids: Vec<PlayerId> = self.players.iter().map(|p| p.player_id).collect();
        let mut chosen: Vec<PlayerId> = if self.any_rated() {
            // Every split with ids[0] on side A (mirror splits are the same match).
            let mut splits: Vec<(f64, Vec<PlayerId>)> = Vec::new();
            for mask in 0u32..(1 << ids.len()) {
                if mask & 1 == 0 || mask.count_ones() as usize != per_team {
                    continue;
                }
                let side: Vec<PlayerId> = ids
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, id)| *id)
                    .collect();
                let sum_a: f64 = side.iter().map(|id| self.rating(*id)).sum();
                let sum_all: f64 = ids.iter().map(|id| self.rating(*id)).sum();
                splits.push(((2.0 * sum_a - sum_all).abs(), side));
            }
            splits.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let best = splits[0].0;
            let current: Option<Vec<PlayerId>> = [&self.teams[0], &self.teams[1]]
                .into_iter()
                .find(|t| t.contains(&ids[0]))
                .map(|t| {
                    let mut t = t.clone();
                    t.sort_unstable();
                    t
                });
            let mut near: Vec<Vec<PlayerId>> = splits
                .iter()
                .filter(|(gap, _)| *gap <= best + BALANCE_TOLERANCE)
                .map(|(_, side)| side.clone())
                .collect();
            if near.len() > 1
                && let Some(current) = current
            {
                near.retain(|side| *side != current);
            }
            let index = self.below(near.len());
            near.swap_remove(index)
        } else {
            let mut shuffled = ids.clone();
            for i in (1..shuffled.len()).rev() {
                let j = self.below(i + 1);
                shuffled.swap(i, j);
            }
            shuffled.truncate(per_team);
            shuffled
        };
        chosen.sort_unstable();
        let rest: Vec<PlayerId> = ids
            .iter()
            .copied()
            .filter(|id| !chosen.contains(id))
            .collect();
        if self.next() & 1 == 0 {
            self.teams = [chosen, rest];
        } else {
            self.teams = [rest, chosen];
        }
    }

    fn roll_map(&mut self) {
        let vetoed: BTreeSet<&String> = self.vetoes.values().flatten().collect();
        let mut open: Vec<String> = self
            .pool
            .iter()
            .filter(|m| !vetoed.contains(m))
            .cloned()
            .collect();
        if open.is_empty() {
            // Everything vetoed: fall back to the least-vetoed maps.
            let count = |m: &String| self.vetoes.values().filter(|v| v.contains(m)).count();
            let least = self.pool.iter().map(count).min().unwrap_or(0);
            open = self
                .pool
                .iter()
                .filter(|m| count(m) == least)
                .cloned()
                .collect();
        }
        let index = self.below(open.len());
        self.map = open.get(index).cloned();
    }

    fn seat_captains(&mut self) {
        self.phase = DraftPhase::Picking;
        let mut by_rating: Vec<(f64, PlayerId)> = self
            .players
            .iter()
            .map(|p| (self.rating(p.player_id), p.player_id))
            .collect();
        // Highest first; ties go to the lower player id.
        by_rating.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let (high, low) = (by_rating[0], by_rating[1]);
        let captains = if !self.any_rated() {
            if self.next() & 1 == 0 {
                [high.1, low.1]
            } else {
                [low.1, high.1]
            }
        } else {
            // Elo balancing: the weaker captain gets the first pick.
            [low.1, high.1]
        };
        self.teams = [vec![captains[0]], vec![captains[1]]];
        self.captains = Some(captains);
        self.pick_order = snake_order(2 * (self.size.per_team() - 1));
        self.pick_index = 0;
        if self.pick_order.is_empty() {
            // 1v1: both players are captains, there is nobody to pick.
            self.phase = DraftPhase::MapVeto;
            self.veto_turn = 1;
        }
    }
}

/// Snake pick order: one pick for team 0, then two each, alternating (`1-2-2-1` for 6 picks).
pub fn snake_order(picks: usize) -> Vec<u8> {
    let mut order = Vec::with_capacity(picks);
    if picks == 0 {
        return order;
    }
    order.push(0);
    let mut team = 1u8;
    while order.len() < picks {
        order.push(team);
        if order.len() < picks {
            order.push(team);
        }
        team ^= 1;
    }
    order
}

/// Swap `a` and `b`, which must sit on opposite teams.
pub fn swap_players(
    teams: &mut [Vec<PlayerId>; 2],
    a: PlayerId,
    b: PlayerId,
) -> Result<(), DraftError> {
    let side = |id: PlayerId| teams.iter().position(|t| t.contains(&id));
    let (Some(sa), Some(sb)) = (side(a), side(b)) else {
        let missing = if side(a).is_none() { a } else { b };
        return Err(DraftError::UnknownPlayer(missing));
    };
    if sa == sb {
        return Err(DraftError::SameTeam);
    }
    for id in teams[sa].iter_mut() {
        if *id == a {
            *id = b;
        }
    }
    for id in teams[sb].iter_mut() {
        if *id == b {
            *id = a;
        }
    }
    Ok(())
}

/// SplitMix64 finaliser, the crate's only mixing function.
pub fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn players(n: u8, elo: impl Fn(u8) -> Option<f64>) -> Vec<DraftPlayer> {
        (1..=n)
            .map(|id| DraftPlayer {
                player_id: id,
                name: format!("p{id}"),
                elo: elo(id),
            })
            .collect()
    }

    #[test]
    fn ranked_pools_match_the_retail_lineup_counts() {
        assert_eq!(ranked_map_pool(TeamSize::OneVOne).len(), 13);
        assert_eq!(ranked_map_pool(TeamSize::TwoVTwo).len(), 14);
        assert_eq!(ranked_map_pool(TeamSize::ThreeVThree).len(), 9);
        assert_eq!(ranked_map_pool(TeamSize::FourVFour).len(), 15);
        assert!(ranked_map_pool(TeamSize::FourVFour).contains(&"8p_redball_express".to_string()));
        assert_eq!(TeamSize::parse("3V3"), Some(TeamSize::ThreeVThree));
    }

    #[test]
    fn snake_orders() {
        assert_eq!(snake_order(2), vec![0, 1]);
        assert_eq!(snake_order(4), vec![0, 1, 1, 0]);
        assert_eq!(snake_order(6), vec![0, 1, 1, 0, 0, 1]);
        assert_eq!(snake_order(8), vec![0, 1, 1, 0, 0, 1, 1, 0]);
    }

    #[test]
    fn roll_until_ready_balances_by_elo_and_respects_vetoes() {
        let elo = [0.0, 1600.0, 1500.0, 1100.0, 1000.0];
        let mut d = DraftState::new(
            DraftMode::RollUntilReady,
            TeamSize::TwoVTwo,
            players(4, |id| Some(elo[usize::from(id)])),
            99,
        )
        .unwrap();
        // Best split is {1600,1000} v {1500,1100}: gap 0.
        let gap = (d.team_elo(0) - d.team_elo(1)).abs();
        assert!(gap <= BALANCE_TOLERANCE / 2.0, "gap {gap}");
        assert_eq!(d.teams[0].len(), 2);
        assert_eq!(d.teams[1].len(), 2);

        let first_map = d.map.clone().unwrap();
        d.apply(2, false, DraftAction::Ready { ready: true })
            .unwrap();
        d.apply(
            1,
            false,
            DraftAction::Veto {
                map: first_map.clone(),
            },
        )
        .unwrap();
        assert_ne!(d.map.as_ref(), Some(&first_map));
        assert!(d.ready.is_empty(), "map change clears ready");
        for m in ranked_map_pool(TeamSize::TwoVTwo)
            .into_iter()
            .filter(|m| *m != first_map)
            .take(2)
        {
            d.apply(1, false, DraftAction::Veto { map: m }).unwrap();
        }
        let extra = ranked_map_pool(TeamSize::TwoVTwo)
            .into_iter()
            .find(|m| !d.vetoes[&1].contains(m))
            .unwrap();
        assert_eq!(
            d.apply(1, false, DraftAction::Veto { map: extra }),
            Err(DraftError::VetoLimit)
        );
        let vetoed: Vec<String> = d.vetoes[&1].clone();
        for _ in 0..20 {
            d.apply(3, false, DraftAction::ReRoll).unwrap();
            assert!(!vetoed.contains(d.map.as_ref().unwrap()));
            let gap = (d.team_elo(0) - d.team_elo(1)).abs();
            assert!(
                gap <= 2.0 * BALANCE_TOLERANCE,
                "re-roll stays balanced: {gap}"
            );
        }

        let a = d.teams[0][0];
        let b = d.teams[1][0];
        assert_eq!(
            d.apply(2, false, DraftAction::Swap { a, b }),
            Err(DraftError::NotHost)
        );
        d.apply(1, true, DraftAction::Swap { a, b }).unwrap();
        assert!(d.teams[1].contains(&a) && d.teams[0].contains(&b));
        for id in 1..=4 {
            d.apply(id, false, DraftAction::Ready { ready: true })
                .unwrap();
        }
        let out = d.outcome().expect("complete");
        assert!(out.teams[1].contains(&a));
    }

    #[test]
    fn captains_draft_4v4_snake_with_weaker_captain_first() {
        let elo = [
            0.0, 1200.0, 1800.0, 1000.0, 1000.0, 1750.0, 900.0, 1100.0, 1300.0,
        ];
        let mut d = DraftState::new(
            DraftMode::CaptainsDraft,
            TeamSize::FourVFour,
            players(8, |id| Some(elo[usize::from(id)])),
            5,
        )
        .unwrap();
        // Captains: 1800 (p2) and 1750 (p5); weaker p5 picks first.
        assert_eq!(d.captains, Some([5, 2]));
        assert_eq!(d.pick_order, vec![0, 1, 1, 0, 0, 1]);
        assert_eq!(
            d.apply(2, false, DraftAction::Pick { player_id: 8 }),
            Err(DraftError::NotYourTurn)
        );
        d.apply(5, false, DraftAction::Pick { player_id: 8 })
            .unwrap();
        d.apply(2, false, DraftAction::Pick { player_id: 1 })
            .unwrap();
        d.apply(2, false, DraftAction::Pick { player_id: 7 })
            .unwrap();
        d.apply(5, false, DraftAction::Pick { player_id: 3 })
            .unwrap();
        d.apply(5, false, DraftAction::Pick { player_id: 4 })
            .unwrap();
        // Player 6 is left and goes to team 1 automatically.
        assert_eq!(d.phase, DraftPhase::MapVeto);
        assert_eq!(d.teams[0], vec![5, 8, 3, 4]);
        assert_eq!(d.teams[1], vec![2, 1, 7, 6]);

        // Team 1's captain strikes first, then they alternate.
        let pool = d.pool.clone();
        assert_eq!(
            d.apply(
                5,
                false,
                DraftAction::Veto {
                    map: pool[0].clone()
                }
            ),
            Err(DraftError::NotYourTurn)
        );
        let mut turn = 1usize;
        while d.pool.len() > 1 {
            let captain = d.captains.unwrap()[turn];
            let map = d.pool[0].clone();
            d.apply(captain, false, DraftAction::Veto { map }).unwrap();
            turn ^= 1;
        }
        assert_eq!(d.phase, DraftPhase::Ready);
        assert_eq!(d.map.as_ref(), pool.last());
        d.apply(1, true, DraftAction::Swap { a: 4, b: 6 }).unwrap();
        for id in 1..=8 {
            d.apply(id, false, DraftAction::Ready { ready: true })
                .unwrap();
        }
        let out = d.outcome().unwrap();
        assert_eq!(out.teams[0], vec![5, 8, 3, 6]);
        assert_eq!(out.teams[1], vec![2, 1, 7, 4]);
    }

    #[test]
    fn draft_is_deterministic_and_random_without_ratings() {
        let make = || {
            DraftState::new(
                DraftMode::RollUntilReady,
                TeamSize::ThreeVThree,
                players(6, |_| None),
                1234,
            )
            .unwrap()
        };
        assert_eq!(make(), make());
        assert!(
            DraftState::new(
                DraftMode::RollUntilReady,
                TeamSize::ThreeVThree,
                players(5, |_| None),
                1
            )
            .is_err()
        );
    }
}
