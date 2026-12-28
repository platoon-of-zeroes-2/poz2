//! Soldiers stay out of tank hulls and wrecks.
//!
//! * **Hulls (BUG-473).** No soldier stands inside a tank hull: neither a battle wreck (its
//!   own retail `wrecked_*` simbox, not the Sherman's for every hull) nor a wreck the map
//!   places (its footprint in the compiled impassability grid). [`SimWorld::m84_clear_of_hulls`]
//!   moves a spot out to [`SOLDIER_HULL_CLEARANCE_M`] beyond the hull; formation slots,
//!   cover snaps and the soldiers of every halted squad go through it.
//! - BUG-640: men in cover at a tank wreck knelt inside its front plate. A wreck the map
//!   places got no hull at all unless the compiled grid blocks cells under it, which it
//!   does for one in three; and its cover line lay across the hull instead of along it, so
//!   the slots behind that line were inside the armour. Every wreck is now the turned box
//!   of its retail simbox, the map's own like a battle wreck.
//! - A collapsed house stays shut to every vehicle, tanks included (retail houses keep their
//!   place in the pathfinding when they die). Tanks used to drive over the rubble (BUG-643).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use poz2_map::ScenarioMap;
use crate::{dist_sq, *, SimWorld};
use crate::pathing::{segment_in_box, NavAgent, NavGrid};

// ---------------------------------------------------------------------------------------
// BUG-473: soldiers stay out of tank hulls
// ---------------------------------------------------------------------------------------

/// How far beyond a hull a soldier's centre stays (m): a crouching soldier's half width
/// plus a hand's breadth (sim choice).
pub const SOLDIER_HULL_CLEARANCE_M: f32 = 0.45;
/// A map wreck's footprint is the compiled grid's blocked cells; its true edge may lie up
/// to half a cell beyond them, so a soldier keeps this much more clear of those cells (m).
pub const MAP_HULL_CELL_SLACK_M: f32 = 0.5;
/// Farthest a soldier is moved to clear a hull (m).
const HULL_PUSH_MAX_M: f32 = 6.0;
/// Step of the search for a clear spot (m).
const HULL_PUSH_STEP_M: f32 = 0.15;

/// The hull of a vehicle wreck a soldier must stay out of.
#[derive(Debug, Clone, PartialEq)]
pub enum Hull {
    /// A battle wreck, or a wreck the map places (BUG-640, M87): an oriented box,
    /// `half_len` along `yaw`'s forward.
    Box {
        x: f32,
        z: f32,
        yaw: f32,
        half_len: f32,
        half_width: f32,
    },
    /// The blocked grid cells at a wreck the map places: their centres, each `half` (m)
    /// from its edge. Two in three map wrecks block no cell at all, so the box above is
    /// what keeps soldiers out of the hull; these cells are kept clear of besides.
    Cells {
        x: f32,
        z: f32,
        half: f32,
        cells: Vec<(f32, f32)>,
    },
}

impl Hull {
    pub(crate) fn centre(&self) -> (f32, f32) {
        match self {
            Hull::Box { x, z, .. } | Hull::Cells { x, z, .. } => (*x, *z),
        }
    }

    /// The corners of the hull, `clear` (m) out from it.
    pub(crate) fn corners(&self, clear: f32) -> [(f32, f32); 4] {
        match self {
            Hull::Box {
                x,
                z,
                yaw,
                half_len,
                half_width,
            } => {
                let (s, c) = yaw.psin_cos();
                let (a, b) = (half_len + clear, half_width + clear);
                [(a, b), (a, -b), (-a, -b), (-a, b)]
                    .map(|(a, b)| (x + s * a + c * b, z + c * a - s * b))
            }
            Hull::Cells { half, cells, .. } => {
                let r = half + MAP_HULL_CELL_SLACK_M + clear;
                let far = f32::INFINITY;
                let (x0, x1, z0, z1) = cells.iter().fold((far, -far, far, -far), |b, c| {
                    (b.0.min(c.0), b.1.max(c.0), b.2.min(c.1), b.3.max(c.1))
                });
                [
                    (x1 + r, z1 + r),
                    (x1 + r, z0 - r),
                    (x0 - r, z0 - r),
                    (x0 - r, z1 + r),
                ]
            }
        }
    }

