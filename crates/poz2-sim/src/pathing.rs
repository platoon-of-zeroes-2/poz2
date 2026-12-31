use poz2_map::portable_math::PortableMath;
use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap};

use poz2_map::{CoverObject, CrushTier, ScenarioMap};

use crate::vehicles::vehicle_drive::{HULL_SQUEEZE_M, Solid};

const CELL_OPEN: u8 = 0;
/// Light fence, hedge, or sandbag. Passable. Not a vault: retail CoH2 has no vault hop.
/// Infantry cross at a small extra cost. Wheeled vehicles prefer a gap. Tracked armor
/// crosses for free and crushes the obstacle when its crush class allows
/// (see [`NavGrid::crush_rank_world`]).
const CELL_LIGHT: u8 = 1;
const CELL_BLOCKED: u8 = 2;

/// `crush` value of a cell no destructible prop covers.
const CRUSH_NONE: u8 = 0;

/// Who is asking for a path. Costs and, for crushable props, passability differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavAgent {
    Infantry,
    /// Infantry of a player with Auto-Vault on (Milestone 60): plans across the wall
    /// pieces retail lets a soldier hop (`vaultable_ext`), at [`VAULT_CROSSING_COST`] each.
    /// It stands and walks like [`NavAgent::Infantry`] everywhere else.
    InfantryVaulting,
    /// Cars, trucks, and wheeled rocket launchers (`crush_light`). They route around fences
    /// and cannot pass walls.
    Wheeled,
    /// Medium tanks and assault guns (`crush_medium`): Panzer IV, T-34, Sherman, StuG.
    /// They crush light and medium props; hedgerows and heavier walls stop them.
    Tracked,
    /// Half-tracks, carriers and light tanks with `crush_light` (M5, SdKfz 251, Stuart, Luchs).
    LightTracked,
    /// Heavy tanks (`crush_heavy`): Panther, Tiger, Churchill, IS-2, KV-1. They drive
    /// straight through hedgerows and crush them open.
    HeavyTracked,
}

impl NavAgent {
    /// Retail crush class of a vehicle agent; `None` for infantry.
    pub fn crush_tier(self) -> Option<CrushTier> {
        match self {
            NavAgent::Infantry | NavAgent::InfantryVaulting => None,
            NavAgent::Wheeled | NavAgent::LightTracked => Some(CrushTier::Light),
            NavAgent::Tracked => Some(CrushTier::Medium),
            NavAgent::HeavyTracked => Some(CrushTier::Heavy),
        }
    }

    /// A soldier on foot (with or without Auto-Vault).
    pub fn is_infantry(self) -> bool {
        matches!(self, NavAgent::Infantry | NavAgent::InfantryVaulting)
    }

    /// Tracked vehicle agent for a crush class.
    pub fn tracked_for(tier: CrushTier) -> Self {
        match tier {
            CrushTier::Light => NavAgent::LightTracked,
            CrushTier::Medium => NavAgent::Tracked,
            CrushTier::Heavy | CrushTier::Uncrushable => NavAgent::HeavyTracked,
        }
    }
}

impl From<bool> for NavAgent {
    /// `true` is a vehicle. Callers that only know "vehicle or not" get tracked costs,
    /// which still refuse buildings, cliffs, and water.
    fn from(is_vehicle: bool) -> Self {
        if is_vehicle {
            Self::Tracked
        } else {
            Self::Infantry
        }
    }
}

/// Clearance a soldier keeps from a wall piece's box (m). The band this leaves round the
/// thinnest fence is wider than the longest step a running squad takes in one tick, so a
/// point test each tick never lets anyone through.
pub const FOOT_WALL_PAD_M: f32 = 0.4;
/// Extra A* cost of hopping one vaultable wall piece with Auto-Vault on (a straight cell
/// costs 10): a squad walks up to about 10 m round a fence before it climbs it.
pub const VAULT_CROSSING_COST: u32 = 50;

/// Fewer connected cells than this are a pocket ([`NavGrid::foot_pocket_exit`]).
const FOOT_POCKET_CELLS: usize = 32;
/// The eight A* steps `(dx, dz, cost)`. Bit `k` of a cell's foot-edge mask is step `k`;
/// the first four are the flood fill's neighbours.
const NAV_DIRS: [(isize, isize, u32); 8] = [
    (1, 0, 10),
    (-1, 0, 10),
    (0, 1, 10),
    (0, -1, 10),
    (1, 1, 14),
    (1, -1, 14),
    (-1, 1, 14),
    (-1, -1, 14),
];

/// The middles of two base structures nobody fits between ([`NavGrid::set_foot_gaps`]).
pub(crate) type FootGap = ((f32, f32), (f32, f32));

/// The segments `a → b` and `c → d` cross or touch.
fn segments_cross(a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)) -> bool {
    let side = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    side(a, b, c) * side(a, b, d) <= 0.0 && side(c, d, a) * side(c, d, b) <= 0.0
}

/// Index into [`NAV_DIRS`] of the step `(dx, dz)`.
fn nav_dir_index(dx: isize, dz: isize) -> usize {
    NAV_DIRS
        .iter()
        .position(|&(x, z, _)| x == dx && z == dz)
        .unwrap_or(0)
}

/// Barbed wire of any kind: strung on fence posts, coiled, or on trench stakes. Nobody vaults
/// it. Retail gives two of its farm fences (`barbedwire_fence_l_01`, `_s_01`) a `vaultable_ext`
/// all the same, so squads hopped some wire and walked round the rest that looks just like it.
pub fn is_barbed_wire(ebp_name: &str) -> bool {
    let stem = poz2_map::walls::prop_stem(ebp_name);
    ["barbedwire", "barbed_wire", "spindle_wire"].iter().any(|w| stem.contains(w))
}

/// A retail wall piece on the map (Milestone 60, BUG-165): a fence, wall, gate or post
/// that stops a soldier on foot ([`poz2_map::retail_wall_prop`]). An oriented box.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FootWall {
    /// The placed entity ([`poz2_map::PlacedEntity::id`]).
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    /// Unit vector along the piece.
    pub tangent_x: f32,
    pub tangent_z: f32,
    pub half_len: f32,
    pub half_depth: f32,
    /// Retail `vaultable_ext`: a soldier can hop it.
    pub vaultable: bool,
    /// The piece is also a cover prop, so it goes when that prop is crushed or blasted.
    pub breakable: bool,
}

impl FootWall {
    /// `(along, across)` of a world point in the piece's own frame.
    pub fn local(&self, wx: f32, wz: f32) -> (f32, f32) {
        let (dx, dz) = (wx - self.x, wz - self.z);
        (
            dx * self.tangent_x + dz * self.tangent_z,
            -dx * self.tangent_z + dz * self.tangent_x,
        )
    }

    /// World point of `(along, across)`.
    pub fn world(&self, along: f32, across: f32) -> (f32, f32) {
        (
            self.x + self.tangent_x * along - self.tangent_z * across,
            self.z + self.tangent_z * along + self.tangent_x * across,
        )
    }

    /// The point lies in the box grown by `pad` on every side.
    pub fn contains(&self, wx: f32, wz: f32, pad: f32) -> bool {
        let (a, c) = self.local(wx, wz);
        a.abs() <= self.half_len + pad && c.abs() <= self.half_depth + pad
    }

    /// The segment `a → b` touches the box grown by `pad` (slab test in the box frame).
    pub fn segment_hits(&self, a: (f32, f32), b: (f32, f32), pad: f32) -> bool {
        let half = (self.half_len + pad, self.half_depth + pad);
        segment_in_box(self.local(a.0, a.1), self.local(b.0, b.1), half)
    }
}

/// The segment `a → b` touches the box of these half extents round the origin (slab test).
pub(crate) fn segment_in_box(a: (f32, f32), b: (f32, f32), half: (f32, f32)) -> bool {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, d, half) in [(a.0, b.0 - a.0, half.0), (a.1, b.1 - a.1, half.1)] {
        if d.abs() < 1e-6 {
            if p.abs() > half {
                return false;
            }
            continue;
        }
        let (mut lo, mut hi) = ((-half - p) / d, (half - p) / d);
        if lo > hi {
            std::mem::swap(&mut lo, &mut hi);
        }
        t0 = t0.max(lo);
        t1 = t1.min(hi);
        if t0 > t1 {
            return false;
        }
    }
    true
}

/// A retail solid map prop standing on the map (Milestone 64c, BUG-219): a movement
/// blocker, barbed wire, grove, boulder, ruin or other prop whose retail `impass_ext`
/// closes the ground under its simbox ([`poz2_map::retail_solid_prop`]). An upright
/// oriented box. Soldiers never enter it; a vehicle is stopped by it when its crush class
/// is below [`Self::tier`], and flattens it otherwise.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NavSolid {
    /// The placed entity ([`poz2_map::PlacedEntity::id`]).
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    /// Unit vector along the box's `half_len` axis.
    pub tangent_x: f32,
    pub tangent_z: f32,
    pub half_len: f32,
    pub half_depth: f32,
    /// Lightest vehicle class that drives through it; `Uncrushable` stops every vehicle.
    pub tier: CrushTier,
    /// Hitpoints a blast must take off before the prop is gone; `0` = no blast removes it.
    pub hp: f32,
}

impl NavSolid {
    fn wall(&self) -> FootWall {
        FootWall {
            entity_id: self.entity_id,
            x: self.x,
            z: self.z,
            tangent_x: self.tangent_x,
            tangent_z: self.tangent_z,
            half_len: self.half_len,
            half_depth: self.half_depth,
            vaultable: false,
            breakable: false,
        }
    }

    /// The point lies in the box grown by `pad` on every side.
    pub fn contains(&self, wx: f32, wz: f32, pad: f32) -> bool {
        self.wall().contains(wx, wz, pad)
    }

    /// Distance from a point to the box (0 inside it).
    pub fn distance(&self, wx: f32, wz: f32) -> f32 {
        let (a, c) = self.wall().local(wx, wz);
        let (da, dc) = (
            (a.abs() - self.half_len).max(0.0),
            (c.abs() - self.half_depth).max(0.0),
        );
        (da * da + dc * dc).sqrt()
    }
}

/// Edge of a retail passability cell (m): the lattice a solid prop's box is sampled on.
const RETAIL_IMPASS_CELL_M: f32 = 1.0;
/// How close a hull's centre comes to a solid prop's box before it flattens the prop (m).
pub const SOLID_CRUSH_CONTACT_M: f32 = 1.6;

/// Deterministic 2 m-cell A* grid from the scenario impassability mask and placed objects.
/// Solid buildings, cliffs, water, and map-impassable cells are blocked. Destructible
/// fences and hedges are light obstacles with a clearance penalty beside solid corners
/// so squads and tanks bow around them instead of scraping the wall.
///
/// Each light cell also records the heaviest retail crush tier stamped on it
/// ([`CoverObject::crush_tier`]) and whether a hedgerow covers it: hedgerows stop
/// infantry, and a vehicle only crosses props its crush class crushes. Open-water holes
/// in broken ice block everything until they refreeze.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct NavGrid {
    width: usize,
    height: usize,
    playable_w: f32,
    playable_h: f32,
    cells: Vec<u8>,
    /// `CrushTier::rank() + 1` of the heaviest destructible prop on the cell; 0 = none.
    crush: Vec<u8>,
    /// A hedgerow covers the cell: infantry cannot cross.
    hedge: Vec<bool>,
    /// Open water in broken ice: nothing crosses.
    holes: Vec<bool>,
    /// Milestone 29: cells inside a vehicle-padded footprint (map house, base structure,
    /// rubble, capture flag) that a vehicle's hull cannot actually occupy. Vehicle A* pays
    /// [`VEHICLE_CLEARANCE_COST`] per cell and pulled lines avoid them, so routes swing
    /// round gaps a hull does not fit through. Empty until the sim sets it.
    veh_clear: Vec<bool>,
    /// Milestone 62 (BUG-181): cells whose centre lies inside the ring a capture flag keeps
    /// a squad on foot out of (pole plus the squad's structure clearance). Foot A* pays
    /// [`FOOT_CLEARANCE_COST`] per cell and pulled lines avoid them, so a walk does not
    /// thread the sliver between a flag and a fence end that the mover then refuses.
    /// Empty until the sim sets it.
    #[serde(default)]
    foot_clear: Vec<bool>,
    /// Milestone 56 (BUG-118): cells inside a map house footprint. Parallel to `cells` so a
    /// destroyed house can open again without unstamping map cover. Empty on old saves
    /// until the sim bakes it; a short vec reads as open.
    #[serde(default)]
    house: Vec<bool>,
    /// Milestone 60 (BUG-165): the standing retail wall pieces. A soldier never stands in
    /// one's padded box ([`FOOT_WALL_PAD_M`]) and A* never steps across one on foot.
    #[serde(default)]
    foot_walls: Vec<FootWall>,
    /// Per cell, where its wall indices start in `foot_cell_items` (`cells + 1` entries);
    /// empty when the map has no wall piece.
    #[serde(default)]
    foot_cell_start: Vec<u32>,
    #[serde(default)]
    foot_cell_items: Vec<u32>,
    /// Per cell, the [`NAV_DIRS`] steps a wall piece crosses (bit `k` = step `k`).
    #[serde(default)]
    foot_edges: Vec<u8>,
    /// The same for the pieces no soldier can hop.
    #[serde(default)]
    foot_edges_hard: Vec<u8>,
    /// Milestone 85 (BUG-495): bits of the [`NAV_DIRS`] steps out of each cell that lead
    /// between two base structures standing too near each other for a man to pass. Empty
    /// without such a pair.
    #[serde(default)]
    foot_shut: Vec<u8>,
    /// Milestone 85 (BUG-594): the same for the steps on which a hull has no room between
    /// base structures and houses, or beside one ([`Self::set_hull_room`]).
    #[serde(default)]
    hull_shut: Vec<u8>,
    /// ... and the cells with no room for one anywhere.
    #[serde(default)]
    hull_closed: Vec<bool>,
    /// Milestone 85 (BUG-497): per cell, 1 + the index in `pocket_exits` of the way out of a
    /// pocket between base structures ([`Self::set_foot_pockets`]), 0 elsewhere; empty
    /// without a pocket. Closed ground for everyone on foot.
    #[serde(default)]
    foot_pocket: Vec<u16>,
    #[serde(default)]
    pocket_exits: Vec<(f32, f32)>,
    /// Milestone 62 (BUG-180): cells of a footbridge deck opened over water
    /// ([`Self::lay_bridge_deck`]). Soldiers cross them; nothing on wheels or tracks does.
    /// Empty until a map has one; a short vec reads as open to everyone.
    #[serde(default)]
    foot_only: Vec<bool>,
    /// Milestone 64c (BUG-219): the standing retail solid props. Each also has a piece in
    /// `foot_walls`, which is what holds a soldier out of its exact box.
    #[serde(default)]
    solids: Vec<NavSolid>,
    /// BUG-685: the finished barbed wire somebody built ([`Self::set_built_wire`]). Each
    /// piece is in `foot_walls` too. No soldier of either side crosses it; what a vehicle does
    /// with it is the crush rules' business, not this grid's.
    #[serde(default)]
    built_wire: Vec<FootWall>,
    /// BUG-677: the solids that are cover props too ([`poz2_map::large_cover_prop`]). Their
    /// hitpoints are the cover object's: the box goes when that breaks.
    #[serde(default)]
    cover_solids: std::collections::BTreeSet<u32>,
    /// Per cell, `CrushTier::rank() + 1` of the heaviest standing solid prop that closes a
    /// retail passability cell under this one's centre, or whose box centre lies in it; 0 =
    /// none. A vehicle whose crush class is below it cannot enter. Empty while the map has no solid prop.
    #[serde(default)]
    solid_tier: Vec<u8>,
    /// Per cell, the same for the solid props whose padded box holds the whole cell: no
    /// soldier can stand anywhere in it. Empty while the map has no solid prop.
    #[serde(default)]
    solid_core: Vec<u8>,
    /// Milestone 70 (BUG-291): per cell, `CrushTier::rank() + 1` of the heaviest wreck or
    /// built defense standing on it; 0 = none. A vehicle below that class plans round it at
    /// almost any price ([`VEHICLE_BAR_COST`]). Empty while nothing bars a vehicle.
    #[serde(default)]
    veh_bar: Vec<u8>,
    /// The same for the ring of cells a stopped hull is held out of beside it: passable, at
    /// [`VEHICLE_CLEARANCE_COST`].
    #[serde(default)]
    veh_bar_ring: Vec<u8>,
}

/// Extra A* cost of a vehicle-clearance cell (a straight cell costs 10).
pub const VEHICLE_CLEARANCE_COST: u32 = 120;
/// Extra A* cost of a cell under a wreck or built defense the vehicle cannot crush: a
/// vehicle drives 300 m round before it plans through one (it would be held outside).
pub const VEHICLE_BAR_COST: u32 = 1500;
/// Extra A* cost of a foot-clearance cell (a straight cell costs 10): a squad walks about
/// 12 m round a capture flag's keep-out ring before it plans through it.
pub const FOOT_CLEARANCE_COST: u32 = 60;

/// How far past a bridge's end its bank may lie for the deck to open
/// ([`NavGrid::lay_bridge_deck`], m).
pub const BRIDGE_BANK_REACH_M: f32 = 6.0;

/// How far (in cells) from an unreachable goal the planner looks for a reachable stand-in.
pub const UNREACHABLE_GOAL_SNAP_CELLS: isize = 8;
/// Ground at least this large (nav cells) is no yard between buildings: a US Forces base has
/// about 230 within its ring.
const DRIVE_OFF_CELLS: usize = 500;
/// Ground this small (nav cells) that a squad on foot cannot walk out of is a pocket.
pub const POCKET_CELLS: usize = 16;
/// How far (nav cells) it may climb out of one.
pub const POCKET_HOP_CELLS: isize = 3;
/// How far (nav cells) it walks out of one in a straight line.
const POCKET_WALK_CELLS: isize = 6;
/// A step leads away from a building when it gains so much (m) on it.
const LEADS_AWAY_M: f32 = 0.1;
/// Cells one A* search may expand before it stops (per round, Milestone 49).
pub const ASTAR_NODE_BUDGET: usize = 22_000;
/// Milestone 49 (BUG-027): further budgeted rounds a search that ran out of nodes may run
/// from its best-progress cell toward a reachable goal.
pub const ASTAR_CONTINUATION_ROUNDS: usize = 6;

/// What a cell with a corner diagonally beside it costs a hull more: less than one beside a wall,
/// so that a lane that is just wide enough is still a way.
const CORNER_COST: u32 = 8;
/// How often [`NavGrid::taut`] goes over a route.
const TAUT_ROUNDS: usize = 3;
/// It cuts a corner this share of the shorter leg before it, the most there is room for ...
const CORNER_CUTS: [f32; 5] = [1.0, 0.7, 0.45, 0.25, 0.12];
/// ... and leaves one it could cut by less than this (m).
const LEAST_CUT_M: f32 = 1.0;

