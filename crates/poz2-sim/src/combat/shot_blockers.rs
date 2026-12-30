//! Props and wall pieces that stop direct fire.
//!
//! - BUG-267: shot-blocking props and wall pieces stop direct fire; the PaK 43
//!   (`ignore_shot_blocking`) fires straight through them ([`ignores_shot_blocking`]).
//! - Issue #162: so do the tall walls, wagons and thick bushes that are cover
//!   ([`poz2_map::retail_shot_blocker`]), and a squad that leans on a wall has it between
//!   itself and whoever is on the other side ([`ShotBlocker::closed`]).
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

/// How far (m) a wall piece reaches past its own ends against shots. Pieces laid end to end
/// leave up to 40 cm between their retail boxes (most of Port of Hamburg's 5 to 10 cm). Retail
/// aims man by man; here one line speaks for the whole squad, and one that met the joint let
/// all of it shoot through the wall. No soldier fits through 40 cm either.
const WALL_JOINT_REACH_M: f32 = 0.2;
/// A box this many times longer than thick is a wall with two sides, not a block with four.
const WALL_SHAPE: f32 = 2.0;
/// A line has to run this far (m) through a box to be stopped, when a man leans on it.
const LEAN_GRAZE_M: f32 = 1.0e-3;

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
    /// Nobody stands in the box: a squad whose middle lies in it leans on the nearest face,
    /// and what is beyond the box is on the other side for it.
    #[serde(default)]
    pub closed: bool,
}