    /// Whether the straight way `a → b` leads through this hull or within `clear` of it.
    pub(crate) fn hit_by(&self, a: (f32, f32), b: (f32, f32), clear: f32) -> bool {
        match self {
            Hull::Box {
                x,
                z,
                yaw,
                half_len,
                half_width,
            } => {
                let (s, c) = yaw.psin_cos();
                let local = |p: (f32, f32)| {
                    let (dx, dz) = (p.0 - x, p.1 - z);
                    (dx * s + dz * c, dx * c - dz * s)
                };
                let half = (half_len + clear, half_width + clear);
                segment_in_box(local(a), local(b), half)
            }
            Hull::Cells { half, cells, .. } => {
                let r = half + MAP_HULL_CELL_SLACK_M + clear;
                cells.iter().any(|&(cx, cz)| {
                    segment_in_box((a.0 - cx, a.1 - cz), (b.0 - cx, b.1 - cz), (r, r))
                })
            }
        }
    }

    /// Whether a soldier at `(px, pz)` stands in this hull or within `clear` of it.
    pub fn clips(&self, px: f32, pz: f32, clear: f32) -> bool {
        match self {
            Hull::Box {
                x,
                z,
                yaw,
                half_len,
                half_width,
            } => {
                let (dx, dz) = (px - x, pz - z);
                let (s, c) = yaw.psin_cos();
                let a = dx * s + dz * c;
                let b = dx * c - dz * s;
                a.abs() < half_len + clear && b.abs() < half_width + clear
            }
            Hull::Cells { half, cells, .. } => {
                let r = half + MAP_HULL_CELL_SLACK_M + clear;
                cells
                    .iter()
                    .any(|&(cx, cz)| (px - cx).abs() < r && (pz - cz).abs() < r)
            }
        }
    }
}

/// Half extents `(along the hull, across it)` of a battle wreck: its retail `wrecked_*`
/// simbox, the Sherman's for a hull the table does not know.
pub fn wreck_hull_half_extents(w: &TankWreck) -> (f32, f32) {
    let profile = crate::vehicles::vehicle_wrecks::wreck_profile(&w.retail_squad, &w.display_name);
    poz2_map::retail_vehicle_prop(profile.wreck_ebp)
        .map(|p| (p.half_len, p.half_width))
        .unwrap_or((
            crate::vehicles::vehicle_wrecks::WRECK_HULL_HALF_LEN_M,
            crate::vehicles::vehicle_wrecks::WRECK_HULL_HALF_WIDTH_M,
        ))
}

/// BUG-473: `(px, pz)`, or the nearest spot outside every hull in `hulls` (with
/// [`SOLDIER_HULL_CLEARANCE_M`]) that a soldier may stand on. The search starts straight
/// away from the hull's centre and widens round it.
pub(crate) fn clear_of(nav: &NavGrid, hulls: &[Hull], px: f32, pz: f32) -> (f32, f32) {
    clear_of_where(nav, hulls, (px, pz), |_| true)
}

/// [`clear_of`] among the spots where a soldier may `stand`.
pub(crate) fn clear_of_where(
    nav: &NavGrid,
    hulls: &[Hull],
    (px, pz): (f32, f32),
    stand: impl Fn((f32, f32)) -> bool,
) -> (f32, f32) {
    let clear = SOLDIER_HULL_CLEARANCE_M;
    let Some(hit) = hulls.iter().find(|h| h.clips(px, pz, clear)) else {
        return (px, pz);
    };
    let free = |(x, z): (f32, f32)| {
        !hulls.iter().any(|h| h.clips(x, z, clear))
            && !nav.is_blocked_world_for(x, z, NavAgent::Infantry)
            && stand((x, z))
    };
    nearest_free(hit, (px, pz), free)
        .or_else(|| crate::vehicles::tank_hulls::out_of_hulls(nav, hulls, (px, pz)))
        .unwrap_or((px, pz))
}

