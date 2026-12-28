//! Holes blown in house walls, and rubble that no longer hides anyone.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::*;

/// [`WorldBuilding::breached_faces`] bits: wall faces by the world direction they face.
pub const BREACH_NORTH: u8 = 1;
pub const BREACH_EAST: u8 = 2;
pub const BREACH_SOUTH: u8 = 4;
pub const BREACH_WEST: u8 = 8;
pub const BREACH_ROOF: u8 = 16;
/// A wall face (or the roof) blows open once a single hit deals this share of max HP, or
/// once the house is below [`BREACH_HP_FRACTION`] of its max HP.
pub const BREACH_HIT_FRACTION: f32 = 0.12;
pub const BREACH_HP_FRACTION: f32 = 0.6;
/// Extra garrison firing capacity per blown-open wall face (+15 %), roof +10 %.
pub const BREACH_FACE_FIRE_BONUS: f32 = 0.15;
pub const BREACH_ROOF_FIRE_BONUS: f32 = 0.10;
/// A house below half its max HP shelters its garrison a little less (received damage).
pub const DAMAGED_HOUSE_COVER_PENALTY: f32 = 1.15;

// ------------------------------------------------------------------ free helpers

/// Angle of an entity's local x axis from world +x toward +z (radians).
pub fn entity_footprint_yaw(ent: &poz2_map::PlacedEntity) -> f32 {
    let bx = ent.basis_x;
    if bx[0].abs() + bx[2].abs() < 1e-5 {
        0.0
    } else {
        bx[2].patan2(bx[0])
    }
}

impl WorldBuilding {
    /// Whether `(x, z)` lies inside the full footprint rectangle (the inscribed square of
    /// [`Self::radius`] when no extents are known).
    pub fn footprint_contains(&self, x: f32, z: f32, margin: f32) -> bool {
        let (hw, hd) = self.footprint_half_extents();
        let (dx, dz) = (x - self.x, z - self.z);
        let (c, s) = (self.footprint_yaw.pcos(), self.footprint_yaw.psin());
        // Local x axis = (cos, sin) in world (x, z); local z axis = (-sin, cos).
        let lx = dx * c + dz * s;
        let lz = -dx * s + dz * c;
        lx.abs() <= hw + margin && lz.abs() <= hd + margin
    }

    /// Half extents (m) of the footprint rectangle.
    pub fn footprint_half_extents(&self) -> (f32, f32) {
        if self.half_w > 0.1 && self.half_d > 0.1 {
            (self.half_w, self.half_d)
        } else {
            let h = (self.radius / std::f32::consts::SQRT_2).max(0.5);
            (h, h)
        }
    }

    /// Wall faces (and roof) blown open.
    pub fn breach_count(&self) -> u32 {
        (self.breached_faces & 0x1f).count_ones()
    }

    /// Garrison firing capacity multiplier: every blown-open wall adds a firing port.
    pub fn garrison_fire_mult(&self) -> f32 {
        let walls = (self.breached_faces & 0x0f).count_ones() as f32;
        let roof = if self.breached_faces & BREACH_ROOF != 0 {
            1.0
        } else {
            0.0
        };
        1.0 + walls * BREACH_FACE_FIRE_BONUS + roof * BREACH_ROOF_FIRE_BONUS
    }

    /// Damage multiplier the garrison takes: a house below half HP shelters less.
    pub fn garrison_cover_mult(&self) -> f32 {
        if self.max_hp > 0.0 && self.hp < self.max_hp * 0.5 && !self.destroyed {
            DAMAGED_HOUSE_COVER_PENALTY
        } else {
            1.0
        }
    }

    /// The wall face that faces a shot coming from `(from_x, from_z)`.
    pub fn face_toward(&self, from_x: f32, from_z: f32) -> u8 {
        let (dx, dz) = (from_x - self.x, from_z - self.z);
        if dx.abs() > dz.abs() {
            if dx > 0.0 { BREACH_EAST } else { BREACH_WEST }
        } else if dz >= 0.0 {
            BREACH_NORTH
        } else {
            BREACH_SOUTH
        }
    }
}