impl ShotBlocker {
    /// Whether the segment `(x0, z0) -> (x1, z1)` passes through the box. A shooter or
    /// target standing inside the box itself is not blocked by it, unless it is `closed`:
    /// then he counts as standing at its nearest face.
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
        let (mut p0, mut p1) = (local(x0, z0), local(x1, z1));
        let mut leans = false;
        for p in [&mut p0, &mut p1] {
            if p.0.abs() <= self.half_len && p.1.abs() <= self.half_depth {
                if !self.closed {
                    return false;
                }
                *p = self.nearest_face(*p);
                leans = true;
            }
        }
        let ((a0, c0), (a1, c1)) = (p0, p1);
        // Slab test in the box frame.
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (p, d, h) in [(a0, a1 - a0, self.half_len), (c0, c1 - c0, self.half_depth)] {
            if d.abs() < 1e-6 {
                // Along the face he leans on is not through it.
                if p.abs() > h || leans && p.abs() >= h {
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
        !leans || (t1 - t0) * (a1 - a0).phypot(c1 - c0) > LEAN_GRAZE_M
    }

    /// Whether `(x, z)` lies in the box.
    fn holds(&self, x: f32, z: f32) -> bool {
        let (dx, dz) = (x - self.x, z - self.z);
        (dx * self.tangent_x + dz * self.tangent_z).abs() <= self.half_len
            && (dz * self.tangent_x - dx * self.tangent_z).abs() <= self.half_depth
    }

    /// The point of the box's rim nearest to `(along, across)` inside it. Of a wall only its
    /// two long faces count: the next piece stands at its ends.
    fn nearest_face(&self, (a, c): (f32, f32)) -> (f32, f32) {
        let (len, depth) = (self.half_len, self.half_depth);
        let to_end = if len >= WALL_SHAPE * depth {
            false
        } else {
            depth >= WALL_SHAPE * len || len - a.abs() < depth - c.abs()
        };
        if to_end {
            (self.half_len.copysign(a), c)
        } else {
            (a, self.half_depth.copysign(c))
        }
    }
}

/// Side (m) of a cell of the lookup grid.
const CELL_M: f32 = 16.0;

fn cell(v: f32) -> i32 {
    (v / CELL_M).floor() as i32
}

/// Blockers with a lookup grid over them.
#[derive(Debug, Clone, Default)]
pub(crate) struct BlockerGrid {
    blockers: Vec<ShotBlocker>,
    /// Blocker indices per cell, row by row from `origin`.
    cells: Vec<Vec<u32>>,
    origin: (i32, i32),
    size: (i32, i32),
}

impl BlockerGrid {
    pub(crate) fn new(blockers: Vec<ShotBlocker>) -> Self {
        if blockers.is_empty() {
            return Self::default();
        }
        let bounds = |b: &ShotBlocker| {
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
        }
    }

    pub(crate) fn blockers(&self) -> &[ShotBlocker] {
        &self.blockers
    }

    /// The blockers that may hold `(x, z)`.
    fn near(&self, x: f32, z: f32) -> impl Iterator<Item = &ShotBlocker> {
        let (cx, cz) = (cell(x) - self.origin.0, cell(z) - self.origin.1);
        let on = (0..self.size.0).contains(&cx) && (0..self.size.1).contains(&cz);
        let ids: &[u32] = if on {
            &self.cells[(cz * self.size.0 + cx) as usize]
        } else {
            &[]
        };
        ids.iter().map(|&i| &self.blockers[i as usize])
    }

    /// Whether a blocker `alive` accepts crosses the segment.
    pub(crate) fn blocks(
        &self,
        x0: f32,
        z0: f32,
        x1: f32,
        z1: f32,
        alive: impl Fn(&ShotBlocker) -> bool,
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

/// Retail `pak43_88mm_atg_mp` `range/max` (m).
pub const PAK43_RANGE_MAX_M: f32 = 80.0;
/// Retail `pak43_88mm_atg_mp` `range/min` (m).
pub const PAK43_RANGE_MIN_M: f32 = 5.0;

/// Cached shot blockers of the map, rebuilt when the map or its destroyed props change.
#[derive(Debug, Clone, Default)]
pub(crate) struct ShotBlockCache {
    grid: BlockerGrid,
    fingerprint: Option<(usize, usize, usize, usize)>,
}

impl SimWorld {
    fn shot_block_fingerprint(&self) -> (usize, usize, usize, usize) {
        (
            std::sync::Arc::as_ptr(&self.map) as usize,
            self.map.placed_entities.len(),
            self.world_buildings.len(),
            self.destroyed_props.len(),
        )
    }

    fn build_shot_blockers(&self) -> Vec<ShotBlocker> {
        let mut out = Vec::new();
        for ent in &self.map.placed_entities {
            if self.destroyed_props.contains(&ent.id) {
                continue;
            }
            let Some(b) = poz2_map::retail_shot_blocker(ent) else {
                continue;
            };
            let f = b.footprint;
            // Along the wall: its longer side.
            let joint = if b.wall { WALL_JOINT_REACH_M } else { 0.0 };
            let along_x = f.half_len >= f.half_depth;
            let mut piece = ShotBlocker {
                entity_id: ent.id,
                x: f.x,
                z: f.z,
                tangent_x: f.tangent_x,
                tangent_z: f.tangent_z,
                half_len: f.half_len + if along_x { joint } else { 0.0 },
                half_depth: f.half_depth + if along_x { 0.0 } else { joint },
                closed: b.closed,
            };
            // A ruin or a silo built into a house: the garrison, which shoots from the house's
            // middle, stands in it.
            piece.closed &= !self.world_buildings.iter().any(|h| piece.holds(h.x, h.z));
            out.push(piece);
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
        self.m68_shot_blocks = ShotBlockCache {
            grid: BlockerGrid::new(self.build_shot_blockers()),
            fingerprint: Some(fp),
        };
    }

    /// The intact shot-blocking props and wall pieces of the map.
    pub fn shot_blockers(&self) -> Vec<ShotBlocker> {
        if self.m68_shot_blocks.fingerprint == Some(self.shot_block_fingerprint()) {
            return self.m68_shot_blocks.grid.blockers().to_vec();
        }
        self.build_shot_blockers()
    }

    /// BUG-267: whether an intact shot-blocking prop or wall piece
    /// (`movement_blocker_shot_block_only`, `movement_blocker_sight_shot_block`,
    /// `1x3_sight_shot_blocking_*`, `concrete_l_04`, `fence_tall_01`, ...) stands between
    /// `(x0, z0)` and `(x1, z1)`.
    pub fn shot_blocker_between(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        match self.shot_block_grid() {
            Some(grid) => grid.blocks(x0, z0, x1, z1, |b| {
                !self.destroyed_props.contains(&b.entity_id)
            }),
            None => self
                .build_shot_blockers()
                .iter()
                .any(|b| b.crosses(x0, z0, x1, z1)),
        }
    }

    /// The cached blockers, when they are this map's. What fell since the last refresh, this
    /// very tick, is still among them.
    fn shot_block_grid(&self) -> Option<&BlockerGrid> {
        let (_, placed, houses, _) = self.m68_shot_blocks.fingerprint?;
        ((placed, houses) == (self.map.placed_entities.len(), self.world_buildings.len()))
            .then_some(&self.m68_shot_blocks.grid)
    }

    /// Whether a hedgerow or a shot-blocking prop or wall piece stops a flat shot from
    /// `(x, z)` at `target`: for guns that are no squad's main weapon (hull and coaxial
    /// machine guns, emplacements, base flak).
    pub fn direct_fire_line_blocked(&self, x: f32, z: f32, target: &Squad) -> bool {
        self.hedgerow_blocks_los(x, z, target.x, target.z) || {
            let to = self.side_of_wall(target);
            self.shot_blocker_between(x, z, to.0, to.1)
        }
    }

    /// Where `sq` stands against the shot blockers. A squad told to take cover at a wall can
    /// have its middle on the wall's own line while its men stand along one side of it; then
    /// the men say which side it is on. Everybody else stands at his middle.
    pub(crate) fn side_of_wall(&self, sq: &Squad) -> (f32, f32) {
        let middle = (sq.x, sq.z);
        if sq.role.is_vehicle()
            || sq.garrisoned_in.is_some()
            || sq.boarded_in.is_some()
            || !self.in_closed_shot_blocker(sq.x, sq.z)
        {
            return middle;
        }
        let men = Self::model_positions(sq);
        if men.is_empty() {
            return middle;
        }
        let n = men.len() as f32;
        let (x, z) = men.iter().fold((0.0, 0.0), |s, m| (s.0 + m.0, s.1 + m.1));
        (x / n, z / n)
    }

    /// Whether `(x, z)` lies in a standing shot blocker nobody can stand in.
    fn in_closed_shot_blocker(&self, x: f32, z: f32) -> bool {
        let inside = |b: &ShotBlocker| b.closed && b.holds(x, z);
        match self.shot_block_grid() {
            Some(grid) => grid
                .near(x, z)
                .any(|b| inside(b) && !self.destroyed_props.contains(&b.entity_id)),
            None => self.build_shot_blockers().iter().any(inside),
        }
    }
}