/// The nearest spot to `(px, pz)` that is `free`: straight away from the middle of `hull`
/// first, then farther and farther round to either side.
pub(crate) fn nearest_free(
    hull: &Hull,
    (px, pz): (f32, f32),
    free: impl Fn((f32, f32)) -> bool,
) -> Option<(f32, f32)> {
    let (hx, hz) = hull.centre();
    let away = if dist_sq(px, pz, hx, hz) > 1e-6 {
        (px - hx).patan2(pz - hz)
    } else {
        0.0
    };
    let steps = (HULL_PUSH_MAX_M / HULL_PUSH_STEP_M) as i32;
    for k in 1..=steps {
        let d = k as f32 * HULL_PUSH_STEP_M;
        for turn in [
            0.0f32,
            0.4,
            -0.4,
            0.8,
            -0.8,
            1.2,
            -1.2,
            1.6,
            -1.6,
            2.2,
            -2.2,
            std::f32::consts::PI,
        ] {
            let (s, c) = (away + turn).psin_cos();
            let at = (px + s * d, pz + c * d);
            if free(at) {
                return Some(at);
            }
        }
    }
    None
}

/// A map wreck or parked vehicle that gives cover, as BUG-473 needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapHullProp {
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    /// Heading of the hull (BUG-640): `half_len` lies along it.
    pub yaw: f32,
    pub half_len: f32,
    pub half_width: f32,
}

impl SimWorld {
    fn m84_scan_map_hull_props(&self) -> Vec<MapHullProp> {
        // BUG-677: the other large cover props (railway cars, fallen halls) are boxes too.
        let boxes = self
            .map
            .placed_entities
            .iter()
            .filter(|e| poz2_map::retail_vehicle_prop(&e.ebp_name).is_none())
            .filter(|e| self.nav.is_cover_solid(e.id))
            .filter_map(|e| Some((e.id, poz2_map::large_cover_footprint(e)?)))
            .map(|(entity_id, f)| MapHullProp {
                entity_id,
                x: f.x,
                z: f.z,
                yaw: f.tangent_x.patan2(f.tangent_z),
                half_len: f.half_len,
                half_width: f.half_depth,
            });
        self.map
            .map_vehicle_props()
            .into_iter()
            .filter(|p| p.cover_level > 0)
            .map(|p| MapHullProp {
                entity_id: p.entity_id,
                x: p.x,
                z: p.z,
                yaw: p.yaw,
                half_len: p.half_len,
                half_width: p.half_width,
            })
            .chain(boxes)
            .collect()
    }

    /// The map's cover-giving vehicle props (scanned once, then kept).
    pub(crate) fn m84_map_hull_props(&self) -> std::sync::Arc<Vec<MapHullProp>> {
        match &self.m84.map_hull_props {
            Some(p) => p.clone(),
            None => std::sync::Arc::new(self.m84_scan_map_hull_props()),
        }
    }

    /// BUG-473: hull `(half along, half across)` of battle wreck `wreck_id`.
    pub fn wreck_hull_extents(&self, wreck_id: u32) -> Option<(f32, f32)> {
        self.wrecks
            .iter()
            .find(|w| w.id == wreck_id)
            .map(wreck_hull_half_extents)
    }

    /// The hulls of the wrecks within `reach` (m) of `(x, z)`: battle wrecks, which the nav
    /// grid knows nothing of, and the ones the map places, most of which block no cell of
    /// it either (BUG-640, M87).
    pub(crate) fn m84_wreck_hulls_near(&self, x: f32, z: f32, reach: f32) -> Vec<Hull> {
        let mut out = self.m87_map_wreck_boxes_near(x, z, reach);
        out.extend(self.battle_wreck_boxes_near(x, z, reach));
        out
    }

