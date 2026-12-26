//! What the AI shells: smoke, flares and the British base barrage.

use crate::{dist_sq, ObservedEnemy, PlayerObservation, SimCommand, SquadId, SquadRole};
use crate::ai_objectives::{AiM85, SEC};

// ---------------------------------------------------------------------------- BUG-547

/// Retail squad upgrade that lets an Infantry Section call the 25-pounders at the base.
pub(crate) const FLARES: &str = "tommy_pyrotechnics_supplies";
/// A spot that was shelled is worth half for this long.
const SHELLED_TICKS: u64 = 12 * SEC;
/// What a dot on the minimap that stands still is worth: some squad, or a gun.
const DOT_WORTH: f32 = 1.0;
/// What a machine gun or an anti-tank gun that has settled is worth.
const LONE_CREW_WORTH: f32 = 1.6;
/// The 25-pounders are called on this much enemy strength (a machine gun that has settled).
const BASE_BARRAGE_WORTH: f32 = 1.5;

impl AiM85 {
    /// BUG-547: what a battery shells. Shells need two to nine seconds to fall, so what counts
    /// is what stands still: machine guns, anti-tank guns, enemy mortars, men in a house or
    /// behind cover, and the more of them close together the better. Nothing within reach of
    /// the blast may be ours or a teammate's.
    ///
    /// The old rule took the nearest gun or house whoever stood beside it, or the thickest
    /// knot of men on the move, looked only at its own squads and not at the teammates', and
    /// let two mortars plough the same spot.
    pub(crate) fn shell_target(
        &self,
        obs: &PlayerObservation,
        reach: &dyn Fn(f32, f32) -> bool,
        spread: f32,
        pinned: Option<(f32, f32)>,
    ) -> Option<(f32, f32, f32)> {
        let tick = obs.tick;
        let worth = |e: &ObservedEnemy| -> f32 {
            let gun = matches!(
                e.role,
                SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar
            );
            let stood = self
                .stands
                .get(&e.squad_id)
                .map_or(0, |s| s.seen.saturating_sub(s.since));
            let settled = stood >= 3 * SEC || e.garrisoned;
            let sure = if settled && e.ticks_since_seen <= if gun { 10 * SEC } else { 2 * SEC } {
                1.0
            } else if e.ticks_since_seen <= SEC {
                0.25
            } else {
                0.0
            };
            let kind = match e.role {
                SquadRole::Mortar => 1.9,
                SquadRole::MachineGun | SquadRole::AtGun => LONE_CREW_WORTH,
                SquadRole::RocketArtillery => 1.2,
                r if r.is_vehicle() => 0.1,
                _ => (e.models as f32 / 4.0).clamp(0.25, 1.25),
            };
            let pins = pinned.is_some_and(|(x, z)| dist_sq(e.x, e.z, x, z) <= 4.0);
            sure * (kind + if e.garrisoned { 0.4 } else { 0.0 } + if pins { 1.0 } else { 0.0 })
        };
        let near = (spread + 6.0) * (spread + 6.0);
        let clear = |x: f32, z: f32| {
            !obs.own_squads
                .iter()
                .any(|o| dist_sq(o.x, o.z, x, z) <= near)
                && !obs
                    .m71
                    .allies
                    .iter()
                    .any(|a| dist_sq(a.x, a.z, x, z) <= near)
        };
        // Milestone 86: and the dots on the minimap that nobody has a name for.
        let targets: Vec<(f32, f32, f32, SquadId)> = (obs.enemies.iter())
            .map(|e| (e.x, e.z, worth(e), e.squad_id))
            .chain((self.dots.iter()).map(|d| (d.0, d.1, DOT_WORTH, SquadId::MAX)))
            .filter(|t| t.2 > 0.0)
            .collect();
        targets
            .iter()
            .filter(|t| reach(t.0, t.1) && clear(t.0, t.1))
            .map(|t| {
                let sum: f32 = targets
                    .iter()
                    .filter(|o| dist_sq(o.0, o.1, t.0, t.1) <= spread * spread)
                    .map(|o| o.2)
                    .sum();
                let again = self.shelled.iter().any(|(x, z, at)| {
                    tick.saturating_sub(*at) < SHELLED_TICKS
                        && dist_sq(*x, *z, t.0, t.1) <= spread * spread
                });
                (if again { sum * 0.5 } else { sum }, t)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.3.cmp(&a.1.3)))
            .map(|(sum, t)| (t.0, t.1, sum))
    }

    /// Whether a barrage may go to the crew at `at` with the shell that flies there, although
    /// `best` is what it would shell otherwise: not from a better target, nor on a spot that
    /// was shelled a moment ago.
    pub(crate) fn worth_following(
        &self,
        tick: u64,
        at: (f32, f32),
        best: Option<(f32, f32, f32)>,
    ) -> bool {
        let near = |x: f32, z: f32| dist_sq(x, z, at.0, at.1) <= 7.0 * 7.0;
        let just = |s: &(f32, f32, u64)| tick.saturating_sub(s.2) < SHELLED_TICKS && near(s.0, s.1);
        !self.shelled.iter().any(just)
            && best.is_none_or(|b| b.2 <= LONE_CREW_WORTH || near(b.0, b.1))
    }

    pub(crate) fn note_shelled(&mut self, tick: u64, x: f32, z: f32) {
        self.shelled
            .retain(|(_, _, t)| tick.saturating_sub(*t) < SHELLED_TICKS);
        self.shelled.push((x, z, tick));
    }

    /// BUG-547: the British base artillery. One Infantry Section carries the flares, and the
    /// 25-pounders are called on a machine gun, a house or a group that has settled.
    pub(crate) fn base_barrage(&mut self, obs: &PlayerObservation) -> Option<SimCommand> {
        let guns = obs.m85.base_guns.as_ref()?;
        let spare = obs.resources.munitions - self.saving;
        if guns.spotters.is_empty() {
            let line = obs
                .own_squads
                .iter()
                .filter(|s| s.role == SquadRole::LineInfantry)
                .count();
            if guns.carried || line < 3 || spare < guns.flares + 10.0 {
                return None;
            }
            return obs
                .own_squads
                .iter()
                .filter(|s| guns.candidates.contains(&s.id) && !s.retreating && !s.in_combat)
                .max_by(|a, b| a.hp_ratio.total_cmp(&b.hp_ratio).then(b.id.cmp(&a.id)))
                .map(|s| SimCommand::PurchaseSquadKitUpgrade {
                    squad_id: s.id,
                    upgrade_stem: FLARES.to_string(),
                });
        }
        let (cost, ..) =
            crate::indirect::base_artillery::base_artillery_mission(crate::BaseArtilleryMode::HighExplosive);
        if spare < cost + 5.0 {
            return None;
        }
        let reach = |x: f32, z: f32| {
            guns.spotters
                .iter()
                .any(|(sx, sz, r)| dist_sq(*sx, *sz, x, z) <= (r - 1.0) * (r - 1.0))
        };
        let (x, z, sum) = self.shell_target(obs, &reach, 12.0, None)?;
        if sum < BASE_BARRAGE_WORTH {
            return None;
        }
        self.note_shelled(obs.tick, x, z);
        Some(SimCommand::FireBaseArtillery {
            mode: crate::BaseArtilleryMode::HighExplosive,
            x,
            z,
        })
    }
}
