//! Barbed wire beside sandbags, and where nobody may stand or land in it.
//!
//! * **AI wire.** Level 10+ AIs string barbed wire along the enemy side of their sandbags.
//! * **Wire (BUG-452).** No vault lands in standing barbed wire; a squad already in wire
//!   may vault or walk out.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{FieldDefenseKind, SimWorld};

// ------------------------------------------------------------------ AI wire

/// Metres from a sandbag wall's centre line to its enemy face: the deepest retail wall's
/// simbox half depth (Soviet and US walls, 0.9 m). BUG-229 (M66): the wire goes tight
/// against that face (it stood 2.8 m out, leaving a lane where enemy infantry took the
/// wall's cover from the wired side).
pub const AI_WIRE_OFFSET_M: f32 = 0.9;
/// Wire half depth ([`crate::construction::wire_placement::WIRE_HALF_DEPTH_M`]) plus a 0.2 m gap, so the wire's
/// footprint just clears the sandbags' own.
pub const AI_WIRE_CLEARANCE_M: f32 = 0.7;

/// Where the AI lays wire for a sandbag wall at `(x, z)` whose cover faces the unit vector
/// `(ax, az)` toward the enemy: the same yaw, on the enemy side.
pub fn ai_wire_spot(x: f32, z: f32, ax: f32, az: f32) -> (f32, f32) {
    let off = AI_WIRE_OFFSET_M + AI_WIRE_CLEARANCE_M;
    (x + ax * off, z + az * off)
}

// ---- BUG-229: wire on the enemy face of a sandbag wall --------------------------------------

/// Retail barbed wire half extents (m): `barbed_wire_fence_mp` `entity_blueprint_ext/simbox/
/// scale` `x 0.5, y 0.925, z 2.126`. The sim lays wire along its yaw like a sandbag wall, so
/// the long extent runs along the line and the short one across it.
pub const WIRE_HALF_LEN_M: f32 = 2.126;
pub const WIRE_HALF_DEPTH_M: f32 = 0.5;
/// A cover slot this near a wire's centre line, across it, is inside the wire (m): its half
/// depth and a soldier's half width.
pub const WIRE_COVER_DENIAL_M: f32 = WIRE_HALF_DEPTH_M + 0.5;

/// Whether a soldier at `(px, pz)` would stand in the barbed wire at `(wx, wz)` laid along
/// `yaw`: such a spot is no cover slot (BUG-229), so no one takes a sandbag wall's cover
/// from its wired face.
pub fn wire_denies_cover(wx: f32, wz: f32, yaw: f32, px: f32, pz: f32) -> bool {
    let (tx, tz) = crate::protocol::defense_axis(yaw);
    let (nx, nz) = crate::protocol::defense_normal(yaw);
    let (dx, dz) = (px - wx, pz - wz);
    let along = dx * tx + dz * tz;
    let side = dx * nx + dz * nz;
    along.abs() <= WIRE_HALF_LEN_M + 0.5 && side.abs() <= WIRE_COVER_DENIAL_M
}

impl SimWorld {
    /// BUG-452: `(x, z)` stands in a finished, standing barbed-wire line.
    pub fn m79_in_barbed_wire(&self, x: f32, z: f32) -> bool {
        self.field_defenses.iter().any(|d| {
            d.kind == FieldDefenseKind::BarbedWire
                && !d.destroyed
                && d.build_progress >= 0.999
                && crate::construction::wire_placement::wire_denies_cover(d.x, d.z, d.yaw, x, z)
        })
    }

    /// BUG-452: a vault from `from` to `to` would land in barbed wire the squad is not
    /// already standing in. Vaulting out of wire (or along inside it) stays allowed.
    pub fn m79_vault_lands_in_wire(&self, from: (f32, f32), to: (f32, f32)) -> bool {
        self.m79_in_barbed_wire(to.0, to.1) && !self.m79_in_barbed_wire(from.0, from.1)
    }
}
