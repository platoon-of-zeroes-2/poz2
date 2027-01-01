//! Turning hulls and guns, automatic reverse and the arcs weapons bear in.
//!
//! * **Casemates (BUG-449).** A turretless gun fires only once its barrel lies inside the
//!   retail `fire_cone_angle` (5°) of the target, and the barrel never leaves the hull's
//!   `tracking/normal` arc.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, *, OrderKind, Squad};

/// Infantry walking under an order fires as far round as its weapon tracks: retail
/// `tracking/normal` ±90° for rifles and submachine guns (never behind). A ±45° cone used to
/// silence a squad that ran across an enemy's front. Standing still it keeps the ±43° aim arc
/// and turns to face its target.
pub const MOVING_FIRE_HALF_ARC_RAD: f32 = std::f32::consts::FRAC_PI_2;
pub const STANDING_FIRE_HALF_ARC_RAD: f32 = 0.75;
/// A tank's coaxial MG fires only within ±6° of the turret, a hull MG within ±18° of the hull.
pub const COAX_MG_HALF_ARC_RAD: f32 = 0.105;
pub const HULL_MG_HALF_ARC_RAD: f32 = 0.314;

/// The yaw step a vehicle hull may turn this tick toward `target` (never a snap).
pub fn turn_toward(current: f32, target: f32, rate_rad_per_sec: f32) -> f32 {
    let max_step = rate_rad_per_sec.max(0.05) * SIM_DT;
    let delta = wrap_angle(target - current);
    wrap_angle(current + delta.clamp(-max_step, max_step))
}

/// Exact auto-reverse rule of [`SimWorld::step_vehicle_travel`]: a tracked vehicle given a
/// plain move to a point within 22 m that lies within 65° of straight behind it backs up
/// instead of turning around. Wheeled vehicles turn for anything but a couple of metres.
pub fn vehicle_will_auto_reverse(sq: &Squad, dest_x: f32, dest_z: f32) -> bool {
    sq.role.is_vehicle() && auto_reverse_rule(sq, dest_x, dest_z)
}

/// The rule itself, shared with the movement code: final point within
/// [`AUTO_REVERSE_MAX_DIST_M`] ([`CAR_BACKS_UP_M`] for a car) and within
/// [`AUTO_REVERSE_REAR_HALF_ARC_RAD`] of dead astern.
pub(crate) fn auto_reverse_rule(sq: &Squad, fx: f32, fz: f32) -> bool {
    let (fdx, fdz) = (fx - sq.x, fz - sq.z);
    let final_dist = (fdx * fdx + fdz * fdz).sqrt();
    let rear_delta = wrap_angle(fdx.patan2(fdz) - wrap_angle(sq.facing_yaw + std::f32::consts::PI));
    final_dist <= backs_up_m(sq) && rear_delta.abs() < AUTO_REVERSE_REAR_HALF_ARC_RAD
}

/// Auto-reverse: how far behind it (m) `sq` backs up to a place instead of turning round.
pub(crate) fn backs_up_m(sq: &Squad) -> f32 {
    if sq.uses_wheeled_drive() {
        CAR_BACKS_UP_M
    } else {
        AUTO_REVERSE_MAX_DIST_M
    }
}

/// Auto-reverse: the farthest order (m) a tracked vehicle backs up to.
pub const AUTO_REVERSE_MAX_DIST_M: f32 = 22.0;
/// ... and a car, which has no room to turn round there (BUG-585, M85: it was put there).
pub const CAR_BACKS_UP_M: f32 = 2.5;
/// Auto-reverse: half arc (rad, 65°) behind the hull an order must fall inside.
pub const AUTO_REVERSE_REAR_HALF_ARC_RAD: f32 = 65.0 * std::f32::consts::PI / 180.0;

/// Casemate vehicles: the half arc (rad) their main gun traverses either side of the hull.
/// Retail `weapon_bag/tracking/normal/max_left`/`max_right` of each main gun
/// ([`crate::vehicle_arcs`]): the casemates, and every car and half-track whose gun looks
/// over the bonnet (Kubelwagen 30°, M3A1, M5 and Sd.Kfz. 250/251 35°).
pub fn vehicle_casemate_half_arc_rad(sq: &Squad) -> Option<f32> {
    if !sq.role.is_vehicle() {
        return None;
    }
    crate::vehicle_arcs::main_gun_half_arc_deg(sq).map(f32::to_radians)
}

/// The half arc the client draws a main gun inside. One that rests over the tail is drawn as
/// it lies: the sim keeps it in its arc.
pub fn drawn_gun_half_arc_rad(sq: &Squad) -> Option<f32> {
    vehicle_casemate_half_arc_rad(sq).filter(|_| crate::vehicle_arcs::main_gun_rest_yaw(sq) == 0.0)
}

