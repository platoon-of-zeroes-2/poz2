//! BUG-286: True Sight. Nobody on the ground sees through what retail marks as blocking
//! sight: thick hedges, tree groves, haystacks, tall walls, the map maker's invisible
//! blockers and every standing house.
//!
//! The boxes come from [`poz2_map::retail_sight_blocker`] and the houses' own footprints.
//! A box never blocks a ray that starts or ends inside it, so a garrison looks out of its
//! house and is seen in it. Low cover is in no table: units see over it. Recon planes,
//! flares and revealed areas look from above and ignore all of this.

use poz2_map::portable_math::PortableMath;
use crate::{SimWorld, TeamId, combat::shot_blockers::ShotBlocker};

/// One thing that hides what is behind it: an oriented box.
pub type SightBlocker = ShotBlocker;

/// Side (m) of a cell of the lookup grid.
const CELL_M: f32 = 16.0;

/// Cached blockers with a lookup grid, rebuilt when the map or its destroyed props change.
#[derive(Debug, Clone, Default)]
pub(crate) struct SightBlockCache {
    blockers: Vec<SightBlocker>,
    /// Blocker indices per cell, row by row from `origin`.
    cells: Vec<Vec<u32>>,
    origin: (i32, i32),
    size: (i32, i32),
    fingerprint: Option<(usize, usize, usize, usize)>,
    /// [`SimWorld::house_shapes`] the boxes were built from.
    houses: u64,
}

fn cell(v: f32) -> i32 {
    (v / CELL_M).floor() as i32
}

impl SightBlockCache {
    fn new(blockers: Vec<SightBlocker>, fingerprint: (usize, usize, usize, usize)) -> Self {
        let bounds = |b: &SightBlocker| {
            // The box's own reach along each world axis.
            let rx = b.half_len * b.tangent_x.abs() + b.half_depth * b.tangent_z.abs();
            let rz = b.half_len * b.tangent_z.abs() + b.half_depth * b.tangent_x.abs();
            (
                cell(b.x - rx),
                cell(b.z - rz),
                cell(b.x + rx),
                cell(b.z + rz),
            )
        };
        let mut lo = (i32::MAX, i32::MAX);
        let mut hi = (i32::MIN, i32::MIN);
        for b in &blockers {
            let (x0, z0, x1, z1) = bounds(b);
            lo = (lo.0.min(x0), lo.1.min(z0));
            hi = (hi.0.max(x1), hi.1.max(z1));
        }
        if blockers.is_empty() {
            return Self {
                fingerprint: Some(fingerprint),
                ..Self::default()
            };
        }
        let size = (hi.0 - lo.0 + 1, hi.1 - lo.1 + 1);
        let mut cells = vec![Vec::new(); (size.0 * size.1) as usize];
        for (i, b) in blockers.iter().enumerate() {
            let (x0, z0, x1, z1) = bounds(b);
            for cz in z0..=z1 {
                for cx in x0..=x1 {
                    cells[((cz - lo.1) * size.0 + cx - lo.0) as usize].push(i as u32);
                }
            }
        }
        Self {
            blockers,
            cells,
            origin: lo,
            size,
            fingerprint: Some(fingerprint),
            houses: 0,
        }
    }

    /// Whether a blocker `alive` accepts crosses the segment.
    fn blocks(
        &self,
        x0: f32,
        z0: f32,
        x1: f32,
        z1: f32,
        alive: impl Fn(&SightBlocker) -> bool,
    ) -> bool {
        if self.cells.is_empty() {
            return false;
        }
        let cols = (cell(x0.min(x1)) - self.origin.0).max(0)
            ..=(cell(x0.max(x1)) - self.origin.0).min(self.size.0 - 1);
        let rows = (cell(z0.min(z1)) - self.origin.1).max(0)
            ..=(cell(z0.max(z1)) - self.origin.1).min(self.size.1 - 1);
        rows.into_iter().any(|cz| {
            cols.clone().any(|cx| {
                self.cells[(cz * self.size.0 + cx) as usize]
                    .iter()
                    .any(|&i| {
                        let b = &self.blockers[i as usize];
                        b.crosses(x0, z0, x1, z1) && alive(b)
                    })
            })
        })
    }
}

impl SimWorld {
    fn sight_block_fingerprint(&self) -> (usize, usize, usize, usize) {
        (
            std::sync::Arc::as_ptr(&self.map) as usize,
            self.map.placed_entities.len(),
            self.destroyed_props.len(),
            self.world_buildings.len(),
        )
    }

