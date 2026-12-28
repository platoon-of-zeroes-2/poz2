//! Towed anti-tank guns: trails, the traverse inside the retail cone and pivoting the carriage.
//!
//! - BUG-128: AT guns lay their barrel at the retail traverse and pivot before they move;
//!   tanks steer at their retail `rotation_rate`.
//! - BUG-254 / BUG-260 / BUG-265: towed AT guns lift their trails before they move or pivot
//!   their carriage, and drop them again before they fire ([`at_gun_trail_secs`]). While set
//!   up the carriage stays put and only the barrel traverses inside the retail cone
//!   ([`AT_GUN_RETAIL`]); [`crate::Squad::at_gun_motion_state`] tells the renderer which.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{wrap_angle, SIM_DT, Squad, SquadRole};

// ---------------------------------------------------------------------------------------
// BUG-128: AT guns
// ---------------------------------------------------------------------------------------

/// A towed gun pointing more than this far off its path pivots in place before it moves.
pub const AT_GUN_PIVOT_BEFORE_MOVE_RAD: f32 = 30.0 * std::f32::consts::PI / 180.0;
/// `75mm_pak_40_mp` `weapon_bag/fire/fire_cone_angle` (deg): the barrel must point within
/// this of the target to fire.
pub const AT_GUN_FIRE_CONE_DEG: f32 = 5.0;
/// `75mm_pak_40_mp` `tracking/speed_horizontal` (deg/s), for guns the archive gave none.
pub const AT_GUN_DEFAULT_TRAVERSE_DEG: f32 = 14.0;

/// Whether `sq` carries out a Reverse Move: a vehicle, or a gun on a carriage its crew can
/// pull back by the trail with the shield toward the enemy. The PaK 43 cannot be moved.
pub fn can_reverse_move(sq: &Squad) -> bool {
    sq.role.is_vehicle()
        || crate::behavioral_parity::rolls_on_carriage(sq)
            && squad_at_gun_retail(sq).is_none_or(|g| g.speed > 0.0)
}

/// Whether a moving towed gun this far (`yaw_delta`, rad) off its path must pivot first.
pub fn at_gun_must_pivot(yaw_delta: f32) -> bool {
    yaw_delta.abs() > AT_GUN_PIVOT_BEFORE_MOVE_RAD
}

/// Lay an AT gun's barrel toward `to_target_yaw` across its arc at the retail traverse.
/// Returns whether it points within [`AT_GUN_FIRE_CONE_DEG`] of the target.
pub fn traverse_at_gun(sq: &mut Squad, to_target_yaw: f32, half_arc: f32) -> bool {
    let rate = if sq.weapon.traverse_deg_per_sec > 0.0 {
        sq.weapon.traverse_deg_per_sec
    } else {
        AT_GUN_DEFAULT_TRAVERSE_DEG
    };
    let rel_want = wrap_angle(to_target_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let rel_now = wrap_angle(sq.turret_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let max_t = rate.to_radians() * SIM_DT;
    let rel_next = rel_now + (rel_want - rel_now).clamp(-max_t, max_t);
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel_next);
    wrap_angle(to_target_yaw - sq.turret_yaw).abs() <= AT_GUN_FIRE_CONE_DEG.to_radians()
}

// ---------------------------------------------------------------------------------------
// BUG-254 / BUG-260 / BUG-265: towed AT guns
// ---------------------------------------------------------------------------------------

/// Retail `data/art/armies/common/vehicles/antitank_guns/antitank_guns.rga`
/// `unhitch\positioning\transitions\ready_setup_trans` (s): the crew lifts the trails off the
/// ground before the carriage moves or pivots. Every AT gun model that hangs this animation
/// set (`antitank_75mm_pak40`, `m1_57mm_antitank_gun` and the 6-pounder that shares it,
/// `antitank_45mm_m1942`, `artillery_76mm_zis3`) plays it. The guns' `weapon_bag/teardown/
/// duration` is 0: retail times the trail lift by this animation, not by the weapon.
pub const AT_GUN_TRAIL_LIFT_SECS: f32 = 1.3;
/// Same set, `unhitch\positioning\transitions\setup_ready_trans` (s): the trails drop and the
/// gun braces before it can fire (`weapon_bag/setup/duration` 0).
pub const AT_GUN_TRAIL_DROP_SECS: f32 = 1.5;
/// `antitank_guns_big.rga` `pickup` (s): the PaK 43's crew lifts its cruciform trails.
pub const PAK43_TRAIL_LIFT_SECS: f32 = 2.033;
/// `antitank_guns_big.rga` `drop` (s).
pub const PAK43_TRAIL_DROP_SECS: f32 = 2.033;
/// A set-up gun turns its carriage only for a facing change larger than this (rad); a
/// smaller one is laid by the barrel alone.
pub const AT_GUN_CARRIAGE_EPS_RAD: f32 = 0.02;

/// One towed gun's live retail numbers: the gun entity's `moving_ext` and its main
/// weapon's `weapon_bag`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtGunRetail {
    /// Display name.
    pub name: &'static str,
    /// Substrings of the squad's retail `sbps` stem that select this gun.
    pub keys: &'static [&'static str],
    /// `ebps` gun entity.
    pub ebps: &'static str,
    /// Main weapon `weapon` blueprint.
    pub weapon: &'static str,
    /// `moving_ext/speed_max` (m/s).
    pub speed: f32,
    /// `moving_ext/acceleration`, `deceleration` (m/s²); -1 is the engine default.
    pub acceleration: f32,
    pub deceleration: f32,
    /// `moving_ext/rotation_rate` (deg/s): the carriage pivot.
    pub rotation_rate: f32,
    /// `weapon_bag/tracking/normal/speed_horizontal` (deg/s): the barrel traverse.
    pub traverse_speed: f32,
    /// `tracking/normal/max_right` (= -`max_left`, deg): half the firing cone.
    pub cone_half_deg: f32,
    /// `weapon_bag/range/max`, `min` (m).
    pub range_max: f32,
    pub range_min: f32,
    /// Seconds to drop the trails and brace (setup) and to lift them (teardown).
    pub setup_secs: f32,
    pub teardown_secs: f32,
    /// `weapon_bag/behaviour/ignore_shot_blocking`.
    pub ignores_shot_blocking: bool,
}

