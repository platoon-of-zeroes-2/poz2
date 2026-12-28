//! Milestone 24 lane A: engineers touch what they build or repair.
//!
//! Retail works on a buildable from its edge: the Soviet repair ability
//! (`abilities/soviet/modal_ability/repair_ability/soviet_repair_ability_mp`) has
//! `ability_bag.range = 2.0` m, measured to the target's simbox, and `squad_engineer_ext`
//! sets no stand-off of its own, so construction also happens at the simbox rim. Here a
//! working squad walks up to the rim of the building, cache, bunker, sandbag line, wire or
//! mine, and its men fan out along that rim [`ENGINEER_TOUCH_GAP_M`] off it, facing in, a
//! little over a metre apart. Work only advances within [`ENGINEER_WORK_RANGE_M`] of the
//! rim (plus the squad's own spread).

use poz2_map::portable_math::PortableMath;
use crate::*;

/// Retail `soviet_repair_ability_mp` `ability_bag.range`: work reach from the target's
/// edge (m).
pub const ENGINEER_WORK_RANGE_M: f32 = 2.0;
/// Gap between a working engineer and the rim of what he works on: hands on it (m).
pub const ENGINEER_TOUCH_GAP_M: f32 = 0.5;
/// Spacing between engineers along the rim (m).
pub const ENGINEER_RIM_SPACING_M: f32 = 1.1;
/// The squad centre of a working squad may stand this far off the rim and still work: the
/// retail reach plus the squad's own spread around its centre (m).
pub const ENGINEER_CENTRE_REACH_M: f32 = ENGINEER_WORK_RANGE_M + 1.0;
/// How close an engineer squad must stop to a stand spot that sits in a nav-blocked cell
/// before it treats itself as arrived (two nav cells and a bit).
const BLOCKED_STAND_ARRIVE_M: f32 = 4.5;
/// A route ending this close (m) to where the squad stands goes nowhere
/// ([`SimWorld::worksite_unreachable`]).
const UNREACHABLE_END_M: f32 = 1.0;
/// ... while its end lies this far (m) from the stand spot it was planned to.
const UNREACHABLE_STAND_GAP_M: f32 = 2.0;
/// A man whose place lies this near (m) the line round the work has his hands on it.
const RIM_SLACK_M: f32 = 0.1;
/// A crew at its site with no man on a marker for this long works from where it stands.
const STALLED_WORK_TICKS: u16 = 6 * crate::SIM_TICK_HZ as u16;

/// Footprint of something engineers work on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WorkShape {
    /// Round footprint (buildings, emplacements, caches, mines, vehicles).
    Disc { x: f32, z: f32, r: f32 },
    /// Line footprint (sandbags, wire, slit trenches): unit tangent `t`, normal `n`.
    Box {
        x: f32,
        z: f32,
        t: (f32, f32),
        n: (f32, f32),
        half_len: f32,
        half_depth: f32,
    },
}

impl WorkShape {
    pub fn centre(&self) -> (f32, f32) {
        match *self {
            WorkShape::Disc { x, z, .. } | WorkShape::Box { x, z, .. } => (x, z),
        }
    }

    /// Distance from `(px, pz)` to the footprint's rim (0 inside).
    pub fn rim_distance(&self, px: f32, pz: f32) -> f32 {
        match *self {
            WorkShape::Disc { x, z, r } => (dist_sq(px, pz, x, z).sqrt() - r).max(0.0),
            WorkShape::Box {
                x,
                z,
                t,
                n,
                half_len,
                half_depth,
            } => {
                let (dx, dz) = (px - x, pz - z);
                let a = ((dx * t.0 + dz * t.1).abs() - half_len).max(0.0);
                let b = ((dx * n.0 + dz * n.1).abs() - half_depth).max(0.0);
                (a * a + b * b).sqrt()
            }
        }
    }

    /// Length of the rim pushed out by `gap`.
    fn perimeter(&self, gap: f32) -> f32 {
        match *self {
            WorkShape::Disc { r, .. } => std::f32::consts::TAU * (r + gap),
            WorkShape::Box {
                half_len,
                half_depth,
                ..
            } => 4.0 * (half_len + gap) + 4.0 * (half_depth + gap),
        }
    }

