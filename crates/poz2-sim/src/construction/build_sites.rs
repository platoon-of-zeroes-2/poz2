//! Whether the ground under a building site is clear.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{building_obstacle_radius, BuildingKind, SimWorld};
use crate::pathing::NavAgent;

// ---- build sites -------------------------------------------------------------------------

/// Points sampled round a base building's centre for the ground test (BUG-025).
pub const BUILD_SITE_GROUND_SAMPLES: usize = 8;
/// The sample ring, as a fraction of the building's obstacle radius.
pub const BUILD_SITE_GROUND_RING_FRAC: f32 = 0.6;

impl SimWorld {
    /// BUG-025: whether the ground under a `kind` base building at `(x, z)` takes it: the
    /// centre and [`BUILD_SITE_GROUND_SAMPLES`] points on a ring at
    /// [`BUILD_SITE_GROUND_RING_FRAC`] of its radius must all be ground infantry can stand
    /// on (no cliff, water, house, base structure or hedgerow). Applies to every army: the
    /// OKW truck path had its own check (BUG-013), the other four had none. No part of it may
    /// lie on ice ([`SimWorld::site_on_ice`]).
    pub fn build_site_ground_clear(&self, x: f32, z: f32, kind: BuildingKind) -> bool {
        let r = building_obstacle_radius(kind);
        self.ground_clear_round(x, z, r) && !self.site_on_ice(x, z, r)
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
            !blocked(x + a.psin() * r, z + a.pcos() * r)
        })
    }
}
