//! Props and wall pieces that stop direct fire.
//!
//! - BUG-267: shot-blocking props and wall pieces stop direct fire; the PaK 43
//!   (`ignore_shot_blocking`) fires straight through them ([`ignores_shot_blocking`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{SimWorld, Squad};
use crate::combat::at_gun_handling::squad_at_gun_retail;

// ---------------------------------------------------------------------------------------
// BUG-267: shot blockers
// ---------------------------------------------------------------------------------------

/// Whether `sq`'s gun fires through shot-blocking props, walls and hedgerows: retail
/// `weapon_bag/behaviour/ignore_shot_blocking`, true only for the PaK 43
/// (`pak43_88mm_atg_mp`) among direct-fire guns. Kept on purpose (JD): the PaK 43 shoots
/// through hedgerows and buildings in range. The ISU-152's concrete-piercing round, an
/// ability's shell, has it too.
pub fn ignores_shot_blocking(sq: &Squad) -> bool {
    let w = sq.weapon.weapon_stem.to_ascii_lowercase();
    w.starts_with("pak43")
        || w == "isu152_ml-20s_152mm_howitzer_gun_piercing_shot_mp"
        || squad_at_gun_retail(sq).is_some_and(|g| g.ignores_shot_blocking)
}

/// One placed prop or wall piece that stops shots (`line_of_sight_ext/is_shot_blocking`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShotBlocker {
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    pub tangent_x: f32,
    pub tangent_z: f32,
    pub half_len: f32,
    pub half_depth: f32,
}

impl ShotBlocker {
    /// Whether the segment `(x0, z0) -> (x1, z1)` passes through the box. A shooter or
    /// target standing inside the box itself is not blocked by it.
    pub fn crosses(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        // Broad phase: the box's bounding circle against the segment's bounding box.
        let r = self.half_len.phypot(self.half_depth);
        if self.x + r < x0.min(x1)
            || self.x - r > x0.max(x1)
            || self.z + r < z0.min(z1)
            || self.z - r > z0.max(z1)
        {
            return false;
        }
        let local = |x: f32, z: f32| {
            let (dx, dz) = (x - self.x, z - self.z);
            (
                dx * self.tangent_x + dz * self.tangent_z,
                -dx * self.tangent_z + dz * self.tangent_x,
            )
        };
        let (a0, c0) = local(x0, z0);
        let (a1, c1) = local(x1, z1);
        let inside = |a: f32, c: f32| a.abs() <= self.half_len && c.abs() <= self.half_depth;
        if inside(a0, c0) || inside(a1, c1) {
            return false;
        }
        // Slab test in the box frame.
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (p, d, h) in [(a0, a1 - a0, self.half_len), (c0, c1 - c0, self.half_depth)] {
            if d.abs() < 1e-6 {
                if p.abs() > h {
                    return false;
                }
                continue;
            }
            let (mut ta, mut tb) = ((-h - p) / d, (h - p) / d);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 > t1 {
                return false;
            }
        }
        true
    }
}

/// Retail `pak43_88mm_atg_mp` `range/max` (m).
pub const PAK43_RANGE_MAX_M: f32 = 80.0;
/// Retail `pak43_88mm_atg_mp` `range/min` (m).
pub const PAK43_RANGE_MIN_M: f32 = 5.0;

/// Cached shot blockers of the map, rebuilt when the map or its destroyed props change.
#[derive(Debug, Clone, Default)]
pub(crate) struct ShotBlockCache {
    blockers: Vec<ShotBlocker>,
    fingerprint: Option<(usize, usize, usize)>,
}

/// Whether a wall piece's stem marks it shot-blocking (`1x3_sight_shot_blocking_*`).
fn wall_stem_blocks_shots(stem: &str) -> bool {
    stem.contains("shot_block")
}

impl SimWorld {
    fn shot_block_fingerprint(&self) -> (usize, usize, usize) {
        (
            std::sync::Arc::as_ptr(&self.map) as usize,
            self.map.placed_entities.len(),
            self.destroyed_props.len(),
        )
    }

    fn build_shot_blockers(&self) -> Vec<ShotBlocker> {
        let mut out = Vec::new();
        for ent in &self.map.placed_entities {
            if self.destroyed_props.contains(&ent.id) {
                continue;
            }
            let prop = match poz2_map::standing_solid_prop(&ent.ebp_name) {
                Some(p) if p.shot_blocking => Some(p),
                Some(_) => None,
                None => poz2_map::retail_wall_prop(&ent.ebp_name)
                    .filter(|w| wall_stem_blocks_shots(w.stem))
                    .map(|w| poz2_map::RetailSolidProp {
                        stem: w.stem,
                        half_x: w.half_len,
                        half_z: w.half_depth,
                        off_x: 0.0,
                        off_z: 0.0,
                        half_height: w.half_height,
                        tier: poz2_map::CrushTier::Uncrushable,
                        hp: 0.0,
                        shot_blocking: true,
                        sight_blocking: true,
                    }),
            };
            let Some(prop) = prop else { continue };
            let f = prop.footprint(ent);
            out.push(ShotBlocker {
                entity_id: ent.id,
                x: f.x,
                z: f.z,
                tangent_x: f.tangent_x,
                tangent_z: f.tangent_z,
                half_len: f.half_len,
                half_depth: f.half_depth,
            });
        }
        out
    }

    /// Rebuild the shot-blocker cache when the map or its destroyed props changed (once a
    /// tick, beside the hedgerow sight cache).
    pub(crate) fn refresh_shot_block_cache(&mut self) {
        let fp = self.shot_block_fingerprint();
        if self.m68_shot_blocks.fingerprint == Some(fp) {
            return;
        }
        let blockers = self.build_shot_blockers();
        self.m68_shot_blocks = ShotBlockCache {
            blockers,
            fingerprint: Some(fp),
        };
    }

    /// The intact shot-blocking props and wall pieces of the map.
    pub fn shot_blockers(&self) -> Vec<ShotBlocker> {
        if self.m68_shot_blocks.fingerprint == Some(self.shot_block_fingerprint()) {
            return self.m68_shot_blocks.blockers.clone();
        }
        self.build_shot_blockers()
    }

    /// BUG-267: whether an intact shot-blocking prop or wall piece
    /// (`movement_blocker_shot_block_only`, `movement_blocker_sight_shot_block`,
    /// `1x3_sight_shot_blocking_*`, ...) stands between `(x0, z0)` and `(x1, z1)`.
    pub fn shot_blocker_between(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        if self.m68_shot_blocks.fingerprint == Some(self.shot_block_fingerprint()) {
            return self
                .m68_shot_blocks
                .blockers
                .iter()
                .any(|b| b.crosses(x0, z0, x1, z1));
        }
        self.build_shot_blockers()
            .iter()
            .any(|b| b.crosses(x0, z0, x1, z1))
    }
}