    /// Point `s` metres around the rim pushed out by `gap`, and its outward normal.
    pub(crate) fn rim_point(&self, gap: f32, s: f32) -> ((f32, f32), (f32, f32)) {
        let p = self.perimeter(gap).max(1e-3);
        let s = s.rem_euclid(p);
        match *self {
            WorkShape::Disc { x, z, r } => {
                let rr = r + gap;
                let th = s / rr.max(1e-3);
                let (sn, cs) = th.psin_cos();
                ((x + rr * sn, z + rr * cs), (sn, cs))
            }
            WorkShape::Box {
                x,
                z,
                t,
                n,
                half_len,
                half_depth,
            } => {
                let a = half_len + gap;
                let b = half_depth + gap;
                // +n face (-a..a), +t end (b..-b), -n face (a..-a), -t end (-b..b).
                let (u, v, normal) = if s < 2.0 * a {
                    (-a + s, b, (n.0, n.1))
                } else if s < 2.0 * a + 2.0 * b {
                    (a, b - (s - 2.0 * a), (t.0, t.1))
                } else if s < 4.0 * a + 2.0 * b {
                    (a - (s - 2.0 * a - 2.0 * b), -b, (-n.0, -n.1))
                } else {
                    (-a, -b + (s - 4.0 * a - 2.0 * b), (-t.0, -t.1))
                };
                ((x + t.0 * u + n.0 * v, z + t.1 * u + n.1 * v), normal)
            }
        }
    }

    /// How far apart (m) `count` engineers stand along the rim.
    fn rim_spacing(&self, count: usize) -> f32 {
        ENGINEER_RIM_SPACING_M.min(self.perimeter(ENGINEER_TOUCH_GAP_M) / count.max(1) as f32)
    }

    /// The `k`-th spot of engineers who stand `spacing` apart along the rim: the first at `s0`,
    /// the others by turns to either side of him.
    fn rim_spot(&self, s0: f32, spacing: f32, k: usize) -> (f32, f32) {
        let step = k.div_ceil(2) as f32 * spacing;
        let s = if k % 2 == 1 { s0 + step } else { s0 - step };
        self.rim_point(ENGINEER_TOUCH_GAP_M, s).0
    }

    /// Every spot round the work for a squad of `count` engineers, the nearest to `from` first.
    fn spots_round(&self, from: (f32, f32), count: usize) -> impl Iterator<Item = (f32, f32)> {
        let spacing = self.rim_spacing(count);
        let s0 = self.nearest_param(ENGINEER_TOUCH_GAP_M, from.0, from.1);
        let all = count.max((self.perimeter(ENGINEER_TOUCH_GAP_M) / spacing) as usize);
        (0..all).map(move |k| self.rim_spot(s0, spacing, k))
    }

    /// Whether a man at `p` has his hands on the work.
    fn at_rim(&self, p: (f32, f32)) -> bool {
        let gap = ENGINEER_TOUCH_GAP_M;
        let (q, _) = self.rim_point(gap, self.nearest_param(gap, p.0, p.1));
        dist_sq(p.0, p.1, q.0, q.1) <= RIM_SLACK_M * RIM_SLACK_M
    }

    /// Rim parameter (pushed out by `gap`) nearest `(px, pz)`.
    fn nearest_param(&self, gap: f32, px: f32, pz: f32) -> f32 {
        match *self {
            WorkShape::Disc { x, z, r } => {
                let mut th = (px - x).patan2(pz - z);
                if th < 0.0 {
                    th += std::f32::consts::TAU;
                }
                th * (r + gap)
            }
            WorkShape::Box {
                x,
                z,
                t,
                n,
                half_len,
                half_depth,
            } => {
                let a = half_len + gap;
                let b = half_depth + gap;
                let (dx, dz) = (px - x, pz - z);
                let u = dx * t.0 + dz * t.1;
                let v = dx * n.0 + dz * n.1;
                // Candidates on each edge: (param, squared distance).
                let cands = [
                    (
                        u.clamp(-a, a) + a,
                        (u - u.clamp(-a, a)).powi(2) + (v - b).powi(2),
                    ),
                    (
                        2.0 * a + (b - v.clamp(-b, b)),
                        (u - a).powi(2) + (v - v.clamp(-b, b)).powi(2),
                    ),
                    (
                        2.0 * a + 2.0 * b + (a - u.clamp(-a, a)),
                        (u - u.clamp(-a, a)).powi(2) + (v + b).powi(2),
                    ),
                    (
                        4.0 * a + 2.0 * b + (v.clamp(-b, b) + b),
                        (u + a).powi(2) + (v - v.clamp(-b, b)).powi(2),
                    ),
                ];
                cands
                    .into_iter()
                    .min_by(|p, q| p.1.total_cmp(&q.1).then(p.0.total_cmp(&q.0)))
                    .map(|c| c.0)
                    .unwrap_or(0.0)
            }
        }
    }
}

