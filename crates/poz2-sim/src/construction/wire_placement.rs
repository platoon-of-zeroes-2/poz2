//! Barbed wire beside sandbags, and where nobody may stand or land in it.
//!
//! * **AI wire.** Level 10+ AIs string barbed wire along the enemy side of their sandbags.
//! * **Wire (BUG-452).** No vault lands in standing barbed wire; a squad already in wire
//!   may vault or walk out.
//! * **Wire stops everyone on foot (BUG-685).** Nobody of either side walks through finished
//!   wire: they go round it, cut it, blow it up or have a vehicle flatten it.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::pathing::{FOOT_WALL_PAD_M, FootWall};
use crate::{FieldDefenseKind, NavGrid, SimWorld, Squad};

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

/// Finished wire waits this long at most (ticks) for the men of its own side who built it from
/// beyond it to come back to their squad before it stops them.
pub const WIRE_GATE_TICKS: u8 = 3 * crate::SIM_TICK_HZ as u8;
/// How far (m) off a new wire's centre line a man counts as one who worked on it.
const WIRE_CREW_REACH_M: f32 = 2.5;

/// The id a built wire has among the wall pieces of the nav grid. Its top bit keeps it apart
/// from the ids of the entities the map maker placed.
fn wire_piece_id(defense_id: u32) -> u32 {
    defense_id | 1 << 31
}

/// A man of `sq` stands beyond `wire`, or in it, seen from the middle of his squad.
fn straddles(sq: &Squad, wire: &FootWall) -> bool {
    let beside = |(along, _): (f32, f32)| along.abs() <= wire.half_len + FOOT_WALL_PAD_M;
    let centre = wire.local(sq.x, sq.z);
    let near = 1.0f32.copysign(centre.1);
    let clear = wire.half_depth + FOOT_WALL_PAD_M;
    let men = sq.slot_offsets.iter().take(sq.models as usize);
    beside(centre)
        && (clear..=2.0 * WIRE_CREW_REACH_M).contains(&centre.1.abs())
        && men.map(|o| wire.local(sq.x + o.0, sq.z + o.1)).any(|man| {
            beside(man) && (-WIRE_CREW_REACH_M..clear).contains(&(man.1 * near))
        })
}

/// One of the legs `sq` still has to walk runs into one of `wires`.
fn walks_into(sq: &Squad, wires: &[FootWall]) -> bool {
    let mut from = (sq.x, sq.z);
    sq.waypoints.iter().any(|&to| {
        let hit = wires.iter().any(|w| w.segment_hits(from, to, FOOT_WALL_PAD_M));
        from = to;
        hit
    })
}

/// A squad on foot whose route new `wires` fell across plans round them.
fn replan_round(squads: &mut std::collections::BTreeMap<u32, Squad>, nav: &NavGrid, wires: &[FootWall]) {
    for sq in squads.values_mut() {
        if sq.role.is_vehicle() || sq.models == 0 || !walks_into(sq, wires) {
            continue;
        }
        let Some(&goal) = sq.waypoints.last() else {
            continue;
        };
        let path = nav.find_path_for(sq.x, sq.z, goal.0, goal.1, sq.nav_agent());
        if !path.is_empty() {
            sq.waypoints = path;
            sq.target_pos = sq.waypoints.first().copied();
        }
    }
}

impl SimWorld {
    /// BUG-685: the nav grid closes under all finished, standing barbed wire to everyone on
    /// foot, and opens where wire was cut, crushed or blown up. Read off the field defenses
    /// each time, since a wire is lost in many ways.
    ///
    /// Retail wire has work places on both faces, so at its last stroke a man or two may stand
    /// beyond it. It stays open until they are back with their squad, or for
    /// [`WIRE_GATE_TICKS`]: closed at once it left them behind it.
    pub(crate) fn refresh_built_wire(&mut self) {
        let mut wires = Vec::new();
        for d in &self.field_defenses {
            let stands = d.kind == FieldDefenseKind::BarbedWire
                && !d.destroyed
                && d.build_progress >= 0.999;
            if !stands {
                continue;
            }
            let shape = self.built_defense_box(d);
            let wire = FootWall {
                entity_id: wire_piece_id(d.id),
                x: shape.x,
                z: shape.z,
                tangent_x: shape.ax,
                tangent_z: shape.az,
                half_len: shape.half_len,
                half_depth: shape.half_width,
                vaultable: false,
                breakable: false,
            };
            wires.push((d.id, d.team, wire));
        }
        self.m70.wire_gates.retain(|id, _| wires.iter().any(|w| w.0 == *id));
        let mut shut = Vec::with_capacity(wires.len());
        for (id, team, wire) in wires {
            let stood = self.nav.built_wire().contains(&wire);
            let waited = self.m70.wire_gates.get(&id).copied().unwrap_or(0);
            let crew_beyond = || {
                self.squads.values().any(|s| {
                    s.team == team
                        && !s.role.is_vehicle()
                        && s.models > 0
                        && s.garrisoned_in.is_none()
                        && s.boarded_in.is_none()
                        && straddles(s, &wire)
                })
            };
            if stood || waited >= WIRE_GATE_TICKS || !crew_beyond() {
                shut.push(wire);
                self.m70.wire_gates.remove(&id);
            } else {
                self.m70.wire_gates.insert(id, waited + 1);
            }
        }
        if shut == self.nav.built_wire() {
            return;
        }
        let new: Vec<FootWall> = shut
            .iter()
            .filter(|w| !self.nav.built_wire().contains(w))
            .copied()
            .collect();
        self.nav.set_built_wire(shut);
        if !new.is_empty() {
            replan_round(&mut self.squads, &self.nav, &new);
        }
    }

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
