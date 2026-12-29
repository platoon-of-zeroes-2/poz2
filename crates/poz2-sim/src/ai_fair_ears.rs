//! What an ear gives away, and to whom ([`Rule::FairEars`]).
//!
//! A mortar, howitzer or rocket launcher on the map marks no target. Until the first round
//! bursts there is nothing but the sound of it, and only a master of the game hears from that
//! where it will come down: levels 18 to 20. Everybody else walks out of a barrage once the
//! first round has hit, and lets the first shell of a mortar come. (Off-map guns announce
//! themselves with smoke or a flare, and grenades are thrown by hand: these are seen, and
//! every level that dodges at all dodges them.)

use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::dist;
use crate::ai_observed_dangers::ArtilleryZone;
use crate::{ObservedHazard, PlayerObservation};

type At = (f32, f32);

/// A shell that fell this near (m), this short a while ago (s), tells where the next will.
const NEXT_ONE_M: f32 = 14.0;
const NEXT_ONE_SECS: u64 = 12;
/// A barrage that is not to be seen for this long (s) is over. A mortar pit has nothing in the
/// air for five seconds between two rounds.
const OVER_SECS: u64 = 10;

/// Shells and barrages the army has heard.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AiEars {
    /// Shells in the air: where to, and the tick they burst.
    falling: Vec<(At, u64)>,
    /// Where shells burst, and when.
    bursts: Vec<(At, u64)>,
    /// Barrages under way: where, the tick their first round bursts, and when seen last.
    barrages: Vec<(At, u64, u64)>,
}

fn ticks(secs: f32) -> u64 {
    (secs.max(0.0) * SEC as f32).ceil() as u64
}

impl AiEars {
    fn listen(&mut self, obs: &PlayerObservation) {
        let tick = obs.tick;
        for (at, when) in std::mem::take(&mut self.falling) {
            if when <= tick {
                self.bursts.push((at, when));
            } else {
                self.falling.push((at, when));
            }
        }
        (self.bursts).retain(|b| tick.saturating_sub(b.1) <= NEXT_ONE_SECS * SEC);
        for h in obs.incoming_hazards.iter().filter(|h| h.shell) {
            let at = (h.x, h.z);
            if !self.falling.iter().any(|f| dist(f.0, at) < 0.2) {
                self.falling.push((at, tick + ticks(h.secs_left)));
            }
        }
        (self.barrages).retain(|b| tick.saturating_sub(b.2) <= OVER_SECS * SEC);
        for z in &obs.m66.artillery {
            let Some(first) = z.unmarked else {
                continue;
            };
            let at = (z.x, z.z);
            match self.barrages.iter_mut().find(|b| dist(b.0, at) <= z.radius) {
                Some(b) => b.2 = tick,
                None => self.barrages.push((at, tick + ticks(first), tick)),
            }
        }
    }

    /// Whether the barrage on `zone` has hit something yet, or marked its target.
    fn shows(&self, zone: &ArtilleryZone, tick: u64) -> bool {
        zone.unmarked.is_none()
            || (self.barrages.iter())
                .any(|b| b.1 <= tick && dist(b.0, (zone.x, zone.z)) <= zone.radius)
    }

    /// Whether `hazard` is seen, or the shell before it was.
    fn expects(&self, hazard: &ObservedHazard) -> bool {
        let near = |b: &(At, u64)| dist(b.0, (hazard.x, hazard.z)) <= NEXT_ONE_M;
        !hazard.shell || self.bursts.iter().any(near)
    }
}

impl AiM86 {
    /// The field without the shells and barrages this level has not noticed yet; `None` when it
    /// has noticed them all.
    pub(crate) fn without_unheard(&mut self, obs: &PlayerObservation) -> Option<PlayerObservation> {
        if !self.has(Rule::FairEars) || obs.m80.ai_takeover {
            return None;
        }
        self.ears.listen(obs);
        let ears = &self.ears;
        let zone = |z: &ArtilleryZone| ears.shows(z, obs.tick);
        let shell = |h: &ObservedHazard| ears.expects(h);
        if obs.m66.artillery.iter().all(zone) && obs.incoming_hazards.iter().all(shell) {
            return None;
        }
        let mut heard = obs.clone();
        heard.m66.artillery.retain(zone);
        heard.incoming_hazards.retain(shell);
        self.count(Rule::FairEars);
        Some(heard)
    }
}