/// Where a working squad stands and how its men spread along the rim.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkLayout {
    /// Squad centre: on the rim side nearest the squad, `centre_gap` off the rim.
    pub stand: (f32, f32),
    /// Each man's offset from `stand`: on the rim, [`ENGINEER_TOUCH_GAP_M`] off it.
    pub offsets: Vec<(f32, f32)>,
    /// Facing toward the work.
    pub facing: f32,
}

/// Lay `count` engineers along `shape`'s rim on the side nearest `from`: the middle man
/// at the rim point nearest `from`, the rest alternating either side of him
/// [`ENGINEER_RIM_SPACING_M`] apart (closer when they would wrap all the way round). The
/// squad centre stands `centre_gap` off the rim behind the middle man.
pub fn work_layout(
    shape: &WorkShape,
    from: (f32, f32),
    count: usize,
    centre_gap: f32,
) -> WorkLayout {
    let gap = ENGINEER_TOUCH_GAP_M;
    let count = count.max(1);
    let spacing = shape.rim_spacing(count);
    let s0 = shape.nearest_param(gap, from.0, from.1);
    let (p0, n0) = shape.rim_point(gap, s0);
    let stand = (
        p0.0 + n0.0 * (centre_gap - gap),
        p0.1 + n0.1 * (centre_gap - gap),
    );
    let offsets = (0..count)
        .map(|i| {
            let p = shape.rim_spot(s0, spacing, i);
            (p.0 - stand.0, p.1 - stand.1)
        })
        .collect();
    let (cx, cz) = shape.centre();
    let facing = (cx - stand.0).patan2(cz - stand.1);
    WorkLayout {
        stand,
        offsets,
        facing,
    }
}

/// Footprint of a field defense for engineers ([`SimWorld::sandbag_half_len`] for bags).
/// Sandbag walls take their own blueprint's half depth (Milestone 52).
pub fn defense_work_shape(
    def: &FieldDefense,
    sandbag_half_len: f32,
    sandbag_half_depth: f32,
) -> WorkShape {
    let line = |half_len: f32, half_depth: f32| WorkShape::Box {
        x: def.x,
        z: def.z,
        t: protocol::defense_axis(def.yaw),
        n: protocol::defense_normal(def.yaw),
        half_len,
        half_depth,
    };
    let disc = |r: f32| WorkShape::Disc {
        x: def.x,
        z: def.z,
        r,
    };
    match def.kind {
        FieldDefenseKind::Sandbags => line(sandbag_half_len, sandbag_half_depth),
        FieldDefenseKind::BarbedWire => line(2.0, 0.5),
        FieldDefenseKind::SlitTrench => line(2.0, 0.9),
        FieldDefenseKind::TankTrap => disc(1.0),
        FieldDefenseKind::LandMine | FieldDefenseKind::TellerMine => disc(0.4),
        // BUG-494 (M85): the square being laid. It was the field's first square, and a squad
        // stood there while its men laid the last one 21 m away.
        FieldDefenseKind::SMineField => {
            let last = def.squares_target.max(1) - 1;
            let square = def.squares_built.min(last);
            let (x, z) = smine_square_center(def.x, def.z, def.yaw, square);
            WorkShape::Disc { x, z, r: 2.0 }
        }
        FieldDefenseKind::FuelCache | FieldDefenseKind::MunitionsCache => disc(1.5),
        FieldDefenseKind::Bunker => disc(building_obstacle_radius(BuildingKind::BaseBunker)),
        FieldDefenseKind::MortarPit
        | FieldDefenseKind::Pak43
        | FieldDefenseKind::Bofors
        | FieldDefenseKind::SeventeenPounder => disc(2.2),
    }
}

/// Footprint radius of a vehicle engineers repair when its hull is not known (m). Repairs
/// use the hull's simbox box ([`SimWorld::vehicle_work_shape`]) since Milestone 27.
pub const VEHICLE_WORK_RADIUS_M: f32 = 2.2;