#[cfg(test)]
thread_local! {
    static SEARCHES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A* searches this thread has run ([`crate::movement::path_bench`]).
#[cfg(test)]
pub(crate) fn searches() -> u32 {
    SEARCHES.with(std::cell::Cell::get)
}

/// Outcome of one budgeted A* search ([`NavGrid::astar_cells`]).
enum AstarRun {
    /// Cells from the start to the goal.
    Found(Vec<(usize, usize)>),
    /// Out of budget: cells from the start to the expanded cell nearest the goal.
    Exhausted(Vec<(usize, usize)>),
    /// The open list emptied: no route from the start.
    Unreachable,
}

/// The cells reachable from one start point ([`NavGrid::reach_from`]).
#[derive(Debug, Clone)]
pub struct NavReach {
    width: usize,
    height: usize,
    playable_w: f32,
    playable_h: f32,
    mask: Vec<bool>,
    /// The cells of `mask`, ascending, that lie in a fence: no step leads into them, but a
    /// man standing in the next cell can walk up to the fence.
    fenced: Vec<usize>,
}

impl NavReach {
    /// A route can end in cell `idx`.
    fn walkable(&self, idx: usize) -> bool {
        self.mask[idx] && self.fenced.binary_search(&idx).is_err()
    }

    /// True when the cell under `(wx, wz)` is connected to the start point.
    pub fn contains(&self, wx: f32, wz: f32) -> bool {
        let fx = (wx + self.playable_w * 0.5) / self.playable_w * self.width as f32;
        let fz = (wz + self.playable_h * 0.5) / self.playable_h * self.height as f32;
        if fx < 0.0 || fz < 0.0 || fx >= self.width as f32 || fz >= self.height as f32 {
            return false;
        }
        self.mask[fz as usize * self.width + fx as usize]
    }
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct OpenNode {
    f_score: u32,
    idx: usize,
}

impl Ord for OpenNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f_score
            .cmp(&self.f_score)
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

impl PartialOrd for OpenNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Reach extension for re-stamping around a removed prop (longest prop half-length + a cell).
const RESTAMP_MARGIN_M: f32 = 8.0;
/// How far short of each end a thin cover piece is stamped on the grid (m).
const STAMP_END_INSET_M: f32 = 0.5;

impl NavGrid {
    pub fn from_map(map: &ScenarioMap) -> Self {
        let pw = map.info.playable_width.max(32.0);
        let ph = map.info.playable_height.max(32.0);
        let width = (pw.round() as usize / 2).clamp(32, 256);
        let height = (ph.round() as usize / 2).clamp(32, 256);
        let mut cells = vec![CELL_OPEN; width * height];

        if let Some(ref im) = map.impass {
            for z in 0..height {
                let wz = -ph * 0.5 + (z as f32 + 0.5) / height as f32 * ph;
                for x in 0..width {
                    let wx = -pw * 0.5 + (x as f32 + 0.5) / width as f32 * pw;
                    if !im.is_passable_world(wx, wz, pw, ph) {
                        cells[z * width + x] = CELL_BLOCKED;
                    }
                }
            }
        }

        // Milestone 79 (BUG-445): deep water (over `DEEP_WATER_DEPTH_M`) is closed to every
        // agent, whatever the scenario's passability map says. A winter map's basins freeze
        // and stay open (`ice.rs` makes them breakable ice); bridges are laid over the
        // closed water below.
        if !map.is_winter_climate() {
            let mask = map.water_mask();
            if !mask.is_dry() {
                for z in 0..height {
                    let wz = -ph * 0.5 + (z as f32 + 0.5) / height as f32 * ph;
                    for x in 0..width {
                        let wx = -pw * 0.5 + (x as f32 + 0.5) / width as f32 * pw;
                        // A bank cell with any deep quarter is closed: nobody stands
                        // even partly in deep water.
                        let (qx, qz) = (pw / width as f32 * 0.25, ph / height as f32 * 0.25);
                        let deep = [(0.0, 0.0), (-qx, -qz), (qx, -qz), (-qx, qz), (qx, qz)]
                            .into_iter()
                            .any(|(dx, dz)| {
                                poz2_map::classify_water_depth(
                                    mask.depth_at(map, wx + dx, wz + dz),
                                ) == poz2_map::WaterDepthClass::Deep
                            });
                        if deep {
                            cells[z * width + x] = CELL_BLOCKED;
                        }
                    }
                }
            }
        }

        // #33: ground wholly past the painted frame is closed. Squads arriving over it and
        // crews leaving over it are walked by hand (`battlefield_arrivals`, `fleeing_crew`).
        if let Some(frame) = map.playable_frame() {
            let (cw, ch) = (pw / width as f32, ph / height as f32);
            for z in 0..height {
                let north = -ph * 0.5 + z as f32 * ch;
                for x in 0..width {
                    let west = -pw * 0.5 + x as f32 * cw;
                    if west >= frame.max_x
                        || west + cw <= frame.min_x
                        || north >= frame.max_z
                        || north + ch <= frame.min_z
                    {
                        cells[z * width + x] = CELL_BLOCKED;
                    }
                }
            }
        }

        let n = width * height;
        let mut nav = Self {
            width,
            height,
            playable_w: pw,
            playable_h: ph,
            cells,
            crush: vec![CRUSH_NONE; n],
            hedge: vec![false; n],
            holes: vec![false; n],
            veh_clear: Vec::new(),
            foot_clear: Vec::new(),
            house: vec![false; n],
            foot_walls: Vec::new(),
            foot_cell_start: Vec::new(),
            foot_cell_items: Vec::new(),
            foot_edges: Vec::new(),
            foot_edges_hard: Vec::new(),
            foot_shut: Vec::new(),
            hull_shut: Vec::new(),
            hull_closed: Vec::new(),
            foot_pocket: Vec::new(),
            pocket_exits: Vec::new(),
            foot_only: Vec::new(),
            solids: Vec::new(),
            built_wire: Vec::new(),
            cover_solids: std::collections::BTreeSet::new(),
            solid_tier: Vec::new(),
            solid_core: Vec::new(),
            veh_bar: Vec::new(),
            veh_bar_ring: Vec::new(),
        };

        // Milestone 62 (BUG-180): a bridge that joins two walkable banks carries its deck
        // over the water the scenario's own passability map leaves blocked under it.
        for b in crate::construction::bridges::gather_map_bridges(&map.placed_entities) {
            nav.lay_bridge_deck(
                b.x,
                b.z,
                b.yaw,
                b.half_len,
                b.half_width,
                crate::construction::bridges::is_foot_bridge(&b.ebp),
            );
        }

        // Fences and hedges are light cells: a vehicle crosses what it crushes. Solid
        // buildings block.
        // Milestone 80 (BUG-460): a dense tree clump is a solid prop, stood up below.
        let clump_ids: std::collections::BTreeSet<u32> = map
            .placed_entities
            .iter()
            .filter(|e| poz2_map::is_dense_tree_clump(&e.ebp_name))
            .map(|e| e.id)
            .collect();
        for obj in &map.cover.objects {
            if !clump_ids.contains(&obj.entity_id) {
                nav.stamp_object(obj, None);
            }
        }

        // Milestone 60 (BUG-165): every retail wall piece stops a soldier on foot.
        let cover_ids: std::collections::BTreeSet<u32> =
            map.cover.objects.iter().map(|o| o.entity_id).collect();
        // Issue #133: a pipe or a container is a wall piece in name and no cover. It stands
        // below with the solid props, which stop vehicles and break.
        let solid_wall = |ent: &poz2_map::PlacedEntity| {
            !cover_ids.contains(&ent.id) && poz2_map::standing_solid_prop(&ent.ebp_name).is_some()
        };
        for ent in &map.placed_entities {
            let Some(prop) = poz2_map::retail_wall_prop(&ent.ebp_name) else {
                continue;
            };
            if solid_wall(ent) {
                continue;
            }
            let tlen = (ent.basis_x[0].powi(2) + ent.basis_x[2].powi(2)).sqrt();
            let zlen = (ent.basis_z[0].powi(2) + ent.basis_z[2].powi(2)).sqrt();
            let (tx, tz) = if tlen > 0.01 {
                (ent.basis_x[0] / tlen, ent.basis_x[2] / tlen)
            } else {
                (1.0, 0.0)
            };
            let sx = if tlen > 0.01 { tlen } else { 1.0 };
            let sz = if zlen > 0.01 { zlen } else { 1.0 };
            nav.foot_walls.push(FootWall {
                entity_id: ent.id,
                x: ent.pos[0],
                z: ent.pos[2],
                tangent_x: tx,
                tangent_z: tz,
                half_len: prop.half_len * sx,
                half_depth: prop.half_depth * sz,
                vaultable: prop.vaultable && !is_barbed_wire(&ent.ebp_name),
                breakable: cover_ids.contains(&ent.id),
            });
        }

        // Milestone 64c (BUG-219): every other prop retail closes the ground under. Cover
        // props and bridges keep their own stamps; capture points are not in the table.
        let bridge_ids: std::collections::BTreeSet<u32> = map
            .placed_entities
            .iter()
            .filter(|e| crate::construction::bridges::retail_bridge(&e.ebp_name).is_some())
            .map(|e| e.id)
            .collect();
        for ent in &map.placed_entities {
            let is_wall = poz2_map::retail_wall_prop(&ent.ebp_name).is_some() && !solid_wall(ent);
            if bridge_ids.contains(&ent.id) || is_wall {
                continue;
            }
            let is_cover = cover_ids.contains(&ent.id) && !clump_ids.contains(&ent.id);
            let prop = if is_cover {
                poz2_map::large_cover_prop(&ent.ebp_name)
            } else {
                poz2_map::standing_solid_prop(&ent.ebp_name)
            };
            let Some(prop) = prop else {
                continue;
            };
            let f = prop.footprint(ent);
            let reach = (f.half_len * f.half_len + f.half_depth * f.half_depth).sqrt();
            if f.x.abs() > pw * 0.5 + reach || f.z.abs() > ph * 0.5 + reach {
                continue;
            }
            let solid = NavSolid {
                entity_id: ent.id,
                x: f.x,
                z: f.z,
                tangent_x: f.tangent_x,
                tangent_z: f.tangent_z,
                half_len: f.half_len,
                half_depth: f.half_depth,
                tier: prop.tier,
                hp: prop.hp,
            };
            nav.foot_walls.push(solid.wall());
            nav.solids.push(solid);
            if is_cover {
                nav.cover_solids.insert(ent.id);
            }
        }
        nav.rebuild_foot_index();
        nav.rebuild_solid_cells();

        nav
    }

    /// The standing retail solid props (Milestone 64c).
    pub fn solids(&self) -> &[NavSolid] {
        &self.solids
    }

    /// Whether the placed entity `id` is a standing solid prop that is cover too (BUG-677).
    pub fn is_cover_solid(&self, id: u32) -> bool {
        self.cover_solids.contains(&id)
    }

    /// Stand a solid prop on the grid (tests and scenario fixtures).
    pub fn add_solid(&mut self, solid: NavSolid) {
        self.foot_walls.push(solid.wall());
        self.solids.push(solid);
        self.rebuild_foot_index();
        self.rebuild_solid_cells();
    }

    /// Take the solid props `ids` off the grid: the ground under them opens again.
    pub fn remove_solids(&mut self, ids: &[u32]) {
        if ids.is_empty() {
            return;
        }
        let before = self.solids.len();
        self.solids.retain(|s| !ids.contains(&s.entity_id));
        if self.solids.len() == before {
            return;
        }
        let standing: std::collections::BTreeSet<u32> =
            self.solids.iter().map(|s| s.entity_id).collect();
        self.foot_walls
            .retain(|w| !ids.contains(&w.entity_id) || standing.contains(&w.entity_id));
        self.rebuild_foot_index();
        self.rebuild_solid_cells();
    }

    /// A vehicle of class `crusher` rolls over `(wx, wz)`: the solid props it flattens
    /// (those it is heavy enough for, within [`SOLID_CRUSH_CONTACT_M`] of its centre) come
    /// off the grid. Returns their entity ids.
    pub fn crush_solids_near(&mut self, wx: f32, wz: f32, crusher: CrushTier) -> Vec<u32> {
        let gone: Vec<u32> = self
            .solids
            .iter()
            .filter(|s| s.tier.crushed_by(crusher) && s.distance(wx, wz) <= SOLID_CRUSH_CONTACT_M)
            .map(|s| s.entity_id)
            .collect();
        self.remove_solids(&gone);
        gone
    }

    /// A blast of `damage` within `radius` of `(wx, wz)`: the solid props with hitpoints
    /// lose that many, and those out of hitpoints come off the grid. `breach` (a
    /// demolition charge) removes every such prop it reaches. Returns the ids removed.
    pub fn blast_solids_near(
        &mut self,
        wx: f32,
        wz: f32,
        radius: f32,
        damage: f32,
        breach: bool,
    ) -> Vec<u32> {
        let mut gone = Vec::new();
        for s in self.solids.iter_mut().filter(|s| s.hp > 0.0) {
            if s.distance(wx, wz) > radius {
                continue;
            }
            s.hp = if breach {
                0.0
            } else {
                (s.hp - damage.max(0.0)).max(0.0)
            };
            if s.hp <= 0.0 {
                gone.push(s.entity_id);
            }
        }
        self.remove_solids(&gone);
        gone
    }

    /// The solid prop whose box holds `(wx, wz)`.
    pub fn solid_at(&self, wx: f32, wz: f32) -> Option<&NavSolid> {
        self.solids.iter().find(|s| s.contains(wx, wz, 0.0))
    }

    /// Re-derive the per-cell solid masks from `solids`.
    ///
    /// Retail closes every 1 m passability cell whose centre lies in a prop's box, and
    /// always the cell under the box's centre (verified against the compiled grid of all
    /// ranked maps). A sim cell reads that grid the way it reads the terrain mask, at
    /// its own centre: it is closed to a vehicle when the retail cell there is, and the
    /// cell under the box's centre always is. Closing a sim cell for any retail cell in it
    /// would shut the 3 m lanes map makers leave between a boulder and a cliff.
    fn rebuild_solid_cells(&mut self) {
        if self.solids.is_empty() {
            self.solid_tier.clear();
            self.solid_core.clear();
            return;
        }
        let n = self.cells.len();
        let (w, h, pw, ph) = (self.width, self.height, self.playable_w, self.playable_h);
        let mut tier = vec![0u8; n];
        let mut core = vec![0u8; n];
        let (cell_w, cell_h) = (pw / w as f32, ph / h as f32);
        let step = RETAIL_IMPASS_CELL_M;
        let lattice = |v: f32| (v / step).floor() * step + step * 0.5;
        for s in &self.solids {
            let rank = s.tier.rank() + 1;
            if s.x.abs() < pw * 0.5 && s.z.abs() < ph * 0.5 {
                let (cx, cz) = self.world_to_cell(s.x, s.z);
                tier[cz * w + cx] = tier[cz * w + cx].max(rank);
            }
            let reach = (s.half_len * s.half_len + s.half_depth * s.half_depth).sqrt();
            let (ccx, ccz) = self.world_to_cell(s.x, s.z);
            let rx = (reach / cell_w).ceil() as isize + 1;
            let rz = (reach / cell_h).ceil() as isize + 1;
            for dz in -rz..=rz {
                for dx in -rx..=rx {
                    let (nx, nz) = (ccx as isize + dx, ccz as isize + dz);
                    if nx < 0 || nz < 0 || nx as usize >= w || nz as usize >= h {
                        continue;
                    }
                    let idx = nz as usize * w + nx as usize;
                    let (px, pz) = self.cell_to_world(nx as usize, nz as usize);
                    if s.contains(lattice(px), lattice(pz), 0.0) {
                        tier[idx] = tier[idx].max(rank);
                    }
                    // Cells no soldier can stand anywhere in: all four corners in the
                    // padded box.
                    let inside = [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)]
                        .iter()
                        .all(|&(ox, oz): &(f32, f32)| {
                            s.contains(px + ox * cell_w, pz + oz * cell_h, FOOT_WALL_PAD_M)
                        });
                    if inside {
                        core[idx] = core[idx].max(rank);
                    }
                }
            }
        }
        self.solid_tier = tier;
        self.solid_core = core;
    }

    /// A standing solid prop closes cell `idx` to `agent`: to a soldier when the prop's
    /// box holds the whole cell, to a vehicle when the prop is above its crush class.
    fn solid_blocks(&self, idx: usize, agent: NavAgent) -> bool {
        match agent.crush_tier() {
            None => self.solid_core.get(idx).copied().unwrap_or(0) != 0,
            Some(class) => self.solid_tier.get(idx).copied().unwrap_or(0) > class.rank() + 1,
        }
    }

    /// A solid prop nothing crushes holds the whole of cell `idx`.
    fn solid_hard(&self, idx: usize) -> bool {
        self.solid_core.get(idx).copied().unwrap_or(0) > CrushTier::Heavy.rank() + 1
    }

    /// Lightest crush class that drives through the solid props closing the cell under
    /// `(wx, wz)` to vehicles; `None` when no solid prop touches it.
    pub fn solid_tier_world(&self, wx: f32, wz: f32) -> Option<CrushTier> {
        let (cx, cz) = self.world_to_cell(wx, wz);
        match self
            .solid_tier
            .get(cz * self.width + cx)
            .copied()
            .unwrap_or(0)
        {
            0 => None,
            v => Some(CrushTier::from_rank(v - 1)),
        }
    }

    /// The standing retail wall pieces (Milestone 60).
    pub fn foot_walls(&self) -> &[FootWall] {
        &self.foot_walls
    }

    /// Replace the wall pieces (tests and scenario fixtures).
    pub fn set_foot_walls(&mut self, walls: Vec<FootWall>) {
        self.foot_walls = walls;
        self.foot_walls.retain(|w| !self.built_wire.contains(w));
        self.foot_walls
            .extend(self.solids.iter().map(NavSolid::wall));
        self.foot_walls.extend(&self.built_wire);
        self.rebuild_foot_index();
    }

    /// The finished barbed wire somebody built, as it stands on the grid (BUG-685).
    pub fn built_wire(&self) -> &[FootWall] {
        &self.built_wire
    }

    /// BUG-685: `wire` is all the finished barbed wire somebody built. It stops every soldier
    /// like the map's own: nobody walks through it or vaults it, and routes on foot lead round
    /// it. Ground whose wire is no longer listed opens at once.
    pub(crate) fn set_built_wire(&mut self, wire: Vec<FootWall>) {
        if wire == self.built_wire {
            return;
        }
        self.foot_walls.retain(|w| !self.built_wire.contains(w));
        self.foot_walls.extend(&wire);
        self.built_wire = wire;
        self.rebuild_foot_index();
    }

    /// Wall indices whose padded box may reach cell `idx`.
    fn foot_walls_in_cell(&self, idx: usize) -> &[u32] {
        match (
            self.foot_cell_start.get(idx),
            self.foot_cell_start.get(idx + 1),
        ) {
            (Some(&a), Some(&b)) => &self.foot_cell_items[a as usize..b as usize],
            _ => &[],
        }
    }

    /// Re-derive the per-cell wall lists and the blocked A* steps from `foot_walls`.
    fn rebuild_foot_index(&mut self) {
        let n = self.cells.len();
        if self.foot_walls.is_empty() {
            self.foot_cell_start.clear();
            self.foot_cell_items.clear();
            self.foot_edges.clear();
            self.foot_edges_hard.clear();
            return;
        }
        let (w, h) = (self.width, self.height);
        let cell_w = self.playable_w / w as f32;
        let cell_h = self.playable_h / h as f32;
        let half_diag = 0.5 * (cell_w * cell_w + cell_h * cell_h).sqrt();
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (wi, wall) in self.foot_walls.iter().enumerate() {
            let reach = ((wall.half_len + FOOT_WALL_PAD_M).powi(2)
                + (wall.half_depth + FOOT_WALL_PAD_M).powi(2))
            .sqrt()
                + half_diag;
            let (cx, cz) = self.world_to_cell(wall.x, wall.z);
            let rx = (reach / cell_w).ceil() as isize + 1;
            let rz = (reach / cell_h).ceil() as isize + 1;
            for dz in -rz..=rz {
                for dx in -rx..=rx {
                    let (nx, nz) = (cx as isize + dx, cz as isize + dz);
                    if nx < 0 || nz < 0 || nx as usize >= w || nz as usize >= h {
                        continue;
                    }
                    let (px, pz) = self.cell_to_world(nx as usize, nz as usize);
                    if wall.contains(px, pz, FOOT_WALL_PAD_M + half_diag) {
                        lists[nz as usize * w + nx as usize].push(wi as u32);
                    }
                }
            }
        }
        let mut edges = vec![0u8; n];
        let mut hard = vec![0u8; n];
        for idx in 0..n {
            if lists[idx].is_empty() {
                continue;
            }
            let (cx, cz) = (idx % w, idx / w);
            let a = self.cell_to_world(cx, cz);
            for (k, &(dx, dz, _)) in NAV_DIRS.iter().enumerate() {
                let (nx, nz) = (cx as isize + dx, cz as isize + dz);
                if nx < 0 || nz < 0 || nx as usize >= w || nz as usize >= h {
                    continue;
                }
                let nidx = nz as usize * w + nx as usize;
                let b = self.cell_to_world(nx as usize, nz as usize);
                let back = nav_dir_index(-dx, -dz);
                for &wi in &lists[idx] {
                    let wall = &self.foot_walls[wi as usize];
                    if wall.segment_hits(a, b, FOOT_WALL_PAD_M) {
                        edges[idx] |= 1 << k;
                        edges[nidx] |= 1 << back;
                        if !wall.vaultable {
                            hard[idx] |= 1 << k;
                            hard[nidx] |= 1 << back;
                        }
                    }
                }
            }
        }
        let mut start = Vec::with_capacity(n + 1);
        let mut items = Vec::new();
        for list in &lists {
            start.push(items.len() as u32);
            items.extend_from_slice(list);
        }
        start.push(items.len() as u32);
        self.foot_cell_start = start;
        self.foot_cell_items = items;
        self.foot_edges = edges;
        self.foot_edges_hard = hard;
    }

    /// A wall piece's padded box holds `(wx, wz)`: no soldier stands there (Milestone 60).
    pub fn is_foot_wall_world(&self, wx: f32, wz: f32) -> bool {
        self.foot_wall_at(wx, wz).is_some()
    }

    /// [`Self::is_foot_wall_world`] for a soldier who is hopping walls (`vaulting`): only a
    /// piece without retail `vaultable_ext` holds him.
    pub fn is_foot_wall_world_for(&self, wx: f32, wz: f32, vaulting: bool) -> bool {
        self.foot_walls_at(wx, wz, vaulting).next().is_some()
    }

    /// The first vaultable piece the walk `from → to` would cross, with the point where it
    /// crosses the piece's centre line (Auto-Vault, Milestone 60).
    ///
    /// Milestone 85 (BUG-590): or the joint between two pieces, which is too narrow for any
    /// man. The middle of a squad slipped through the 30 cm between two lengths of fence, no
    /// vault began, and its men, who found the joint shut, ran 90 metres round the fence.
    pub fn vaultable_wall_crossed(
        &self,
        from: (f32, f32),
        to: (f32, f32),
    ) -> Option<(FootWall, (f32, f32))> {
        if self.foot_cell_start.is_empty() {
            return None;
        }
        let at = |k: f32| (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        // Half-metre samples: every wall the segment touches is listed in a sampled cell.
        let len = (to.0 - from.0).phypot(to.1 - from.1);
        let steps = (len / 0.5).ceil().max(1.0) as usize;
        let mut last = usize::MAX;
        let mut best: Option<(f32, u32)> = None;
        for i in 0..=steps {
            let (x, z) = at(i as f32 / steps as f32);
            let (cx, cz) = self.world_to_cell(x, z);
            let idx = cz * self.width + cx;
            if idx == last {
                continue;
            }
            last = idx;
            for &wi in self.foot_walls_in_cell(idx) {
                let wall = &self.foot_walls[wi as usize];
                let (_, c0) = wall.local(from.0, from.1);
                let (_, c1) = wall.local(to.0, to.1);
                if !wall.vaultable
                    || c0 * c1 >= 0.0
                    || !wall.segment_hits(from, to, FOOT_WALL_PAD_M)
                {
                    continue;
                }
                let k = c0 / (c0 - c1);
                let hit = at(k);
                let joint = || {
                    let mut near = self.foot_walls_at(hit.0, hit.1, false);
                    near.any(|other| *other != *wall)
                };
                let crosses = wall.segment_hits(from, to, 0.05) || joint();
                if crosses && best.is_none_or(|b| (k, wi) < b) {
                    best = Some((k, wi));
                }
            }
        }
        best.map(|(k, wi)| (self.foot_walls[wi as usize], at(k)))
    }

    /// A wall piece or solid prop reaches into the circle of `r` metres round `(wx, wz)`.
    pub fn foot_wall_within(&self, wx: f32, wz: f32, r: f32) -> bool {
        if self.foot_cell_start.is_empty() {
            return false;
        }
        let (x0, z0) = self.world_to_cell(wx - r, wz - r);
        let (x1, z1) = self.world_to_cell(wx + r, wz + r);
        (z0..=z1).any(|cz| {
            (x0..=x1).any(|cx| {
                self.foot_walls_in_cell(cz * self.width + cx)
                    .iter()
                    .map(|&wi| &self.foot_walls[wi as usize])
                    .any(|wall| {
                        let (along, across) = wall.local(wx, wz);
                        let (a, c) = (
                            (along.abs() - wall.half_len).max(0.0),
                            (across.abs() - wall.half_depth).max(0.0),
                        );
                        a * a + c * c < r * r
                    })
            })
        })
    }

    /// The wall piece whose padded box holds `(wx, wz)`.
    pub fn foot_wall_at(&self, wx: f32, wz: f32) -> Option<&FootWall> {
        self.foot_walls_at(wx, wz, false).next()
    }

    /// All the pieces whose padded box holds `(wx, wz)`, but for those a soldier who is
    /// hopping walls (`vaulting`) can climb.
    pub(crate) fn foot_walls_at(
        &self,
        wx: f32,
        wz: f32,
        vaulting: bool,
    ) -> impl Iterator<Item = &FootWall> {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.foot_walls_in_cell(cz * self.width + cx)
            .iter()
            .map(|&wi| &self.foot_walls[wi as usize])
            .filter(move |wall| {
                !(vaulting && wall.vaultable) && wall.contains(wx, wz, FOOT_WALL_PAD_M)
            })
    }

    /// The pieces a soldier walking straight from `a` to `b` would brush against or run into
    /// (`vaulting`: and could not climb).
    pub(crate) fn foot_walls_on_leg(
        &self,
        a: (f32, f32),
        b: (f32, f32),
        vaulting: bool,
    ) -> Vec<&FootWall> {
        let mut on: Vec<&FootWall> = Vec::new();
        if !self.foot_wall_crossed(a, b, vaulting) {
            return on;
        }
        // Half-metre samples: every wall the segment touches is listed in a sampled cell.
        let steps = ((b.0 - a.0).phypot(b.1 - a.1) / 0.5).ceil().max(1.0);
        for i in 0..=steps as usize {
            let t = i as f32 / steps;
            let (cx, cz) = self.world_to_cell(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            for &wi in self.foot_walls_in_cell(cz * self.width + cx) {
                let wall = &self.foot_walls[wi as usize];
                if !(vaulting && wall.vaultable)
                    && wall.segment_hits(a, b, FOOT_WALL_PAD_M)
                    && !on.contains(&wall)
                {
                    on.push(wall);
                }
            }
        }
        on
    }

    /// Milestone 64c (BUG-220). Where a soldier standing inside a wall piece's or solid
    /// prop's padded box walks to leave it: the nearest spot outside every piece that he
    /// reaches without stepping across a piece's centre line (out by the face on his own
    /// side, or by either end; where two fences meet, out of the second one too). `None`
    /// when he stands in the open, or in a notch with no such way out.
    /// `vaulting`: a piece he can hop does not hold him.
    pub fn foot_exit_point(&self, wx: f32, wz: f32, vaulting: bool) -> Option<(f32, f32)> {
        self.foot_exit_where((wx, wz), vaulting, |_| true)
    }

    /// [`Self::foot_exit_point`] by a way whose every turn is a spot where he may `stand`.
    ///
    /// Milestone 85 (BUG-576): the nearest way out from between a house and a fence along it
    /// led into the house, which put him back the same tick. Two men of a machine gun crew
    /// stood there for half a minute while their squad ran home.
    pub(crate) fn foot_exit_where(
        &self,
        (wx, wz): (f32, f32),
        vaulting: bool,
        stand: impl Fn((f32, f32)) -> bool,
    ) -> Option<(f32, f32)> {
        if self.foot_cell_start.is_empty() {
            return None;
        }
        let out = FOOT_WALL_PAD_M + 0.12;
        let holding = |x: f32, z: f32| self.foot_walls_at(x, z, vaulting);
        let mut best: Option<(f32, (f32, f32))> = None;
        for wall in holding(wx, wz) {
            let (along, across) = wall.local(wx, wz);
            let face = wall.world(along, (wall.half_depth + out).copysign(across));
            let ends = [
                wall.world(wall.half_len + out, across),
                wall.world(-(wall.half_len + out), across),
            ];
            for first in [face, ends[0], ends[1]] {
                // Out of whatever piece that spot is in as well, by its face on his side.
                let mut legs = vec![(wx, wz), first];
                for _ in 0..2 {
                    let at = *legs.last().unwrap();
                    let Some(next) = holding(at.0, at.1).next() else {
                        break;
                    };
                    let (a, c) = next.local(at.0, at.1);
                    legs.push(next.world(a, (next.half_depth + out).copysign(c)));
                }
                let end = *legs.last().unwrap();
                if holding(end.0, end.1).next().is_some()
                    || !legs[1..].iter().all(|&at| stand(at))
                    || legs
                        .windows(2)
                        .any(|l| self.foot_step_crosses_for(l[0], l[1], vaulting))
                {
                    continue;
                }
                let len: f32 = legs
                    .windows(2)
                    .map(|l| ((l[1].0 - l[0].0).powi(2) + (l[1].1 - l[0].1).powi(2)).sqrt())
                    .sum();
                if best.is_none_or(|b| len < b.0) {
                    best = Some((len, legs[1]));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Milestone 85 (BUG-568): the way out of a notch [`Self::foot_exit_point`] finds none
    /// from: the nearest spot outside every piece, with a way on from there, and no piece
    /// in between that nobody can climb. `None` when no piece holds him.
    ///
    /// A man who had come down between a fence and a house 30 cm behind it stood there for
    /// over two minutes.
    pub(crate) fn foot_notch_exit(&self, at: (f32, f32), vaulting: bool) -> Option<(f32, f32)> {
        if !self.is_foot_wall_world_for(at.0, at.1, vaulting) {
            return None;
        }
        // Every 30 cm outward, every 22.5 degrees round.
        let spots = (1..=14u8).flat_map(|ring| {
            (0..16u8).map(move |k| {
                let (s, c) = (f32::from(k) * std::f32::consts::TAU / 16.0).psin_cos();
                let r = f32::from(ring) * 0.3;
                (at.0 + c * r, at.1 + s * r)
            })
        });
        let good = |p: &(f32, f32)| {
            !self.is_foot_wall_world_for(p.0, p.1, false) && self.leads_somewhere(p.0, p.1)
        };
        let reached = |p: &(f32, f32), climbs| !self.foot_wall_crossed_pad(at, *p, climbs, 0.05);
        let out: Vec<(f32, f32)> = spots.filter(good).collect();
        out.iter()
            .find(|p| reached(p, false))
            .or_else(|| out.iter().find(|p| reached(p, true)))
            .copied()
    }

    /// Walking straight from `a` to `b` crosses a wall piece a soldier cannot pass
    /// (`vaulting`: one he cannot hop either). Exact for segments up to a few cells long.
    pub fn foot_wall_crossed(&self, a: (f32, f32), b: (f32, f32), vaulting: bool) -> bool {
        self.foot_wall_crossed_pad(a, b, vaulting, FOOT_WALL_PAD_M)
    }

    /// [`Self::foot_wall_crossed`] against the pieces grown by `pad` instead of a body's
    /// width: with a small `pad`, whether the two points are on opposite sides of a piece.
    pub(crate) fn foot_wall_crossed_pad(
        &self,
        a: (f32, f32),
        b: (f32, f32),
        vaulting: bool,
        pad: f32,
    ) -> bool {
        if self.foot_cell_start.is_empty() {
            return false;
        }
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        // Half-metre samples: every wall the segment touches is listed in a sampled cell.
        let steps = (len / 0.5).ceil().max(1.0) as usize;
        let mut last = usize::MAX;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let (cx, cz) = self.world_to_cell(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let idx = cz * self.width + cx;
            if idx == last {
                continue;
            }
            last = idx;
            if self
                .foot_walls_in_cell(idx)
                .iter()
                .map(|&wi| &self.foot_walls[wi as usize])
                .any(|wall| !(vaulting && wall.vaultable) && wall.segment_hits(a, b, pad))
            {
                return true;
            }
        }
        false
    }

    /// One step `from → to` of a soldier (or of a squad's centre) would carry him through a
    /// wall piece to its other side. A man already inside a piece's padded box may still
    /// walk out of it on his own side; this is what stops him leaving on the far one.
    pub fn foot_step_crosses(&self, from: (f32, f32), to: (f32, f32)) -> bool {
        self.foot_step_crosses_for(from, to, false)
    }

    /// [`Self::foot_step_crosses`] for a soldier following his squad over a wall it just
    /// vaulted (`vaulting`): vaultable pieces let him by.
    pub fn foot_step_crosses_for(&self, from: (f32, f32), to: (f32, f32), vaulting: bool) -> bool {
        if self.foot_cell_start.is_empty() {
            return false;
        }
        let (ax, az) = self.world_to_cell(from.0, from.1);
        let (bx, bz) = self.world_to_cell(to.0, to.1);
        let a_idx = az * self.width + ax;
        let b_idx = bz * self.width + bx;
        let crosses = |wi: &u32| {
            let wall = &self.foot_walls[*wi as usize];
            if vaulting && wall.vaultable {
                return false;
            }
            let (_, c0) = wall.local(from.0, from.1);
            let (_, c1) = wall.local(to.0, to.1);
            c0 * c1 < 0.0 && wall.segment_hits(from, to, 0.05)
        };
        self.foot_walls_in_cell(a_idx).iter().any(crosses)
            || (b_idx != a_idx && self.foot_walls_in_cell(b_idx).iter().any(crosses))
    }

    /// Bits of the [`NAV_DIRS`] steps `agent` cannot take out of cell `idx`, though the cell
    /// they lead to is open: walls (on foot) and gaps too narrow for it.
    fn shut_steps(&self, idx: usize, agent: NavAgent) -> u8 {
        let bits = |of: &[u8]| of.get(idx).copied().unwrap_or(0);
        match agent {
            NavAgent::Infantry => bits(&self.foot_edges) | bits(&self.foot_shut),
            NavAgent::InfantryVaulting => bits(&self.foot_edges_hard) | bits(&self.foot_shut),
            _ => bits(&self.hull_shut),
        }
    }

    /// The cell a soldier at `(wx, wz)` plans from or to: his own when he can walk
    /// straight to its centre, else the nearest neighbour on his side of the wall. A cell
    /// is 2 m and a fence 20 cm, so the centre of his cell is often across it.
    fn foot_anchor_cell(&self, wx: f32, wz: f32, agent: NavAgent) -> (usize, usize) {
        let (cx, cz) = self.world_to_cell(wx, wz);
        if !agent.is_infantry() || self.foot_cell_start.is_empty() {
            return (cx, cz);
        }
        let vaulting = agent == NavAgent::InfantryVaulting;
        // Milestone 62 (BUG-183): a cell whose centre lies inside a piece's padded box has
        // every step out of it blocked (`rebuild_foot_index` tests the steps with the full
        // pad), so a plan anchored there finds no route at all. It is never the anchor.
        let open = |x: usize, z: usize| {
            let (px, pz) = self.cell_to_world(x, z);
            !self.blocked_idx(z * self.width + x, agent)
                && !self.is_foot_wall_world_for(px, pz, vaulting)
                && !self.foot_wall_crossed_pad((wx, wz), (px, pz), vaulting, 0.05)
        };
        if open(cx, cz) {
            return (cx, cz);
        }
        // The eight neighbours first, then the ring beyond them (a man in the notch where
        // two fences meet has no open neighbour).
        for ring in 1..=2isize {
            let mut best: Option<(f32, usize, usize)> = None;
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs() != ring && dz.abs() != ring {
                        continue;
                    }
                    let (nx, nz) = (cx as isize + dx, cz as isize + dz);
                    if nx < 0 || nz < 0 || nx as usize >= self.width || nz as usize >= self.height {
                        continue;
                    }
                    let (nx, nz) = (nx as usize, nz as usize);
                    if !open(nx, nz) {
                        continue;
                    }
                    let (px, pz) = self.cell_to_world(nx, nz);
                    let d2 = (px - wx).powi(2) + (pz - wz).powi(2);
                    if best.is_none_or(|b| d2 < b.0) {
                        best = Some((d2, nx, nz));
                    }
                }
            }
            if let Some((_, x, z)) = best {
                return (x, z);
            }
        }
        (cx, cz)
    }

    /// BUG-456 (M80): the way out of a pocket. Two fences can meet leaving a gap a man slips
    /// through in formation but no route is planned through (its steps are tested with a
    /// body's width), so a man in there found no way back to his squad and hopped on the
    /// spot for the rest of the match. From such a pocket (fewer than [`FOOT_POCKET_CELLS`] cells)
    /// this is the nearest spot outside it he can walk straight to (`walkable(from, to)`),
    /// or, failing that, one no fence stands before; `None` when he is in no pocket.
    pub(crate) fn foot_pocket_exit(
        &self,
        at: (f32, f32),
        agent: NavAgent,
        walkable: &dyn Fn((f32, f32), (f32, f32)) -> bool,
    ) -> Option<(f32, f32)> {
        if self.foot_cell_start.is_empty()
            || !self.is_pocket(self.foot_anchor_cell(at.0, at.1, agent), agent)
        {
            return None;
        }
        let vaulting = agent == NavAgent::InfantryVaulting;
        let mut second = None;
        for ring in 2..=8u8 {
            for k in 0..16u8 {
                let (s, c) = (f32::from(k) * std::f32::consts::TAU / 16.0).psin_cos();
                let r = f32::from(ring) * 0.5;
                let to = (at.0 + c * r, at.1 + s * r);
                let (x, z) = self.world_to_cell(to.0, to.1);
                if self.blocked_idx(z * self.width + x, agent)
                    || self.is_foot_wall_world_for(to.0, to.1, vaulting)
                    || self.foot_wall_crossed_pad(at, to, vaulting, 0.05)
                    || self.is_pocket(self.foot_anchor_cell(to.0, to.1, agent), agent)
                {
                    continue;
                }
                if walkable(at, to) {
                    return Some(to);
                }
                second = second.or(Some(to));
            }
        }
        second
    }

    /// Fewer than [`FOOT_POCKET_CELLS`] cells can be walked to from `from`.
    fn is_pocket(&self, from: (usize, usize), agent: NavAgent) -> bool {
        let mut seen = vec![from];
        let mut next = 0;
        while next < seen.len() {
            let (x, z) = seen[next];
            next += 1;
            let shut = self.shut_steps(z * self.width + x, agent);
            for (k, &(dx, dz, _)) in NAV_DIRS.iter().enumerate() {
                let (nx, nz) = (x as isize + dx, z as isize + dz);
                if shut & (1 << k) != 0
                    || nx < 0
                    || nz < 0
                    || nx as usize >= self.width
                    || nz as usize >= self.height
                {
                    continue;
                }
                let cell = (nx as usize, nz as usize);
                // No diagonal past a blocked corner, as in the route search.
                if dx != 0
                    && dz != 0
                    && (self.blocked_idx(z * self.width + cell.0, agent)
                        || self.blocked_idx(cell.1 * self.width + x, agent))
                {
                    continue;
                }
                if !self.blocked_idx(cell.1 * self.width + cell.0, agent) && !seen.contains(&cell) {
                    seen.push(cell);
                    if seen.len() >= FOOT_POCKET_CELLS {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// A point inside a wall piece's padded box, moved just outside it on the side `from`
    /// is on (a click on a fence ends the walk in front of it, not in it).
    ///
    /// Milestone 85 (BUG-607): a wreck or a crate has sides of its own: an order onto one of
    /// them means that side, wherever the squad comes from. And nobody is sent to the side
    /// where the ground is closed when it is open on the other. On Red Ball Express an order
    /// to a wreck at the edge of a wood, 14 metres off, led 235 metres round to the far edge.
    fn foot_push_out(&self, wx: f32, wz: f32, from: (f32, f32)) -> (f32, f32) {
        const THICK_M: f32 = 0.5;
        let closed = |(x, z): (f32, f32)| {
            let (cx, cz) = self.world_to_cell(x, z);
            self.blocked_idx(cz * self.width + cx, NavAgent::Infantry)
        };
        let (mut x, mut z) = (wx, wz);
        for _ in 0..3 {
            let Some(wall) = self.foot_wall_at(x, z) else {
                break;
            };
            let (along, across) = wall.local(x, z);
            let (_, from_across) = wall.local(from.0, from.1);
            let own_side = wall.half_depth > THICK_M && across.abs() > 0.25 * wall.half_depth;
            let side = if !own_side && from_across.abs() > 1e-3 {
                from_across.signum()
            } else if across >= 0.0 {
                1.0
            } else {
                -1.0
            };
            let face =
                |side: f32| wall.world(along, side * (wall.half_depth + FOOT_WALL_PAD_M + 0.12));
            (x, z) = if closed(face(side)) && !closed(face(-side)) {
                face(-side)
            } else {
                face(side)
            };
        }
        (x, z)
    }

    /// Milestone 85 (BUG-605): the spot nearest to `at`, which lies in a wall or between two,
    /// where a man has room to stand.
    fn room_near(&self, at: (f32, f32)) -> Option<(f32, f32)> {
        let open = |p: (f32, f32)| !self.is_blocked_world_for(p.0, p.1, NavAgent::Infantry);
        let out = self.foot_exit_where(at, false, open).filter(|&p| open(p));
        let over = self.foot_notch_exit(at, false);
        let far = |p: (f32, f32)| crate::dist_sq(at.0, at.1, p.0, p.1);
        let both = out.into_iter().chain(over);
        both.min_by(|&a, &b| far(a).total_cmp(&far(b)))
    }

    /// Milestone 85 (BUG-606): the way out for a squad whose middle is inside a wall, between
    /// its two faces; `None` for any other.
    ///
    /// Every step out of there crosses the wall, so no route began anywhere. A British section
    /// called home while it went over a low wall on Red Ball Express went straight for its
    /// base and slid to and fro between that wall and the next for the rest of the match.
    fn out_of_wall(&self, at: (f32, f32), agent: NavAgent) -> Option<(f32, f32)> {
        let vaulting = agent == NavAgent::InfantryVaulting;
        let mut held = self.foot_walls_at(at.0, at.1, vaulting);
        if !held.any(|wall| wall.contains(at.0, at.1, 0.05)) {
            return None;
        }
        let open = |p: (f32, f32)| !self.is_blocked_world_for(p.0, p.1, agent);
        self.foot_exit_where(at, vaulting, open)
            .filter(|&p| open(p))
            .or_else(|| self.foot_notch_exit(at, vaulting))
    }

    /// Milestone 71 (BUG-323): the step `from → to`, which ends in a wall piece's padded box,
    /// laid along the face of that piece `from` is in front of. `None` when `to` is clear of
    /// every piece, or no such spot is found between two of them.
    pub(crate) fn foot_slide(&self, from: (f32, f32), to: (f32, f32)) -> Option<(f32, f32)> {
        const OFF_M: f32 = 0.01;
        self.foot_wall_at(to.0, to.1)?;
        let (mut x, mut z) = to;
        for _ in 0..3 {
            let Some(wall) = self.foot_wall_at(x, z) else {
                return Some((x, z));
            };
            let (along, across) = wall.local(x, z);
            let (from_along, from_across) = wall.local(from.0, from.1);
            let (len, depth) = (
                wall.half_len + FOOT_WALL_PAD_M,
                wall.half_depth + FOOT_WALL_PAD_M,
            );
            (x, z) = if from_along.abs() >= len {
                wall.world((len + OFF_M).copysign(from_along), across)
            } else {
                wall.world(along, (depth + OFF_M).copysign(from_across))
            };
        }
        self.foot_wall_at(x, z).is_none().then_some((x, z))
    }

    /// Stamp one cover prop. `clip` limits the stamp to a disc `(x, z, r)`.
    fn stamp_object(&mut self, obj: &CoverObject, clip: Option<(f32, f32, f32)>) {
        // Milestone 62 (BUG-188): the clip is tested on the centre of the cell a sample
        // falls in, the same test [`Self::for_cells_in_disc`] clears cells by. Tested on
        // the sample itself, a cell whose centre lay inside the disc and whose only
        // samples lay just outside it was cleared by a re-stamp and never stamped back: a
        // standing wall's cell read as open ground until the next crush nearby.
        let (pw, ph, gw, gh) = (
            self.playable_w,
            self.playable_h,
            self.width as f32,
            self.height as f32,
        );
        let inside = |wx: f32, wz: f32| {
            clip.is_none_or(|(cx, cz, r)| {
                let (cw, ch) = (pw / gw, ph / gh);
                let ix = ((wx + pw * 0.5) / cw).floor().clamp(0.0, gw - 1.0);
                let iz = ((wz + ph * 0.5) / ch).floor().clamp(0.0, gh - 1.0);
                let (px, pz) = ((ix + 0.5) * cw - pw * 0.5, (iz + 0.5) * ch - ph * 0.5);
                (px - cx).powi(2) + (pz - cz).powi(2) <= r * r
            })
        };
        if obj.destructible {
            // Milestone 60 (BUG-178): a thin piece is sampled short of its ends, so a wall
            // that pokes a few centimetres into a 2 m cell does not close that cell (a road
            // gate between two posts). Pieces laid end to end still chain: the samples
            // either side of a joint are at most a metre apart.
            let reach = if obj.blocks_infantry {
                obj.half_len
            } else {
                obj.half_len - STAMP_END_INSET_M.min(obj.half_len * 0.5)
            };
            let steps = ((reach * 2.0) / 1.2).ceil().max(2.0) as i32;
            let tier = obj.crush_tier.rank() + 1;
            // Fences and walls are a line of cells; a hedgerow (bocage) is its whole
            // retail simbox, metres thick, so infantry cannot slip through diagonally.
            let (depth, depth_steps) = if obj.blocks_infantry {
                let d = (obj.half_depth - 0.3).max(0.0);
                (d, ((d * 2.0) / 0.9).ceil() as i32)
            } else {
                (0.0, 0)
            };
            for i in 0..=steps {
                let frac = (i as f32 / steps as f32) * 2.0 - 1.0;
                for j in 0..=depth_steps {
                    let fv = if depth_steps == 0 {
                        0.0
                    } else {
                        (j as f32 / depth_steps as f32) * 2.0 - 1.0
                    };
                    let wx = obj.x + obj.tangent_x * (frac * reach) + obj.normal_x * (fv * depth);
                    let wz = obj.z + obj.tangent_z * (frac * reach) + obj.normal_z * (fv * depth);
                    if !inside(wx, wz) {
                        continue;
                    }
                    let (cx, cz) = self.world_to_cell(wx, wz);
                    let idx = cz * self.width + cx;
                    if self.cells[idx] == CELL_OPEN {
                        self.cells[idx] = CELL_LIGHT;
                    }
                    if self.cells[idx] == CELL_LIGHT {
                        self.crush[idx] = self.crush[idx].max(tier);
                        self.hedge[idx] |= obj.blocks_infantry;
                    }
                }
            }
        } else {
            let rx = obj.half_len.clamp(1.5, 6.0);
            let rz = obj.half_depth.clamp(1.2, 4.5);
            let u_steps = ((rx * 2.0) / 1.5).ceil().max(2.0) as i32;
            let v_steps = ((rz * 2.0) / 1.5).ceil().max(2.0) as i32;
            for iu in 0..=u_steps {
                let fu = (iu as f32 / u_steps as f32) * 2.0 - 1.0;
                for iv in 0..=v_steps {
                    let fv = (iv as f32 / v_steps as f32) * 2.0 - 1.0;
                    let wx = obj.x + obj.tangent_x * (fu * rx) + obj.normal_x * (fv * rz);
                    let wz = obj.z + obj.tangent_z * (fu * rx) + obj.normal_z * (fv * rz);
                    if !inside(wx, wz) {
                        continue;
                    }
                    let (cx, cz) = self.world_to_cell(wx, wz);
                    let idx = cz * self.width + cx;
                    self.cells[idx] = CELL_BLOCKED;
                    self.crush[idx] = CRUSH_NONE;
                    self.hedge[idx] = false;
                }
            }
        }
    }

    /// Grid size in cells `(width, height)`.
    pub fn dims(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// World centre of cell `(cx, cz)`.
    pub fn cell_center(&self, cx: usize, cz: usize) -> (f32, f32) {
        self.cell_to_world(cx, cz)
    }

    /// Cell under `(wx, wz)`, clamped to the grid.
    pub fn cell_at(&self, wx: f32, wz: f32) -> (usize, usize) {
        self.world_to_cell(wx, wz)
    }

    /// True on a light fence, hedge, or sandbag. Nothing vaults these anymore.
    pub fn is_vaultable_world(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.cells[cz * self.width + cx] == CELL_LIGHT
    }

    /// True on a building, cliff, water, map-impassable cell, or an open-water hole.
    pub fn is_blocked_world(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        let idx = cz * self.width + cx;
        self.cells[idx] == CELL_BLOCKED
            || self.holes[idx]
            || self.house_at(idx)
            || self.solid_hard(idx)
    }

    /// A map-house footprint covers the cell under `(wx, wz)` (BUG-118).
    pub fn is_house_world(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.house_at(cz * self.width + cx)
    }

    /// Cells in the grid.
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Cells the house mask covers (0 before the first bake or on an old save).
    pub fn house_mask_len(&self) -> usize {
        self.house.len()
    }

    fn house_at(&self, idx: usize) -> bool {
        self.house.get(idx).copied().unwrap_or(false)
    }

    /// Replace the house mask with every cell whose centre lies in one of `obbs`
    /// `(x, z, half_w, half_d, yaw)`. Yaw is the local x axis from world +x toward +z,
    /// the same frame as [`crate::WorldBuilding::footprint_contains`].
    pub fn set_house_obbs(&mut self, obbs: &[(f32, f32, f32, f32, f32)]) {
        self.house = vec![false; self.cells.len()];
        let (w, h, pw, ph) = (self.width, self.height, self.playable_w, self.playable_h);
        for &(wx, wz, half_w, half_d, yaw) in obbs {
            let reach = (half_w * half_w + half_d * half_d).sqrt();
            let (c, s) = (yaw.pcos(), yaw.psin());
            let (cx, cz) = self.world_to_cell(wx, wz);
            let cell_m = (pw / w as f32).max(0.25);
            let r = (reach / cell_m).ceil() as isize + 1;
            for dz in -r..=r {
                for dx in -r..=r {
                    let nx = cx as isize + dx;
                    let nz = cz as isize + dz;
                    if nx < 0 || nz < 0 || nx as usize >= w || nz as usize >= h {
                        continue;
                    }
                    let px = -pw * 0.5 + (nx as f32 + 0.5) / w as f32 * pw;
                    let pz = -ph * 0.5 + (nz as f32 + 0.5) / h as f32 * ph;
                    let (ox, oz) = (px - wx, pz - wz);
                    let lx = ox * c + oz * s;
                    let lz = -ox * s + oz * c;
                    if lx.abs() > half_w || lz.abs() > half_d {
                        continue;
                    }
                    self.house[nz as usize * w + nx as usize] = true;
                }
            }
        }
    }

    /// [`Self::is_blocked_world`] for one agent: hedgerows also stop infantry, and props
    /// heavier than a vehicle's crush class stop that vehicle.
    pub fn is_blocked_world_for(&self, wx: f32, wz: f32, agent: impl Into<NavAgent>) -> bool {
        let agent = agent.into();
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.blocked_idx(cz * self.width + cx, agent)
            || (agent.is_infantry()
                && self.is_foot_wall_world_for(wx, wz, agent == NavAgent::InfantryVaulting))
    }

    /// Heaviest retail crush tier of a destructible prop on the cell under `(wx, wz)`.
    pub fn crush_rank_world(&self, wx: f32, wz: f32) -> Option<CrushTier> {
        let (cx, cz) = self.world_to_cell(wx, wz);
        match self.crush[cz * self.width + cx] {
            CRUSH_NONE => None,
            v => Some(CrushTier::from_rank(v - 1)),
        }
    }

    /// A hedgerow covers the cell under `(wx, wz)`.
    pub fn is_hedgerow_world(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.hedge[cz * self.width + cx]
    }

    /// Open (`true`) or refreeze (`false`) a water hole on cell `(cx, cz)`.
    pub fn set_water_hole(&mut self, cx: usize, cz: usize, open: bool) {
        if cx < self.width && cz < self.height {
            self.holes[cz * self.width + cx] = open;
        }
    }

    /// An open-water hole covers the cell under `(wx, wz)`.
    pub fn is_water_hole_world(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.holes[cz * self.width + cx]
    }

    /// Mark every cell whose centre lies inside a disc `(x, z, r)` grown by `pad` as a
    /// vehicle-clearance cell (see [`Self::veh_clear`]), replacing the previous marks.
    pub fn set_vehicle_clearance(&mut self, discs: &[(f32, f32, f32)], pad: f32) {
        self.veh_clear = vec![false; self.cells.len()];
        for &(x, z, r) in discs {
            self.for_cells_in_disc(x, z, r + pad, |nav, idx| nav.veh_clear[idx] = true);
        }
    }

    /// Mark every cell whose centre lies inside a disc `(x, z, r)` grown by `pad` as a
    /// foot-clearance cell (see [`Self::foot_clear`]), replacing the previous marks.
    pub fn set_foot_clearance(&mut self, discs: &[(f32, f32, f32)], pad: f32) {
        self.foot_clear = vec![false; self.cells.len()];
        for &(x, z, r) in discs {
            self.for_cells_in_disc(x, z, r + pad, |nav, idx| nav.foot_clear[idx] = true);
        }
    }

    /// Milestone 85 (BUG-495): nobody on foot is routed between the points of any of `gaps`
    /// (the middles of two base structures that all but touch), replacing the previous ones.
    ///
    /// The grid blocks the cells whose centre lies in a structure, so between two of them a
    /// diagonal of open cells is often left, however little room there is.
    pub(crate) fn set_foot_gaps(&mut self, gaps: &[FootGap]) {
        self.foot_shut = self.steps_across(gaps);
    }

    /// BUG-594: where hulls find room beside what is `solid`, replacing what was known of it.
    /// No route of theirs leads over an edge between two cells that is nowhere
    /// [`HULL_SQUEEZE_M`] off everything, unless it leads away from there.
    ///
    /// A clearance cell only cost more ([`VEHICLE_CLEARANCE_COST`]), however narrow the place.
    /// On The Steppes a supply truck was sent through a lane 45 cm wide beside its own base,
    /// and stood before it for fifteen minutes.
    pub(crate) fn set_hull_room(&mut self, solid: &Solid) {
        self.hull_shut.clear();
        self.hull_closed.clear();
        let (hw, hh) = (
            0.5 * self.playable_w / self.width as f32,
            0.5 * self.playable_h / self.height as f32,
        );
        let mut near: Vec<(usize, usize)> = (0..solid.len())
            .flat_map(|k| {
                let (x, z, r) = solid.reach(k);
                let cells = self.cells_in_disc(x, z, r + HULL_SQUEEZE_M + 3.0 * hw.max(hh));
                cells.into_iter().map(move |idx| (idx, k))
            })
            .collect();
        if near.is_empty() {
            return;
        }
        near.sort_unstable();
        self.hull_shut = vec![0; self.cells.len()];
        self.hull_closed = vec![false; self.cells.len()];
        for beside in near.chunk_by(|a, b| a.0 == b.0) {
            let idx = beside[0].0;
            let at = self.cell_to_world(idx % self.width, idx / self.width);
            let room = |p: (f32, f32)| {
                beside
                    .iter()
                    .map(|&(_, k)| solid.gap(k, p))
                    .fold(f32::INFINITY, f32::min)
            };
            let here = room(at);
            if here >= HULL_SQUEEZE_M + hw.phypot(hh) {
                continue;
            }
            let mut open = here >= HULL_SQUEEZE_M;
            for (k, &(dx, dz, _)) in NAV_DIRS.iter().enumerate() {
                let (dx, dz) = (dx as f32 * hw, dz as f32 * hh);
                let edge = (at.0 + dx, at.1 + dz);
                let most = if dx != 0.0 && dz != 0.0 {
                    room(edge)
                } else {
                    // Along the edge the two share, from corner to corner.
                    let (ex, ez) = if dx == 0.0 { (hw, 0.0) } else { (0.0, hh) };
                    [-1.0f32, -0.5, 0.0, 0.5, 1.0]
                        .into_iter()
                        .map(|t| room((edge.0 + ex * t, edge.1 + ez * t)))
                        .fold(f32::NEG_INFINITY, f32::max)
                };
                if most >= HULL_SQUEEZE_M {
                    open = true;
                } else if room((edge.0 + dx, edge.1 + dz)) < here + LEADS_AWAY_M {
                    self.hull_shut[idx] |= 1 << k;
                }
            }
            self.hull_closed[idx] = !open;
        }
    }

    /// Per cell, bits of the [`NAV_DIRS`] steps that cross any of `gaps`; empty without one.
    fn steps_across(&self, gaps: &[FootGap]) -> Vec<u8> {
        if gaps.is_empty() {
            return Vec::new();
        }
        let mut shut = vec![0; self.cells.len()];
        let cell = (self.playable_w / self.width as f32).max(self.playable_h / self.height as f32);
        for &(a, b) in gaps {
            let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
            let reach = 0.5 * (b.0 - a.0).phypot(b.1 - a.1) + 1.5 * cell;
            for idx in self.cells_in_disc(mid.0, mid.1, reach) {
                let (cx, cz) = (idx % self.width, idx / self.width);
                let from = self.cell_to_world(cx, cz);
                for (k, &(dx, dz, _)) in NAV_DIRS.iter().enumerate() {
                    let to = (from.0 + dx as f32 * cell, from.1 + dz as f32 * cell);
                    if segments_cross(from, to, a, b) {
                        shut[idx] |= 1 << k;
                    }
                }
            }
        }
        shut
    }

    /// Whether `idx` is a foot-clearance cell for `agent` (only for infantry).
    fn foot_tight(&self, idx: usize, agent: NavAgent) -> bool {
        agent.is_infantry() && self.foot_clear.get(idx).copied().unwrap_or(false)
    }

    /// The cell under `(wx, wz)` is a foot-clearance cell ([`Self::set_foot_clearance`]).
    pub fn is_foot_clearance_world(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.foot_clear
            .get(cz * self.width + cx)
            .copied()
            .unwrap_or(false)
    }

    /// Stamp the wrecks and built defenses that stop some vehicles (Milestone 70), replacing
    /// the previous ones.
    pub fn set_vehicle_bars(&mut self, bars: &[crate::vehicles::vehicle_crush::VehicleBar]) {
        if bars.is_empty() {
            self.veh_bar.clear();
            self.veh_bar_ring.clear();
            return;
        }
        self.veh_bar = vec![0; self.cells.len()];
        self.veh_bar_ring = vec![0; self.cells.len()];
        let half_cell = 0.5 * self.playable_w / self.width as f32;
        for b in bars {
            let rank = b.tier.rank() + 1;
            let reach =
                (b.shape.half_len.powi(2) + b.shape.half_width.powi(2)).sqrt() + b.pad + half_cell;
            let mut hits = Vec::new();
            self.for_cells_in_disc(b.shape.x, b.shape.z, reach, |nav, idx| {
                let (px, pz) = nav.cell_to_world(idx % nav.width, idx / nav.width);
                hits.push((idx, b.shape.distance(px, pz)));
            });
            for (idx, d) in hits {
                if d <= half_cell {
                    self.veh_bar[idx] = self.veh_bar[idx].max(rank);
                } else if d <= b.pad + 0.25 {
                    self.veh_bar_ring[idx] = self.veh_bar_ring[idx].max(rank);
                }
            }
        }
    }

    /// Cell `idx` lies under a wreck or defense a vehicle of `agent`'s class cannot crush.
    fn veh_barred(&self, idx: usize, agent: NavAgent) -> bool {
        agent
            .crush_tier()
            .is_some_and(|c| self.veh_bar.get(idx).copied().unwrap_or(0) > c.rank() + 1)
    }

    /// The straight leg `a -> b` runs over something `agent` cannot crush.
    pub(crate) fn leg_hits_vehicle_bar(
        &self,
        a: (f32, f32),
        b: (f32, f32),
        agent: NavAgent,
    ) -> bool {
        if self.veh_bar.is_empty() {
            return false;
        }
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let n = (len / 0.5).ceil().max(1.0) as usize;
        (0..=n).any(|i| {
            let t = i as f32 / n as f32;
            let (cx, cz) = self.world_to_cell(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            self.veh_barred(cz * self.width + cx, agent)
        })
    }

    /// Whether `idx` is a vehicle-clearance cell for `agent` (never for infantry).
    fn veh_tight(&self, idx: usize, agent: NavAgent) -> bool {
        agent.crush_tier().is_some_and(|c| {
            self.veh_clear.get(idx).copied().unwrap_or(false)
                || self.veh_bar_ring.get(idx).copied().unwrap_or(0) > c.rank() + 1
                || self.veh_barred(idx, agent)
        })
    }

    /// [`Self::is_blocked_world_for`] without the house mask (M56 BUG-118): for spots a
    /// caller already tests against the exact house footprints, such as a door's step-out
    /// point, which the coarse house cells around the wall would otherwise swallow.
    pub fn is_blocked_world_for_ignoring_houses(
        &self,
        wx: f32,
        wz: f32,
        agent: impl Into<NavAgent>,
    ) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.blocked_idx_terrain(cz * self.width + cx, agent.into())
    }

    fn blocked_idx(&self, idx: usize, agent: NavAgent) -> bool {
        self.house_at(idx)
            || self.blocked_idx_terrain(idx, agent)
            || (agent.is_infantry() && self.pocket_at(idx).is_some())
    }

    /// The way out of the pocket cell `idx` lies in, if it lies in one.
    fn pocket_at(&self, idx: usize) -> Option<(f32, f32)> {
        match self.foot_pocket.get(idx) {
            None | Some(0) => None,
            Some(&k) => self.pocket_exits.get(usize::from(k) - 1).copied(),
        }
    }

    /// Whether `(wx, wz)` lies in a pocket between base structures
    /// ([`Self::set_foot_pockets`]): closed to the planner, open ground to a man in it.
    pub(crate) fn in_foot_pocket(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.pocket_at(cz * self.width + cx).is_some()
    }

    /// Whether a squad on foot at `(wx, wz)` can get anywhere from there.
    pub(crate) fn leads_somewhere(&self, wx: f32, wz: f32) -> bool {
        !self.is_blocked_world_for(wx, wz, NavAgent::Infantry)
            && !self.is_pocket(
                self.foot_anchor_cell(wx, wz, NavAgent::Infantry),
                NavAgent::Infantry,
            )
    }

    /// Milestone 85 (BUG-498): whether a hull driven by `agent` gets anywhere from `(wx, wz)`
    /// over cells that are open to it and clear of every structure
    /// ([`Self::set_vehicle_clearance`]). `shut` collects the cells found to lead nowhere, for
    /// the next question about the same place.
    pub(crate) fn drives_off(
        &self,
        (wx, wz): (f32, f32),
        agent: NavAgent,
        shut: &mut BTreeSet<usize>,
    ) -> bool {
        let clear = |idx: usize| {
            !self.blocked_idx(idx, agent) && !self.veh_clear.get(idx).copied().unwrap_or(false)
        };
        let (cx, cz) = self.world_to_cell(wx, wz);
        let from = cz * self.width + cx;
        if !clear(from) || shut.contains(&from) {
            return false;
        }
        let mut seen = BTreeSet::from([from]);
        let mut open = vec![from];
        while let Some(idx) = open.pop() {
            if seen.len() >= DRIVE_OFF_CELLS {
                return true;
            }
            let (x, z) = (idx % self.width, idx / self.width);
            for (dx, dz) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                let (nx, nz) = (x as isize + dx, z as isize + dz);
                if nx < 0 || nz < 0 || nx as usize >= self.width || nz as usize >= self.height {
                    continue;
                }
                let n = nz as usize * self.width + nx as usize;
                if clear(n) && seen.insert(n) {
                    open.push(n);
                }
            }
        }
        shut.extend(seen);
        false
    }

    /// Milestone 85 (BUG-497): find the pockets between the base structures `discs`
    /// `(x, z, r)` and what else is closed beside them, replacing the previous ones: at most
    /// [`POCKET_CELLS`] open cells no route leads into or out of. Each is closed to the
    /// planner and gets a way out: the nearest open cell a man can walk straight to, `room`
    /// metres off every structure.
    ///
    /// The grid does not step diagonally past a blocked corner. The Company Post of a US
    /// Forces base on Crossing in the Woods stands 1.7 m from its headquarters, wide enough
    /// to walk through, and the one open cell between them had only diagonal neighbours. Its
    /// Captain came out there and never left it: every order ended where he stood.
    pub(crate) fn set_foot_pockets(&mut self, discs: &[(f32, f32, f32)], room: f32) {
        self.foot_pocket.clear();
        self.pocket_exits.clear();
        let agent = NavAgent::InfantryVaulting;
        let cell = (self.playable_w / self.width as f32).max(self.playable_h / self.height as f32);
        let near: BTreeSet<usize> = discs
            .iter()
            .flat_map(|&(x, z, r)| self.cells_in_disc(x, z, r + 2.0 * cell))
            .collect();
        let mut known: BTreeSet<usize> = BTreeSet::new();
        for idx in near {
            if known.contains(&idx) || self.blocked_idx(idx, agent) {
                continue;
            }
            let (cells, whole) = self.open_cells_from(idx, agent, POCKET_CELLS);
            known.extend(cells.iter().copied());
            if !whole {
                continue;
            }
            if self.foot_pocket.is_empty() {
                self.foot_pocket = vec![0; self.cells.len()];
            }
            for &c in &cells {
                let Some(out) = self.way_out_of(c, &cells, discs, room) else {
                    continue;
                };
                let k = match self.pocket_exits.iter().position(|e| *e == out) {
                    Some(k) => k,
                    None => {
                        self.pocket_exits.push(out);
                        self.pocket_exits.len() - 1
                    }
                };
                self.foot_pocket[c] = (k + 1) as u16;
            }
        }
    }

    /// The cells `agent` gets to from cell `from` by the planner's own steps, and whether
    /// these are all of them (no more than `most`).
    fn open_cells_from(&self, from: usize, agent: NavAgent, most: usize) -> (Vec<usize>, bool) {
        let mut seen = vec![from];
        let mut next = 0;
        while next < seen.len() {
            let idx = seen[next];
            next += 1;
            for n in self.steps_out(idx, agent) {
                if seen.contains(&n) {
                    continue;
                }
                if seen.len() == most {
                    return (seen, false);
                }
                seen.push(n);
            }
        }
        (seen, true)
    }

    /// The cells one step of the planner leads `agent` to from cell `idx`.
    fn steps_out(&self, idx: usize, agent: NavAgent) -> impl Iterator<Item = usize> {
        let (x, z) = (idx % self.width, idx / self.width);
        let shut = self.shut_steps(idx, agent);
        let steps = NAV_DIRS.iter().enumerate();
        steps.filter_map(move |(k, &(dx, dz, _))| {
            let nx = x.checked_add_signed(dx).filter(|&nx| nx < self.width)?;
            let nz = z.checked_add_signed(dz).filter(|&nz| nz < self.height)?;
            let n = nz * self.width + nx;
            let corner = dx != 0
                && dz != 0
                && (self.blocked_idx(z * self.width + nx, agent)
                    || self.blocked_idx(nz * self.width + x, agent));
            (shut & (1 << k) == 0 && !corner && !self.blocked_idx(n, agent)).then_some(n)
        })
    }

    /// All the ground routes lead to for a man at `at`, cell by cell ([`Self::on_ground`]).
    pub(crate) fn foot_ground(&self, at: (f32, f32), agent: NavAgent) -> Vec<bool> {
        let (cx, cz) = self.foot_anchor_cell(at.0, at.1, agent);
        let from = cz * self.width + cx;
        let mut ground = vec![false; self.width * self.height];
        ground[from] = true;
        let mut open = vec![from];
        while let Some(idx) = open.pop() {
            for n in self.steps_out(idx, agent) {
                if !std::mem::replace(&mut ground[n], true) {
                    open.push(n);
                }
            }
        }
        ground
    }

    /// Whether a man at `at` stands on `ground` ([`Self::foot_ground`]).
    pub(crate) fn on_ground(&self, ground: &[bool], at: (f32, f32), agent: NavAgent) -> bool {
        let (cx, cz) = self.foot_anchor_cell(at.0, at.1, agent);
        ground.get(cz * self.width + cx).copied().unwrap_or(false)
    }

    /// The middles of the cells within `reach` metres of `at` either way.
    pub(crate) fn foot_cells_near(&self, at: (f32, f32), reach: f32) -> Vec<(f32, f32)> {
        let (x0, z0) = self.world_to_cell(at.0 - reach, at.1 - reach);
        let (x1, z1) = self.world_to_cell(at.0 + reach, at.1 + reach);
        let cells = (z0..=z1).flat_map(|z| (x0..=x1).map(move |x| (x, z)));
        cells.map(|(x, z)| self.cell_to_world(x, z)).collect()
    }

    /// The nearest open cell outside `pocket` a man gets to from cell `from` in a straight
    /// line `room` metres off `discs`; failing that, the nearest one.
    fn way_out_of(
        &self,
        from: usize,
        pocket: &[usize],
        discs: &[(f32, f32, f32)],
        room: f32,
    ) -> Option<(f32, f32)> {
        const REACH: isize = 5;
        let agent = NavAgent::InfantryVaulting;
        let (cx, cz) = (from % self.width, from / self.width);
        let at = self.cell_to_world(cx, cz);
        let mut outside: Vec<(f32, (f32, f32))> = Vec::new();
        for dz in -REACH..=REACH {
            for dx in -REACH..=REACH {
                let (nx, nz) = (cx as isize + dx, cz as isize + dz);
                if nx < 0 || nz < 0 || nx as usize >= self.width || nz as usize >= self.height {
                    continue;
                }
                let n = nz as usize * self.width + nx as usize;
                if pocket.contains(&n)
                    || self.blocked_idx(n, agent)
                    || self.open_cells_from(n, agent, POCKET_CELLS).1
                {
                    continue;
                }
                let to = self.cell_to_world(nx as usize, nz as usize);
                outside.push(((to.0 - at.0).phypot(to.1 - at.1), to));
            }
        }
        outside.sort_by(|a, b| a.0.total_cmp(&b.0));
        let walkable = |to: (f32, f32)| {
            let n = ((to.0 - at.0).phypot(to.1 - at.1) / 0.25).ceil() as i32;
            !self.foot_wall_crossed_pad(at, to, false, 0.05)
                && (0..=n).all(|i| {
                    let t = i as f32 / n as f32;
                    let p = (at.0 + (to.0 - at.0) * t, at.1 + (to.1 - at.1) * t);
                    let (px, pz) = self.world_to_cell(p.0, p.1);
                    let idx = pz * self.width + px;
                    // A cell only a structure closes is open ground outside its rim.
                    let stamped = discs.iter().any(|d| {
                        let c = self.cell_to_world(px, pz);
                        (c.0 - d.0).phypot(c.1 - d.1) <= d.2 + 0.05
                    });
                    (stamped || !self.blocked_idx(idx, agent))
                        && discs
                            .iter()
                            .all(|d| (p.0 - d.0).phypot(p.1 - d.1) >= d.2 + room)
                })
        };
        outside
            .iter()
            .find(|o| walkable(o.1))
            .or(outside.first())
            .map(|o| o.1)
    }

    fn blocked_idx_terrain(&self, idx: usize, agent: NavAgent) -> bool {
        if self.holes[idx] || self.solid_blocks(idx, agent) {
            return true;
        }
        if self.cells[idx] == CELL_BLOCKED {
            return true;
        }
        // Milestone 62: a footbridge deck carries soldiers only.
        if !agent.is_infantry() && self.foot_only.get(idx).copied().unwrap_or(false) {
            return true;
        }
        if self.cells[idx] != CELL_LIGHT {
            return false;
        }
        match agent.crush_tier() {
            None => self.hedge[idx],
            Some(class) => self.crush[idx] > class.rank() + 1,
        }
    }

    /// Clear light fence cells after a tank crushes them or a blast destroys them.
    pub fn clear_vaultable_near(&mut self, wx: f32, wz: f32, radius: f32) {
        self.for_cells_in_disc(wx, wz, radius, |nav, idx| {
            if nav.cells[idx] == CELL_LIGHT {
                nav.cells[idx] = CELL_OPEN;
                nav.crush[idx] = CRUSH_NONE;
                nav.hedge[idx] = false;
            }
        });
    }

    /// Re-derive the light cells around `(wx, wz)` from the props still standing, after
    /// props within `radius` were crushed, blasted or breached.
    pub fn restamp_cover_near(&mut self, objects: &[CoverObject], wx: f32, wz: f32, radius: f32) {
        let reach = radius + RESTAMP_MARGIN_M;
        self.clear_vaultable_near(wx, wz, reach);
        for obj in objects {
            let near = (obj.x - wx).powi(2) + (obj.z - wz).powi(2)
                <= (reach + obj.half_len + obj.half_depth).powi(2);
            if near && obj.destructible {
                self.stamp_object(obj, Some((wx, wz, reach)));
            }
        }
        // BUG-677: a railway car shot to pieces opens the ground it stood on.
        if !self.cover_solids.is_empty() {
            let standing: std::collections::BTreeSet<u32> =
                objects.iter().map(|o| o.entity_id).collect();
            let gone: Vec<u32> = self.cover_solids.difference(&standing).copied().collect();
            if !gone.is_empty() {
                self.cover_solids.retain(|id| standing.contains(id));
                self.remove_solids(&gone);
            }
        }
        // Milestone 60: a wall piece whose cover prop is gone no longer stops anyone.
        if self.foot_walls.iter().any(|w| w.breakable) {
            let standing: std::collections::BTreeSet<u32> =
                objects.iter().map(|o| o.entity_id).collect();
            let before = self.foot_walls.len();
            self.foot_walls
                .retain(|w| !w.breakable || standing.contains(&w.entity_id));
            if self.foot_walls.len() != before {
                self.rebuild_foot_index();
            }
        }
    }

    fn for_cells_in_disc(
        &mut self,
        wx: f32,
        wz: f32,
        radius: f32,
        mut f: impl FnMut(&mut Self, usize),
    ) {
        for idx in self.cells_in_disc(wx, wz, radius) {
            f(self, idx);
        }
    }

    /// The cells whose centre lies within `radius` of `(wx, wz)`, row by row.
    fn cells_in_disc(&self, wx: f32, wz: f32, radius: f32) -> Vec<usize> {
        let (cx, cz) = self.world_to_cell(wx, wz);
        let cell_m = (self.playable_w / self.width as f32).max(1.0);
        let r = (radius / cell_m).ceil() as isize + 1;
        let mut cells = Vec::new();
        for dz in -r..=r {
            for dx in -r..=r {
                let nx = cx as isize + dx;
                let nz = cz as isize + dz;
                if nx < 0 || nz < 0 || nx as usize >= self.width || nz as usize >= self.height {
                    continue;
                }
                let (px, pz) = self.cell_to_world(nx as usize, nz as usize);
                let d2 = (px - wx) * (px - wx) + (pz - wz) * (pz - wz);
                if d2 <= radius * radius {
                    cells.push(nz as usize * self.width + nx as usize);
                }
            }
        }
        cells
    }

    /// Block or unblock a circular base structure footprint so infantry path cleanly
    /// around HQs, barracks, depots, and bunkers instead of walking through them.
    pub fn set_obstacle_disc(&mut self, wx: f32, wz: f32, radius: f32, blocked: bool) {
        self.for_cells_in_disc(wx, wz, radius, |nav, idx| {
            if blocked {
                nav.cells[idx] = CELL_BLOCKED;
                nav.crush[idx] = CRUSH_NONE;
                nav.hedge[idx] = false;
            } else if nav.cells[idx] == CELL_BLOCKED {
                nav.cells[idx] = CELL_OPEN;
            }
        });
    }

    /// Block or unblock a rotated rectangle: centre `(wx, wz)`, half extents `half_w` along
    /// its local x axis (at `yaw` from world +x toward +z) and `half_d` along its local z.
    pub fn set_obstacle_rect(
        &mut self,
        wx: f32,
        wz: f32,
        half_w: f32,
        half_d: f32,
        yaw: f32,
        blocked: bool,
    ) {
        let reach = (half_w * half_w + half_d * half_d).sqrt();
        let (c, s) = (yaw.pcos(), yaw.psin());
        let (w, h, pw, ph) = (self.width, self.height, self.playable_w, self.playable_h);
        let (cx, cz) = self.world_to_cell(wx, wz);
        let cell_m = (pw / w as f32).max(0.25);
        let r = (reach / cell_m).ceil() as isize + 1;
        for dz in -r..=r {
            for dx in -r..=r {
                let nx = cx as isize + dx;
                let nz = cz as isize + dz;
                if nx < 0 || nz < 0 || nx as usize >= w || nz as usize >= h {
                    continue;
                }
                let px = -pw * 0.5 + (nx as f32 + 0.5) / w as f32 * pw;
                let pz = -ph * 0.5 + (nz as f32 + 0.5) / h as f32 * ph;
                let (ox, oz) = (px - wx, pz - wz);
                let lx = ox * c + oz * s;
                let lz = -ox * s + oz * c;
                if lx.abs() > half_w || lz.abs() > half_d {
                    continue;
                }
                let idx = nz as usize * w + nx as usize;
                if blocked {
                    self.cells[idx] = CELL_BLOCKED;
                    self.crush[idx] = CRUSH_NONE;
                    self.hedge[idx] = false;
                } else if self.cells[idx] == CELL_BLOCKED {
                    self.cells[idx] = CELL_OPEN;
                }
            }
        }
    }

    /// Milestone 62 (BUG-180): open the deck of a bridge over ground the terrain blocks.
    ///
    /// The deck is the box centred on `(wx, wz)`, `half_len` along `(sin yaw, cos yaw)`.
    /// Retail scenarios bake most decks passable; some (the Hürtgen Forest stone bridge,
    /// the Port of Hamburg footbridge) leave the water under the span blocked and rely on
    /// the bridge itself. The deck opens only when walkable ground lies at both ends:
    /// a scenery bridge that leads off the map stays closed. `foot_only` (a footbridge)
    /// opens the cells to soldiers alone. Returns how many cells it opened.
    pub fn lay_bridge_deck(
        &mut self,
        wx: f32,
        wz: f32,
        yaw: f32,
        half_len: f32,
        half_width: f32,
        foot_only: bool,
    ) -> usize {
        let (s, c) = yaw.psin_cos();
        let at =
            |along: f32, across: f32| (wx + s * along + c * across, wz + c * along - s * across);
        let cell_of = |nav: &Self, along: f32, across: f32| {
            let (x, z) = at(along, across);
            let (cx, cz) = nav.world_to_cell(x, z);
            cz * nav.width + cx
        };
        // How far along the centre line each bank's first walkable ground lies: from 4 m
        // inside the end to [`BRIDGE_BANK_REACH_M`] past it.
        let bank = |nav: &Self, sign: f32| {
            let from = (half_len - 4.0).max(0.0);
            (0..=((BRIDGE_BANK_REACH_M + half_len - from) as i32))
                .map(|k| from + k as f32)
                .find(|&a| nav.cells[cell_of(nav, sign * a, 0.0)] != CELL_BLOCKED)
        };
        let (Some(fore), Some(aft)) = (bank(self, 1.0), bank(self, -1.0)) else {
            return 0;
        };
        // A hull keeps a metre off each rail; a footbridge is one file wide.
        let lane = if foot_only {
            half_width.max(0.5)
        } else {
            (half_width - 1.0).max(0.5)
        };
        let across_steps = (lane / 0.5).ceil() as i32;
        let mut opened = 0;
        let mut a = -aft;
        while a <= fore {
            for j in -across_steps..=across_steps {
                let idx = cell_of(self, a, (j as f32 * 0.5).clamp(-lane, lane));
                if self.cells[idx] == CELL_BLOCKED {
                    self.cells[idx] = CELL_OPEN;
                    self.crush[idx] = CRUSH_NONE;
                    self.hedge[idx] = false;
                    if foot_only {
                        if self.foot_only.len() != self.cells.len() {
                            self.foot_only = vec![false; self.cells.len()];
                        }
                        self.foot_only[idx] = true;
                    }
                    opened += 1;
                }
            }
            a += 0.5;
        }
        opened
    }

    /// The cell under `(wx, wz)` is a footbridge deck: open to soldiers, closed to vehicles.
    pub fn is_foot_only_world(&self, wx: f32, wz: f32) -> bool {
        let (cx, cz) = self.world_to_cell(wx, wz);
        self.foot_only
            .get(cz * self.width + cx)
            .copied()
            .unwrap_or(false)
    }

    /// Close every cell of a box (Milestone 44 collapsed bridge spans) and return what they
    /// held, `(index, cell, crush, hedge)`, for [`Self::restore_cells`]. The box is centred
    /// on `(wx, wz)`, `half_len` along `(sin yaw, cos yaw)` and `half_width` across.
    pub fn close_box_saving(
        &mut self,
        wx: f32,
        wz: f32,
        yaw: f32,
        half_len: f32,
        half_width: f32,
    ) -> Vec<(u32, u8, u8, bool)> {
        let reach = (half_len * half_len + half_width * half_width).sqrt();
        let (s, c) = yaw.psin_cos();
        let (w, h, pw, ph) = (self.width, self.height, self.playable_w, self.playable_h);
        let (cx, cz) = self.world_to_cell(wx, wz);
        let cell_m = (pw / w as f32).max(0.25);
        let r = (reach / cell_m).ceil() as isize + 1;
        let mut saved = Vec::new();
        for dz in -r..=r {
            for dx in -r..=r {
                let nx = cx as isize + dx;
                let nz = cz as isize + dz;
                if nx < 0 || nz < 0 || nx as usize >= w || nz as usize >= h {
                    continue;
                }
                let px = -pw * 0.5 + (nx as f32 + 0.5) / w as f32 * pw;
                let pz = -ph * 0.5 + (nz as f32 + 0.5) / h as f32 * ph;
                let (ox, oz) = (px - wx, pz - wz);
                let along = ox * s + oz * c;
                let across = ox * c - oz * s;
                if along.abs() > half_len || across.abs() > half_width {
                    continue;
                }
                let idx = nz as usize * w + nx as usize;
                saved.push((
                    idx as u32,
                    self.cells[idx],
                    self.crush[idx],
                    self.hedge[idx],
                ));
                self.cells[idx] = CELL_BLOCKED;
                self.crush[idx] = CRUSH_NONE;
                self.hedge[idx] = false;
            }
        }
        saved
    }

    /// Put cells back as [`Self::close_box_saving`] found them.
    pub fn restore_cells(&mut self, saved: &[(u32, u8, u8, bool)]) {
        for &(idx, cell, crush, hedge) in saved {
            let i = idx as usize;
            if i < self.cells.len() {
                self.cells[i] = cell;
                self.crush[i] = crush;
                self.hedge[i] = hedge;
            }
        }
    }

    fn world_to_cell(&self, wx: f32, wz: f32) -> (usize, usize) {
        let fx = ((wx + self.playable_w * 0.5) / self.playable_w * self.width as f32)
            .clamp(0.0, (self.width - 1) as f32);
        let fz = ((wz + self.playable_h * 0.5) / self.playable_h * self.height as f32)
            .clamp(0.0, (self.height - 1) as f32);
        (fx as usize, fz as usize)
    }

    fn cell_to_world(&self, cx: usize, cz: usize) -> (f32, f32) {
        let wx = -self.playable_w * 0.5 + (cx as f32 + 0.5) / self.width as f32 * self.playable_w;
        let wz = -self.playable_h * 0.5 + (cz as f32 + 0.5) / self.height as f32 * self.playable_h;
        (wx, wz)
    }

    fn nearest_passable(&self, cx: usize, cz: usize, agent: NavAgent) -> Option<(usize, usize)> {
        self.nearest_cell((cx, cz), |idx| !self.blocked_idx(idx, agent))
    }

    /// The cell a route to a goal in `(cx, cz)` ends in: that one, or the nearest that is open
    /// to `agent` and, for a hull, has room for it.
    fn goal_cell(&self, cx: usize, cz: usize, agent: NavAgent) -> Option<(usize, usize)> {
        self.nearest_cell((cx, cz), |idx| {
            !self.blocked_idx(idx, agent) && !self.no_room(idx, agent)
        })
        .or_else(|| self.nearest_passable(cx, cz, agent))
    }

    /// No hull has room anywhere in cell `idx`.
    fn no_room(&self, idx: usize, agent: NavAgent) -> bool {
        !agent.is_infantry() && self.hull_closed.get(idx).copied().unwrap_or(false)
    }

    /// The nearest cell to `(cx, cz)` that is `open`, at most ten off.
    fn nearest_cell(
        &self,
        (cx, cz): (usize, usize),
        open: impl Fn(usize) -> bool,
    ) -> Option<(usize, usize)> {
        if open(cz * self.width + cx) {
            return Some((cx, cz));
        }
        for r in 1..=10isize {
            // The nearest of the ring, not its first corner (Milestone 71).
            let mut best: Option<(isize, (usize, usize))> = None;
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dz.abs() != r {
                        continue;
                    }
                    let nx = cx as isize + dx;
                    let nz = cz as isize + dz;
                    if nx >= 0
                        && nz >= 0
                        && (nx as usize) < self.width
                        && (nz as usize) < self.height
                        && open(nz as usize * self.width + nx as usize)
                        && best.is_none_or(|b| dx * dx + dz * dz < b.0)
                    {
                        best = Some((dx * dx + dz * dz, (nx as usize, nz as usize)));
                    }
                }
            }
            if let Some((_, at)) = best {
                return Some(at);
            }
        }
        None
    }

    /// The centre of the cell nearest `from` (rings out to `max_cells`) that `agent` can walk
    /// to from `anchor`, or `None`. Milestone 29: walk-on call-ins that enter on a blocked
    /// map-edge strip finish their entry here instead of freezing on the strip.
    pub fn nearest_reachable_world(
        &self,
        from: (f32, f32),
        anchor: (f32, f32),
        agent: impl Into<NavAgent>,
        max_cells: isize,
    ) -> Option<(f32, f32)> {
        let agent = agent.into();
        let reach = self.flood(anchor.0, anchor.1, Some(agent));
        self.nearest_in_reach(&reach, from, max_cells)
    }

    /// No route to the goal (it sits in another walled-off region, or inside a blocked
    /// block): plan to the nearest cell within [`UNREACHABLE_GOAL_SNAP_CELLS`] of it that
    /// the agent can reach. The old straight-line fallback drove units into the wall at
    /// full speed for the rest of the match (Milestone 29 soak). Nothing that near: the
    /// nearest one there is ([`Self::nearest_reached`]).
    fn path_to_nearest_reachable(
        &self,
        sx: f32,
        sz: f32,
        gx: f32,
        gz: f32,
        goal_idx: usize,
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let reach = self.flood(sx, sz, Some(agent));
        if reach.walkable(goal_idx) {
            // The open list emptied with the goal in the flood: the two disagree only on a
            // start cell that snapped elsewhere. Head straight there, as before.
            return vec![(gx, gz)];
        }
        if reach.mask[goal_idx] {
            return self.path_up_to_fence((sx, sz), (gx, gz), &reach, agent);
        }
        let near = self.nearest_in_reach(&reach, (gx, gz), UNREACHABLE_GOAL_SNAP_CELLS);
        // Walled in, and the goal lies outside: straight on, until its guard finds it the way
        // over what holds it ([`Self::pocket_exit`]). A cell in there would be the end of its
        // walk: a retreat that ends where it began.
        let (acx, acz) = self.foot_anchor_cell(sx, sz, agent);
        if near.is_none()
            && agent.is_infantry()
            && self.small_pocket(acx, acz, agent, POCKET_CELLS).is_some()
        {
            return vec![(gx, gz)];
        }
        match near.or_else(|| self.nearest_reached(&reach, (gx, gz))) {
            Some(open) => {
                let (ox, oz) = self.world_to_cell(open.0, open.1);
                let (scx, scz) = self.world_to_cell(sx, sz);
                if (ox, oz) == (scx, scz) {
                    let held = agent.is_infantry()
                        && self.small_pocket(scx, scz, agent, POCKET_CELLS).is_some();
                    vec![if held { (gx, gz) } else { open }]
                } else {
                    // Reachable by construction, so this search does not come back here
                    // (out of budget, it carries on from its best cell: Milestone 49).
                    // Should the two ever disagree, the walker stays where he is.
                    self.find_path_inner(sx, sz, open.0, open.1, agent, ASTAR_NODE_BUDGET, false)
                }
            }
            None => vec![(gx, gz)],
        }
    }

    /// Milestone 85 (BUG-489): the way to a goal whose cell lies in a fence. No step leads
    /// into such a cell, so the search finds nothing, and the squad used to walk straight at
    /// the goal, whatever lay between: Combat Engineers on Crossing in the Woods ran into the
    /// edge of a wood and slid to and fro along it until the stall guard stopped them. It
    /// walks to the nearest open cell beside the fence and steps up to the goal from there.
    fn path_up_to_fence(
        &self,
        from: (f32, f32),
        goal: (f32, f32),
        reach: &NavReach,
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let (cx, cz) = self.world_to_cell(goal.0, goal.1);
        let mut beside: Vec<(f32, (f32, f32))> = Vec::new();
        for z in cz.saturating_sub(1)..=(cz + 1).min(self.height - 1) {
            for x in cx.saturating_sub(1)..=(cx + 1).min(self.width - 1) {
                if reach.walkable(z * self.width + x) {
                    let at = self.cell_to_world(x, z);
                    beside.push((crate::dist_sq(at.0, at.1, goal.0, goal.1), at));
                }
            }
        }
        beside.sort_by(|a, b| a.0.total_cmp(&b.0));
        let steps_up = |at: (f32, f32)| self.leg_clear_for(at, goal, agent);
        let Some(&(_, open)) = beside
            .iter()
            .find(|b| steps_up(b.1))
            .or_else(|| beside.first())
        else {
            return vec![goal];
        };
        let start = self.world_to_cell(from.0, from.1);
        let mut path = if self.world_to_cell(open.0, open.1) == start {
            Vec::new()
        } else {
            self.find_path_inner(
                from.0,
                from.1,
                open.0,
                open.1,
                agent,
                ASTAR_NODE_BUDGET,
                false,
            )
        };
        if path.is_empty() || steps_up(open) {
            path.push(if steps_up(open) { goal } else { open });
        }
        path
    }

    /// Milestone 62 (BUG-189): the centre of the cell a route from `(wx, wz)` starts on
    /// (the walker's side of a fence, then the nearest passable cell), or `None` on a grid
    /// with no passable cell. A unit set down at `(wx, wz)` can go wherever that cell can.
    pub(crate) fn plan_start_world(&self, wx: f32, wz: f32, agent: NavAgent) -> Option<(f32, f32)> {
        let (cx, cz) = self.foot_anchor_cell(wx, wz, agent);
        self.nearest_passable(cx, cz, agent)
            .map(|(x, z)| self.cell_to_world(x, z))
    }

    /// Milestone 62 (BUG-189): the cell centre of `reach` within `radius` of `centre` that
    /// `score` rates lowest (`None` from `score` rules a cell out). Ties keep the first
    /// cell in row order, so the answer is the same on every machine.
    pub(crate) fn best_reach_cell(
        &self,
        reach: &NavReach,
        centre: (f32, f32),
        radius: f32,
        score: impl Fn(f32, f32) -> Option<f32>,
    ) -> Option<(f32, f32)> {
        let (x0, z0) = self.world_to_cell(centre.0 - radius, centre.1 - radius);
        let (x1, z1) = self.world_to_cell(centre.0 + radius, centre.1 + radius);
        let mut best: Option<(f32, (f32, f32))> = None;
        for cz in z0..=z1 {
            for cx in x0..=x1 {
                if !reach
                    .mask
                    .get(cz * self.width + cx)
                    .copied()
                    .unwrap_or(false)
                {
                    continue;
                }
                let (wx, wz) = self.cell_to_world(cx, cz);
                let (dx, dz) = (wx - centre.0, wz - centre.1);
                if dx * dx + dz * dz > radius * radius {
                    continue;
                }
                if let Some(v) = score(wx, wz)
                    && best.is_none_or(|b| v < b.0)
                {
                    best = Some((v, (wx, wz)));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Milestone 85 (BUG-489): the centre of the cell of `reach` nearest to `to`, however far
    /// off (`None` when nothing is in reach). A squad sent into the middle of a lake or a
    /// wood forty metres wide used to walk straight at it from wherever it stood, through
    /// whatever lay between, and ran on the spot at the first hedge.
    fn nearest_reached(&self, reach: &NavReach, to: (f32, f32)) -> Option<(f32, f32)> {
        (0..self.cells.len())
            .filter(|&idx| reach.walkable(idx))
            .map(|idx| self.cell_to_world(idx % self.width, idx / self.width))
            .min_by(|a, b| {
                let far = |p: &(f32, f32)| crate::dist_sq(p.0, p.1, to.0, to.1);
                far(a).total_cmp(&far(b))
            })
    }

    fn nearest_in_reach(
        &self,
        reach: &NavReach,
        from: (f32, f32),
        max_cells: isize,
    ) -> Option<(f32, f32)> {
        let (cx, cz) = self.world_to_cell(from.0, from.1);
        for r in 0..=max_cells {
            let mut best: Option<(f32, usize, usize)> = None;
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dz.abs() != r {
                        continue;
                    }
                    let nx = cx as isize + dx;
                    let nz = cz as isize + dz;
                    if nx < 0 || nz < 0 || nx as usize >= self.width || nz as usize >= self.height {
                        continue;
                    }
                    let idx = nz as usize * self.width + nx as usize;
                    if !reach.walkable(idx) {
                        continue;
                    }
                    let d2 = (dx * dx + dz * dz) as f32;
                    if best.is_none_or(|b| d2 < b.0) {
                        best = Some((d2, nx as usize, nz as usize));
                    }
                }
            }
            if let Some((_, x, z)) = best {
                return Some(self.cell_to_world(x, z));
            }
        }
        None
    }

    /// Every cell a ground unit can reach from `(wx, wz)` (snapped to the nearest passable
    /// cell) through unblocked cells, as a flood fill over the four neighbours. Crushable
    /// props count as open here; see [`Self::reach_from_for`] for one agent.
    pub fn reach_from(&self, wx: f32, wz: f32) -> NavReach {
        self.flood(wx, wz, None)
    }

    /// [`Self::reach_from`] for one agent: hedgerows stop infantry, heavier props stop
    /// lighter vehicles.
    pub fn reach_from_for(&self, wx: f32, wz: f32, agent: impl Into<NavAgent>) -> NavReach {
        self.flood(wx, wz, Some(agent.into()))
    }

    fn flood(&self, wx: f32, wz: f32, agent: Option<NavAgent>) -> NavReach {
        let blocked = |idx: usize| match agent {
            Some(a) => self.blocked_idx(idx, a),
            None => {
                self.cells[idx] == CELL_BLOCKED
                    || self.holes[idx]
                    || self.house_at(idx)
                    || self.solid_hard(idx)
            }
        };
        let mut mask = vec![false; self.cells.len()];
        let mut fenced = Vec::new();
        // On foot the fill starts where a route would: on the walker's side of a fence.
        let (cx, cz) = match agent {
            Some(a) => self.foot_anchor_cell(wx, wz, a),
            None => self.world_to_cell(wx, wz),
        };
        if let Some((sx, sz)) =
            self.nearest_passable(cx, cz, agent.unwrap_or(NavAgent::HeavyTracked))
        {
            let mut queue = std::collections::VecDeque::new();
            mask[sz * self.width + sx] = true;
            queue.push_back((sx, sz));
            while let Some((x, z)) = queue.pop_front() {
                let foot = agent.map_or(0, |a| self.shut_steps(z * self.width + x, a));
                for (k, &(dx, dz, _)) in NAV_DIRS.iter().take(4).enumerate() {
                    let nx = x as isize + dx;
                    let nz = z as isize + dz;
                    if nx < 0 || nz < 0 || nx as usize >= self.width || nz as usize >= self.height {
                        continue;
                    }
                    if foot & (1 << k) != 0 {
                        continue;
                    }
                    let idx = nz as usize * self.width + nx as usize;
                    if !mask[idx] && !blocked(idx) {
                        mask[idx] = true;
                        queue.push_back((nx as usize, nz as usize));
                    }
                }
            }
        }
        // Milestone 60: a 2 m cell whose centre lies in a fence is cut off from every
        // neighbour, yet a man stands in the half of it on his side. It counts as reached
        // when a neighbour is, so a point beside a fence is not reported as walled off.
        if let Some(a) = agent.filter(|a| a.is_infantry() && !self.foot_cell_start.is_empty()) {
            let vaulting = a == NavAgent::InfantryVaulting;
            for idx in 0..mask.len() {
                if mask[idx] || self.foot_walls_in_cell(idx).is_empty() || blocked(idx) {
                    continue;
                }
                let (x, z) = (idx % self.width, idx / self.width);
                let (wx, wz) = self.cell_to_world(x, z);
                if !self.is_foot_wall_world_for(wx, wz, vaulting) {
                    continue;
                }
                let near = NAV_DIRS.iter().take(4).any(|&(dx, dz, _)| {
                    let (nx, nz) = (x as isize + dx, z as isize + dz);
                    nx >= 0
                        && nz >= 0
                        && (nx as usize) < self.width
                        && (nz as usize) < self.height
                        && mask[nz as usize * self.width + nx as usize]
                });
                if near {
                    fenced.push(idx);
                }
            }
            for &idx in &fenced {
                mask[idx] = true;
            }
        }
        NavReach {
            width: self.width,
            height: self.height,
            playable_w: self.playable_w,
            playable_h: self.playable_h,
            mask,
            fenced,
        }
    }

    /// The cells `agent` can walk to from cell `(cx, cz)`, when there are no more than
    /// `max_cells` of them.
    fn small_pocket(
        &self,
        cx: usize,
        cz: usize,
        agent: NavAgent,
        max_cells: usize,
    ) -> Option<Vec<(usize, usize)>> {
        let mut cells = vec![(cx, cz)];
        let mut at = 0;
        while at < cells.len() {
            let (x, z) = cells[at];
            at += 1;
            let foot = self.shut_steps(z * self.width + x, agent);
            for (k, &(dx, dz, _)) in NAV_DIRS.iter().take(4).enumerate() {
                let (nx, nz) = (x as isize + dx, z as isize + dz);
                if foot & (1 << k) != 0
                    || nx < 0
                    || nz < 0
                    || nx as usize >= self.width
                    || nz as usize >= self.height
                {
                    continue;
                }
                let n = (nx as usize, nz as usize);
                if self.blocked_idx(n.1 * self.width + n.0, agent) || cells.contains(&n) {
                    continue;
                }
                if cells.len() == max_cells {
                    return None;
                }
                cells.push(n);
            }
        }
        Some(cells)
    }

    /// Milestone 71 (BUG-308): the way out for a squad on foot that stands walled in. When
    /// the ground it can walk to is a pocket of at most [`POCKET_CELLS`] cells (sandbags and
    /// wire went up round it), the centre of the nearest open cell outside, within
    /// [`POCKET_HOP_CELLS`]. Never through a house or a wall no soldier can hop.
    pub(crate) fn pocket_exit(&self, wx: f32, wz: f32, agent: NavAgent) -> Option<(f32, f32)> {
        let over = |to: (f32, f32)| {
            let through_house = (1..8).any(|i| {
                let t = i as f32 / 8.0;
                self.is_house_world(wx + (to.0 - wx) * t, wz + (to.1 - wz) * t)
            });
            let free = !through_house && !self.foot_wall_crossed_pad((wx, wz), to, true, 0.05);
            free.then_some(to)
        };
        self.nearest_outside_pocket((wx, wz), agent, POCKET_HOP_CELLS, &over)
    }

    /// Milestone 85 (BUG-497): the same for one that walks: a spot on the nearest open cell
    /// outside the pocket it gets to in a straight line over open ground, within
    /// [`POCKET_WALK_CELLS`]. Not always the cell's centre: where no step leads from one
    /// centre to the next, a wall stands beside the line through them. Always a spot the
    /// planner starts on that cell from (BUG-564): one a wall cut off from its centre counted
    /// to the pocket still.
    fn walk_out(&self, wx: f32, wz: f32, agent: NavAgent) -> Option<(f32, f32)> {
        const BESIDE_M: f32 = 0.7;
        let vaulting = agent == NavAgent::InfantryVaulting;
        let open = |to: (f32, f32)| {
            let n = ((to.0 - wx).phypot(to.1 - wz) / 0.5).ceil().max(1.0);
            !self.foot_wall_crossed_pad((wx, wz), to, vaulting, 0.05)
                && (1..=n as i32).all(|i| {
                    let t = i as f32 / n;
                    let (x, z) = (wx + (to.0 - wx) * t, wz + (to.1 - wz) * t);
                    !self.is_blocked_world_for(x, z, agent)
                })
        };
        self.nearest_outside_pocket((wx, wz), agent, POCKET_WALK_CELLS, &|c| {
            let cell = self.world_to_cell(c.0, c.1);
            [0.0, BESIDE_M, -BESIDE_M]
                .into_iter()
                .flat_map(|dx| [0.0, BESIDE_M, -BESIDE_M].map(|dz| (c.0 + dx, c.1 + dz)))
                .find(|&p| open(p) && self.foot_anchor_cell(p.0, p.1, agent) == cell)
        })
    }

    /// The way out for a squad on foot at `(wx, wz)` in a pocket of at most [`POCKET_CELLS`]
    /// cells: the spot it `gets_to` on the nearest open cell (given by its centre) at most
    /// `reach` cells off that lies in none.
    fn nearest_outside_pocket(
        &self,
        (wx, wz): (f32, f32),
        agent: NavAgent,
        reach: isize,
        gets_to: &dyn Fn((f32, f32)) -> Option<(f32, f32)>,
    ) -> Option<(f32, f32)> {
        if !agent.is_infantry() {
            return None;
        }
        let (cx, cz) = self.foot_anchor_cell(wx, wz, agent);
        let (cx, cz) = self.nearest_passable(cx, cz, agent)?;
        let pocket = self.small_pocket(cx, cz, agent, POCKET_CELLS)?;
        let mut best: Option<(f32, (f32, f32))> = None;
        for z in (cz as isize - reach).max(0)..=(cz as isize + reach).min(self.height as isize - 1)
        {
            for x in
                (cx as isize - reach).max(0)..=(cx as isize + reach).min(self.width as isize - 1)
            {
                let (x, z) = (x as usize, z as usize);
                if pocket.contains(&(x, z)) || self.blocked_idx(z * self.width + x, agent) {
                    continue;
                }
                let at = self.cell_to_world(x, z);
                let d2 = (at.0 - wx).powi(2) + (at.1 - wz).powi(2);
                if best.is_some_and(|b| d2 >= b.0) {
                    continue;
                }
                if let Some(spot) = gets_to(at)
                    && self.small_pocket(x, z, agent, POCKET_CELLS).is_none()
                {
                    best = Some((d2, spot));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Something that stops `agent` stands in one of the cells round this one that `beside`
    /// names: 0 to 4 those at its sides, 4 to 8 those at its corners.
    fn near_blocked(
        &self,
        cx: usize,
        cz: usize,
        agent: NavAgent,
        beside: std::ops::Range<usize>,
    ) -> bool {
        for &(dx, dz, _) in &NAV_DIRS[beside] {
            let nx = cx as isize + dx;
            let nz = cz as isize + dz;
            if nx < 0 || nz < 0 || nx as usize >= self.width || nz as usize >= self.height {
                continue;
            }
            let idx = nz as usize * self.width + nx as usize;
            if self.cells[idx] == CELL_BLOCKED
                || self.holes[idx]
                || self.house_at(idx)
                || self.solid_blocks(idx, agent)
                || (self.cells[idx] == CELL_LIGHT && self.blocked_idx(idx, agent))
            {
                return true;
            }
        }
        false
    }

    /// Moving from `(ax, az)` to `(bx, bz)` crosses a blocked cell for `agent`, including a
    /// diagonal squeeze between two blocked corner cells.
    pub fn step_blocked_for(
        &self,
        ax: f32,
        az: f32,
        bx: f32,
        bz: f32,
        agent: impl Into<NavAgent>,
    ) -> bool {
        let agent = agent.into();
        let (x0, z0) = self.world_to_cell(ax, az);
        let (x1, z1) = self.world_to_cell(bx, bz);
        if self.blocked_idx(z1 * self.width + x1, agent) {
            return true;
        }
        if x0 != x1 && z0 != z1 {
            return self.blocked_idx(z0 * self.width + x1, agent)
                && self.blocked_idx(z1 * self.width + x0, agent);
        }
        false
    }

    /// The straight leg `a → b` stays on ground `agent` may stand on: no blocked cell under
    /// the true segment, however small the corner it clips, and, on foot, no wall piece
    /// across it. This is the leg a unit really drives, from wherever it happens to be
    /// (Milestone 62, BUG-182). The planner's pulled lines must pass it too (Milestone 71).
    pub fn leg_clear_for(&self, a: (f32, f32), b: (f32, f32), agent: impl Into<NavAgent>) -> bool {
        let agent = agent.into();
        self.cells_clear_under(a, b, |idx| self.blocked_idx(idx, agent))
            && !(agent.is_infantry()
                && self.foot_wall_crossed(a, b, agent == NavAgent::InfantryVaulting))
    }

    /// The first cell closed to a soldier on a way of his own under the straight leg `a → b`,
    /// but for the one it starts in (Milestone 85, BUG-573). A pocket is no obstacle to him,
    /// nor are the blocked cells whose centre `open` names: under a flag or a base structure,
    /// which he goes round himself.
    pub(crate) fn soldier_cell_under(
        &self,
        (a, b): ((f32, f32), (f32, f32)),
        agent: NavAgent,
        open: impl Fn((f32, f32)) -> bool,
    ) -> Option<usize> {
        self.first_cell_under(a, b, |idx| self.shuts_out_soldier(idx, agent, &open))
    }

    /// The cell `p` lies in when it is closed to him.
    pub(crate) fn soldier_cell_at(
        &self,
        p: (f32, f32),
        agent: NavAgent,
        open: impl Fn((f32, f32)) -> bool,
    ) -> Option<usize> {
        let (cx, cz) = self.world_to_cell(p.0, p.1);
        Some(cz * self.width + cx).filter(|&idx| self.shuts_out_soldier(idx, agent, open))
    }

    fn shuts_out_soldier(
        &self,
        idx: usize,
        agent: NavAgent,
        open: impl Fn((f32, f32)) -> bool,
    ) -> bool {
        self.blocked_idx(idx, agent)
            && self.pocket_at(idx).is_none()
            && !open(self.cell_to_world(idx % self.width, idx / self.width))
    }

    /// The closed cells ([`Self::soldier_cell_under`]) that hang together with `idx`, at most
    /// `reach` cells from it either way; and, `out` metres off the corners of their block, the
    /// spots where a man turns on his way round it.
    pub(crate) fn soldier_cells_round(
        &self,
        idx: usize,
        agent: NavAgent,
        (out, reach): (f32, usize),
        open: impl Fn((f32, f32)) -> bool,
    ) -> (BTreeSet<usize>, Vec<(f32, f32)>) {
        let (w, h) = (self.width as isize, self.height as isize);
        let (x0, z0) = ((idx % self.width) as isize, (idx / self.width) as isize);
        let shut = |x: isize, z: isize| {
            (0..w).contains(&x)
                && (0..h).contains(&z)
                && self.shuts_out_soldier((z * w + x) as usize, agent, &open)
        };
        let mut block = BTreeSet::from([idx]);
        let mut edge = vec![(x0, z0)];
        let mut corners = Vec::new();
        let half = (
            self.playable_w / self.width as f32 * 0.5 + out,
            self.playable_h / self.height as f32 * 0.5 + out,
        );
        while let Some((x, z)) = edge.pop() {
            let (cx, cz) = self.cell_to_world(x as usize, z as usize);
            for (dx, dz) in [(1, 1), (1, -1), (-1, -1), (-1, 1)] {
                if !shut(x + dx, z) && !shut(x, z + dz) && !shut(x + dx, z + dz) {
                    corners.push((cx + dx as f32 * half.0, cz + dz as f32 * half.1));
                }
            }
            for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                let near = nx.abs_diff(x0) <= reach && nz.abs_diff(z0) <= reach;
                if near && shut(nx, nz) && block.insert((nz * w + nx) as usize) {
                    edge.push((nx, nz));
                }
            }
        }
        (block, corners)
    }

    /// No cell under the straight leg `a → b`, but for the one it starts in, is `shut`.
    fn cells_clear_under(
        &self,
        a: (f32, f32),
        b: (f32, f32),
        shut: impl Fn(usize) -> bool,
    ) -> bool {
        self.first_cell_under(a, b, shut).is_none()
    }

    /// The first cell under the straight leg `a → b`, but for the one it starts in, that is
    /// `shut`.
    fn first_cell_under(
        &self,
        a: (f32, f32),
        b: (f32, f32),
        shut: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        // Walk the cells under the segment in order. `t` runs from 0 at `a` to 1 at `b`.
        let (cw, ch) = (
            self.playable_w / self.width as f32,
            self.playable_h / self.height as f32,
        );
        let grid = |p: (f32, f32)| {
            (
                (p.0 + self.playable_w * 0.5) / cw,
                (p.1 + self.playable_h * 0.5) / ch,
            )
        };
        let ((ax, az), (bx, bz)) = (grid(a), grid(b));
        let (mut cx, mut cz) = self.world_to_cell(a.0, a.1);
        let (ex, ez) = self.world_to_cell(b.0, b.1);
        let (dx, dz) = (bx - ax, bz - az);
        // `t` at which the segment leaves the cell in x and in z.
        let cross = |from: f32, d: f32, cell: usize| {
            if d.abs() < 1e-6 {
                f32::INFINITY
            } else {
                let edge = if d > 0.0 {
                    cell as f32 + 1.0
                } else {
                    cell as f32
                };
                (edge - from) / d
            }
        };
        for _ in 0..(self.width + self.height) * 2 {
            if (cx, cz) == (ex, ez) {
                break;
            }
            let (tx, tz) = (cross(ax, dx, cx), cross(az, dz, cz));
            if tx.min(tz) > 1.0 {
                break;
            }
            // Through the very corner of four cells the segment touches only the far one.
            let (step_x, step_z) = (tx <= tz + 1e-5, tz <= tx + 1e-5);
            let next = |c: usize, d: f32, len: usize| {
                if d > 0.0 {
                    (c + 1).min(len - 1)
                } else {
                    c.saturating_sub(1)
                }
            };
            let at = (cx, cz);
            if step_x {
                cx = next(cx, dx, self.width);
            }
            if step_z {
                cz = next(cz, dz, self.height);
            }
            // ... but there is no way through between two that are shut (Milestone 85).
            let beside = [at.1 * self.width + cx, cz * self.width + at.0];
            if step_x && step_z && beside.iter().all(|&idx| shut(idx)) {
                return Some(beside[0]);
            }
            if at == (cx, cz) {
                break;
            }
            // The cell the unit already stands in never fails the leg: it may have been
            // pushed onto it, and it is leaving.
            if shut(cz * self.width + cx) {
                return Some(cz * self.width + cx);
            }
        }
        let end = ez * self.width + ex;
        ((cx, cz) != (ex, ez) && shut(end)).then_some(end)
    }

    /// Compute a smoothed deterministic A* waypoint list from `(sx, sz)` to `(gx, gz)`.
    pub fn find_path(&self, sx: f32, sz: f32, gx: f32, gz: f32) -> Vec<(f32, f32)> {
        self.find_path_for(sx, sz, gx, gz, NavAgent::Infantry)
    }

    pub fn find_path_for(
        &self,
        sx: f32,
        sz: f32,
        gx: f32,
        gz: f32,
        agent: impl Into<NavAgent>,
    ) -> Vec<(f32, f32)> {
        self.find_path_budgeted(sx, sz, gx, gz, agent.into(), ASTAR_NODE_BUDGET)
    }

    /// [`Self::find_path_for`] with an explicit A* node budget per search round.
    pub(crate) fn find_path_budgeted(
        &self,
        sx: f32,
        sz: f32,
        gx: f32,
        gz: f32,
        agent: NavAgent,
        budget: usize,
    ) -> Vec<(f32, f32)> {
        let path = self.find_path_inner(sx, sz, gx, gz, agent, budget, true);
        let path = self.with_lead_in(sx, sz, path, agent);
        self.with_lead_out(sx, sz, path, agent)
    }

    /// Milestone 62 (BUG-187), the far end: a route's last waypoint is the exact goal,
    /// which lies anywhere in its cell, while the leg before it was tested to that cell's
    /// centre. When the true last leg clips blocked ground or a wall piece's box (a fence
    /// post beside a victory point), the goal cell's centre goes in before the goal.
    fn with_lead_out(
        &self,
        sx: f32,
        sz: f32,
        mut path: Vec<(f32, f32)>,
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let Some(&goal) = path.last() else {
            return path;
        };
        let prev = if path.len() >= 2 {
            path[path.len() - 2]
        } else {
            (sx, sz)
        };
        if self.leg_clear_for(prev, goal, agent) {
            return path;
        }
        let (gcx, gcz) = self.foot_anchor_cell(goal.0, goal.1, agent);
        let Some((cx, cz)) = self.nearest_passable(gcx, gcz, agent) else {
            return path;
        };
        let centre = self.cell_to_world(cx, cz);
        let far =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) > 0.3 * 0.3;
        let on_its_side = !agent.is_infantry()
            || !self.foot_wall_crossed_pad(centre, goal, agent == NavAgent::InfantryVaulting, 0.05);
        if far(centre, goal)
            && far(centre, prev)
            && on_its_side
            && self.leg_clear_for(prev, centre, agent)
        {
            let at = path.len() - 1;
            path.insert(at, centre);
        }
        path
    }

    /// Milestone 62 (BUG-187). A route is planned from the centre of the unit's start cell,
    /// but the unit stands somewhere else in (or beside) that cell, up to a cell's diagonal
    /// away, and the route's first waypoint is the cell *after* the start cell. The leg it
    /// really walks first, from where it stands to that waypoint, was never tested: beside
    /// a fence end or a hedge corner it cuts through what the planned line went round, the
    /// mover refuses every step of it, and each re-plan hands back the same route. When
    /// that first leg is not clear the start cell's centre goes in front of the route, however
    /// near to it he stands: 0.26 m off it was enough to clip a corner (Road to Arnhem,
    /// Wolfheze).
    fn with_lead_in(
        &self,
        sx: f32,
        sz: f32,
        mut path: Vec<(f32, f32)>,
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let Some(&first) = path.first() else {
            return path;
        };
        if self.leg_clear_for((sx, sz), first, agent) {
            return path;
        }
        let Some(start) = self.route_start((sx, sz), agent) else {
            return path;
        };
        let far =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) > 0.3 * 0.3;
        let on_his_side = !agent.is_infantry()
            || !self.foot_wall_crossed_pad(
                (sx, sz),
                start,
                agent == NavAgent::InfantryVaulting,
                0.05,
            );
        if start != (sx, sz)
            && far(start, first)
            && on_his_side
            && self.leg_clear_for(start, first, agent)
        {
            path.insert(0, start);
        }
        path
    }

    /// The middle of the cell a route of `agent` from `at` is planned from.
    pub(crate) fn route_start(&self, at: (f32, f32), agent: NavAgent) -> Option<(f32, f32)> {
        let (cx, cz) = self.foot_anchor_cell(at.0, at.1, agent);
        let (cx, cz) = self.nearest_passable(cx, cz, agent)?;
        Some(self.cell_to_world(cx, cz))
    }

    /// `snap`: an unreachable goal is replaced by the nearest reachable cell. Off for that
    /// second search itself, which then ends in place instead of searching again.
    #[allow(clippy::too_many_arguments)]
    fn find_path_inner(
        &self,
        sx: f32,
        sz: f32,
        gx: f32,
        gz: f32,
        agent: NavAgent,
        budget: usize,
        snap: bool,
    ) -> Vec<(f32, f32)> {
        // Milestone 85 (BUG-497): out of a pocket between base structures first.
        if agent.is_infantry() {
            let (cx, cz) = self.world_to_cell(sx, sz);
            if let Some(out) = self.pocket_at(cz * self.width + cx) {
                let mut path = self.find_path_inner(out.0, out.1, gx, gz, agent, budget, snap);
                if !path.is_empty() {
                    path.insert(0, out);
                }
                return path;
            }
            // BUG-606: and out of a wall.
            if let Some(out) = self.out_of_wall((sx, sz), agent) {
                let mut path = self.find_path_inner(out.0, out.1, gx, gz, agent, budget, snap);
                if !path.is_empty() {
                    path.insert(0, out);
                }
                return path;
            }
        }
        // Milestone 60 (BUG-165): a walk ordered onto a fence ends in front of it, and both
        // ends plan from a cell on their own side of any wall.
        let (gx, gz) = if agent.is_infantry() {
            self.foot_push_out(gx, gz, (sx, sz))
        } else {
            (gx, gz)
        };
        // Milestone 85 (BUG-605): over a wall, a squad has to come down somewhere: not in a
        // corner between two of them where nobody has room.
        let (gx, gz) = if agent == NavAgent::InfantryVaulting && self.is_foot_wall_world(gx, gz) {
            self.room_near((gx, gz)).unwrap_or((gx, gz))
        } else {
            (gx, gz)
        };
        let (scx, scz) = self.foot_anchor_cell(sx, sz, agent);
        let (gcx, gcz) = self.foot_anchor_cell(gx, gz, agent);
        let Some((sx_c, sz_c)) = self.nearest_passable(scx, scz, agent) else {
            return vec![(gx, gz)];
        };
        let Some((gx_c, gz_c)) = self.goal_cell(gcx, gcz, agent) else {
            // Deep in closed ground (BUG-489).
            let goal_idx = gcz * self.width + gcx;
            return if snap {
                self.path_to_nearest_reachable(sx, sz, gx, gz, goal_idx, agent)
            } else {
                vec![(gx, gz)]
            };
        };
        // A unit sent into blocked ground ends its route on the nearest open cell, not on
        // the blocked point it could only grind against (Milestone 29 soak: half-tracks
        // pressed into a wood at full throttle, a ZiS-3 crew pushing into a hedgerow).
        // BUG-318: on a map with fences `foot_anchor_cell` already stepped off a blocked goal
        // cell, so the goal's own cell is asked too.
        let (ox, oz) = self.world_to_cell(gx, gz);
        let (gx, gz) =
            if (gx_c, gz_c) != (gcx, gcz) || self.blocked_idx(oz * self.width + ox, agent) {
                self.cell_to_world(gx_c, gz_c)
            } else {
                (gx, gz)
            };
        if (sx_c, sz_c) == (gx_c, gz_c) {
            return vec![(gx, gz)];
        }

        // Straight shot only when the line stays off walls.
        let (start, end) = (
            self.cell_to_world(sx_c, sz_c),
            self.cell_to_world(gx_c, gz_c),
        );
        if self.line_clear(sx_c, sz_c, gx_c, gz_c, true, agent)
            && self.leg_clear_for(start, end, agent)
        {
            return self.last_leg(start, end, (gx, gz), agent);
        }

        let goal_idx = gz_c * self.width + gx_c;
        match self.astar_cells((sx_c, sz_c), (gx_c, gz_c), agent, budget) {
            AstarRun::Found(raw_cells) => self.smooth_path(&raw_cells, gx, gz, agent),
            // Milestone 85 (BUG-497): nor does a squad on a few cells of ground the grid finds
            // no step out of (a lane between two rows of wire on Red Ball Express, 1.3 m wide
            // and half a cell off) end its walk there: it goes on along the lane.
            AstarRun::Unreachable if snap => match self.walk_out(sx, sz, agent) {
                Some(out) => {
                    // BUG-564: it walks out once. Looking for the next way out from there, and
                    // from there again, never ended when the first led nowhere: the game
                    // crashed on The Steppes, for one man between a house and a fence.
                    let mut path = self.find_path_inner(out.0, out.1, gx, gz, agent, budget, false);
                    if path.is_empty() {
                        path =
                            self.path_to_nearest_reachable(out.0, out.1, gx, gz, goal_idx, agent);
                    }
                    path.insert(0, out);
                    path
                }
                None => self.path_to_nearest_reachable(sx, sz, gx, gz, goal_idx, agent),
            },
            AstarRun::Unreachable => Vec::new(),
            AstarRun::Exhausted(partial) => self.path_after_budget(
                sx,
                sz,
                (gx, gz),
                (gx_c, gz_c),
                goal_idx,
                agent,
                partial,
                budget,
                snap,
            ),
        }
    }

    /// Milestone 49 (BUG-027): A* ran out of its node budget. A goal in another region gets
    /// the nearest reachable cell ([`Self::path_to_nearest_reachable`]). A reachable goal is
    /// not driven at in a straight line any more (that sent a T-34 into a Red Ball hedgerow
    /// for the rest of the match): the search carries on from the cell that came closest to
    /// the goal, up to [`ASTAR_CONTINUATION_ROUNDS`] times while each round gets closer, and
    /// the stitched route is string-pulled as usual. Still short: the route ends on the
    /// best-progress cell, and the squad re-plans from there.
    #[allow(clippy::too_many_arguments)]
    fn path_after_budget(
        &self,
        sx: f32,
        sz: f32,
        goal: (f32, f32),
        goal_cell: (usize, usize),
        goal_idx: usize,
        agent: NavAgent,
        partial: Vec<(usize, usize)>,
        budget: usize,
        snap: bool,
    ) -> Vec<(f32, f32)> {
        let reach = self.flood(sx, sz, Some(agent));
        if !reach.mask[goal_idx] {
            if !snap {
                return Vec::new();
            }
            return self.path_to_nearest_reachable(sx, sz, goal.0, goal.1, goal_idx, agent);
        }
        let h = |c: (usize, usize)| octile(c.0, c.1, goal_cell.0, goal_cell.1);
        let mut cells = partial;
        for _ in 0..ASTAR_CONTINUATION_ROUNDS {
            let Some(&from) = cells.last() else { break };
            match self.astar_cells(from, goal_cell, agent, budget) {
                AstarRun::Found(rest) => {
                    cells.extend(rest.into_iter().skip(1));
                    return self.smooth_path(&cells, goal.0, goal.1, agent);
                }
                AstarRun::Exhausted(rest) => {
                    let Some(&best) = rest.last() else { break };
                    if h(best) >= h(from) {
                        break;
                    }
                    cells.extend(rest.into_iter().skip(1));
                }
                AstarRun::Unreachable => break,
            }
        }
        let Some(&best) = cells.last() else {
            return vec![(sx, sz)];
        };
        if cells.len() < 2 {
            return vec![self.cell_to_world(best.0, best.1)];
        }
        let (bx, bz) = self.cell_to_world(best.0, best.1);
        self.smooth_path(&cells, bx, bz, agent)
    }

    /// One budgeted A* search over cells: the route when it reaches `goal`, the route to the
    /// expanded cell nearest the goal (lowest heuristic, then lowest cost) when the budget
    /// runs out, or [`AstarRun::Unreachable`] when the open list empties first.
    fn astar_cells(
        &self,
        start: (usize, usize),
        goal: (usize, usize),
        agent: NavAgent,
        budget: usize,
    ) -> AstarRun {
        #[cfg(test)]
        SEARCHES.with(|n| n.set(n.get() + 1));
        let (sx_c, sz_c) = start;
        let (gx_c, gz_c) = goal;
        let n = self.width * self.height;
        let start_idx = sz_c * self.width + sx_c;
        let goal_idx = gz_c * self.width + gx_c;

        let mut g_score = vec![u32::MAX; n];
        let mut came_from = vec![u32::MAX; n];
        let mut heap = BinaryHeap::new();

        g_score[start_idx] = 0;
        heap.push(OpenNode {
            f_score: octile(sx_c, sz_c, gx_c, gz_c),
            idx: start_idx,
        });

        let vaulting = agent == NavAgent::InfantryVaulting;

        let mut expanded = 0usize;
        let mut found = false;
        let mut exhausted = false;
        // (heuristic, cost, cell) of the expanded cell nearest the goal.
        let mut best = (octile(sx_c, sz_c, gx_c, gz_c), 0u32, start_idx);
        while let Some(OpenNode { idx, .. }) = heap.pop() {
            if idx == goal_idx {
                found = true;
                break;
            }
            expanded += 1;
            if expanded > budget {
                exhausted = true;
                break;
            }
            let cx = idx % self.width;
            let cz = idx / self.width;
            let cur_g = g_score[idx];
            let h_here = octile(cx, cz, gx_c, gz_c);
            if (h_here, cur_g) < (best.0, best.1) {
                best = (h_here, cur_g, idx);
            }

            let foot = self.shut_steps(idx, agent);
            let hops = if vaulting {
                self.foot_edges.get(idx).copied().unwrap_or(0)
            } else {
                0
            };
            for (k, &(dx, dz, base_cost)) in NAV_DIRS.iter().enumerate() {
                if foot & (1 << k) != 0 {
                    continue;
                }
                let nx = cx as isize + dx;
                let nz = cz as isize + dz;
                if nx < 0 || nz < 0 || (nx as usize) >= self.width || (nz as usize) >= self.height {
                    continue;
                }
                let nux = nx as usize;
                let nuz = nz as usize;
                let nidx = nuz * self.width + nux;
                if self.blocked_idx(nidx, agent) {
                    continue;
                }
                if dx != 0
                    && dz != 0
                    && (self.blocked_idx(cz * self.width + nux, agent)
                        || self.blocked_idx(nuz * self.width + cx, agent))
                {
                    continue;
                }
                let cell = self.cells[nidx];
                let mut step_cost = base_cost;
                if hops & (1 << k) != 0 {
                    step_cost += VAULT_CROSSING_COST;
                }
                // One-cell margin beside buildings and cliffs. Still usable, just expensive,
                // so paths swing wide of corners when the open ground is there.
                if cell == CELL_OPEN && self.near_blocked(nux, nuz, agent, 0..4) {
                    step_cost += 18;
                } else if cell == CELL_OPEN
                    && !agent.is_infantry()
                    && self.near_blocked(nux, nuz, agent, 4..8)
                {
                    step_cost += CORNER_COST;
                }
                if self.veh_barred(nidx, agent) {
                    step_cost += VEHICLE_BAR_COST;
                } else if self.veh_tight(nidx, agent) {
                    step_cost += VEHICLE_CLEARANCE_COST;
                }
                if self.foot_tight(nidx, agent) {
                    step_cost += FOOT_CLEARANCE_COST;
                }
                if cell == CELL_LIGHT {
                    step_cost += match agent {
                        NavAgent::Infantry | NavAgent::InfantryVaulting => 6,
                        // Milestone 70 (BUG-291): every retail vehicle is at least
                        // `crush_light`, so a car drives straight through a light fence (a
                        // heavier prop already blocks its cell).
                        NavAgent::Wheeled => 0,
                        // Crushing a hedgerow open or a wall down is slower than a gap.
                        NavAgent::Tracked | NavAgent::LightTracked => 0,
                        NavAgent::HeavyTracked => {
                            if self.crush[nidx] > CrushTier::Medium.rank() + 1 {
                                12
                            } else {
                                0
                            }
                        }
                    };
                }
                let tentative_g = cur_g.saturating_add(step_cost);
                if tentative_g < g_score[nidx] {
                    g_score[nidx] = tentative_g;
                    came_from[nidx] = idx as u32;
                    let f = tentative_g.saturating_add(octile(nux, nuz, gx_c, gz_c));
                    heap.push(OpenNode {
                        f_score: f,
                        idx: nidx,
                    });
                }
            }
        }

        let end_idx = if found {
            goal_idx
        } else if exhausted {
            best.2
        } else {
            return AstarRun::Unreachable;
        };
        let mut raw_cells = Vec::new();
        let mut cur = end_idx;
        while cur != start_idx && cur != u32::MAX as usize {
            raw_cells.push((cur % self.width, cur / self.width));
            cur = came_from[cur] as usize;
        }
        raw_cells.push((sx_c, sz_c));
        raw_cells.reverse();
        if found {
            AstarRun::Found(raw_cells)
        } else {
            AstarRun::Exhausted(raw_cells)
        }
    }

    /// String-pull the raw A* cells, clear of the one-cell margin beside a wall wherever the
    /// route itself is, and pull the line taut round the corners that are left.
    fn smooth_path(
        &self,
        raw_cells: &[(usize, usize)],
        gx: f32,
        gz: f32,
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let pulled = self.pull(raw_cells, gx, gz, agent);
        match raw_cells.first() {
            // Men turn on their heels: they gain nothing by it, and every point more on their
            // way is one more at which those behind turn back for their places.
            Some(&(cx, cz)) if !agent.is_infantry() => {
                self.taut(self.cell_to_world(cx, cz), pulled, agent)
            }
            _ => pulled,
        }
    }

    /// The straight leg `a → b` leads over ground where `agent` has room on every side: over no
    /// cell beside something it cannot pass, none in the clearance of a structure, and, on
    /// foot, over no wall whatever.
    pub(crate) fn roomy_leg(&self, a: (f32, f32), b: (f32, f32), agent: NavAgent) -> bool {
        self.cells_clear_under(a, b, |idx| self.is_cramped(idx, agent))
            && !(agent.is_infantry() && self.foot_wall_crossed(a, b, false))
    }

    /// Cell `idx` is closed to `agent`, or so near to something that it is only driven or
    /// walked over where there is no other way.
    fn is_cramped(&self, idx: usize, agent: NavAgent) -> bool {
        self.blocked_idx(idx, agent)
            || self.veh_tight(idx, agent)
            || self.foot_tight(idx, agent)
            || self.shut_steps(idx, agent) != 0
            || self.no_elbow_room(idx, agent)
    }

    /// A straight line keeps off the cells beside whatever stops `agent`. A hull is wider than
    /// a cell: the corner of a wall diagonally before it is as much in its way as the wall
    /// beside it.
    fn no_elbow_room(&self, idx: usize, agent: NavAgent) -> bool {
        let beside = if agent.is_infantry() { 4 } else { 8 };
        self.near_blocked(idx % self.width, idx / self.width, agent, 0..beside)
    }

    /// Issue #173: cuts the corners of route `path` from `from` as far as there is room beside
    /// them. A pulled route turns on the middles of cells, up to a cell and a half wide of the
    /// corner it goes round, and a hull stops and swings round on the spot at a bend of more
    /// than 55 degrees; two gentle ones it drives round.
    fn taut(
        &self,
        from: (f32, f32),
        path: Vec<(f32, f32)>,
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let mut line = path;
        line.insert(0, from);
        for _ in 0..TAUT_ROUNDS {
            let mut cut = vec![line[0]];
            let mut any = false;
            for i in 1..line.len() - 1 {
                let (a, b, c) = (cut[cut.len() - 1], line[i], line[i + 1]);
                let (to_a, to_c) = ((a.0 - b.0, a.1 - b.1), (c.0 - b.0, c.1 - b.1));
                let (la, lc) = (to_a.0.phypot(to_a.1), to_c.0.phypot(to_c.1));
                if la < 0.05 || lc < 0.05 {
                    any = true;
                    continue;
                }
                if self.roomy_leg(a, c, agent) {
                    any = true;
                    continue;
                }
                let least = la.min(lc);
                let chord = CORNER_CUTS.iter().map(|share| share * least).find_map(|far| {
                    let p = (b.0 + to_a.0 / la * far, b.1 + to_a.1 / la * far);
                    let q = (b.0 + to_c.0 / lc * far, b.1 + to_c.1 / lc * far);
                    let bends = (p.0 - q.0).phypot(p.1 - q.1) < 1.98 * far;
                    (far >= LEAST_CUT_M && bends && self.roomy_leg(p, q, agent)).then_some((p, q))
                });
                match chord {
                    Some((p, q)) => {
                        any = true;
                        if (p.0 - a.0).phypot(p.1 - a.1) > 0.5 {
                            cut.push(p);
                        }
                        if (q.0 - c.0).phypot(q.1 - c.1) > 0.5 {
                            cut.push(q);
                        }
                    }
                    None => cut.push(b),
                }
            }
            cut.push(line[line.len() - 1]);
            line = cut;
            if !any {
                break;
            }
        }
        line.remove(0);
        line
    }

    /// Milestone 71 (BUG-306): the end of a route whose last leg was proved clear from
    /// `from` to the centre of the goal's cell. The goal lies anywhere in that cell, so the
    /// leg straight to it can clip a blocked corner the proved one cleared: it then goes by
    /// way of the centre.
    fn last_leg(
        &self,
        from: (f32, f32),
        centre: (f32, f32),
        goal: (f32, f32),
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let near = (centre.0 - goal.0).powi(2) + (centre.1 - goal.1).powi(2) <= 0.3 * 0.3;
        if near || self.leg_clear_for(from, goal, agent) || !self.leg_clear_for(centre, goal, agent)
        {
            vec![goal]
        } else {
            vec![centre, goal]
        }
    }

    fn pull(
        &self,
        raw_cells: &[(usize, usize)],
        gx: f32,
        gz: f32,
        agent: NavAgent,
    ) -> Vec<(f32, f32)> {
        let mut smoothed = Vec::new();
        let mut anchor = 0usize;
        let clear = |a: usize, b: usize, clearance: bool| {
            let (p, q) = (raw_cells[a], raw_cells[b]);
            // `line_clear` walks whole cells from row to row and skips a corner the true line
            // clips, which the mover then refuses (BUG-306).
            self.line_clear(p.0, p.1, q.0, q.1, clearance, agent)
                && self.leg_clear_for(
                    self.cell_to_world(p.0, p.1),
                    self.cell_to_world(q.0, q.1),
                    agent,
                )
        };
        let cramped = |k: usize| self.is_cramped(raw_cells[k].1 * self.width + raw_cells[k].0, agent);
        while anchor + 1 < raw_cells.len() {
            let from = self.cell_to_world(raw_cells[anchor].0, raw_cells[anchor].1);
            let mut farthest = (anchor + 2..raw_cells.len())
                .rev()
                .find(|&test| clear(anchor, test, true))
                .unwrap_or(anchor + 1);
            if farthest == anchor + 1 {
                // Issue #173: a lane that is narrow all the way has no clearance to keep. Its
                // line was never pulled, and a car weaved down it from cell to cell.
                for test in anchor + 2..raw_cells.len() {
                    if !cramped(test - 1) {
                        break;
                    }
                    if clear(anchor, test, false) {
                        farthest = test;
                    }
                }
            }
            if farthest + 1 == raw_cells.len() {
                let end = self.cell_to_world(raw_cells[farthest].0, raw_cells[farthest].1);
                smoothed.extend(self.last_leg(from, end, (gx, gz), agent));
            } else {
                smoothed.push(self.cell_to_world(raw_cells[farthest].0, raw_cells[farthest].1));
            }
            anchor = farthest;
        }
        if smoothed.is_empty() {
            smoothed.push((gx, gz));
        }
        smoothed
    }

    #[allow(clippy::too_many_arguments)]
    fn line_clear(
        &self,
        x0: usize,
        z0: usize,
        x1: usize,
        z1: usize,
        clearance: bool,
        agent: NavAgent,
    ) -> bool {
        let mut cx = x0 as isize;
        let mut cz = z0 as isize;
        let ex = x1 as isize;
        let ez = z1 as isize;
        let dx = (ex - cx).abs();
        let dz = (ez - cz).abs();
        let sx = if cx < ex { 1 } else { -1 };
        let sz = if cz < ez { 1 } else { -1 };
        let mut err = dx - dz;
        // Milestone 60: a pulled line may not cut across a wall piece on foot.
        if agent.is_infantry()
            && self.foot_wall_crossed(
                self.cell_to_world(x0, z0),
                self.cell_to_world(x1, z1),
                agent == NavAgent::InfantryVaulting,
            )
        {
            return false;
        }

        loop {
            let at_end = (cx == x0 as isize && cz == z0 as isize) || (cx == ex && cz == ez);
            let idx = cz as usize * self.width + cx as usize;
            if self.blocked_idx(idx, agent) {
                return false;
            }
            if clearance && !at_end && self.no_elbow_room(idx, agent) {
                return false;
            }
            if clearance && !at_end && (self.veh_tight(idx, agent) || self.foot_tight(idx, agent)) {
                return false;
            }
            if !at_end && self.veh_barred(idx, agent) {
                return false;
            }
            if cx == ex && cz == ez {
                return true;
            }
            let e2 = 2 * err;
            let step_x = e2 > -dz;
            let step_z = e2 < dx;
            let k = nav_dir_index(if step_x { sx } else { 0 }, if step_z { sz } else { 0 });
            if self.shut_steps(idx, agent) & (1 << k) != 0 {
                return false;
            }
            // A diagonal step may not clip a blocked corner cell: the true segment passes
            // through the corner of both side cells, so either one blocked means the pulled
            // line would cut a building corner, hedgerow or wall end (A* already refuses
            // the same diagonal).
            if step_x && step_z {
                let a = cz as usize * self.width + (cx + sx) as usize;
                let b = (cz + sz) as usize * self.width + cx as usize;
                if self.blocked_idx(a, agent) || self.blocked_idx(b, agent) {
                    return false;
                }
            }
            if step_x {
                err -= dz;
                cx += sx;
            }
            if step_z {
                err += dx;
                cz += sz;
            }
        }
    }
}

fn octile(ax: usize, az: usize, bx: usize, bz: usize) -> u32 {
    let dx = ax.abs_diff(bx) as u32;
    let dz = az.abs_diff(bz) as u32;
    let mn = dx.min(dz);
    let mx = dx.max(dz);
    mn * 14 + (mx - mn) * 10
}
