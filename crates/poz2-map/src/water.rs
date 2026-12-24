//! Flooded basins of a scenario's `H2OE` marks.
//!
//! Retail floods the heightfield's own vertex grid (1 m on every ranked map),
//! 4-connected, through vertices strictly under the mark's plane. A bank a few
//! centimetres over the plane holds the water back. The 2 m sheet then covers
//! only cells that touch that reached grid and sit at or below the plane plus a
//! small bank slack. Whiteball Express's pond (plane 10.70 m) stops at its
//! 10.725 m rim; the west bases behind it lie at 10.00 m and stay dry
//! (BUG-250, BUG-388). The nearest mark's height is not a water level for the
//! whole map.
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

use crate::{ScenarioMap, WaterMark};

/// Flood step. Fine enough that a stream bank stops the sheet within a cell.
const WATER_CELL_M: f32 = 2.0;
/// A cell is wet when the heightfield is at or below the mark plus this, and it
/// touches a heightfield vertex the mark's water reaches. The slack only widens
/// the sheet up the bank; it never decides which basin connects.
const WATER_SURFACE_SLACK_M: f32 = 0.12;
/// A mark standing on the bank still seeds the basin beside it, up to this far.
const WATER_SEED_SEARCH_M: f32 = 6.0;

/// BUG-444 (M79): water deeper than this wets a soldier's boots. Retail paints fords and
/// shallows `tp_water`, which the sim scores as Negative (red) cover.
pub const SHALLOW_WATER_MIN_DEPTH_M: f32 = 0.05;
/// BUG-445 (M79): water deeper than this is deep water. No infantry or vehicle wades it;
/// the nav grid closes it and the movement clamp refuses a step or push into it.
pub const DEEP_WATER_DEPTH_M: f32 = 0.7;

/// How deep the water at a spot is, for cover and passability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaterDepthClass {
    /// Dry ground, or a puddle under [`SHALLOW_WATER_MIN_DEPTH_M`].
    Dry,
    /// Over [`SHALLOW_WATER_MIN_DEPTH_M`] and up to [`DEEP_WATER_DEPTH_M`]: wadeable,
    /// Negative (red) cover.
    Shallow,
    /// Over [`DEEP_WATER_DEPTH_M`]: impassable.
    Deep,
}

/// Classify a water depth (m), `None` meaning dry ground.
pub fn classify_water_depth(depth: Option<f32>) -> WaterDepthClass {
    match depth {
        Some(d) if d > DEEP_WATER_DEPTH_M => WaterDepthClass::Deep,
        Some(d) if d > SHALLOW_WATER_MIN_DEPTH_M => WaterDepthClass::Shallow,
        _ => WaterDepthClass::Dry,
    }
}

/// Plane heights of one flooded grid. Shared so a mask can be asked once per nav cell
/// without copying the grid.
#[derive(Debug)]
struct MaskInner {
    nx: usize,
    nz: usize,
    half_x: f32,
    half_z: f32,
    /// Plane height of each flooded cell; `NaN` when dry.
    plane: Vec<f32>,
    wet: usize,
}

/// The flooded cells of a map's water basins on the 2 m grid over the playable rect.
#[derive(Clone, Debug)]
pub struct WaterMask {
    inner: std::sync::Arc<MaskInner>,
}

impl Default for WaterMask {
    fn default() -> Self {
        Self::from_parts(0, 0, 0.0, 0.0, Vec::new(), 0)
    }
}

impl WaterMask {
    fn from_parts(
        nx: usize,
        nz: usize,
        half_x: f32,
        half_z: f32,
        plane: Vec<f32>,
        wet: usize,
    ) -> Self {
        Self {
            inner: std::sync::Arc::new(MaskInner {
                nx,
                nz,
                half_x,
                half_z,
                plane,
                wet,
            }),
        }
    }
}

impl WaterMask {
    /// No basin floods anything.
    pub fn is_dry(&self) -> bool {
        self.inner.wet == 0
    }

    /// Flooded 2 m cells.
    pub fn wet_cell_count(&self) -> usize {
        self.inner.wet
    }

    fn index(&self, ix: usize, iz: usize) -> usize {
        iz * self.inner.nx + ix
    }