impl SimWorld {
    /// Footprint of base building `bid`.
    pub fn building_work_shape(&self, bid: BuildingId) -> Option<WorkShape> {
        self.buildings
            .iter()
            .find(|b| b.id == bid)
            .map(|b| WorkShape::Disc {
                x: b.x,
                z: b.z,
                r: building_obstacle_radius(b.kind),
            })
    }

    /// Footprint of field defense `did`.
    pub fn defense_work_shape(&self, did: u32) -> Option<WorkShape> {
        self.field_defenses.iter().find(|d| d.id == did).map(|d| {
            defense_work_shape(
                d,
                self.sandbag_half_len(d.id),
                self.sandbag_half_depth(d.id),
            )
        })
    }

    /// Where squad `sid` stands to work on `shape`: its centre just clear of the footprint
    /// (base buildings keep the [`STRUCTURE_INFANTRY_CLEARANCE`] every squad centre keeps),
    /// its men touching the rim.
    ///
    /// Milestone 85 (BUG-592): on the side nearest the squad that it can walk to. Engineers
    /// sent to a tank with a house right beside it, whose nearest spot lay in the house,
    /// dropped their order on the way.
    pub fn work_layout_for(
        &self,
        sid: SquadId,
        shape: &WorkShape,
        base_structure: bool,
    ) -> Option<WorkLayout> {
        let sq = self.squads.get(&sid)?;
        let centre_gap = if base_structure {
            STRUCTURE_INFANTRY_CLEARANCE + 0.1
        } else {
            ENGINEER_TOUCH_GAP_M + 0.5
        };
        let men = sq.models.max(1) as usize;
        let from = |at| work_layout(shape, at, men, centre_gap);
        let open = |l: &WorkLayout| self.nav.leads_somewhere(l.stand.0, l.stand.1);
        let nearest = from((sq.x, sq.z));
        if open(&nearest) {
            return Some(nearest);
        }
        let mut round = shape.spots_round((sq.x, sq.z), men).map(from);
        Some(round.find(open).unwrap_or(nearest))
    }

