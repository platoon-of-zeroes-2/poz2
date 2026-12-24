//! Milestone 49: infantry and vehicle movement overhaul, tank crush against infantry dodge,
//! vehicle alley traffic and reverse polish, and the fixes for BUG-025 (build sites on
//! impassable ground), BUG-027 (A* budget exhaustion, in [`crate::pathing`]) and BUG-055
//! (indirect shell flight times and shell suppression).
//!
//! Retail values read from the live `AttribArchive.sga` (patch 4.0.24336.0):
//!
//! * **Crush.** `crush_ext` on the T-34/76 (`t_34_76_mp`): `crushes_humans` true,
//!   `default_crush_mode` `crush_medium`, and `crush_mode_actions_medium` slows the crusher to
//!   `speed_maximum` x 0.5 for 1.5 s after a 0.5 s delay ([`CRUSH_MEDIUM_SLOW_MULT`]). Heavy
//!   and light crush modes author no slowdown. No ebps authors a crush speed gate.
//! * **Retreat.** `squad_retreat_ext/modifiers` (`riflemen_squad_mp`) adds 2 m/s, takes
//!   `received_accuracy` x 0.4 and `received_suppression` x 0, and switches
//!   `reaction_enabled_squad_modifier` off. It grants no crush immunity, so a retreating
//!   squad does not dodge a tank and can be run over.
//! * **Soldier movement.** `moving_ext` on every soldier: `speed_max` 3, `acceleration` and
//!   `deceleration` -1 (engine default), `rotation_rate` 150 deg/s on the move.
//! * **Artillery arcs.** `projectile_ext/artillery` on mortar rounds: launch speed `speed`
//!   (26 m/s on the GrW 34, M1 and 3-inch rounds, 27 on the HM-38) plus
//!   `speed_distance_multiplier` (0.1) per metre of range, raised in `speed_increment`
//!   (0.5) steps until the range is reachable; `acceleration` (25, the HM-38 50) is the
//!   shell's fall; `firing_angle_type` 1 lobs on the high arc ([`ArtilleryArc`]).
//! * **Shell suppression.** Mortar weapons author `suppression.amount` 0. Off-map HE shells
//!   author 0.001 (105 mm, 155 mm, Sexton), the 105 mm airburst 0.15, the Panzerwerfer 0.8.

use std::collections::BTreeMap;

use poz2_rgd::{RgdTable, RgdValue};
use serde::{Deserialize, Serialize};

use crate::pathing::NavAgent;
use crate::{
    BuildingKind, OrderKind, SIM_DT, SimWorld, Squad, SquadId, building_obstacle_radius, dist_sq,
};

// ---- crush and dodge ---------------------------------------------------------------------

/// Seconds a healthy squad needs to notice a tank bearing down on it before it sprints out
/// of the lane (a human reaction; retail authors none). A tank that closes faster than this
/// can catch a squad that would otherwise have dodged.
pub const CRUSH_DODGE_REACTION_SECS: f32 = 0.4;
/// Retail `crush_mode_actions_medium`: the crusher's top speed multiplier after a crush...
pub const CRUSH_MEDIUM_SLOW_MULT: f32 = 0.5;
/// ...starting this long after the crush...
pub const CRUSH_MEDIUM_SLOW_DELAY_SECS: f32 = 0.5;
/// ...for this long.
pub const CRUSH_MEDIUM_SLOW_SECS: f32 = 1.5;

// ---- vehicles ----------------------------------------------------------------------------

/// Fastest sideways slide (m/s) of a vehicle giving way to an oncoming or crossing vehicle.
/// The old slide added up to 0.7 m a tick (5.6 m/s) and drove yielding hulls into walls.
pub const VEHICLE_YIELD_SLIDE_MPS: f32 = 2.4;

// ---- indirect fire -----------------------------------------------------------------------