    fn cell_at(&self, x: f32, z: f32) -> Option<(usize, usize)> {
        if self.inner.nx == 0 || self.inner.nz == 0 {
            return None;
        }
        let ix = ((x + self.inner.half_x) / WATER_CELL_M).floor();
        let iz = ((z + self.inner.half_z) / WATER_CELL_M).floor();
        if !(ix >= 0.0 && iz >= 0.0 && ix < self.inner.nx as f32 && iz < self.inner.nz as f32) {
            return None;
        }
        Some((ix as usize, iz as usize))
    }

    /// The water plane over `(x, z)`, when that spot is inside a flooded basin.
    pub fn plane_at(&self, x: f32, z: f32) -> Option<f32> {
        let (ix, iz) = self.cell_at(x, z)?;
        let y = self.inner.plane[self.index(ix, iz)];
        y.is_finite().then_some(y)
    }

    /// Water depth (m) at `(x, z)`: the plane over it minus the ground. `None` on dry ground,
    /// including ground that merely sits below some other basin's plane.
    pub fn depth_at(&self, map: &ScenarioMap, x: f32, z: f32) -> Option<f32> {
        let y = self.plane_at(x, z)?;
        let h = map.heightfield.sample_world(x, z);
        h.is_finite().then(|| (y - h).max(0.0))
    }

    /// Flood every `H2OE` basin. Each mark floods only where it is the nearest mark, only
    /// where the ground is below that mark, and only cells that touch the heightfield
    /// vertices its water reaches.
    pub fn flood(map: &ScenarioMap) -> Self {
        let marks = map.water_marks();
        if marks.is_empty() {
            return Self::default();
        }
        let pw = map.info.playable_width;
        let ph = map.info.playable_height;
        if !(pw.is_finite() && ph.is_finite()) || pw < 4.0 || ph < 4.0 {
            return Self::default();
        }
        let half_x = pw * 0.5;
        let half_z = ph * 0.5;
        let nx = (pw / WATER_CELL_M).floor() as usize;
        let nz = (ph / WATER_CELL_M).floor() as usize;
        if nx < 2 || nz < 2 {
            return Self::default();
        }
        let reach: Vec<Option<VertexReach>> = marks
            .iter()
            .map(|mark| VertexReach::flood(map, mark))
            .collect();
        let center = |ix: usize, iz: usize| -> (f32, f32) {
            (
                -half_x + (ix as f32 + 0.5) * WATER_CELL_M,
                -half_z + (iz as f32 + 0.5) * WATER_CELL_M,
            )
        };
        let owner = |x: f32, z: f32| -> usize {
            let mut best = 0usize;
            let mut best_d = f32::MAX;
            for (i, mark) in marks.iter().enumerate() {
                let d = (mark.x - x) * (mark.x - x) + (mark.z - z) * (mark.z - z);
                if d < best_d {
                    best_d = d;
                    best = i;
                }
            }
            best
        };
        let wet = |mark_i: usize, ix: usize, iz: usize| -> bool {
            let (x, z) = center(ix, iz);
            if owner(x, z) != mark_i {
                return false;
            }
            let h = map.heightfield.sample_world(x, z);
            let half = WATER_CELL_M * 0.5;
            h.is_finite()
                && h <= marks[mark_i].y + WATER_SURFACE_SLACK_M
                && reach[mark_i]
                    .as_ref()
                    .is_some_and(|r| r.touches(x - half, z - half, x + half, z + half))
        };
        let mut plane = vec![f32::NAN; nx * nz];
        let mut wet_n = 0usize;
        // `reach` already decides which water connects over the full heightfield: a basin whose
        // mark lies outside the playable square (Redball Express's pier) or that joins its mark
        // only out there (Nordwind's harbour, Arnhem, Rostov) still floods every playable cell it
        // reaches, with no arbitrary cell cap (BUG-390).
        for (mi, mark) in marks.iter().enumerate() {
            if !mark.x.is_finite() || !mark.y.is_finite() || !mark.z.is_finite() {
                continue;
            }
            for iz in 0..nz {
                for ix in 0..nx {
                    if wet(mi, ix, iz) {
                        let idx = iz * nx + ix;
                        if !plane[idx].is_finite() {
                            wet_n += 1;
                        }
                        plane[idx] = mark.y;
                    }
                }
            }
        }
        Self::from_parts(nx, nz, half_x, half_z, plane, wet_n)
    }
}

