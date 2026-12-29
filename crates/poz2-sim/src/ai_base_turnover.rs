//! Squads that come home hurt do not stay there.
//!
//! * **One after the other** ([`Rule::RefillInTurn`]): when the bank does not pay for a man for
//!   everybody, the squad that lacks the fewest gets them until it is full and leaves.
//! * **Good enough** ([`Rule::GoShort`]): a squad nobody pays a man for goes back out as it is
//!   once it can hold its own.
//!
//! A squad short of men used to wait for as long as it took. An army with twenty manpower in
//! the bank gave a man to whoever was next in line, so none of its seven squads was ever full:
//! they stood in the yard for five minutes while the enemy walked onto every point.

use std::collections::BTreeMap;

use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::{ObservedSquad, PlayerObservation, SquadId, dist_sq};

/// The yard: a squad this near (m) to its headquarters is at home.
pub(crate) const YARD_M: f32 = 24.0;
/// Below this health a squad at home waits for men or medics.
pub(crate) const HURT: f32 = 0.88;
/// A squad without a new man for this long (s) goes as it is with this health ...
const WAITS_SECS: u64 = 10;
const FIT_ENOUGH: f32 = 0.6;
/// ... and with this little after this long.
const WAITS_LONG_SECS: u64 = 30;
const FIT_AT_ALL: f32 = 0.45;

/// A squad waiting at home.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wait {
    /// Since when it got nothing.
    since: u64,
    health: f32,
    /// It has been told to go.
    gone: bool,
}

/// Who waits at home, and who was sent out short of men.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AiYard {
    waits: BTreeMap<SquadId, Wait>,
}

pub(crate) fn at_home(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
    dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= YARD_M * YARD_M
}

impl AiM86 {
    /// The squads at home that get a man now, out of `manpower`: all of them if it lasts,
    /// otherwise those that lack the fewest, strictly in turn.
    pub(crate) fn refill_turn(
        &mut self,
        obs: &PlayerObservation,
        manpower: f32,
    ) -> Option<Vec<SquadId>> {
        if !self.has(Rule::RefillInTurn) {
            return None;
        }
        let mut line: Vec<(u32, SquadId, f32)> = obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && s.hp_ratio < HURT && at_home(obs, s))
            .filter_map(|s| {
                let man = obs.m85.refills.iter().find(|r| r.squad == s.id)?;
                Some((s.max_models.saturating_sub(s.models), s.id, man.price))
            })
            .collect();
        line.sort_by_key(|l| (l.0, l.1));
        let mut left = manpower;
        let all = line.len();
        let served: Vec<SquadId> = line
            .into_iter()
            .map_while(|(_, id, price)| {
                left -= price;
                (left >= 0.0).then_some(id)
            })
            .collect();
        if served.len() < all {
            self.count(Rule::RefillInTurn);
        }
        Some(served)
    }

    /// Whether `sq`, hurt and at home, goes back out as it is. `served`: it gets a man now.
    pub(crate) fn leaves_short(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        served: bool,
    ) -> bool {
        if !self.has(Rule::GoShort) || sq.role.is_vehicle() || sq.models >= sq.max_models {
            return false;
        }
        let tick = obs.tick;
        let wait = self.yard.waits.entry(sq.id).or_insert(Wait {
            since: tick,
            health: sq.hp_ratio,
            gone: false,
        });
        if wait.gone {
            return true;
        }
        if served || sq.hp_ratio > wait.health + 0.005 {
            wait.since = tick;
            wait.health = sq.hp_ratio.max(wait.health);
            return false;
        }
        let waited = tick.saturating_sub(wait.since);
        wait.gone = (sq.hp_ratio >= FIT_ENOUGH && waited >= WAITS_SECS * SEC)
            || (sq.hp_ratio >= FIT_AT_ALL && waited >= WAITS_LONG_SECS * SEC);
        if wait.gone {
            self.count(Rule::GoShort);
        }
        self.yard.waits[&sq.id].gone
    }

    /// Who is out in the field has no place in the queue any more.
    pub(crate) fn survey_yard(&mut self, obs: &PlayerObservation) {
        self.yard.waits.retain(|id, _| {
            (obs.own_squads.iter())
                .any(|s| s.id == *id && !s.retreating && s.hp_ratio < HURT && at_home(obs, s))
        });
    }
}