/// Off-map shells come in from beyond the map edge: the leg (m) their arc is solved over.
pub const OFFMAP_SHELL_LEG_M: f32 = 60.0;
/// Incoming flight of an off-map shell (s): the whistle before the burst.
pub const OFFMAP_SHELL_FLIGHT_MIN_SECS: f32 = 1.2;
pub const OFFMAP_SHELL_FLIGHT_MAX_SECS: f32 = 2.2;
/// Flight of an off-map shell whose projectile is not known (s).
pub const OFFMAP_SHELL_FLIGHT_DEFAULT_SECS: f32 = 1.8;
/// Bounds on a squad mortar shell's flight (s).
pub const MORTAR_FLIGHT_MIN_SECS: f32 = 0.8;
///
/// M85 (BUG-504): the 75 mm pack howitzer and le.IG 18 lob their shells for up to 8 s.
pub const MORTAR_FLIGHT_MAX_SECS: f32 = 9.0;

// ---- build sites -------------------------------------------------------------------------

/// Points sampled round a base building's centre for the ground test (BUG-025).
pub const BUILD_SITE_GROUND_SAMPLES: usize = 8;
/// The sample ring, as a fraction of the building's obstacle radius.
pub const BUILD_SITE_GROUND_RING_FRAC: f32 = 0.6;

/// Milestone 49 per-match state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M49State {
    /// Off-map shell (grenade id) -> its retail suppression on impact (BUG-055).
    #[serde(default)]
    pub shell_suppression: BTreeMap<u32, f32>,
    /// Medium crushers slowed after running a soldier over: tank -> (delay left, slow left).
    #[serde(default)]
    pub crush_slow: BTreeMap<SquadId, (f32, f32)>,
}

/// A retail artillery projectile's arc (`projectile_ext` with `artillery.is_artillery`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ArtilleryArc {
    /// `projectile_ext.speed`: launch speed at zero range (m/s).
    pub speed: f32,
    /// `projectile_ext.acceleration`: the shell's fall (m/s^2).
    pub gravity: f32,
    /// `artillery.speed_distance_multiplier`: extra launch speed per metre of range.
    pub speed_per_m: f32,
    /// `artillery.speed_increment`: step the launch speed rises by until the range is reachable.
    pub speed_increment: f32,
    /// `artillery.firing_angle_type` 1: the high (lobbed) solution.
    pub high_angle: bool,
}

impl ArtilleryArc {
    /// The 81 mm / 3-inch mortar round (`grw_34_81mm_mortar_round_mp`,
    /// `aef_m43a1_light_he_81mm_mortar_round_mp`, `brit_3_inch_mortar_round_slot_1_mp`):
    /// the offline stand-in for any squad mortar.
    pub const MORTAR_81MM: Self = Self {
        speed: 26.0,
        gravity: 25.0,
        speed_per_m: 0.1,
        speed_increment: 0.5,
        high_angle: true,
    };
    /// `offmap_usf_medium_artillery_shell_mp`: the offline stand-in for an off-map shell.
    pub const OFFMAP_MEDIUM: Self = Self {
        speed: 29.0,
        gravity: 30.0,
        speed_per_m: 0.1,
        speed_increment: 0.5,
        high_angle: true,
    };

    /// Read an artillery projectile's `projectile_ext`; `None` when it is not artillery.
    pub fn read(root: &RgdTable) -> Option<Self> {
        let f = |k: &[&str]| root.get_path(k).and_then(RgdValue::as_f32);
        let is_art = root
            .get_path(&["projectile_ext", "artillery", "is_artillery"])
            .and_then(RgdValue::as_bool)
            .unwrap_or(false);
        if !is_art {
            return None;
        }
        Some(Self {
            speed: f(&["projectile_ext", "speed"])?,
            gravity: f(&["projectile_ext", "acceleration"]).unwrap_or(0.0),
            speed_per_m: f(&["projectile_ext", "artillery", "speed_distance_multiplier"])
                .unwrap_or(0.0),
            speed_increment: f(&["projectile_ext", "artillery", "speed_increment"]).unwrap_or(0.5),
            high_angle: root
                .get_path(&["projectile_ext", "artillery", "firing_angle_type"])
                .and_then(|v| v.as_i32().or_else(|| v.as_f32().map(|f| f as i32)))
                == Some(1),
        })
    }

