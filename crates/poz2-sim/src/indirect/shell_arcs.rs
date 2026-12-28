//! Low and high shell arcs of guns that lob.
//!
//! * **Barrages (BUG-092, BUG-093).** A squad firing a barrage holds its main weapon; AT
//!   guns apply their retail `target_type_table` infantry row; the SU-76 fires its retail 6
//!   HE rounds; the ZiS-3 and SU-76 HE shells fly their retail low arc ([`ShellArc`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{dist_sq, SIM_DT, SimWorld};
use crate::abilities::squad_kit_barrages::ActiveKitBarrage;
use crate::indirect::shell_flight::ArtilleryArc;

/// Gun barrages whose HE shell flies a retail low arc, with the projectile it fires:
/// SU-76 `su-76_barrage_ability_mp` (`use_accessory_weapon su76m_he_round_item_mp`,
/// weapon `su76_zis-3sh_gun_barrage_mp`) and ZiS-3 `at_76mm_he_barrage_ability_mp`
/// (`zis3_at_gun_he_shots_mp`).
pub const LOW_ARC_GUN_BARRAGES: [(&str, &str); 2] = [
    ("su-76_barrage_ability_mp", "su76_he_76mm_shell_mp"),
    ("at_76mm_he_barrage_ability_mp", "zis3_he_76mm_shell_mp"),
];

/// Retail `su76_he_76mm_shell_mp` / `zis3_he_76mm_shell_mp` `projectile_ext`: speed 29,
/// acceleration 5, `artillery/speed_distance_multiplier 0.05`, `speed_increment 0.5`,
/// `firing_angle_type 0` (the low solution). Used when the archive was not read.
pub const LOW_ARC_76MM_HE: ArtilleryArc = ArtilleryArc {
    speed: 29.0,
    gravity: 5.0,
    speed_per_m: 0.05,
    speed_increment: 0.5,
    high_angle: false,
};

/// Flight shape of one gun-barrage HE shell (BUG-093), for the shell's look: Lane C draws
/// the round from `from` to `to` over `flight_secs` peaking `apex_m` above the line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellArc {
    pub grenade_id: u32,
    /// Retail projectile blueprint (`su76_he_76mm_shell_mp`, `zis3_he_76mm_shell_mp`).
    pub projectile_stem: String,
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub flight_secs: f32,
    /// Height of the arc's peak above the straight line (m).
    pub apex_m: f32,
    /// Retail `firing_angle_type 0`: the flat, direct solution (not a mortar lob).
    pub low_angle: bool,
}

/// Launch speed and elevation of `arc` over `dist` m (the solution
/// [`ArtilleryArc::flight_secs`] flies).
pub fn arc_solution(arc: &ArtilleryArc, dist: f32) -> (f32, f32) {
    let d = dist.max(0.5);
    let mut v = (arc.speed + arc.speed_per_m * d).max(1.0);
    let g = arc.gravity;
    if g <= 0.01 {
        return (v, 0.0);
    }
    let need = (g * d).sqrt();
    if v < need {
        let step = arc.speed_increment.max(0.05);
        v += ((need - v) / step).ceil() * step;
    }
    let s = (g * d / (v * v)).clamp(0.0, 1.0);
    let low = s.pasin();
    let theta = if arc.high_angle {
        (std::f32::consts::PI - low) * 0.5
    } else {
        low * 0.5
    };
    (v, theta)
}

/// Peak height (m) of `arc` over `dist` m.
pub fn arc_apex_m(arc: &ArtilleryArc, dist: f32) -> f32 {
    let (v, theta) = arc_solution(arc, dist);
    if arc.gravity <= 0.01 {
        return 0.0;
    }
    let vy = v * theta.psin();
    vy * vy / (2.0 * arc.gravity)
}

impl SimWorld {
    /// The retail projectile and arc of a low-arc gun barrage (`None` for other barrages).
    pub fn m53_gun_barrage_arc(&self, ability_stem: &str) -> Option<(&'static str, ArtilleryArc)> {
        let (_, projectile) = LOW_ARC_GUN_BARRAGES
            .iter()
            .find(|(a, _)| *a == ability_stem)?;
        let arc = self
            .retail_projectile_arc(projectile)
            .unwrap_or(LOW_ARC_76MM_HE);
        Some((projectile, arc))
    }

    /// Flight (s) of a gun-barrage shell over `dist` m on its retail arc.
    pub(crate) fn m53_kit_shell_flight(&self, b: &ActiveKitBarrage, dist: f32) -> Option<f32> {
        let (_, arc) = self.m53_gun_barrage_arc(&b.stem)?;
        Some(arc.flight_secs(dist).max(SIM_DT))
    }

    /// Remember a gun-barrage shell's arc for its look.
    pub(crate) fn m53_tag_shell(
        &mut self,
        grenade_id: u32,
        ability_stem: &str,
        from: (f32, f32),
        to: (f32, f32),
        flight_secs: f32,
    ) {
        let Some((projectile, arc)) = self.m53_gun_barrage_arc(ability_stem) else {
            return;
        };
        let dist = dist_sq(from.0, from.1, to.0, to.1).sqrt();
        self.m53.shell_arcs.insert(
            grenade_id,
            ShellArc {
                grenade_id,
                projectile_stem: projectile.to_string(),
                from,
                to,
                flight_secs,
                apex_m: arc_apex_m(&arc, dist),
                low_angle: !arc.high_angle,
            },
        );
    }

    /// The flight shape of gun-barrage shell `grenade_id` (an [`crate::ActiveGrenade`]),
    /// while it is in the air (BUG-093, for the shell's look).
    pub fn shell_arc(&self, grenade_id: u32) -> Option<&ShellArc> {
        self.m53.shell_arcs.get(&grenade_id)
    }
}
