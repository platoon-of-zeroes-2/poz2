//! How long shells and grenades fly and when they burst.
//!
//! * **Artillery arcs.** `projectile_ext/artillery` on mortar rounds: launch speed `speed`
//!   (26 m/s on the GrW 34, M1 and 3-inch rounds, 27 on the HM-38) plus
//!   `speed_distance_multiplier` (0.1) per metre of range, raised in `speed_increment`
//!   (0.5) steps until the range is reachable; `acceleration` (25, the HM-38 50) is the
//!   shell's fall; `firing_angle_type` 1 lobs on the high arc ([`ArtilleryArc`]).
//! * **Shell suppression.** Mortar weapons author `suppression.amount` 0. Off-map HE shells
//!   author 0.001 (105 mm, 155 mm, Sexton), the 105 mm airburst 0.15, the Panzerwerfer 0.8.
//! * **Grenades burst on their retail fuse (BUG-080).** The live projectile
//!   `delay_detonate_time` is the ground fuse after landing: Grenadier rifle grenade 0.0
//!   (it bursts on impact, after a flight that grows with range:
//!   [`rifle_grenade_flight_secs`]), Guards RGD-33 1.25 (it shared the RG-42's 0.75),
//!   Paratrooper and Ranger Mk 2 (`aef_mk_2_frag_grenade_short_timer_mp`) 0.75 (they
//!   shared the Mk 2's 1.25) and the heavy Gammon bomb 3.3 (it had 1.25).
//!   [`crate::ActiveGrenade::shows_fuse_countdown`] tells the render which projectiles
//!   carry a countdown at all.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use poz2_rgd::{RgdTable, RgdValue};
use serde::{Deserialize, Serialize};
use crate::SimWorld;
use crate::squads::retail_roster_tables::RetailFireRule;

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
        let low = s.pasin();
        let theta = if self.high_angle {
            (std::f32::consts::PI - low) * 0.5
        } else {
            low * 0.5
        };
        2.0 * v * theta.psin() / g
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

impl SimWorld {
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
    pub fn m49_offmap_group_flight_secs(&self, g: &crate::indirect::retail_barrages::RetailSalvoGroup) -> f32 {
        g.drop_secs()
            .unwrap_or_else(|| offmap_shell_flight_secs(Some(ArtilleryArc::OFFMAP_MEDIUM)))
    }
}

/// Retail `projectile_ext/delay_detonate_time` of the heavy Gammon bomb
/// (`british_gammon_bomb_heavy`).
pub const GAMMON_HEAVY_DELAY_SECS: f32 = 3.3;
/// Hand frag flight (s) the sim uses for every thrown grenade over a 15 m throw.
pub const HAND_GRENADE_FLIGHT_SECS: f32 = 0.97;
/// Heavy Gammon bomb release-to-detonation (flight plus its 3.3 s ground fuse).
pub const GAMMON_HEAVY_FUSE_SECS: f32 = HAND_GRENADE_FLIGHT_SECS + GAMMON_HEAVY_DELAY_SECS;
/// Guards RGD-33 (`guard_troop_rgd_33_sleeved_mp`): `ready_aim_time` 0.125 + `fire/wind_up`
/// 0.125 (the RG-42 winds up for 0.25).
pub const RGD33_WINDUP_SECS: f32 = 0.25;

/// Retail Grenadier rifle grenade projectile (`grenadier_rifle_grenade`): `speed` 7,
/// `acceleration` 10, `artillery/speed_distance_multiplier` 0.3.
pub const RIFLE_GRENADE_SPEED: f32 = 7.0;
pub const RIFLE_GRENADE_ACCEL: f32 = 10.0;
pub const RIFLE_GRENADE_SPEED_PER_M: f32 = 0.3;

/// Seconds a Grenadier rifle grenade flies to a point `dist` m away: launched at
/// `speed + speed_distance_multiplier * dist` and accelerating at `acceleration`
/// (`d = v t + a t^2 / 2`), the same model the sim's 1.14 s at 22 m came from. It bursts
/// the moment it lands: the projectile's `delay_detonate_time` is 0.
pub fn rifle_grenade_flight_secs(dist: f32) -> f32 {
    let d = dist.max(0.5);
    let v = RIFLE_GRENADE_SPEED + RIFLE_GRENADE_SPEED_PER_M * d;
    let a = RIFLE_GRENADE_ACCEL;
    ((v * v + 2.0 * a * d).sqrt() - v) / a
}