    /// Seconds the shell flies to a point `dist` m away: launch speed
    /// `speed + speed_per_m * dist`, raised in `speed_increment` steps until `v^2 >= g d`,
    /// then the high (or low) ballistic solution `t = 2 v sin(theta) / g`. Without a fall
    /// the shell flies straight at its launch speed.
    pub fn flight_secs(&self, dist: f32) -> f32 {
        let d = dist.max(0.5);
        let mut v = (self.speed + self.speed_per_m * d).max(1.0);
        let g = self.gravity;
        if g <= 0.01 {
            return d / v;
        }
        let need = (g * d).sqrt();
        if v < need {
            let step = self.speed_increment.max(0.05);
            v += ((need - v) / step).ceil() * step;
        }
        let s = (g * d / (v * v)).clamp(0.0, 1.0);
        let low = s.asin();
        let theta = if self.high_angle {
            (std::f32::consts::PI - low) * 0.5
        } else {
            low * 0.5
        };
        2.0 * v * theta.sin() / g
    }

    /// Seconds a shell takes to come down on a point from `height` m above it and `dist` m to
    /// one side, where an off-map shell starts (`source_offset_x` / `_y`): the same launch
    /// speed rule, and the high or low solution through both ends (M85, BUG-508).
    pub fn drop_secs(&self, dist: f32, height: f32) -> f32 {
        let (d, h, g) = (dist.max(0.5), height.max(0.0), self.gravity);
        let mut v = (self.speed + self.speed_per_m * d).max(1.0);
        if g <= 0.01 {
            return (d * d + h * h).sqrt() / v;
        }
        // Landing h below the muzzle at d: a t^2 - d t + (a - h) = 0 for t = tan(elevation),
        // a = g d^2 / 2 v^2.
        let reach = |v: f32| {
            let a = g * d * d / (2.0 * v * v);
            (a, d * d - 4.0 * a * (a - h))
        };
        let step = self.speed_increment.max(0.05);
        let (mut a, mut disc) = reach(v);
        while disc < 0.0 {
            v += step;
            (a, disc) = reach(v);
        }
        let root = disc.sqrt();
        let tan = if self.high_angle { d + root } else { d - root } / (2.0 * a);
        d * (1.0 + tan * tan).sqrt() / v
    }
}

/// Incoming flight (s) of an off-map shell on `arc` (the whistle before it lands).
pub fn offmap_shell_flight_secs(arc: Option<ArtilleryArc>) -> f32 {
    match arc {
        Some(a) => a
            .flight_secs(OFFMAP_SHELL_LEG_M)
            .clamp(OFFMAP_SHELL_FLIGHT_MIN_SECS, OFFMAP_SHELL_FLIGHT_MAX_SECS),
        None => OFFMAP_SHELL_FLIGHT_DEFAULT_SECS,
    }
}

/// Top speed multiplier of a tank still slowed by a medium crush.
pub(crate) fn crush_speed_mult(slow: &BTreeMap<SquadId, (f32, f32)>, id: SquadId) -> f32 {
    match slow.get(&id) {
        Some(&(delay, left)) if delay <= 0.0 && left > 0.0 => CRUSH_MEDIUM_SLOW_MULT,
        _ => 1.0,
    }
}