/// Every towed AT gun of the five armies, as `AttribArchive.sga` 4.0.24336.0 authors it.
pub const AT_GUN_RETAIL: [AtGunRetail; 7] = [
    AtGunRetail {
        name: "PaK 40 75 mm",
        keys: &["pak40", "pak_40"],
        ebps: "pak40_75mm_at_gun_mp",
        weapon: "75mm_pak_40_mp",
        speed: 3.6,
        acceleration: 3.0,
        deceleration: 4.0,
        rotation_rate: 75.0,
        traverse_speed: 14.0,
        cone_half_deg: 30.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "M1 57 mm",
        keys: &["57mm"],
        ebps: "m1_57mm_antitank_gun_mp",
        weapon: "m1_57mm_at_gun__mp",
        speed: 3.6,
        acceleration: -1.0,
        deceleration: -1.0,
        rotation_rate: 75.0,
        traverse_speed: 18.0,
        cone_half_deg: 40.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "QF 6-pounder",
        keys: &["6_pounder", "6-pounder", "6pounder", "6lb"],
        ebps: "brit_6_pounder_at_gun_mp",
        weapon: "brit_6_pounder_at_gun_mp",
        speed: 3.6,
        acceleration: 3.0,
        deceleration: 4.0,
        rotation_rate: 75.0,
        traverse_speed: 12.0,
        cone_half_deg: 30.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "M-42 45 mm",
        keys: &["45mm", "53-k", "53k"],
        ebps: "m1937_53-k_45mm_at_gun_mp",
        weapon: "53k_45mm_m1937_at_gun_mp",
        speed: 3.6,
        acceleration: -1.0,
        deceleration: -1.0,
        rotation_rate: 135.0,
        traverse_speed: 20.0,
        cone_half_deg: 40.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "ZiS-3 76 mm",
        keys: &["zis"],
        ebps: "m1942_76mm_divisional_gun_zis-3_mp",
        weapon: "zis3_76mm_m1942__at_gun_mp",
        speed: 3.6,
        acceleration: -1.0,
        deceleration: -1.0,
        rotation_rate: 75.0,
        traverse_speed: 12.0,
        cone_half_deg: 30.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "Raketenwerfer 43",
        keys: &["raketenwerfer", "puppchen"],
        ebps: "raketenwerfer43_88mm_puppchen_antitank_gun_mp",
        weapon: "raketenwerfer43_88mm_wg_mp",
        speed: 3.6,
        acceleration: 2.5,
        deceleration: 3.5,
        rotation_rate: 75.0,
        traverse_speed: 12.0,
        cone_half_deg: 35.0,
        range_max: 55.0,
        range_min: 0.0,
        // No trails: `weapon_bag/setup/duration` 0.75, teardown 0 (it runs off at once).
        setup_secs: 0.75,
        teardown_secs: 0.0,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "PaK 43 88 mm",
        keys: &["pak43", "pak_43"],
        ebps: "pak43_88mm_at_gun_mp",
        weapon: "pak43_88mm_atg_mp",
        // `speed_max` 0: an emplacement that only pivots.
        speed: 0.0,
        acceleration: 1.875,
        deceleration: 5.5,
        rotation_rate: 20.0,
        traverse_speed: 25.0,
        cone_half_deg: 20.0,
        range_max: 80.0,
        range_min: 5.0,
        setup_secs: PAK43_TRAIL_DROP_SECS,
        teardown_secs: PAK43_TRAIL_LIFT_SECS,
        ignores_shot_blocking: true,
    },
];

