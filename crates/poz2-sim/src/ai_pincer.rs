//! Attacks where the enemy is not, and the decisions about the whole field.
//!
//! * **Pincer** ([`Rule::Pincer`]): an enemy with most of his army in one place has nobody
//!   anywhere else. More squads than usual go round it: for the point that cuts him off, his
//!   fuel, and victory points nobody guards.
//! * **Blind overwatch** ([`Rule::BlindOverwatch`]): Anti-Tank Overwatch shoots at what a
//!   spotter sees. Whoever looks into the circle is smoked, shot at and chased off.
//! * **Panther or Elefant** ([`Rule::HeavyPick`]): the Elefant is worth its fuel where one sees
//!   as far as it shoots; between houses and hedges a Panther is.

use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::{Desk, dist, press, toward};
use crate::ai_objectives::{foe_strength, strength};
use crate::ai_unorthodox::{At, ELEFANT_CARD, sendable};
use crate::squad_kits::AbilityArchetype as A;
use crate::{ObservedEnemy, PlayerObservation, SimCommand, SquadId, dist_sq};

/// Enemies seen in the last so many seconds are somewhere near where they were.
const FRESH_SECS: u64 = 9;
/// One seen this long ago (s) elsewhere may still be there.
const ABOUT_SECS: u64 = 30;
/// This much of him within so many metres is most of his army, if there is this much of it.
const MASS_M: f32 = 42.0;
const MASS_SHARE: f32 = 0.7;
const MASS_LEAST: f32 = 4.0;
/// Whoever stands before him has to hold with this share of his strength, or nobody leaves.
const HOLD_SHARE: f32 = 0.8;
const HOLD_M: f32 = 65.0;
/// He has to stand there this long (s) before anybody goes round him.
const MASS_SECS: u64 = 4;
/// This far (m) from his army a point is not guarded by it.
pub(crate) const FLANK_M: f32 = 58.0;

/// Who stands this near (m) round a circle may look into it.
const SPOTTERS_M: f32 = 26.0;
/// Squads this near (m) a spotter go for him.
const CHASE_M: f32 = 42.0;

/// The Elefant takes 14 command points; from this many on nothing else gets its fuel.
pub(crate) const ELEFANT_SOON_CP: u32 = 13;
/// A map with less of a view than this is a Panther's.
const ELEFANT_VIEW: f32 = 0.65;

impl AiM86 {
    /// Where the enemy has most of what is seen of his army.
    pub(crate) fn watch_mass(&mut self, obs: &PlayerObservation) {
        let seen: Vec<&ObservedEnemy> = obs
            .enemies
            .iter()
            .filter(|e| e.models > 0 && e.ticks_since_seen <= ABOUT_SECS * SEC)
            .collect();
        let all: f32 = seen.iter().map(|e| foe_strength(e)).sum();
        let held = |at: At, theirs: f32| {
            let ours = obs.own_squads.iter().filter(|s| !s.retreating);
            let ours = ours
                .filter(|s| dist((s.x, s.z), at) <= HOLD_M)
                .map(strength);
            let allies = obs
                .m71
                .allies
                .iter()
                .filter(|a| dist((a.x, a.z), at) <= HOLD_M);
            ours.sum::<f32>() + allies.count() as f32 >= theirs * HOLD_SHARE
        };
        let thick = seen
            .iter()
            .filter(|e| e.ticks_since_seen <= FRESH_SECS * SEC)
            .map(|e| {
                let near = seen
                    .iter()
                    .filter(|o| dist_sq(o.x, o.z, e.x, e.z) <= MASS_M * MASS_M);
                (near.map(|o| foe_strength(o)).sum::<f32>(), e)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.squad_id.cmp(&a.1.squad_id)));
        self.tricks.massed = thick
            .filter(|t| t.0 >= MASS_LEAST && t.0 >= all * MASS_SHARE)
            .filter(|(sum, e)| held((e.x, e.z), *sum))
            .map(|(_, e)| {
                let at = (e.x, e.z);
                let since = self
                    .tricks
                    .massed
                    .filter(|m| dist(m.1, at) <= MASS_M)
                    .map_or(obs.tick, |m| m.0);
                (since, at)
            });
    }