/// Heightfield vertices one mark's water reaches: a 4-connected flood from the wet vertex
/// nearest the mark, through vertices strictly under the plane.
struct VertexReach {
    width: usize,
    height: usize,
    cell_size: f32,
    half_w: f32,
    half_h: f32,
    reached: Vec<bool>,
}

impl VertexReach {
    fn flood(map: &ScenarioMap, mark: &WaterMark) -> Option<Self> {
        let hf = &map.heightfield;
        let (w, h, cs) = (hf.width, hf.height, hf.cell_size);
        if w < 2 || h < 2 || !(cs.is_finite() && cs > 0.0) || hf.heights.len() < w * h {
            return None;
        }
        let half_w = (w - 1) as f32 * cs * 0.5;
        let half_h = (h - 1) as f32 * cs * 0.5;
        let under = |i: usize| hf.heights[i].is_finite() && hf.heights[i] < mark.y;
        let gx = (mark.x + half_w) / cs;
        let gz = (mark.z + half_h) / cs;
        let r = (WATER_SEED_SEARCH_M / cs).ceil() as i64;
        let (cx, cz) = (gx.round() as i64, gz.round() as i64);
        let mut seed: Option<(f32, usize)> = None;
        for z in (cz - r)..=(cz + r) {
            for x in (cx - r)..=(cx + r) {
                if x < 0 || z < 0 || x >= w as i64 || z >= h as i64 {
                    continue;
                }
                let i = z as usize * w + x as usize;
                let d2 = (x as f32 - gx).powi(2) + (z as f32 - gz).powi(2);
                if d2 * cs * cs <= WATER_SEED_SEARCH_M * WATER_SEED_SEARCH_M
                    && under(i)
                    && seed.is_none_or(|(bd, _)| d2 < bd)
                {
                    seed = Some((d2, i));
                }
            }
        }
        let (_, start) = seed?;
        let mut reached = vec![false; w * h];
        reached[start] = true;
        let mut queue = VecDeque::from([start]);
        while let Some(i) = queue.pop_front() {
            let (x, z) = (i % w, i / w);
            let mut visit = |j: usize| {
                if !reached[j] && under(j) {
                    reached[j] = true;
                    queue.push_back(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if z > 0 {
                visit(i - w);
            }
            if z + 1 < h {
                visit(i + w);
            }
        }
        Some(Self {
            width: w,
            height: h,
            cell_size: cs,
            half_w,
            half_h,
            reached,
        })
    }

    /// Any reached vertex lies in `[x0, x1] x [z0, z1]`. When the grid is coarser than the
    /// square, the vertex nearest its centre decides.
    fn touches(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        let to_grid = |v: f32, half: f32| (v + half) / self.cell_size;
        let (gx0, gx1) = (
            to_grid(x0, self.half_w).ceil(),
            to_grid(x1, self.half_w).floor(),
        );
        let (gz0, gz1) = (
            to_grid(z0, self.half_h).ceil(),
            to_grid(z1, self.half_h).floor(),
        );
        let max_x = (self.width - 1) as f32;
        let max_z = (self.height - 1) as f32;
        if gx0 <= gx1 && gz0 <= gz1 {
            if gx1 < 0.0 || gz1 < 0.0 || gx0 > max_x || gz0 > max_z {
                return false;
            }
            let (ax, bx) = (gx0.max(0.0) as usize, gx1.min(max_x) as usize);
            let (az, bz) = (gz0.max(0.0) as usize, gz1.min(max_z) as usize);
            return (az..=bz).any(|z| (ax..=bx).any(|x| self.reached[z * self.width + x]));
        }
        let cx = to_grid((x0 + x1) * 0.5, self.half_w).round();
        let cz = to_grid((z0 + z1) * 0.5, self.half_h).round();
        if !(cx >= 0.0 && cz >= 0.0 && cx <= max_x && cz <= max_z) {
            return false;
        }
        self.reached[cz as usize * self.width + cx as usize]
    }
}

fn mask_cache() -> &'static Mutex<HashMap<String, WaterMask>> {
    static TABLE: OnceLock<Mutex<HashMap<String, WaterMask>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn forget_mask(vfs_base: &str) {
    if vfs_base.is_empty() {
        return;
    }
    if let Ok(mut guard) = mask_cache().lock() {
        guard.remove(vfs_base);
    }
}

/// The flooded basins of `map`, cached by `vfs_base` so a winter map's ice grid can ask
/// once per cell. An empty base (hand-built test maps) is never cached: those maps share
/// no water and must not share a mask.
pub fn cached_mask(map: &ScenarioMap) -> WaterMask {
    if map.vfs_base.is_empty() {
        return WaterMask::flood(map);
    }
    if let Ok(guard) = mask_cache().lock()
        && let Some(mask) = guard.get(&map.vfs_base)
    {
        return mask.clone();
    }
    let mask = WaterMask::flood(map);
    if let Ok(mut guard) = mask_cache().lock() {
        guard
            .entry(map.vfs_base.clone())
            .or_insert_with(|| mask.clone());
    }
    mask
}

#[cfg(test)]
mod tests {
    use crate::{CoverGrid, Heightfield, ScenarioInfo, ScenarioMap, WaterMark};

    fn flat_map(
        name: &str,
        width: usize,
        height: usize,
        play_w: f32,
        play_h: f32,
        heights: Vec<f32>,
    ) -> ScenarioMap {
        let min_h = heights.iter().copied().fold(f32::INFINITY, f32::min);
        let max_h = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        ScenarioMap {
            vfs_base: name.into(),
            info: ScenarioInfo {
                scenario_name: name.into(),
                max_players: 2,
                playable_width: play_w,
                playable_height: play_h,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width,
                height,
                cell_size: 1.0,
                heights,
                min_height: min_h,
                max_height: max_h,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 0,
                height: 0,
                cells: Vec::new(),
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    /// A low plateau behind a rim sits under the pond's plane and used to count as flooded.
    #[test]
    fn a_rim_holds_the_basin_off_the_low_ground_behind_it() {
        let (vw, vh) = (65usize, 33usize);
        let mut heights = vec![0.0f32; vw * vh];
        for z in 0..vh {
            for x in 0..vw {
                let wx = -32.0 + x as f32;
                heights[z * vw + x] = if wx < -8.0 {
                    4.0
                } else if wx <= -4.0 {
                    12.0
                } else {
                    6.0
                };
            }
        }
        let map = flat_map("m73-synthetic-rim", vw, vh, 64.0, 32.0, heights);
        map.set_water_marks(vec![WaterMark {
            x: -20.0,
            y: 10.0,
            z: 0.0,
        }]);
        assert!(map.is_underwater(-20.0, 0.0, 0.3), "the pond itself");
        assert!(
            !map.is_underwater(16.0, 0.0, 0.25),
            "the far plateau is under the plane and cut off by the rim"
        );
        assert!(!map.is_underwater(-6.0, 0.0, 0.25), "the rim stays dry");
        let mask = map.water_mask();
        assert!(mask.wet_cell_count() > 0);
        assert!(
            mask.wet_cell_count() < 200,
            "the pond spilled: {}",
            mask.wet_cell_count()
        );
    }

    /// BUG-388 live: Whiteball's west bases sit under the pond's plane and stay dry.
    #[test]
    fn bug388_whiteball_bases_stay_dry_while_the_pond_holds_water() {
        let Some(dir) = poz2_vfs::discover_coh2_install(None).ok() else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let Ok(map) = ScenarioMap::load_from_vfs(&vfs, "8p_whiteball_express") else {
            return;
        };
        let marks = map.water_marks();
        assert_eq!(marks.len(), 1);
        let plane = marks[0].y;
        assert!((plane - 10.70).abs() < 0.02, "{plane}");
        let starts = map.starting_positions();
        assert_eq!(starts.len(), 8);
        let below = starts
            .iter()
            .filter(|&&(x, z)| map.heightfield.sample_world(x, z) < plane - 0.25)
            .count();
        assert!(below >= 4, "the west bases sit under the plane ({below})");
        for &(x, z) in &starts {
            assert!(
                !map.is_underwater(x, z, 0.2),
                "base at ({x:.0}, {z:.0}) is flooded"
            );
        }
        assert!(
            map.is_underwater(marks[0].x, marks[0].z, 0.2)
                || map.water_mask().plane_at(marks[0].x, marks[0].z).is_some(),
            "the pond keeps its water"
        );
        let wet = map.water_mask().wet_cell_count();
        assert!(
            wet > 0 && wet < 1000,
            "pond spilled or vanished: {wet} cells"
        );
    }
}