/// Where a lobbed shell comes down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LobAim {
    /// In the weapon's scatter around the point.
    Scatter,
    /// On the point: the round hits what it was fired at, or something stands in its way.
    Exact,
}

impl crate::SimWorld {
    /// The main gun of `attacker` lobs a shell at `(x, z)` when it is one that lobs: the
    /// shell's grenade id. `None`, and nothing fired, for a gun that fires flat.
    pub(crate) fn fire_main_gun_lob(
        &mut self,
        attacker: &crate::Squad,
        attacker_id: crate::SquadId,
        (x, z): (f32, f32),
        aim: LobAim,
    ) -> Option<u32> {
        if crate::vehicles::howitzer_motor_carriage::is_m8_howitzer_weapon(&attacker.weapon) {
            return Some(self.m57_fire_howitzer_shell(attacker, attacker_id, x, z, aim));
        }
        let rule = crate::squads::retail_roster_tables::fire_rule(&attacker.retail_squad, &attacker.weapon)?;
        self.m58_fire_lob_shell(attacker, attacker_id, x, z, rule, aim)
    }

    /// Where a shell `attacker` lobs at `(tx, tz)` comes down.
    pub(crate) fn lob_landing(&mut self, attacker: &crate::Squad, tx: f32, tz: f32, aim: LobAim) -> (f32, f32) {
        if aim == LobAim::Exact {
            return (tx, tz);
        }
        let (u_lat, u_depth) = (self.next_rand_f32(), self.next_rand_f32());
        attacker
            .weapon
            .scatter_point(attacker.x, attacker.z, tx, tz, u_lat, u_depth)
            .map(|(px, pz)| {
                (
                    tx + (px - tx) * attacker.bulletin_mods.scatter,
                    tz + (pz - tz) * attacker.bulletin_mods.scatter,
                )
            })
            .unwrap_or((tx + (u_lat - 0.5) * 3.0, tz + (u_depth - 0.5) * 3.0))
    }

    /// BUG-150: lob one shell of a `firing_angle_type 2` howitzer (Brummbär, Sherman
    /// bulldozer 105 mm, StuG III E) at a point. It lands after its retail flight time on
    /// the weapon's scatter and bursts with the weapon's damage over its area radius,
    /// instead of rolling a flat cannon hit against one soldier.
    pub(crate) fn m58_fire_lob_shell(
        &mut self,
        attacker: &crate::Squad,
        attacker_id: crate::SquadId,
        tx: f32,
        tz: f32,
        rule: &RetailFireRule,
        aim: LobAim,
    ) -> Option<u32> {
        let offline_arc = rule.lob()?;
        let (land_x, land_z) = self.lob_landing(attacker, tx, tz, aim);
        let dist = crate::dist_sq(attacker.x, attacker.z, land_x, land_z).sqrt();
        let mut arc = self
            .retail_projectile_arc(rule.lob_projectile)
            .unwrap_or(offline_arc);
        arc.high_angle = false;
        let flight = arc.flight_secs(dist).clamp(0.15, 4.0);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let damage = attacker.weapon.damage.max(1.0);
        let radius = attacker.weapon.aoe_radius.max(1.0);
        self.grenades.push(crate::ActiveGrenade {
            id,
            owner_team: attacker.team,
            start_x: attacker.x,
            start_z: attacker.z,
            target_x: land_x,
            target_z: land_z,
            fuse_total: flight,
            fuse_remaining: flight,
            payload: crate::GrenadePayload::Shell {
                radius_dm: (radius * 10.0).round() as u16,
                damage: damage.round().min(f32::from(u16::MAX)) as u16,
            },
            source_player: attacker.owner,
            source_name: attacker.display_name.clone(),
            source_role: attacker.role,
            source_mortar: true,
            source_squad: Some(attacker_id),
        });
        self.m53.shell_arcs.insert(
            id,
            crate::indirect::shell_arcs::ShellArc {
                grenade_id: id,
                projectile_stem: rule.lob_projectile.to_string(),
                from: (attacker.x, attacker.z),
                to: (land_x, land_z),
                flight_secs: flight,
                apex_m: crate::indirect::shell_arcs::arc_apex_m(&arc, dist),
                low_angle: true,
            },
        );
        if let Some(a) = self.squads.get_mut(&attacker_id) {
            a.last_combat_tick = Some(self.tick);
        }
        Some(id)
    }
}