    /// Walk a working squad onto its rim layout, or hold it there with its men touching
    /// the work. Returns `true` once the squad centre is in reach.
    pub(crate) fn approach_worksite(
        &mut self,
        sid: SquadId,
        shape: &WorkShape,
        base_structure: bool,
    ) -> bool {
        let Some(layout) = self.work_layout_for(sid, shape, base_structure) else {
            return false;
        };
        let Some(sq) = self.squads.get(&sid) else {
            return false;
        };
        let (x, z) = (sq.x, sq.z);
        let stopped = sq.target_pos.is_none();
        let route_end = sq.waypoints.last().copied().or(sq.target_pos);
        let in_reach = shape.rim_distance(x, z) <= ENGINEER_CENTRE_REACH_M;
        let arrived = dist_sq(x, z, layout.stand.0, layout.stand.1) <= 0.6 * 0.6;
        if arrived || (stopped && in_reach) {
            // Hold here; each man's slot is his spot on the rim, measured from where the
            // squad centre actually stopped (a 2 m nav cell can stop it short of `stand`).
            let spots = self.rim_places(sq, shape);
            let offsets = spots.into_iter().map(|p| (p.0 - x, p.1 - z)).collect();
            let (cx, cz) = shape.centre();
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.target_pos = None;
                sq.waypoints.clear();
                sq.desired_facing = Some((cx - x).patan2(cz - z));
                set_formation_goal(sq, offsets);
            }
            return true;
        }
        // Re-plan only when idle or when the route no longer ends at the stand point, so a
        // walking squad keeps its path.
        let off_route = route_end
            .is_none_or(|(ex, ez)| dist_sq(ex, ez, layout.stand.0, layout.stand.1) > 1.5 * 1.5);
        if stopped || off_route {
            let agent = sq.nav_agent();
            let path = self
                .nav
                .find_path_for(x, z, layout.stand.0, layout.stand.1, agent);
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.waypoints = if path.is_empty() {
                    vec![layout.stand]
                } else {
                    path
                };
                sq.target_pos = sq.waypoints.first().copied();
                sq.capturing_point = None;
            }
        }
        in_reach
    }

    /// Where the men of `sq`, which holds at `shape`, stand along its rim, in their order.
    ///
    /// Milestone 85 (BUG-592): they keep the places they have for as long as the work stays
    /// where it is. Those were dealt out anew every tick, round wherever the squad's middle had
    /// been nudged to, by who stood where at the moment: four men who mended a tank beside a
    /// house changed places for more than a minute. And nobody is sent to a place in a house, in
    /// another hull or behind a wall while there is a free one along the rim.
    fn rim_places(&self, sq: &Squad, shape: &WorkShape) -> Vec<(f32, f32)> {
        let men = sq.models.max(1) as usize;
        let at = (sq.x, sq.z);
        let world = |o: &(f32, f32)| (at.0 + o.0, at.1 + o.1);
        let spacing = shape.rim_spacing(men);
        let held: Vec<(f32, f32)> = sq.slot_goal_offsets.iter().take(men).map(world).collect();
        let apart = |(k, p): (usize, &(f32, f32))| {
            let near = 0.5 * spacing;
            let on_him = |q: &(f32, f32)| dist_sq(p.0, p.1, q.0, q.1) < near * near;
            !held[..k].iter().any(on_him)
        };
        if held.len() == men
            && held.iter().all(|&p| shape.at_rim(p))
            && held.iter().enumerate().all(apart)
        {
            return held;
        }
        let free = self.m85_ground_round(at, shape.perimeter(ENGINEER_TOUCH_GAP_M), None);
        let (mut spots, shut): (Vec<_>, Vec<_>) =
            shape.spots_round(at, men).partition(|&p| free(p));
        spots.extend(shut);
        spots.truncate(men);
        let stand: Vec<(f32, f32)> = sq.slot_offsets.iter().map(world).collect();
        assign_in_rim_order(shape, at, &stand, &spots)
    }

    /// Milestone 34: whether squad `sid` has walked as far toward `shape` as its ground
    /// allows and is still out of reach: its planned route ends where it stands (A* fell back
    /// to the nearest reachable cell) while the work spot lies well beyond. A hull parked
    /// behind a wall, a cliff or inside a sealed yard is unreachable, and a chase that
    /// re-plans to the same cell every tick would never end.
    pub(crate) fn worksite_unreachable(
        &self,
        sid: SquadId,
        shape: &WorkShape,
        base_structure: bool,
    ) -> bool {
        let (Some(layout), Some(sq)) = (
            self.work_layout_for(sid, shape, base_structure),
            self.squads.get(&sid),
        ) else {
            return false;
        };
        if shape.rim_distance(sq.x, sq.z) <= ENGINEER_CENTRE_REACH_M {
            return false;
        }
        let Some(end) = sq.waypoints.last().copied().or(sq.target_pos) else {
            return false;
        };
        dist_sq(sq.x, sq.z, end.0, end.1) <= UNREACHABLE_END_M * UNREACHABLE_END_M
            && shape.rim_distance(end.0, end.1) > ENGINEER_CENTRE_REACH_M
            && dist_sq(end.0, end.1, layout.stand.0, layout.stand.1)
                > UNREACHABLE_STAND_GAP_M * UNREACHABLE_STAND_GAP_M
    }
}

impl SimWorld {
    /// Footprint the squad centre keeps clear of while working `site`, and whether it is a
    /// base structure.
    fn site_shape(&self, site: WorkSite) -> Option<(WorkShape, bool)> {
        match site {
            WorkSite::Building(bid) => self.building_work_shape(bid).map(|s| (s, true)),
            WorkSite::Defense(did) => self.defense_work_shape(did).map(|s| (s, false)),
        }
    }

