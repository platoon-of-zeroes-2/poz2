//! The playable border is one-way.
//!
//! * **BUG-104** the playable border is one-way ([`SimWorld::m55_enforce_border`]).
//! * **#33** the border is the dashed frame of the minimap ([`SimWorld::playable_bounds`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::PlayableBounds;

use crate::SimWorld;

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-104
    // -----------------------------------------------------------------------------------

    /// The battlefield: the dashed frame painted on the scenario's minimap (#33), or the whole
    /// `playable_width` by `playable_height` rect where no frame is known. Orders, buildings
    /// and units on the ground belong inside; arrivals, fleeing crews and aircraft cross it.
    ///
    /// The frame is seldom centred on the map: compare with the bounds, not with `abs()`.
    pub fn playable_bounds(&self) -> PlayableBounds {
        self.playable_frame.unwrap_or_else(|| self.whole_map_bounds())
    }

    /// `(x, z)` is on the battlefield ([`Self::playable_bounds`]): what the order cursor asks.
    pub fn is_inside_playable(&self, x: f32, z: f32) -> bool {
        self.playable_bounds().contains(x, z)
    }

    /// The whole `mapsize` rect: every grid of the map covers it, and aircraft fly over it.
    pub fn whole_map_bounds(&self) -> PlayableBounds {
        PlayableBounds::centred(self.playable_width * 0.5, self.playable_height * 0.5)
    }

    /// The battlefield less a strip along the edge of the whole map: `share` of its width and
    /// height is left (0.49 keeps a hundredth clear on each side). A painted frame lies
    /// further in than that strip and is the border itself, half a metre short of it.
    pub(crate) fn playable_bounds_share(&self, share: f32) -> PlayableBounds {
        let within = PlayableBounds::centred(self.playable_width * share, self.playable_height * share);
        match self.playable_frame {
            Some(frame) => within.within(&frame.inset(BORDER_INSET_M)),
            None => within,
        }
    }

    /// Half extents of the largest rect centred on the map that every unit on the battlefield
    /// can stand in. The battlefield itself is [`Self::playable_bounds`].
    pub fn playable_half_extents(&self) -> (f32, f32) {
        let (hw, hh) = self.playable_bounds().centred_half_extents();
        ((hw - BORDER_INSET_M).max(1.0), (hh - BORDER_INSET_M).max(1.0))
    }

    /// The one-way border: a squad on the map stays on it, and one still outside (a walk-on
    /// call-in) may only come closer. It may never end the tick further out to any side than
    /// the battlefield or than where the squad began it.
    pub(crate) fn m55_enforce_border(&mut self) {
        let b = self.playable_bounds().inset(BORDER_INSET_M);
        let start = std::mem::take(&mut self.m55.tick_start);
        for (id, x0, z0) in start {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            if sq.boarded_in.is_some() {
                continue;
            }
            let allowed = PlayableBounds {
                min_x: b.min_x.min(x0),
                max_x: b.max_x.max(x0),
                min_z: b.min_z.min(z0),
                max_z: b.max_z.max(z0),
            };
            (sq.x, sq.z) = allowed.clamp(sq.x, sq.z);
        }
    }
}

/// Inset of the one-way border from the playable edge (m).
pub const BORDER_INSET_M: f32 = 0.5;
