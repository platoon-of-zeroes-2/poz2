//! A tank's turret never waits for its loader.
//!
//! * **Laying while loading.** A turret starts round to the next target the moment there is
//!   one, not once the shell is in: in [`crate::SimWorld`]'s fire step a vehicle whose main gun
//!   is still loading picks its target and traverses ([`gun_lays`]), it just does not fire.
//!   The coaxial machine gun looks where the turret looks, so it opens up meanwhile. The
//!   turret used to stand still through the whole reload (up to 6 s on a T-34) and the coaxial
//!   gun with it.
//! * **A target the gun may not shoot yet.** Told to shoot something it sees but cannot reach,
//!   the turret follows it on the way there. With Prioritize Vehicles on and only infantry
//!   about, the main gun stays silent but the turret turns the coaxial gun on them
//!   ([`SimWorld::point_to_look_at`]).
//! * **Idle turrets.** Its gun's own `aim/post_firing_aim_time` after it was last laid (4 s
//!   for most tank guns, 2 for the Comet's, 1 for an armored car's) a turret goes back to straight ahead at
//!   [`IDLE_TRAVERSE_SHARE`] of its traverse, and stays there with the hull.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::vehicles::vehicle_facing::{turn_toward, vehicle_casemate_half_arc_rad};
use crate::vehicles::vehicle_secondary_weapons::SecondaryMount;
use crate::{dist_sq, wrap_angle, OrderKind, SimWorld, Squad, SIM_TICK_HZ};
use poz2_map::portable_math::PortableMath;

/// How long (s) a turret keeps looking where it last aimed, when its gun's file is not read:
/// what most tank guns have.
pub const TURRET_IDLE_SECS: f32 = 4.0;

/// How long (s) the turret of `sq` keeps looking where it last aimed.
fn idle_secs(sq: &Squad) -> f32 {
    sq.weapon.handling.map_or(TURRET_IDLE_SECS, |h| h.post_firing_aim_secs)
}

/// The share of its traverse rate an idle turret comes back to the front at.
pub const IDLE_TRAVERSE_SHARE: f32 = 0.5;
/// An idle turret this close (rad) to straight ahead is there.
const STRAIGHT_AHEAD_RAD: f32 = 0.002;

/// Whether the main gun of `sq` is laid by [`crate::vehicles::vehicle_facing::aim_vehicle_gun`],
/// so that it can be while it loads.
pub(crate) fn gun_lays(sq: &Squad) -> bool {
    sq.role.is_vehicle() && !sq.weapon.is_mortar
}

/// A vehicle with a turret that turns all round.
fn has_turret(sq: &Squad) -> bool {
    gun_lays(sq) && vehicle_casemate_half_arc_rad(sq).is_none()
}

/// The reach (m) of the coaxial machine gun on the turret of `sq`.
fn coaxial_reach(sq: &Squad) -> Option<f32> {
    sq.secondary_weapons
        .iter()
        // Neither a gun that is not bought yet nor one that turns by itself.
        .filter(|s| sq.secondary_fitted(s) && crate::vehicle_arcs::weapon_arc_deg(&s.weapon).is_some())
        .filter(|s| match s.heading {
            // It hangs on the main gun and looks the same way.
            Some(rest) => s.parent == Some(sq.main_hardpoint()) && rest.abs() < std::f32::consts::FRAC_PI_2,
            None => s.mount == SecondaryMount::Coaxial,
        })
        .map(|s| s.weapon.range_far)
        .reduce(f32::max)
}

impl SimWorld {
    /// Where the turret of `sq`, whose main gun has nothing it may shoot, looks meanwhile: at
    /// the squad it was told to attack, or at the nearest infantry its coaxial gun reaches.
    pub(crate) fn point_to_look_at(&self, sq: &Squad) -> Option<(f32, f32)> {
        if !has_turret(sq) {
            return None;
        }
        if matches!(sq.order, OrderKind::AttackSquad(_)) {
            return sq
                .focus_target
                .and_then(|id| self.squads.get(&id))
                .filter(|t| {
                    t.team != sq.team
                        && t.models > 0
                        && t.boarded_in.is_none()
                        && self.is_squad_visible_to_team(t.id, sq.team)
                })
                .map(|t| (t.x, t.z));
        }
        if sq.hold_fire {
            return None;
        }
        let reach = coaxial_reach(sq)?;
        self.squads
            .values()
            .filter(|t| {
                t.team != sq.team
                    && t.models > 0
                    && t.boarded_in.is_none()
                    && !t.role.is_vehicle()
                    && dist_sq(sq.x, sq.z, t.x, t.z) <= reach * reach
                    && self.is_squad_visible_to_team(t.id, sq.team)
                    && !self.line_blocked_by_smoke(sq.x, sq.z, t.x, t.z)
                    && !self.direct_fire_blocked_at(sq, t)
                    && self.house_wall_before(sq, t).is_none()
            })
            .min_by(|a, b| {
                dist_sq(sq.x, sq.z, a.x, a.z).total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z))
            })
            .map(|t| (t.x, t.z))
    }

    /// One tick of the turrets nobody lays: back to straight ahead after a while.
    pub(crate) fn return_idle_turrets(&mut self) {
        let tick = self.tick;
        for sq in self.squads.values_mut() {
            if sq.models == 0 || !has_turret(sq) {
                continue;
            }
            let wait = (idle_secs(sq) * SIM_TICK_HZ as f32) as u16;
            let idle = &mut sq.gun_crew.turret_idle_ticks;
            *idle = idle.saturating_add(1);
            let fired_lately = sq
                .last_combat_tick
                .is_some_and(|t| tick.saturating_sub(t) < u64::from(wait));
            if *idle <= wait
                || fired_lately
                || sq.abandoned_vehicle
                || sq.crew_shocked_ticks > 0
                || sq.pending_barrage.is_some()
                || matches!(
                    sq.order,
                    OrderKind::AttackGround { .. } | OrderKind::AttackBuilding(_)
                )
            {
                continue;
            }
            let off = wrap_angle(sq.facing_yaw - sq.turret_yaw).abs();
            sq.turret_yaw = if off <= STRAIGHT_AHEAD_RAD {
                sq.facing_yaw
            } else {
                let rate = sq.turret_traverse_rad_per_sec() * IDLE_TRAVERSE_SHARE;
                turn_toward(sq.turret_yaw, sq.facing_yaw, rate)
            };
        }
    }

    /// The bearing from `sq` to `at`.
    pub(crate) fn bearing_to(sq: &Squad, at: (f32, f32)) -> f32 {
        (at.0 - sq.x).patan2(at.1 - sq.z)
    }
}