/// The retail row of the towed gun a squad of retail stem `stem` serves.
pub fn at_gun_retail(stem: &str) -> Option<&'static AtGunRetail> {
    let s = stem.to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    // PaK 43 before PaK 40 is moot (distinct keys), Raketenwerfer before nothing.
    AT_GUN_RETAIL
        .iter()
        .find(|g| g.keys.iter().any(|k| s.contains(k)))
}

/// The retail row of `sq`'s gun when it is an AT gun squad (a default AT gun squad with no
/// known stem counts as a PaK 40-class towed gun).
pub fn squad_at_gun_retail(sq: &Squad) -> Option<&'static AtGunRetail> {
    if sq.role != SquadRole::AtGun {
        return None;
    }
    at_gun_retail(&sq.retail_squad)
        .or_else(|| at_gun_retail(&sq.weapon.weapon_stem))
        .or_else(|| at_gun_retail(&sq.display_name.replace(' ', "")))
        .or(Some(&AT_GUN_RETAIL[0]))
}

/// `(setup, teardown)` seconds of an AT gun squad: drop and lift its trails.
pub fn at_gun_trail_secs(sq: &Squad) -> Option<(f32, f32)> {
    squad_at_gun_retail(sq).map(|g| (g.setup_secs, g.teardown_secs))
}

/// Half the firing cone (deg) of an AT gun squad (`tracking/normal/max_right`).
pub fn at_gun_cone_half_deg(sq: &Squad) -> Option<f32> {
    squad_at_gun_retail(sq).map(|g| g.cone_half_deg)
}

/// Barrel traverse (deg/s) of an AT gun: the loaded weapon's `speed_horizontal`, else the
/// retail table.
pub fn at_gun_traverse_deg(sq: &Squad) -> f32 {
    if sq.weapon.traverse_deg_per_sec > 0.0 {
        sq.weapon.traverse_deg_per_sec
    } else {
        squad_at_gun_retail(sq).map_or(crate::combat::at_gun_handling::AT_GUN_DEFAULT_TRAVERSE_DEG, |g| {
            g.traverse_speed
        })
    }
}

/// `aim/ready_aim_time`, `fire_aim_time` and `fire/wind_up` of an anti-tank gun (s): 0.125 +
/// 0.375 + 0 for the Raketenwerfer (`raketenwerfer43_88mm_wg_mp`), 0.125 + 0.19 + 0.25 for the
/// PaK 40 (`75mm_pak_40_mp`). Without it a gun fired on the very tick it stood (PT-21).
pub const AT_GUN_AIM_SECS: f32 = 0.5;

/// The gun has just been set up: its crew takes aim before the first shot.
pub fn take_aim_after_setup(sq: &mut Squad) {
    if sq.role == SquadRole::AtGun {
        sq.shot_cooldown = sq.shot_cooldown.max(AT_GUN_AIM_SECS);
    }
}

/// Whether an AT gun stands where it is going to fire from: set up, not rolling, turning its
/// carriage or packing up, and with nowhere left to go (`disable_moving_firing` of every
/// gun). Any other squad counts as standing.
pub fn at_gun_stands_to_fire(sq: &Squad) -> bool {
    sq.role != SquadRole::AtGun
        || sq.garrisoned_in.is_some()
        || (sq.setup_progress >= 1.0
            && sq.packup_timer_secs <= 0.0
            && sq.target_pos.is_none()
            && sq.waypoints.is_empty()
            && sq.desired_facing.is_none()
            && sq.cur_speed < 0.05)
}

/// Where a towed gun's trails are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AtGunPhase {
    /// Trails down and braced: the carriage is fixed, only the barrel traverses.
    SetUp,
    /// The crew is lifting the trails (`teardown_progress` 0 .. 1).
    TearingDown,
    /// Trails up: the carriage moves or pivots.
    Mobile,
    /// The crew is dropping the trails (`setup_progress` 0 .. 1).
    SettingUp,
}