/// Whether a tracked vehicle on a plain move drives this leg in reverse. Milestone 49: the
/// auto-reverse rule ([`crate::m26::auto_reverse_rule`]) is decided once per goal and then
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
        && dist_sq(sq.x, sq.z, fx, fz) <= (crate::m26::AUTO_REVERSE_MAX_DIST_M + 4.0).powi(2)
    {
        return true;
    }
    sq.reverse_latch = None;
    if same(sq.nav_progress.forward) {
        return false;
    }
    let (s, c) = sq.facing_yaw.sin_cos();
    let begins_behind = (to.0 - sq.x) * s + (to.1 - sq.z) * c < 0.0;
    if begins_behind && crate::m26::auto_reverse_rule(sq, fx, fz) {
        sq.nav_progress.forward = None;
        sq.reverse_latch = Some(goal);
        return true;
    }
    sq.nav_progress.forward = Some(goal);
    false
}

impl SimWorld {
    /// BUG-025: whether the ground under a `kind` base building at `(x, z)` takes it: the
    /// centre and [`BUILD_SITE_GROUND_SAMPLES`] points on a ring at
    /// [`BUILD_SITE_GROUND_RING_FRAC`] of its radius must all be ground infantry can stand
    /// on (no cliff, water, house, base structure or hedgerow). Applies to every army: the
    /// OKW truck path had its own check (BUG-013), the other four had none.
    pub fn build_site_ground_clear(&self, x: f32, z: f32, kind: BuildingKind) -> bool {
        self.ground_clear_round(x, z, building_obstacle_radius(kind))
    }

    /// BUG-549 (M85): whether a wall, fence, tree or other solid prop stands under a `kind`
    /// base building at `(x, z)`. Retail forbids it: their blueprints are
    /// `impass_ext/cant_build` (189 of 192 wall and fence pieces, and the trees). Soldiers
    /// hop a low wall and the navigation grid leaves it open, so one ran through a Barracks
    /// site on Red Ball Express, and the builders stood before it for the whole match.
    pub fn build_site_obstructed(&self, x: f32, z: f32, kind: BuildingKind) -> bool {
        self.nav
            .foot_wall_within(x, z, building_obstacle_radius(kind))
    }

    /// [`Self::build_site_ground_clear`] for a footprint of `radius` metres.
    pub(crate) fn ground_clear_round(&self, x: f32, z: f32, radius: f32) -> bool {
        let r = radius * BUILD_SITE_GROUND_RING_FRAC;
        let blocked = |px: f32, pz: f32| {
            self.nav.is_blocked_world_for(px, pz, NavAgent::Infantry)
                || self.nav.is_water_hole_world(px, pz)
        };
        if blocked(x, z) {
            return false;
        }
        (0..BUILD_SITE_GROUND_SAMPLES).all(|k| {
            let a = k as f32 * std::f32::consts::TAU / BUILD_SITE_GROUND_SAMPLES as f32;
            !blocked(x + a.sin() * r, z + a.cos() * r)
        })
    }

    /// Retail arc of a projectile stem, when the live archive was read.
    pub fn retail_projectile_arc(&self, projectile_stem: &str) -> Option<ArtilleryArc> {
        self.stats
            .retail_projectile_arcs
            .get(&projectile_stem.to_ascii_lowercase())
            .copied()
    }

    /// BUG-055: flight (s) of a squad mortar shell fired `dist` m: its projectile's retail
    /// arc ([`ArtilleryArc::flight_secs`]), else the 81 mm round's arc at the weapon's own
    /// projectile speed. Replaces the old fixed 2.1 s.
    pub fn mortar_shell_flight_secs(&self, weapon: &crate::WeaponStats, dist: f32) -> f32 {
        let arc = self
            .retail_projectile_arc(&weapon.projectile_stem)
            .unwrap_or({
                let mut a = ArtilleryArc::MORTAR_81MM;
                if weapon.projectile_speed > 0.0 {
                    a.speed = weapon.projectile_speed;
                }
                a
            });
        arc.flight_secs(dist)
            .clamp(MORTAR_FLIGHT_MIN_SECS, MORTAR_FLIGHT_MAX_SECS)
    }