    /// BUG-549 (M85): the markers of a site that `men` builders who stand together can put
    /// their hands on, where walls cut others off from the ground before them. `None` for the
    /// usual site, which has no wall between any marker and its rim.
    ///
    /// A crew whose nearest markers lay behind a low wall claimed those, stood before the
    /// wall with nobody on a marker, and the building never rose.
    pub(crate) fn open_side(
        &self,
        shape: &WorkShape,
        centre_gap: f32,
        slots: &[(f32, f32)],
        taken: &[bool],
        men: usize,
        from: (f32, f32),
    ) -> Option<Vec<usize>> {
        let before = |p: (f32, f32)| work_layout(shape, p, 1, centre_gap).stand;
        let shut = |a: (f32, f32), b: (f32, f32)| self.nav.foot_wall_crossed(a, b, false);
        let open: Vec<usize> = (0..slots.len())
            .filter(|&k| !shut(before(slots[k]), slots[k]))
            .collect();
        if open.len() == slots.len() {
            return None;
        }
        let free: Vec<usize> = open.into_iter().filter(|&k| !taken[k]).collect();
        // Round each marker in turn, the nearest to the crew first, the ones beside it.
        let mut around = free.clone();
        around.sort_by(|&a, &b| {
            let d = |k: usize| dist_sq(slots[k].0, slots[k].1, from.0, from.1);
            d(a).total_cmp(&d(b)).then(a.cmp(&b))
        });
        let mut best: Option<Vec<usize>> = None;
        for &anchor in &around {
            let mut side = free.clone();
            side.sort_by(|&a, &b| {
                let c = slots[anchor];
                let d = |k: usize| dist_sq(slots[k].0, slots[k].1, c.0, c.1);
                d(a).total_cmp(&d(b)).then(a.cmp(&b))
            });
            side.truncate(men.max(1));
            let n = side.len() as f32;
            let mean = side.iter().fold((0.0, 0.0), |a, &k| {
                (a.0 + slots[k].0 / n, a.1 + slots[k].1 / n)
            });
            let stand = before(mean);
            side.retain(|&k| !shut(stand, slots[k]));
            if best.as_ref().is_none_or(|b| side.len() > b.len()) {
                best = Some(side);
            }
            if best
                .as_ref()
                .is_some_and(|b| b.len() >= men.min(free.len()))
            {
                break;
            }
        }
        best.filter(|b| !b.is_empty())
    }

    /// BUG-549 (M85): the men who work on `site` without a marker under their hands: a crew
    /// that has stood there for [`STALLED_WORK_TICKS`] with nobody on his marker (walls,
    /// hulls or other works keep them off) works from where it stands, every man within the
    /// retail work range of the footprint.
    pub(crate) fn stalled_builders(&mut self, sid: SquadId, site: WorkSite) -> usize {
        let Some((shape, _)) = self.site_shape(site) else {
            return 0;
        };
        let stands = self
            .squads
            .get(&sid)
            .is_some_and(|s| s.target_pos.is_none() && s.models > 0);
        let Some(claim) = self.m27.claims.get_mut(&sid).filter(|c| c.site == site) else {
            return 0;
        };
        if !stands {
            claim.idle = 0;
            return 0;
        }
        claim.idle = claim.idle.saturating_add(1);
        if claim.idle < STALLED_WORK_TICKS {
            return 0;
        }
        self.models_within_rim(sid, &shape, ENGINEER_WORK_RANGE_M)
    }