impl SimWorld {
    /// Record a breach on house `id` from a hit of `amount` landing at `(x, z)`: indirect
    /// fire (mortars, howitzers, rockets) opens the roof, anything else the wall facing the
    /// blast. A face opens on a heavy single hit or once the house is badly damaged.
    pub(crate) fn note_house_breach(
        &mut self,
        id: u32,
        x: f32,
        z: f32,
        amount: f32,
        source: Option<&DamageSource>,
    ) {
        let indirect = source.is_some_and(|s| {
            s.is_mortar || matches!(s.role, SquadRole::Mortar | SquadRole::RocketArtillery)
        });
        // A blast centred on the house: the wall toward the firer.
        let from = source
            .and_then(|s| s.squad_id)
            .and_then(|id| self.squads.get(&id))
            .map(|s| (s.x, s.z));
        let Some(b) = self.world_buildings.iter_mut().find(|b| b.id == id) else {
            return;
        };
        if b.destroyed || b.max_hp <= 0.0 {
            return;
        }
        let heavy_hit = amount >= b.max_hp * BREACH_HIT_FRACTION;
        let worn = b.hp - amount <= b.max_hp * BREACH_HP_FRACTION;
        if !(heavy_hit || worn) {
            return;
        }
        let face = if indirect {
            BREACH_ROOF
        } else {
            let (fx, fz) = if dist_sq(x, z, b.x, b.z) > 1.0 {
                (x, z)
            } else {
                from.unwrap_or((x, z + 1.0))
            };
            b.face_toward(fx, fz)
        };
        b.breached_faces |= face;
    }

    /// A vehicle crushing into house `id` from `(x, z)` caves in the wall it hit.
    pub fn breach_house_wall(&mut self, id: u32, from_x: f32, from_z: f32) {
        if let Some(b) = self
            .world_buildings
            .iter_mut()
            .find(|b| b.id == id && !b.destroyed)
        {
            b.breached_faces |= b.face_toward(from_x, from_z);
        }
    }

    /// Garrison firing capacity of house `id` ([`WorldBuilding::garrison_fire_mult`]).
    pub fn house_fire_mult(&self, id: Option<u32>) -> f32 {
        id.and_then(|id| self.world_buildings.iter().find(|b| b.id == id))
            .map_or(1.0, WorldBuilding::garrison_fire_mult)
    }

    /// Damage a garrison takes in house `id` ([`WorldBuilding::garrison_cover_mult`]).
    pub fn house_cover_mult(&self, id: Option<u32>) -> f32 {
        id.and_then(|id| self.world_buildings.iter().find(|b| b.id == id))
            .map_or(1.0, WorldBuilding::garrison_cover_mult)
    }

    /// Whether the rubble of a collapsed house lies across the line `(x0, z0)`-`(x1, z1)`:
    /// it stops direct fire (indirect fire arcs over). Rubble the shooter or the target
    /// stands in does not count.
    pub fn rubble_blocks_direct_fire(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        self.world_buildings.iter().any(|b| {
            if !b.destroyed
                || b.footprint_contains(x0, z0, 0.5)
                || b.footprint_contains(x1, z1, 0.5)
            {
                return false;
            }
            segment_crosses_footprint(b, x0, z0, x1, z1)
        })
    }
}

/// Whether the segment passes through house `b`'s footprint rectangle (sampled every 0.5 m).
pub(crate) fn segment_crosses_footprint(b: &WorldBuilding, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
    let (hw, hd) = b.footprint_half_extents();
    let reach = (hw * hw + hd * hd).sqrt();
    // Quick reject: the segment's closest approach to the centre.
    let (dx, dz) = (x1 - x0, z1 - z0);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 1e-6 {
        (((b.x - x0) * dx + (b.z - z0) * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if dist_sq(x0 + dx * t, z0 + dz * t, b.x, b.z) > reach * reach {
        return false;
    }
    let steps = (len2.sqrt() / 0.5).ceil().max(1.0) as u32;
    (0..=steps).any(|i| {
        let f = i as f32 / steps as f32;
        b.footprint_contains(x0 + dx * f, z0 + dz * f, 0.0)
    })
}
