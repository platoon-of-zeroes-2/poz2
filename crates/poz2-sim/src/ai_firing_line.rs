//! How the AI's vehicles stand in a fight: a tank whose gun suffers on the move stops once it
//! has a clear shot, and several of them stand side by side, not one behind the other.
use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::ai_ladder::SEC;
use crate::ai_vehicle_tactics::{Drive, GUN_REACH_M};
use crate::{
    ObservedSquad, PlayerId, PlayerObservation, SimWorld, SquadId, SquadRole, TacticalAiController,
    dist_sq,
};

type At = (f32, f32);

/// A main gun that keeps less than this share of its accuracy on the move is fired from a halt.
/// Most tank guns keep half of it.
pub const HALT_ACCURACY: f32 = 0.75;
/// Within this share of its reach a gun hits often enough to stop for.
const GOOD_RANGE: f32 = 0.9;

/// An own vehicle that shoots better from a halt, and an enemy it can hit from where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteadyShot {
    pub squad: SquadId,
    pub foe: SquadId,
}

impl SimWorld {
    /// The shots `player`'s vehicles have now and would spoil by driving on.
    pub(crate) fn steady_shots(&self, player: PlayerId) -> Vec<SteadyShot> {
        let tanks = self.squads.values().filter(|s| {
            s.owner == player
                && s.role.is_vehicle()
                && s.models > 0
                && !s.retreating
                && s.weapon.is_cannon
                && s.weapon_online()
                && s.weapon.moving_acc_mult * s.vet_mods().moving_accuracy_mult < HALT_ACCURACY
        });
        let mut shots = Vec::new();
        for s in tanks {
            let reach = GOOD_RANGE * s.vet_weapon_range_far();
            let hits = self.squads.values().filter(|e| {
                e.team != s.team
                    && e.models > 0
                    && !e.abandoned_vehicle
                    && e.boarded_in.is_none()
                    && dist_sq(s.x, s.z, e.x, e.z) <= reach * reach
                    && self.is_squad_visible_to_team(e.id, s.team)
                    && !self.line_blocked_by_smoke(s.x, s.z, e.x, e.z)
                    && !self.terrain_blocks_sight(s.x, s.z, e.x, e.z)
            });
            shots.extend(hits.map(|e| SteadyShot {
                squad: s.id,
                foe: e.id,
            }));
        }
        shots
    }
}

/// How far (m) to either side of the best spot a vehicle looks for one of its own.
const ASIDE_M: [f32; 5] = [0.0, 9.0, -9.0, 18.0, -18.0];
/// Vehicles that fight side by side leave this much (m) between their centres.
pub(crate) const ABREAST_M: f32 = 8.0;

impl TacticalAiController {
    /// Whether `sq` stops for a shot at `foe`: its gun needs a halt, and he is one it may stand
    /// in front of. An anti-tank gun outranges it: it goes on, or away.
    pub(crate) fn halts_to_fire(
        &self,
        obs: &PlayerObservation,
        sq: SquadId,
        foe: SquadId,
        role: SquadRole,
    ) -> bool {
        let shot = SteadyShot { squad: sq, foe };
        role != SquadRole::AtGun && obs.m85.steady_shots.contains(&shot)
    }

    /// Where vehicle `sq` goes instead of `spot`, so that it does not stand on, before or behind
    /// another: `spot` moved sideways, on the ring around the enemy at `foe`, or across the way
    /// from the headquarters when there is none.
    pub(crate) fn abreast(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        spot: At,
        foe: Option<At>,
    ) -> At {
        let gap = |a: At, b: At| dist_sq(a.0, a.1, b.0, b.1).sqrt();
        let hull = |role: SquadRole| role.is_vehicle() && !role.is_team_weapon();
        let mates = obs
            .own_squads
            .iter()
            .filter(|s| s.id != sq.id && s.models > 0 && hull(s.role))
            .map(|s| {
                // (One sent off a moment ago still looks idle.)
                let sent = |d: &&Drive| !s.idle || obs.tick.saturating_sub(d.at) < SEC;
                let under_way = self.m85.driven.get(&s.id).filter(sent);
                under_way.map_or((s.x, s.z), |d| d.to)
            });
        let allies = obs.m71.allies.iter().filter(|a| hull(a.role));
        let taken: Vec<At> = mates.chain(allies.map(|a| (a.x, a.z))).collect();
        if taken.iter().all(|t| gap(*t, spot) >= ABREAST_M) {
            return spot;
        }
        let aside = |m: f32| {
            let centre = foe.unwrap_or(obs.hq);
            let (dx, dz) = (spot.0 - centre.0, spot.1 - centre.1);
            let r = dx.phypot(dz).max(1.0);
            let turn = (m / r).clamp(-1.2, 1.2);
            let (sin, cos) = turn.psin_cos();
            (centre.0 + dx * cos - dz * sin, centre.1 + dx * sin + dz * cos)
        };
        // Of two places as far aside the one on its own side.
        let from = self
            .m85
            .driven
            .get(&sq.id)
            .filter(|_| !sq.idle)
            .map_or((sq.x, sq.z), |d| d.to);
        let gunned = |at: At| {
            obs.enemies.iter().any(|e| {
                e.role == SquadRole::AtGun && e.models > 0 && gap((e.x, e.z), at) <= GUN_REACH_M
            })
        };
        let bad = gunned(spot);
        ASIDE_M
            .iter()
            .map(|m| (m.abs(), aside(*m)))
            .filter(|(_, at)| taken.iter().all(|t| gap(*t, *at) >= ABREAST_M))
            .filter(|(_, at)| bad || !gunned(*at))
            .min_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(gap(a.1, from).total_cmp(&gap(b.1, from)))
            })
            .map_or(spot, |b| b.1)
    }
}