    /// Milestone 27: walk builder squad `sid` up to `site` and put each living man on the
    /// retail `build_sync` marker he claimed ([`SimWorld::claim_site_slots`]), facing the
    /// work. Men without a free marker wait just behind the squad. Returns `true` once the
    /// squad holds at the site.
    pub(crate) fn approach_marker_site(&mut self, sid: SquadId, site: WorkSite) -> bool {
        let (Some(slots), Some((shape, base))) = (self.site_slots(site), self.site_shape(site))
        else {
            return false;
        };
        let centre_gap = if base {
            STRUCTURE_INFANTRY_CLEARANCE + 0.1
        } else {
            ENGINEER_TOUCH_GAP_M + 0.5
        };
        let claim = self.claim_site_slots(sid, site, &slots.slots, &shape, centre_gap);
        let mine: Vec<(f32, f32)> = claim
            .iter()
            .flatten()
            .filter_map(|&k| slots.slots.get(k).copied())
            .collect();
        if mine.is_empty() {
            // Every slot is held: stand by the rim, out of the way.
            return self.approach_worksite(sid, &shape, base);
        }
        let Some(sq) = self.squads.get(&sid) else {
            return false;
        };
        let n = mine.len() as f32;
        let mean = mine
            .iter()
            .fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
        let stand = work_layout(&shape, mean, 1, centre_gap).stand;
        let (x, z) = (sq.x, sq.z);
        let stopped = sq.target_pos.is_none();
        let route_end = sq.waypoints.last().copied().or(sq.target_pos);
        let in_reach = shape.rim_distance(x, z) <= ENGINEER_CENTRE_REACH_M;
        // A stand spot in a nav-blocked cell (a site wedged against a hedge or another
        // footprint) can never be walked onto: the M29 soak caught engineers running in place
        // beside such a site forever. They stop at the nearest open cell instead.
        let agent = sq.nav_agent();
        let stand_blocked = self.nav.is_blocked_world_for(stand.0, stand.1, agent);
        let near_blocked_stand = stand_blocked
            && dist_sq(x, z, stand.0, stand.1) <= BLOCKED_STAND_ARRIVE_M * BLOCKED_STAND_ARRIVE_M;
        let arrived = dist_sq(x, z, stand.0, stand.1) <= 0.6 * 0.6;
        // Milestone 52 (BUG-073): a wire, sandbag or tank-trap segment is worked from beside
        // it. The 3 m rim reach let a squad that finished one segment stay put for the next
        // and stretch its men up to 6 m out to the next segment's markers; it now walks up
        // to each segment's own stand spot first.
        let in_reach = if self.m52_line_site(site) {
            dist_sq(x, z, stand.0, stand.1)
                <= crate::construction::sandbag_lines::LINE_STAND_REACH_M * crate::construction::sandbag_lines::LINE_STAND_REACH_M
        } else {
            in_reach
        };
        if arrived || (stopped && (in_reach || near_blocked_stand)) {
            let (cx, cz) = slots.centre;
            // Waiting men line up behind the squad centre, away from the work.
            let away = {
                let (dx, dz) = (x - cx, z - cz);
                let d = (dx * dx + dz * dz).sqrt().max(1e-3);
                (dx / d, dz / d)
            };
            let mut waiting = 0.0f32;
            let offsets: Vec<(f32, f32)> = claim
                .iter()
                .map(|k| match k.and_then(|k| slots.slots.get(k)) {
                    Some(&(mx, mz)) => (mx - x, mz - z),
                    None => {
                        let side = (waiting - 1.0) * 1.0;
                        waiting += 1.0;
                        (away.0 * 1.2 - away.1 * side, away.1 * 1.2 + away.0 * side)
                    }
                })
                .collect();
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.target_pos = None;
                sq.waypoints.clear();
                sq.desired_facing = Some((cx - x).patan2(cz - z));
                set_formation_goal(sq, offsets);
            }
            return true;
        }
        let route_slack = if stand_blocked {
            BLOCKED_STAND_ARRIVE_M
        } else {
            1.5
        };
        let off_route = route_end
            .is_none_or(|(ex, ez)| dist_sq(ex, ez, stand.0, stand.1) > route_slack * route_slack);
        if stopped || off_route {
            let goal = if stand_blocked {
                self.nav
                    .nearest_reachable_world(stand, (x, z), agent, 2)
                    .unwrap_or(stand)
            } else {
                stand
            };
            let path = self.nav.find_path_for(x, z, goal.0, goal.1, agent);
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.waypoints = if path.is_empty() { vec![goal] } else { path };
                sq.target_pos = sq.waypoints.first().copied();
                sq.capturing_point = None;
            }
        }
        in_reach
    }
}

/// Give each man the rim spot that keeps the squad's order along the rim, so nobody walks
/// across another man (or around the building) to reach his spot. Men without a current
/// position (`men` shorter than `spots`) take the spots left over in order.
fn assign_in_rim_order(
    shape: &WorkShape,
    stand: (f32, f32),
    men: &[(f32, f32)],
    spots: &[(f32, f32)],
) -> Vec<(f32, f32)> {
    let gap = ENGINEER_TOUCH_GAP_M;
    let perim = shape.perimeter(gap).max(1e-3);
    let s0 = shape.nearest_param(gap, stand.0, stand.1);
    let rel = |p: (f32, f32)| {
        (shape.nearest_param(gap, p.0, p.1) - s0 + perim * 0.5).rem_euclid(perim) - perim * 0.5
    };
    let n = men.len().min(spots.len());
    let mut man_order: Vec<usize> = (0..n).collect();
    man_order.sort_by(|&a, &b| rel(men[a]).total_cmp(&rel(men[b])).then(a.cmp(&b)));
    let mut spot_order: Vec<usize> = (0..n).collect();
    spot_order.sort_by(|&a, &b| rel(spots[a]).total_cmp(&rel(spots[b])).then(a.cmp(&b)));
    let mut out = spots.to_vec();
    for (m, sp) in man_order.into_iter().zip(spot_order) {
        out[m] = spots[sp];
    }
    out
}

/// Orders that hold a squad on a worksite layout instead of an idle cover formation.
pub(crate) fn works_at_rim(order: OrderKind) -> bool {
    matches!(
        order,
        OrderKind::ConstructBuilding(_)
            | OrderKind::ConstructDefense(_)
            | OrderKind::RepairVehicle(_)
    )
}