    /// Suppression an off-map shell (grenade `id`) deals on impact, taken off the table.
    pub(crate) fn m49_take_shell_suppression(&mut self, id: u32) -> f32 {
        self.m49.shell_suppression.remove(&id).unwrap_or(0.0)
    }

    /// Record a soldier run over by `tank`: a medium crusher slows (retail
    /// `crush_mode_actions_medium`).
    pub(crate) fn m49_note_crush(&mut self, tank: SquadId) {
        let medium = self
            .squads
            .get(&tank)
            .and_then(|t| t.crush_tier())
            .is_some_and(|t| t == poz2_map::CrushTier::Medium);
        if medium {
            self.m49
                .crush_slow
                .entry(tank)
                .and_modify(|e| e.1 = e.1.max(CRUSH_MEDIUM_SLOW_SECS))
                .or_insert((CRUSH_MEDIUM_SLOW_DELAY_SECS, CRUSH_MEDIUM_SLOW_SECS));
        }
    }

    /// Per-tick Milestone 49 work after movement: crush slowdowns count down and reverse
    /// latches of squads with no move clear.
    pub(crate) fn step_m49_after_movement(&mut self) {
        let squads = &self.squads;
        self.m49.crush_slow.retain(|id, (delay, left)| {
            if !squads.contains_key(id) {
                return false;
            }
            if *delay > 0.0 {
                *delay = (*delay - SIM_DT).max(0.0);
            } else {
                *left -= SIM_DT;
            }
            *left > 0.0
        });
        for sq in self.squads.values_mut() {
            // The latch lives as long as the move: arriving (or a halt) clears it, and an
            // explicit reverse order needs none.
            if sq.reverse_latch.is_some()
                && ((sq.target_pos.is_none() && sq.waypoints.is_empty())
                    || matches!(sq.order, OrderKind::ReverseMove { .. }))
            {
                sq.reverse_latch = None;
            }
        }
    }
}

/// Read every retail artillery projectile's arc (`attrib/ebps/projectile/*.rgd`).
pub fn read_retail_projectile_arcs(vfs: &poz2_vfs::Vfs) -> BTreeMap<String, ArtilleryArc> {
    let mut out = BTreeMap::new();
    for e in vfs.iter() {
        let p = e.vfs_path.as_str();
        let Some(stem) = p
            .strip_prefix("attrib/ebps/projectile/")
            .and_then(|f| f.rsplit('/').next())
            .and_then(|f| f.strip_suffix(".rgd"))
        else {
            continue;
        };
        let Some(rgd) = crate::stats::read_rgd(vfs, p) else {
            continue;
        };
        if let Some(arc) = ArtilleryArc::read(&rgd.root) {
            out.insert(stem.to_ascii_lowercase(), arc);
        }
    }
    out
}

impl SimWorld {
    /// Incoming flight (s) of the shells of one live barrage group: its projectile's retail
    /// arc down from the action's `source_offset` (M85, BUG-508: it used to be the arc over
    /// [`OFFMAP_SHELL_LEG_M`] cut to 1.2 to 2.2 s), else the medium off-map shell's.
    pub fn m49_offmap_group_flight_secs(&self, g: &crate::m48::RetailSalvoGroup) -> f32 {
        g.drop_secs()
            .unwrap_or_else(|| offmap_shell_flight_secs(Some(ArtilleryArc::OFFMAP_MEDIUM)))
    }
}

/// Whether a vehicle drives backwards right now: an explicit reverse order, or a plain move
/// it latched into reverse ([`latched_auto_reverse`]). Its lane (crush, sidestep, yielding)
/// is then behind the hull.
pub(crate) fn drives_reversed(s: &Squad) -> bool {
    matches!(s.order, OrderKind::ReverseMove { .. })
        || (s.role.is_vehicle() && s.reverse_latch.is_some())
}
