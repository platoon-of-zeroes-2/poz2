//! Satchel charges and the RG-42 against houses.
//!
//! * **Explosives.** The RG-42 keeps its retail far-band `0.5` (other frags 0.25); a
//!   satchel deals its retail `building_damage` bands (x4 / x2 / x0.0077 of 340) to a
//!   house, blows out the wall it lies against and flattens an ordinary house outright.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, SimWorld, WorldBuilding};

// ------------------------------------------------------------------ explosives

/// Live `rg_42_mp` `area_effect/damage` far band (`1 / 0.75 / 0.5`): wider lethal reach
/// than every other hand frag's `0.25`.
pub const RG42_FAR_DAMAGE_MULT: f32 = 0.5;
/// Live `penal_troop_satchel_charge_mp` `area_effect/building_damage` near / mid / far
/// multipliers of its 340 damage, by the house's distance from the charge (`distance`
/// 1.25 / 2.5 / 3.75 m).
pub const SATCHEL_BUILDING_DAMAGE_BANDS: (f32, f32, f32) = (4.0, 2.0, 0.0077);
/// A satchel this close (m) to a wall blows that wall section out whatever the damage.
pub const SATCHEL_BREACH_REACH_M: f32 = 2.5;

/// Structural damage a satchel deals a house whose nearest wall is `gap` metres away.
pub fn satchel_structure_damage(gap: f32) -> f32 {
    let (near, mid, far) = SATCHEL_BUILDING_DAMAGE_BANDS;
    let r = crate::SATCHEL_BLAST_RADIUS;
    let mult = if gap <= r * 0.25 {
        near
    } else if gap <= r * 0.5 {
        mid
    } else if gap <= r * 0.75 {
        far
    } else {
        0.0
    };
    crate::SATCHEL_DAMAGE * mult
}

/// Distance (m) from `(x, z)` to the house's footprint (`0` inside it).
pub fn footprint_gap(b: &WorldBuilding, x: f32, z: f32) -> f32 {
    let (hw, hd) = b.footprint_half_extents();
    let (s, c) = b.footprint_yaw.psin_cos();
    let (dx, dz) = (x - b.x, z - b.z);
    // Local axes: x along (cos, sin), z along (-sin, cos).
    let lx = dx * c + dz * s;
    let lz = -dx * s + dz * c;
    let ox = (lx.abs() - hw).max(0.0);
    let oz = (lz.abs() - hd).max(0.0);
    (ox * ox + oz * oz).sqrt()
}

impl SimWorld {
    /// A satchel that went off at `(gx, gz)`: each house in reach takes the retail
    /// `building_damage` band of the charge on every panel it reaches (BUG-301), and the
    /// wall section it lay against is blown out.
    pub(crate) fn m47_satchel_vs_houses(
        &mut self,
        gx: f32,
        gz: f32,
        source: Option<&crate::DamageSource>,
    ) {
        let reach = crate::SATCHEL_BLAST_RADIUS * 0.75;
        let hits: Vec<(u32, f32)> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .map(|b| (b.id, footprint_gap(b, gx, gz)))
            .filter(|&(_, gap)| gap <= reach)
            .collect();
        for (id, gap) in hits {
            if gap <= SATCHEL_BREACH_REACH_M
                && let Some(b) = self.world_buildings.iter_mut().find(|b| b.id == id)
            {
                // The wall the charge lay against (the roof only if it was set inside).
                let face = if dist_sq(gx, gz, b.x, b.z) > 0.25 {
                    b.face_toward(gx, gz)
                } else {
                    crate::garrison::house_breaches::BREACH_ROOF
                };
                b.breached_faces |= face;
            }
        }
        self.satchel_on_houses(gx, gz, source);
    }
}