/// The same as `(to the left, to the right)` (rad).
pub fn vehicle_casemate_arc_rad(sq: &Squad) -> Option<(f32, f32)> {
    if !sq.role.is_vehicle() {
        return None;
    }
    crate::vehicle_arcs::main_gun_arc_deg(sq).map(|(left, right)| (left.to_radians(), right.to_radians()))
}

/// Whether the squad has a coaxial machine gun on its turret (tanks) as opposed to a bow
/// (hull) machine gun only (casemate vehicles with an MG).
pub fn vehicle_mg_is_hull(sq: &Squad) -> bool {
    vehicle_casemate_half_arc_rad(sq).is_some()
}

/// Whether the target bearing `yaw_to_target` is inside a tank MG's arc: coaxial ±6° of
/// the turret, hull ±18° of the hull.
pub fn tank_mg_can_bear(sq: &Squad, yaw_to_target: f32) -> bool {
    let coax_ok = wrap_angle(yaw_to_target - sq.turret_yaw).abs() <= COAX_MG_HALF_ARC_RAD;
    let hull_ok = wrap_angle(yaw_to_target - sq.facing_yaw).abs() <= HULL_MG_HALF_ARC_RAD;
    if vehicle_mg_is_hull(sq) {
        hull_ok
    } else {
        coax_ok || hull_ok
    }
}

/// Retail `tracking/normal/max_right` (rad) of a handheld weapon: from its file, else by the
/// names of those where it is not ±90°.
fn moving_fire_half_arc(w: &crate::WeaponStats) -> f32 {
    if let Some(h) = &w.handling {
        return h.left_deg.max(h.right_deg).to_radians().max(STANDING_FIRE_HALF_ARC_RAD);
    }
    let has = |s: &str| w.weapon_stem.contains(s);
    if has("panzer_grenadier_mp40") || has("panzerfusilier_mp44") || has("shock_troops_mosin") {
        100.0f32.to_radians()
    } else if has("bar_30_06") {
        80.0f32.to_radians()
    } else if has("weapon_crew") || has("pistol") || has("elite_grenadier_mp44") || has("gewehr_42") {
        60.0f32.to_radians()
    } else {
        MOVING_FIRE_HALF_ARC_RAD
    }
}

/// Aim half arc (rad) an infantry squad fires inside: wider while walking under an order.
pub fn infantry_fire_half_arc(sq: &Squad) -> f32 {
    let moving = sq.target_pos.is_some() || !sq.waypoints.is_empty();
    if moving && !sq.retreating && !sq.weapon.disable_moving_firing {
        moving_fire_half_arc(&sq.weapon)
    } else {
        STANDING_FIRE_HALF_ARC_RAD
    }
}

// ------------------------------------------------------------------ aiming

/// Turn `sq` toward bearing `yaw`: a vehicle hull at its retail rotation rate (never a
/// snap), anything else at once.
pub(crate) fn face_or_turn(sq: &mut Squad, yaw: f32) {
    if sq.role.is_vehicle() {
        sq.facing_yaw = turn_toward(sq.facing_yaw, yaw, sq.rotation_rate_rad);
        if let Some((left, right)) = vehicle_casemate_arc_rad(sq) {
            let rest = sq.facing_yaw + crate::vehicle_arcs::main_gun_rest_yaw(sq);
            let rel = wrap_angle(sq.turret_yaw - rest).clamp(-right, left);
            sq.turret_yaw = wrap_angle(rest + rel);
        }
    } else {
        sq.facing_yaw = yaw;
    }
}