    fn battle_wreck_boxes_near(
        &self,
        x: f32,
        z: f32,
        reach: f32,
    ) -> impl Iterator<Item = Hull> + '_ {
        self.wrecks
            .iter()
            .filter_map(move |w| {
                let (half_len, half_width) = wreck_hull_half_extents(w);
                let r = reach + half_len.phypot(half_width);
                (dist_sq(x, z, w.x, w.z) <= r * r).then_some(Hull::Box {
                    x: w.x,
                    z: w.z,
                    yaw: w.yaw,
                    half_len,
                    half_width,
                })
            })
    }

    /// BUG-473: every vehicle hull within `reach` (m) of `(x, z)`.
    pub fn m84_hulls_near(&self, x: f32, z: f32, reach: f32) -> Vec<Hull> {
        let mut out = self.m84_wreck_hulls_near(x, z, reach);
        let (gw, _) = self.nav.dims();
        let cell = (self.playable_width / gw.max(1) as f32).max(0.25);
        let props = self.m84_map_hull_props();
        for p in props.iter() {
            if self.destroyed_props.contains(&p.entity_id) {
                continue;
            }
            let span = p.half_len.phypot(p.half_width) + cell;
            let r = reach + span;
            if dist_sq(x, z, p.x, p.z) > r * r {
                continue;
            }
            let (c0, r0) = self.nav.cell_at(p.x - span, p.z - span);
            let (c1, r1) = self.nav.cell_at(p.x + span, p.z + span);
            let mut cells = Vec::new();
            for cz in r0..=r1 {
                for cx in c0..=c1 {
                    let (wx, wz) = self.nav.cell_center(cx, cz);
                    if dist_sq(wx, wz, p.x, p.z) <= span * span
                        && self.nav.is_blocked_world_for(wx, wz, NavAgent::Infantry)
                    {
                        cells.push((wx, wz));
                    }
                }
            }
            if !cells.is_empty() {
                out.push(Hull::Cells {
                    x: p.x,
                    z: p.z,
                    half: cell * 0.5,
                    cells,
                });
            }
        }
        out
    }

    /// BUG-473: [`clear_of`] on this world's ground.
    pub(crate) fn m84_clear_of(&self, hulls: &[Hull], px: f32, pz: f32) -> (f32, f32) {
        clear_of(&self.nav, hulls, px, pz)
    }

    /// BUG-473: [`Self::m84_clear_of`] against every hull near `(px, pz)`.
    pub fn m84_clear_of_hulls(&self, px: f32, pz: f32) -> (f32, f32) {
        let hulls = self.m84_hulls_near(px, pz, SOLDIER_HULL_CLEARANCE_M + 1.0);
        self.m84_clear_of(&hulls, px, pz)
    }

    /// BUG-473: formation slots moved out of hulls.
    pub(crate) fn m84_slots_clear_of_hulls(
        &self,
        x: f32,
        z: f32,
        mut slots: Vec<FormationSlot>,
    ) -> Vec<FormationSlot> {
        let reach = slots
            .iter()
            .map(|s| dist_sq(s.x, s.z, x, z).sqrt())
            .fold(0.0f32, f32::max)
            + 2.0;
        let hulls = self.m84_hulls_near(x, z, reach);
        if hulls.is_empty() {
            return slots;
        }
        let mut spots: Vec<_> = slots.iter().map(|s| (s.x, s.z)).collect();
        crate::vehicles::tank_hulls::spots_clear_of_hulls(&self.nav, &hulls, &mut spots);
        for (s, at) in slots.iter_mut().zip(spots) {
            (s.x, s.z) = at;
        }
        slots
    }

    /// BUG-473: the map's vehicle props, found on the first tick and kept.
    pub(crate) fn m84_know_map_hulls(&mut self) {
        if self.m84.map_hull_props.is_none() {
            self.m84.map_hull_props = Some(std::sync::Arc::new(self.m84_scan_map_hull_props()));
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-640: wreck hulls
// ---------------------------------------------------------------------------------------

/// Two men moved out of the same hull stay this far apart (m).
pub const MEN_APART_M: f32 = 0.7;
/// Farthest a man is moved out of a hull with nothing free beside it (m).
const FAR_PUSH_MAX_M: f32 = 16.0;

/// The cover of the map's vehicle props laid along their hulls.
///
/// A vehicle blueprint is long along its local z axis, the way it drives; walls and fences,
/// for which the cover lines are built, are long along x. Idempotent.
pub(crate) fn lay_vehicle_cover_along_hulls(map: &mut ScenarioMap) {
    let props = map.map_vehicle_props();
    if props.is_empty() {
        return;
    }
    let by_id: std::collections::BTreeMap<u32, _> =
        props.iter().map(|p| (p.entity_id, p)).collect();
    for o in &mut map.cover.objects {
        let Some(p) = by_id.get(&o.entity_id) else {
            continue;
        };
        let (s, c) = p.yaw.psin_cos();
        (o.tangent_x, o.tangent_z) = (s, c);
        (o.normal_x, o.normal_z) = (-c, s);
        (o.half_len, o.half_depth) = (p.half_len, p.half_width);
    }
}

/// The nearest open ground outside every hull, looked for all round and far out: what is
/// left for a man whose own side of the hull is shut.
pub(crate) fn out_of_hulls(
    nav: &NavGrid,
    hulls: &[Hull],
    (px, pz): (f32, f32),
) -> Option<(f32, f32)> {
    let clear = SOLDIER_HULL_CLEARANCE_M;
    (1..=(FAR_PUSH_MAX_M / 0.25) as i32)
        .flat_map(|k| (0..24).map(move |t| (k as f32 * 0.25, t as f32 * 0.2618)))
        .map(|(d, turn)| (px + d * turn.psin(), pz + d * turn.pcos()))
        .find(|&(x, z)| {
            !hulls.iter().any(|h| h.clips(x, z, clear))
                && !nav.is_blocked_world_for(x, z, NavAgent::Infantry)
        })
}

/// Move the places of a squad's men out of `hulls`, no two onto the same spot. `true` when
/// one was moved.
pub(crate) fn spots_clear_of_hulls(
    nav: &NavGrid,
    hulls: &[Hull],
    spots: &mut [(f32, f32)],
) -> bool {
    let clips = |p: (f32, f32)| {
        hulls
            .iter()
            .any(|h| h.clips(p.0, p.1, SOLDIER_HULL_CLEARANCE_M))
    };
    let mut settled: Vec<bool> = spots.iter().map(|&p| !clips(p)).collect();
    let mut moved = false;
    for i in 0..spots.len() {
        if settled[i] {
            continue;
        }
        let stand = |p: (f32, f32)| {
            spots
                .iter()
                .zip(&settled)
                .all(|(q, s)| !s || dist_sq(p.0, p.1, q.0, q.1) >= MEN_APART_M * MEN_APART_M)
        };
        spots[i] = crate::vehicles::tank_hulls::clear_of_where(nav, hulls, spots[i], stand);
        settled[i] = true;
        moved = true;
    }
    moved
}

impl SimWorld {
    /// The hulls of the wrecks and parked vehicles the map places within `reach` (m) of
    /// `(x, z)`, as they stand: turned, in their retail size.
    pub(crate) fn m87_map_wreck_boxes_near(&self, x: f32, z: f32, reach: f32) -> Vec<Hull> {
        self.m84_map_hull_props()
            .iter()
            .filter(|p| {
                let r = reach + p.half_len.phypot(p.half_width);
                dist_sq(x, z, p.x, p.z) <= r * r && !self.destroyed_props.contains(&p.entity_id)
            })
            .map(|p| Hull::Box {
                x: p.x,
                z: p.z,
                yaw: p.yaw,
                half_len: p.half_len,
                half_width: p.half_width,
            })
            .collect()
    }
}