    fn build_sight_blockers(&self) -> Vec<SightBlocker> {
        let mut open_houses = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for ent in &self.map.placed_entities {
            if !poz2_map::house_blocks_sight(&ent.ebp_name) {
                open_houses.insert(ent.id);
            }
            if self.destroyed_props.contains(&ent.id) {
                continue;
            }
            if let Some(f) = poz2_map::retail_sight_blocker(ent) {
                out.push(SightBlocker {
                    entity_id: ent.id,
                    x: f.x,
                    z: f.z,
                    tangent_x: f.tangent_x,
                    tangent_z: f.tangent_z,
                    half_len: f.half_len,
                    half_depth: f.half_depth,
                });
            }
        }
        for b in self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed && !open_houses.contains(&b.entity_id))
        {
            let (half_len, half_depth) = b.footprint_half_extents();
            out.push(SightBlocker {
                entity_id: b.entity_id,
                x: b.x,
                z: b.z,
                tangent_x: b.footprint_yaw.pcos(),
                tangent_z: b.footprint_yaw.psin(),
                half_len,
                half_depth,
            });
        }
        out
    }

    /// Where the houses stand and how big they are.
    fn house_shapes(&self) -> u64 {
        self.world_buildings.iter().filter(|b| !b.destroyed).fold(
            0xcbf2_9ce4_8422_2325,
            |sig, b| {
                let (hw, hd) = b.footprint_half_extents();
                [b.x, b.z, b.footprint_yaw, hw, hd]
                    .iter()
                    .fold(sig, |s: u64, v| {
                        (s ^ u64::from(v.to_bits())).wrapping_mul(0x0000_0100_0000_01b3)
                    })
            },
        )
    }

    /// Rebuild the sight-blocker cache when the map, its houses or its destroyed props
    /// changed (once a tick).
    ///
    /// BUG-544 (M85): the houses get their retail outlines after the cache was first built,
    /// and nothing noticed: until the first prop fell, a barn hid what stood behind it as a
    /// square of 8.5 m. A loaded game and a player who came back into a match built the cache
    /// anew, saw other things than the running match and drifted away from it.
    pub(crate) fn refresh_sight_block_cache(&mut self) {
        let fp = self.sight_block_fingerprint();
        let houses = self.house_shapes();
        if self.m70_sight.fingerprint != Some(fp) || self.m70_sight.houses != houses {
            self.m70_sight = SightBlockCache {
                houses,
                ..SightBlockCache::new(self.build_sight_blockers(), fp)
            };
        }
    }

    /// Every standing prop and house that blocks ground sight, for the fog shroud. Heavy
    /// hedgerows are in it too.
    pub fn sight_blockers(&self) -> Vec<SightBlocker> {
        if self.m70_sight.fingerprint == Some(self.sight_block_fingerprint()) {
            return self.m70_sight.blockers.clone();
        }
        self.build_sight_blockers()
    }

    /// Changes whenever [`Self::sight_blockers`] may have: a key to cache a shroud by.
    pub fn sight_blockers_revision(&self) -> u64 {
        let (_, entities, destroyed, houses) = self.sight_block_fingerprint();
        (entities as u64) << 40 ^ (houses as u64) << 24 ^ destroyed as u64 ^ self.house_shapes()
    }

    /// Whether a sight-blocking prop or a standing house stands between two points.
    pub fn sight_blocker_between(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        let cache = &self.m70_sight;
        match cache.fingerprint {
            Some(fp) if fp == self.sight_block_fingerprint() => {
                cache.blocks(x0, z0, x1, z1, |_| true)
            }
            // Something fell since the last refresh, this very tick.
            Some(_) => cache.blocks(x0, z0, x1, z1, |b| {
                !self.destroyed_props.contains(&b.entity_id)
                    && !self.world_buildings.iter().any(|h| {
                        h.destroyed && h.entity_id == b.entity_id && (h.x, h.z) == (b.x, b.z)
                    })
            }),
            None => self
                .build_sight_blockers()
                .iter()
                .any(|b| b.crosses(x0, z0, x1, z1)),
        }
    }

    /// Whether ground sight is cut between two points by the map itself: a heavy hedgerow,
    /// a sight-blocking prop or a house. Smoke is separate (`line_blocked_by_smoke`).
    pub fn terrain_blocks_sight(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        self.hedgerow_blocks_los(x0, z0, x1, z1) || self.sight_blocker_between(x0, z0, x1, z1)
    }

    /// The squads of `viewer` that see `(x, z)` themselves, through smoke and terrain.
    pub fn squads_seeing(&self, viewer: TeamId, x: f32, z: f32) -> Vec<crate::SquadId> {
        self.squads
            .values()
            .filter(|s| s.team == viewer && self.squad_sees_point(s, x, z))
            .map(|s| s.id)
            .collect()
    }

    /// Whether squad `s` sees the ground at `(x, z)`: within its sight, with neither smoke
    /// nor terrain in the way.
    pub fn squad_sees_point(&self, s: &crate::Squad, x: f32, z: f32) -> bool {
        s.models > 0
            && s.boarded_in.is_none()
            && self.squad_sight_reaches(s, x, z)
            && !self.line_blocked_by_smoke(s.x, s.z, x, z)
            && !self.terrain_blocks_sight(s.x, s.z, x, z)
    }
}