/// Lay a vehicle's main gun on bearing `yaw`; returns whether it is on target (±12.5°).
/// Turreted vehicles traverse the turret. Casemate vehicles traverse the gun only inside
/// [`vehicle_casemate_half_arc_rad`] and, standing still, pivot the hull at its rotation
/// rate until the target is inside that arc.
pub(crate) fn aim_vehicle_gun(sq: &mut Squad, yaw: f32) -> bool {
    let traverse = sq.turret_traverse_rad_per_sec();
    sq.gun_crew.turret_idle_ticks = 0;
    if let Some((left, right)) = vehicle_casemate_arc_rad(sq) {
        // Yaw grows to the left.
        let in_reach = |rel: f32| rel.clamp(-right, left);
        let rest = crate::vehicle_arcs::main_gun_rest_yaw(sq);
        let rel = wrap_angle(yaw - sq.facing_yaw - rest);
        if matches!(sq.order, OrderKind::AttackSquad(_)) {
            // Told to shoot at it: that is where it faces now.
            sq.desired_facing = None;
        }
        // PT-22: a hull still turning to the facing it was ordered to finishes that turn. The
        // gun pulled it the other way in the same tick, and it swung to and fro.
        if in_reach(rel) != rel
            && sq.target_pos.is_none()
            && sq.waypoints.is_empty()
            && sq.desired_facing.is_none()
        {
            // The hull brings the gun to bear, not its nose: the M15A1 turns its tail.
            sq.facing_yaw = turn_toward(sq.facing_yaw, wrap_angle(yaw - rest), sq.rotation_rate_rad);
        }
        // The gun swings inside its arc, never across the gap behind it: the M15A1's, which
        // turns 135° either way, ran into the end of its arc for good when the short way round
        // led over the blind side.
        let rest = sq.facing_yaw + rest;
        let want_rel = in_reach(wrap_angle(yaw - rest));
        let now_rel = in_reach(wrap_angle(sq.turret_yaw - rest));
        let step = traverse.max(0.05) * SIM_DT;
        let tr = now_rel + (want_rel - now_rel).clamp(-step, step);
        sq.turret_yaw = wrap_angle(rest + tr);
        // BUG-449 (M79): a casemate fires only with the target inside its gun's retail
        // `fire_cone_angle` (5°), never sideways out of the hull: the old 12.6° tolerance let
        // a 15° casemate shoot 27° off its nose.
        wrap_angle(yaw - sq.turret_yaw).abs() <= crate::vehicles::vehicle_facing::casemate_fire_cone_rad()
    } else {
        let delta = wrap_angle(yaw - sq.turret_yaw);
        let max_trav = traverse * SIM_DT;
        sq.turret_yaw = wrap_angle(sq.turret_yaw + delta.clamp(-max_trav, max_trav));
        delta.abs() <= 0.22
    }
}

/// Bring the main gun of `sq` onto bearing `yaw` the way that gun turns: the turret or the
/// hull of a vehicle, the trails of an anti-tank gun, or the men themselves. `true` once it
/// bears. Every order that names a target on the ground goes through here before it fires.
pub(crate) fn lay_main_gun_on(sq: &mut Squad, yaw: f32, tick: u64) -> bool {
    if sq.role.is_vehicle() {
        aim_vehicle_gun(sq, yaw)
    } else if crate::combat::at_gun_handling::lays_by_carriage(sq) {
        crate::combat::at_gun_handling::lay_gun_on(sq, yaw, tick)
    } else {
        if is_crewed_weapon(sq.role) {
            sq.turret_yaw = yaw;
        } else if sq.target_pos.is_none() {
            sq.facing_yaw = yaw;
            sq.turret_yaw = yaw;
        }
        true
    }
}

/// Whether the crew of `sq` can fire the main gun at all: set up, not in shock, the gun
/// neither wrecked nor switched off.
pub(crate) fn main_gun_works(sq: &Squad) -> bool {
    sq.is_deployed()
        && crate::combat::at_gun_handling::at_gun_stands_to_fire(sq)
        && sq.crew_shocked_ticks == 0
        && !sq.is_disarmed()
        && !(sq.main_gun_destroyed && sq.weapon.is_cannon)
}

impl SimWorld {
    /// Free Fire AT gun: an enemy base building, finished field defense (mines excluded) or
    /// base module it can see and reach.
    pub(crate) fn at_gun_structure_in_reach(&self, sq: &Squad, range: f32) -> bool {
        let r2 = range * range;
        use crate::behavioral_parity::AimedAt;
        let ok = |x: f32, z: f32, what: AimedAt| {
            dist_sq(sq.x, sq.z, x, z) <= r2
                && crate::combat::at_gun_handling::gun_bears_on(sq, x, z)
                && !self.line_blocked_by_smoke(sq.x, sq.z, x, z)
                && !self.hedgerow_blocks_direct_fire(sq, x, z)
                && self.house_wall_on_line(sq, (x, z), what).is_none()
                && self.is_point_visible_to_team(sq.team, x, z)
        };
        self.buildings
            .iter()
            .any(|b| b.team != sq.team && b.hp > 0.0 && ok(b.x, b.z, AimedAt::Building(b.id)))
            || self.field_defenses.iter().any(|d| {
                !d.destroyed
                    && d.team != sq.team
                    && d.build_progress >= 0.999
                    && !d.kind.is_mine()
                    // Milestone 47: neutral sandbags, wire and tank traps are no target.
                    && !crate::combat::defense_targeting::is_neutral_defense(d, d.kind == FieldDefenseKind::SlitTrench)
                    && ok(d.x, d.z, AimedAt::Open)
            })
            || self
                .nearest_enemy_base_module(sq.team, sq.x, sq.z, range)
                .is_some_and(|(_, _, mx, mz)| ok(mx, mz, AimedAt::Open))
    }
}

