//! Each soldier snaps to the nearest cover.
//!
//! *  **Cover snapping and garrison windows.** [`SimWorld::cover_snapped_model_offsets`]
//!    places each soldier of a stationary squad on the cover-line formation slot nearest
//!    them and hugs wreck hulls; a garrisoned HMG or AT gun takes
//!    [`GARRISON_WINDOW_REPOSITION_SECS`] (sim choice, ~2 s) to move to a window on another
//!    wall when its enemy shows up there, holding fire meanwhile.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::construction::bridges::MapBridge;
use crate::vehicles::vehicle_wrecks::{box_distance, hull_local, WRECK_COVER_RIM_M};

impl SimWorld {
    // ------------------------------------------------------------- 3. cover snapping

    /// Per-soldier `(offset x, offset z, facing yaw)` of a stationary infantry squad in
    /// cover: each soldier on the cover-line slot the formation solver gives around the
    /// squad's position, and soldiers beside a wreck pressed against its hull looking over
    /// it. Offsets are from the squad's `(x, z)`. Empty for vehicles, moving or garrisoned
    /// squads, and squads in the open (draw `slot_offsets` then).
    pub fn cover_snapped_model_offsets(&self, squad_id: SquadId) -> Vec<(f32, f32, f32)> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        if sq.role.is_vehicle()
            || sq.models == 0
            || sq.garrisoned_in.is_some()
            || sq.cur_speed > 0.2
            || sq.target_pos.is_some()
            || !sq.waypoints.is_empty()
        {
            return Vec::new();
        }
        let in_cover = sq.cover != CoverLevel::Open || self.near_wreck_cover(sq.x, sq.z);
        if !in_cover {
            return Vec::new();
        }
        let yaw = sq.cover_facing.unwrap_or(sq.facing_yaw);
        let slots = self.preview_formation(
            sq.x,
            sq.z,
            yaw,
            sq.cover_facing.is_some(),
            sq.max_models as usize,
        );
        let n = sq.models as usize;
        let hulls = self.m84_hulls_near(sq.x, sq.z, 12.0);
        // Each soldier takes the free slot nearest where it stands now.
        let current: Vec<(f32, f32)> = (0..n)
            .map(|i| {
                sq.slot_offsets
                    .get(i)
                    .map(|&(ox, oz)| (sq.x + ox, sq.z + oz))
                    .unwrap_or((sq.x, sq.z))
            })
            .collect();
        let mut taken = vec![false; slots.len()];
        let mut out: Vec<(f32, f32, f32)> = Vec::with_capacity(n);
        for &(cx, cz) in &current {
            let pick = (0..slots.len()).filter(|&k| !taken[k]).min_by(|&a, &b| {
                dist_sq(slots[a].x, slots[a].z, cx, cz)
                    .total_cmp(&dist_sq(slots[b].x, slots[b].z, cx, cz))
            });
            let (mut px, mut pz, mut face) = match pick {
                Some(k) => {
                    taken[k] = true;
                    (slots[k].x, slots[k].z, slots[k].cover_facing.unwrap_or(yaw))
                }
                None => (cx, cz, yaw),
            };
            // Beside a hull: hug its side and look over it.
            if let Some(w) = self
                .wrecks
                .iter()
                .filter(|w| {
                    let (a, c) = hull_local(w.x, w.z, w.yaw, px, pz);
                    let (hl, hw) = crate::vehicles::tank_hulls::wreck_hull_half_extents(w);
                    box_distance(a, c, hl, hw) <= WRECK_COVER_RIM_M
                })
                .min_by(|a, b| dist_sq(a.x, a.z, px, pz).total_cmp(&dist_sq(b.x, b.z, px, pz)))
            {
                // BUG-473 (M84): hug this hull's own retail side, not a Sherman's.
                let (hl, hw) = crate::vehicles::tank_hulls::wreck_hull_half_extents(w);
                let (a, c) = hull_local(w.x, w.z, w.yaw, px, pz);
                let side = if c >= 0.0 { 1.0 } else { -1.0 };
                let a = a.clamp(-hl, hl);
                let c = side
                    * (hw + COVER_HUG_GAP_M.max(crate::vehicles::tank_hulls::SOLDIER_HULL_CLEARANCE_M + 0.05));
                let (s, co) = w.yaw.psin_cos();
                px = w.x + a * s + c * co;
                pz = w.z + a * co - c * s;
                // Look across the hull, away from this side.
                face = (-side * co).patan2(side * s);
            }
            // BUG-473 (M84): nobody stands inside a hull, a map wreck's included.
            // BUG-640 (M87): nor in a man who has his place already.
            let stand = |p: (f32, f32)| {
                let apart = crate::vehicles::tank_hulls::MEN_APART_M.powi(2);
                out.iter()
                    .all(|o| dist_sq(sq.x + o.0, sq.z + o.1, p.0, p.1) >= apart)
            };
            let (cx, cz) = crate::vehicles::tank_hulls::clear_of_where(&self.nav, &hulls, (px, pz), stand);
            out.push((cx - sq.x, cz - sq.z, face));
        }
        out
    }
}

/// The bank end of `b` nearer `from`.
pub(crate) fn nearer_end(b: &MapBridge, from: (f32, f32)) -> (f32, f32) {
    let [e0, e1] = b.ends();
    if dist_sq(e0.0, e0.1, from.0, from.1) <= dist_sq(e1.0, e1.1, from.0, from.1) {
        e0
    } else {
        e1
    }
}
