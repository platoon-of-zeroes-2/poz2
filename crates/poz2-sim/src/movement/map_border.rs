//! The playable border is one-way.
//!
//! * **BUG-104** the playable border is one-way ([`SimWorld::m55_enforce_border`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::SimWorld;

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-104
    // -----------------------------------------------------------------------------------

    /// Half extents of the rect every unit stays inside once it is on the map.
    pub fn playable_half_extents(&self) -> (f32, f32) {
        (
            (self.playable_width * 0.5 - BORDER_INSET_M).max(1.0),
            (self.playable_height * 0.5 - BORDER_INSET_M).max(1.0),
        )
    }

    /// The one-way border: a squad on the map stays on it, and one still outside (a walk-on
    /// call-in) may only come closer. Each axis may never end the tick further out than the
    /// rect or than where the squad began it.
    pub(crate) fn m55_enforce_border(&mut self) {
        let (hw, hh) = self.playable_half_extents();
        let start = std::mem::take(&mut self.m55.tick_start);
        for (id, x0, z0) in start {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            if sq.boarded_in.is_some() {
                continue;
            }
            let ax = hw.max(x0.abs());
            let az = hh.max(z0.abs());
            if sq.x.is_finite() && sq.x.abs() > ax {
                sq.x = sq.x.clamp(-ax, ax);
            }
            if sq.z.is_finite() && sq.z.abs() > az {
                sq.z = sq.z.clamp(-az, az);
            }
        }
    }
}

/// Inset of the one-way border from the playable edge (m).
pub const BORDER_INSET_M: f32 = 0.5;