    /// [`Rule::Pincer`]: where he is, if most of him is in one place.
    pub(crate) fn overcommitted(&self, obs: &PlayerObservation) -> Option<At> {
        let (since, at) = self.tricks.massed.filter(|_| self.has(Rule::Pincer))?;
        (obs.tick.saturating_sub(since) >= MASS_SECS * SEC).then_some(at)
    }

    // ------------------------------------------------------------------ overwatch

    /// [`Rule::BlindOverwatch`]: smoke on whoever looks into an enemy circle with vehicles of
    /// ours about, and every squad near him goes for him.
    pub(crate) fn blind_overwatch(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        for z in obs
            .m85
            .m86
            .late
            .zones
            .iter()
            .filter(|z| !z.ours && z.vehicles_only && z.left > 1.5)
        {
            let at = (z.x, z.z);
            let ours = obs
                .own_squads
                .iter()
                .any(|s| s.role.is_vehicle() && dist((s.x, s.z), at) <= z.radius + 35.0);
            if !ours {
                continue;
            }
            let mut eyes: Vec<&ObservedEnemy> = obs
                .enemies
                .iter()
                .filter(|e| e.models > 0 && !e.role.is_vehicle())
                .filter(|e| e.ticks_since_seen <= 2 * SEC && !obs.m85.fleeing.contains(&e.squad_id))
                .filter(|e| dist((e.x, e.z), at) <= z.radius + SPOTTERS_M)
                .collect();
            eyes.sort_by(|a, b| {
                dist_sq(a.x, a.z, z.x, z.z)
                    .total_cmp(&dist_sq(b.x, b.z, z.x, z.z))
                    .then(a.squad_id.cmp(&b.squad_id))
            });
            let Some(first) = eyes.first() else {
                continue;
            };
            let eye = (first.x, first.z);
            let key = 110_000 + first.squad_id;
            if self.ready(Rule::BlindOverwatch, key, obs.tick, 15) {
                let spot = toward(eye, at, 5.0f32.min(dist(eye, at)));
                let card = self
                    .launchers(obs, &[A::BarrageSmoke], d)
                    .into_iter()
                    .find(|c| Self::reaches(obs, c, spot));
                if let Some(c) = card {
                    d.munitions -= c.munitions;
                    d.order(c.squad, press(&c, spot, None, None));
                    self.note(Rule::BlindOverwatch, key, obs.tick);
                }
            }
            let hunters: Vec<SquadId> = obs
                .own_squads
                .iter()
                .filter(|s| sendable(s) && s.hp_ratio > 0.6 && d.free(s))
                .filter(|s| dist((s.x, s.z), eye) <= CHASE_M)
                .filter(|s| self.ready(Rule::BlindOverwatch, s.id, obs.tick, 6))
                .map(|s| s.id)
                .collect();
            for id in hunters {
                d.order(
                    id,
                    SimCommand::AttackSquad {
                        squad_id: id,
                        target_id: first.squad_id,
                    },
                );
                self.note(Rule::BlindOverwatch, id, obs.tick);
            }
        }
    }

    // ------------------------------------------------------------------ heavy tanks

    /// [`Rule::HeavyPick`]: whether the card `key` waits because this map is a Panther's.
    pub(crate) fn leaves_heavy(&self, obs: &PlayerObservation, key: &str) -> bool {
        self.has(Rule::HeavyPick)
            && key == ELEFANT_CARD
            && obs
                .m85
                .m86
                .tricks
                .openness
                .is_some_and(|v| v < ELEFANT_VIEW)
    }

    /// Whether the fuel is kept for an Elefant: the card is there and soon to be played, the
    /// map is one for it, and none is on the field.
    pub(crate) fn saves_for_heavy(&self, obs: &PlayerObservation) -> bool {
        self.has(Rule::HeavyPick)
            && obs
                .m85
                .m86
                .tricks
                .openness
                .is_some_and(|v| v >= ELEFANT_VIEW)
    }
}