/// Whether a tracked vehicle on a plain move drives this leg in reverse. Milestone 49: the
/// auto-reverse rule ([`crate::vehicles::vehicle_facing::auto_reverse_rule`]) is decided once per goal and then
/// held, so a short move behind the hull stays in reverse gear all the way. Re-testing it
/// every tick flipped it off whenever the goal drifted out of the 65 deg rear arc (a detour
/// waypoint, or the last metre beside the goal) and the hull spun 180 deg on the spot.
///
/// Milestone 85 (BUG-597): forward gear is held as well. A tank that had turned round to take
/// its way past a house found its goal within 22 m behind it half-way, went into reverse and
/// turned back to where it had come from, and so on. And only a way that begins behind it
/// (`to`, its next point) is driven backwards.
pub(crate) fn latched_auto_reverse(sq: &mut Squad, to: (f32, f32), goal: (f32, f32)) -> bool {
    const SAME_GOAL_M: f32 = 2.0;
    let (fx, fz) = goal;
    let same = |held: Option<(f32, f32)>| {
        held.is_some_and(|(x, z)| dist_sq(x, z, fx, fz) <= SAME_GOAL_M * SAME_GOAL_M)
    };
    if same(sq.reverse_latch)
        && dist_sq(sq.x, sq.z, fx, fz) <= (crate::vehicles::vehicle_facing::AUTO_REVERSE_MAX_DIST_M + 4.0).powi(2)
    {
        return true;
    }
    sq.reverse_latch = None;
    if same(sq.nav_progress.forward) {
        return false;
    }
    let (s, c) = sq.facing_yaw.psin_cos();
    let begins_behind = (to.0 - sq.x) * s + (to.1 - sq.z) * c < 0.0;
    if begins_behind && crate::vehicles::vehicle_facing::auto_reverse_rule(sq, fx, fz) {
        sq.nav_progress.forward = None;
        sq.reverse_latch = Some(goal);
        return true;
    }
    sq.nav_progress.forward = Some(goal);
    false
}

/// PT-22: beyond this angle (rad, 150°) off its way a hull keeps turning the way round it
/// began.
const PIVOT_HOLD_RAD: f32 = 150.0 * std::f32::consts::PI / 180.0;
/// PT-22: a hull that has turned so far (rad, one and a quarter times round) on the spot for
/// one goal gives it up.
const PIVOT_GIVES_UP_RAD: f32 = 2.5 * std::f32::consts::PI;

/// PT-22: how far and which way round a tracked hull still has to turn on the spot. With its
/// way dead astern the shorter side changes with every step its target takes; the hull
/// twitched left and right and never came round. It keeps to the side it began with.
pub(crate) fn held_pivot(sq: &mut Squad, delta: f32) -> f32 {
    let held = sq.nav_progress.pivot_sign;
    let delta = if held * delta < 0.0 && delta.abs() > PIVOT_HOLD_RAD {
        delta + held * std::f32::consts::TAU
    } else {
        delta
    };
    sq.nav_progress.pivot_sign = if delta == 0.0 { 0.0 } else { delta.signum() };
    delta
}

/// PT-22: count `step` rad of turning on the spot for `goal`. True once the hull has been
/// right round and more for the same goal: no way lies there, and it would turn for ever.
pub(crate) fn spins_for_nothing(sq: &mut Squad, goal: (f32, f32), step: f32) -> bool {
    let spun = match sq.nav_progress.spun {
        Some((for_goal, so_far)) if dist_sq(for_goal.0, for_goal.1, goal.0, goal.1) <= 4.0 => {
            so_far + step.abs()
        }
        _ => step.abs(),
    };
    sq.nav_progress.spun = Some((goal, spun));
    spun > PIVOT_GIVES_UP_RAD
}

/// Whether a vehicle drives backwards right now: an explicit reverse order, or a plain move
/// it latched into reverse ([`latched_auto_reverse`]). Its lane (crush, sidestep, yielding)
/// is then behind the hull.
pub(crate) fn drives_reversed(s: &Squad) -> bool {
    matches!(s.order, OrderKind::ReverseMove { .. })
        || (s.role.is_vehicle() && s.reverse_latch.is_some())
}

/// BUG-449: retail `weapon_bag/fire_cone_angle` (deg) of every casemate main gun.
pub const CASEMATE_FIRE_CONE_DEG: f32 = 5.0;

/// BUG-449: half the fire cone (rad) inside which a casemate gun may fire.
pub fn casemate_fire_cone_rad() -> f32 {
    CASEMATE_FIRE_CONE_DEG.to_radians()
}