/// What the renderer needs to pose a towed AT gun ([`Squad::at_gun_motion_state`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AtGunMotionState {
    pub phase: AtGunPhase,
    /// Carriage heading (rad, `atan2(dx, dz)`): the firing cone is anchored to it.
    pub carriage_yaw: f32,
    /// Barrel heading (rad): inside `carriage_yaw ± cone_half_angle_rad` while set up.
    pub barrel_yaw: f32,
    /// Half the retail firing cone (rad).
    pub cone_half_angle_rad: f32,
    /// The trails are off the ground (mobile, or more than half lifted or not yet half down).
    pub trails_lifted: bool,
    /// 0 = trails on the ground, 1 = trails fully lifted, blended through the transitions.
    pub trail_lift: f32,
    /// Trail drop / brace progress, 0 .. 1 (1 = set up).
    pub setup_progress: f32,
    /// Trail lift progress, 0 .. 1 (1 = lifted, or not tearing down).
    pub teardown_progress: f32,
    /// The carriage is turning to a new facing (trails up).
    pub carriage_pivoting: bool,
    /// Retail trail drop and lift times (s).
    pub setup_secs: f32,
    pub teardown_secs: f32,
}

impl Squad {
    /// BUG-254 / BUG-260 / BUG-265: the trails, carriage and barrel of a towed AT gun, for
    /// the renderer. `None` for every other squad.
    pub fn at_gun_motion_state(&self) -> Option<AtGunMotionState> {
        let g = squad_at_gun_retail(self)?;
        let teardown_secs = g.teardown_secs;
        let setup_secs = g.setup_secs;
        let moving = self.target_pos.is_some() || self.cur_speed > 0.05;
        let pivoting = !moving && self.desired_facing.is_some() && self.packup_timer_secs <= 0.0;
        let teardown_progress = if self.packup_timer_secs > 0.0 && teardown_secs > 0.0 {
            (1.0 - self.packup_timer_secs / teardown_secs.max(self.packup_timer_secs))
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        let setup = self.setup_progress.clamp(0.0, 1.0);
        let phase = if self.packup_timer_secs > 0.0 {
            AtGunPhase::TearingDown
        } else if setup >= 1.0 {
            AtGunPhase::SetUp
        } else if moving || pivoting || setup <= 0.0 {
            AtGunPhase::Mobile
        } else {
            AtGunPhase::SettingUp
        };
        let trail_lift = match phase {
            AtGunPhase::SetUp => 0.0,
            AtGunPhase::TearingDown => teardown_progress,
            AtGunPhase::Mobile => 1.0,
            AtGunPhase::SettingUp => 1.0 - setup,
        };
        Some(AtGunMotionState {
            phase,
            carriage_yaw: self.facing_yaw,
            barrel_yaw: self.turret_yaw,
            cone_half_angle_rad: g.cone_half_deg.to_radians(),
            trails_lifted: trail_lift >= 0.5,
            trail_lift,
            setup_progress: setup,
            teardown_progress,
            carriage_pivoting: pivoting,
            setup_secs,
            teardown_secs,
        })
    }
}

/// Lay a set-up AT gun's barrel toward `to_target_yaw` at its retail traverse, inside its
/// cone round the fixed carriage. Returns whether it points within the retail
/// `fire_cone_angle` of the target. The carriage never turns here.
pub fn traverse_at_gun_barrel(sq: &mut Squad, to_target_yaw: f32, half_arc: f32) -> bool {
    let rate = at_gun_traverse_deg(sq);
    let rel_want = wrap_angle(to_target_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let rel_now = wrap_angle(sq.turret_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let max_t = rate.to_radians() * SIM_DT;
    let rel_next = rel_now + (rel_want - rel_now).clamp(-max_t, max_t);
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel_next);
    wrap_angle(to_target_yaw - sq.turret_yaw).abs() <= crate::combat::at_gun_handling::AT_GUN_FIRE_CONE_DEG.to_radians()
}

/// An anti-tank gun out in the open: its carriage gives the direction, its barrel only the
/// last few degrees ([`traverse_at_gun_barrel`]).
pub(crate) fn lays_by_carriage(sq: &Squad) -> bool {
    sq.role == SquadRole::AtGun
        && !sq.weapon.is_mortar
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
}

/// Whether `(x, z)` lies in the cone `sq` covers without turning its carriage. Anything but
/// an anti-tank gun looks where it likes.
pub(crate) fn gun_bears_on(sq: &Squad, x: f32, z: f32) -> bool {
    !lays_by_carriage(sq)
        || wrap_angle((x - sq.x).patan2(z - sq.z) - sq.facing_yaw).abs()
            <= crate::crewed_weapon_half_arc(sq)
}

/// Lay anti-tank gun `sq` on a structure at `yaw`: the barrel inside its cone; outside it the
/// crew packs up and turns the carriage at its retail rate first (not again at once, should
/// walls keep it from looking there). `true` once it points there.
pub(crate) fn lay_gun_on(sq: &mut Squad, yaw: f32, tick: u64) -> bool {
    let half_arc = crate::crewed_weapon_half_arc(sq);
    if wrap_angle(yaw - sq.facing_yaw).abs() <= half_arc {
        return traverse_at_gun_barrel(sq, yaw, half_arc);
    }
    let again = crate::combat::team_weapon_pack_up::TURN_AGAIN_TICKS;
    if sq.target_pos.is_none()
        && sq
            .gun_crew
            .turned_tick
            .is_none_or(|t| tick.saturating_sub(t) >= again)
    {
        sq.desired_facing = Some(yaw);
        sq.gun_crew.turned_tick = Some(tick);
        sq.gun_crew.turned_for = None;
    }
    false
}

/// Whether a team weapon is a mortar, an infantry gun or a howitzer: it shoots all round.
pub fn lobs_its_shells(sq: &Squad) -> bool {
    sq.role == SquadRole::Mortar || sq.role.is_team_weapon() && sq.weapon.is_mortar
}

/// A mortar on a baseplate: it fires all round, and its crew turns the tube with the plate
/// down. The 120 mm mortar rolls on wheels but fires off a plate like the others; the infantry
/// guns that fight as mortars have to turn their carriage.
///
/// The weapon tells, not the role: the Soviet 120 mm fills the machine guns' role.
pub fn turns_on_its_baseplate(sq: &Squad) -> bool {
    lobs_its_shells(sq)
        && (!crate::behavioral_parity::rolls_on_carriage(sq) || sq.retail_squad.contains("hm-120"))
}

/// Whether a team weapon is still on its way round to where it is to look, further off than
/// it can turn once it is down: it does not go down before. A machine gun used to go down
/// half-way, was taken up again to turn on, and so up to five times for one order.
pub fn gun_still_turns(sq: &Squad) -> bool {
    sq.desired_facing.is_some_and(|face| {
        crate::behavioral_parity::rolls_on_carriage(sq)
            || !turns_on_its_baseplate(sq)
                && wrap_angle(face - sq.facing_yaw).abs()
                    > crate::movement::infantry_gait::CREW_HOLDS_RAD
    })
}

/// Whether a team weapon asked to face `yaw_delta` (rad) off its carriage or tripod must pack
/// up first: it is (partly) set up and the turn is more than [`AT_GUN_CARRIAGE_EPS_RAD`], or,
/// for a tripod, more than the crew shuffles round with it down. A mortar never does
/// ([`turns_on_its_baseplate`]).
pub fn at_gun_must_lift_trails_to_pivot(sq: &Squad, yaw_delta: f32) -> bool {
    sq.role.is_team_weapon()
        && !turns_on_its_baseplate(sq)
        && sq.setup_progress > 0.0
        && sq.packup_timer_secs <= 0.0
        && yaw_delta.abs()
            > if sq.role == SquadRole::AtGun {
                AT_GUN_CARRIAGE_EPS_RAD
            } else {
                crate::movement::infantry_gait::CREW_HOLDS_RAD
            }
}

/// A gun on a carriage (an anti-tank gun, the leIG 18, the pack howitzer) that stands where it
/// was sent. Its spades hold it: nobody shoves it along, and it turns before it goes down.
pub fn gun_is_planted(sq: &Squad) -> bool {
    crate::behavioral_parity::rolls_on_carriage(sq)
        && crate::combat::team_weapon_pack_up::team_weapon_is_stationary(sq)
}

/// While the trails come up the barrel swings back over them at its traverse rate.
pub fn center_at_gun_barrel(sq: &mut Squad) {
    if sq.role != SquadRole::AtGun {
        return;
    }
    let rel = wrap_angle(sq.turret_yaw - sq.facing_yaw);
    let max_t = at_gun_traverse_deg(sq).to_radians() * SIM_DT;
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel - rel.clamp(-max_t, max_t));
}
