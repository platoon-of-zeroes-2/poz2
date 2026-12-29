//! Milestone 80 track 2 (BUG-459): a main base the map gives no emplacement is guarded on
//! the ways into it.
//!
//! A team gets one emplacement per authored `bunker_marker` on its side, as retail does, and
//! nothing else: the map author's layout stands as it is (issue #88: added ones used to
//! crowd authored pairs and aim into them). Every ranked map authors markers for both sides.
//!
//! On a side with none, the sim plans the routes into each base (from the nearest enemy HQs,
//! on foot and by tank, and from the nearest capture points), groups them where they come
//! within [`APPROACH_GATE_M`] of the HQ, and adds an emplacement where a base has fewer than
//! [`MIN_BASE_DEFENSES`] or a main approach no friendly emplacement can fire on. Added ones
//! stand in the HQ's own sector on dry, open ground beside the route, never on it, face out
//! along it, and keep [`ADDED_DEFENSE_SPACING_M`] from every allied emplacement.

use poz2_map::portable_math::PortableMath;
use crate::{
    BaseDefenseKind, BuildingKind, NavAgent, PlayerId, SimWorld,
    building_obstacle_radius, dist_sq, wrap_angle,
};

/// Distance (m) from the HQ at which a route counts as coming into the base.
pub const APPROACH_GATE_M: f32 = 32.0;
/// The stretch of a route (m from the HQ) an emplacement has to fire on.
pub const APPROACH_NEAR_M: f32 = 22.0;
pub const APPROACH_FAR_M: f32 = 46.0;
/// Every base has at least this many emplacements (the pillboxes inside the US Forces ring
/// do not count: they guard the HQ, not the way in).
pub const MIN_BASE_DEFENSES: usize = 2;
/// Most emplacements added to one base.
pub const MAX_ADDED_BASE_DEFENSES: usize = 3;
/// Share of an approach's stretch an emplacement must reach to guard it.
pub const APPROACH_COVER_SHARE: f32 = 0.5;
/// Share of all routes that makes an approach a main one without an enemy HQ behind it.
pub const MAIN_APPROACH_SHARE: f32 = 0.2;

/// Least distance (m) from a site the sim picks to every allied emplacement. Retail's data
/// has none to read: its base emplacements carry `spacing_distance` 0.
pub const ADDED_DEFENSE_SPACING_M: f32 = 14.0;
/// Least distance (m) from a site the sim picks to every allied HQ.
pub const ADDED_DEFENSE_HQ_GAP_M: f32 = 17.5;
/// Two emplacements nearer than this, each with the other inside
/// [`FACING_PAIR_HALF_ANGLE`] of its front, aim into each other.
pub const FACING_PAIR_M: f32 = 20.0;
pub const FACING_PAIR_HALF_ANGLE: f32 = std::f32::consts::FRAC_PI_4;

/// Whether two emplacements `(x, z, yaw)` stand close together and aim into each other.
pub fn emplacements_face_each_other(a: (f32, f32, f32), b: (f32, f32, f32)) -> bool {
    let off = |from: (f32, f32, f32), to: (f32, f32, f32)| {
        wrap_angle((to.0 - from.0).patan2(to.1 - from.1) - from.2).abs()
    };
    dist_sq(a.0, a.1, b.0, b.1) < FACING_PAIR_M * FACING_PAIR_M
        && off(a, b) <= FACING_PAIR_HALF_ANGLE
        && off(b, a) <= FACING_PAIR_HALF_ANGLE
}

/// Routes planned into a base: from the nearest enemy HQs and the nearest capture points.
const ROUTED_ENEMY_HQS: usize = 2;
const ROUTED_POINTS: usize = 8;

/// Routes that come in closer together than this are one approach.
const SAME_APPROACH_M: f32 = 18.0;
/// Clear ground (m) between a route's centre line and an added emplacement's edge.
const ROUTE_CLEARANCE_M: f32 = 2.2;
/// Clear ground (m) kept round a base module pad.
const PAD_CLEARANCE_M: f32 = 8.0;

/// One way into a base.
#[derive(Debug, Clone, PartialEq)]
pub struct BaseApproach {
    /// Where it comes within [`APPROACH_GATE_M`] of the HQ.
    pub gate: (f32, f32),
    /// The stretch between [`APPROACH_NEAR_M`] and [`APPROACH_FAR_M`], from the HQ outward.
    pub lane: Vec<(f32, f32)>,
    /// Routes that use it.
    pub routes: usize,
    /// An enemy HQ lies at the end of one of them.
    pub from_enemy_hq: bool,
}

/// `(range, half arc)` of an army's base emplacement.
fn fire_sector(kind: BaseDefenseKind) -> (f32, f32) {
    let half_arc = match kind {
        BaseDefenseKind::UsM2hbNest => crate::US_BASE_MG_HALF_ARC_RAD,
        BaseDefenseKind::OkwFlakEmplacement => std::f32::consts::PI,
        BaseDefenseKind::MgBunker => crate::BASE_BUNKER_HALF_ARC_RAD,
    };
    (kind.range_m(), half_arc)
}

impl SimWorld {
    /// The main ways into `pid`'s base, the busiest first.
    pub fn base_approaches(&self, pid: PlayerId) -> Vec<BaseApproach> {
        let Some(p) = self.players.get(pid as usize) else {
            return Vec::new();
        };
        let (hq, team) = ((p.hq_x, p.hq_z), p.team);
        let far = |x: f32, z: f32| dist_sq(x, z, hq.0, hq.1);
        let nearest = |mut at: Vec<(f32, f32)>, n: usize| {
            at.sort_by(|a, b| far(a.0, a.1).total_cmp(&far(b.0, b.1)));
            at.truncate(n);
            at
        };
        let enemies = nearest(
            self.players
                .iter()
                .filter(|e| e.team != team)
                .map(|e| (e.hq_x, e.hq_z))
                .collect(),
            ROUTED_ENEMY_HQS,
        );
        let points = nearest(
            self.points
                .iter()
                .map(|p| (p.x, p.z))
                .filter(|&(x, z)| far(x, z) > APPROACH_FAR_M * APPROACH_FAR_M)
                .collect(),
            ROUTED_POINTS,
        );
        let mut goals: Vec<((f32, f32), NavAgent, bool)> = Vec::new();
        for at in enemies {
            goals.push((at, NavAgent::Infantry, true));
            goals.push((at, NavAgent::Tracked, true));
        }
        goals.extend(points.into_iter().map(|at| (at, NavAgent::Infantry, false)));
        let mut found: Vec<BaseApproach> = Vec::new();
        let mut routes = 0usize;
        for (goal, agent, enemy) in goals {
            let path = self.nav.find_path_for(hq.0, hq.1, goal.0, goal.1, agent);
            let Some((gate, lane)) = route_lane(hq, &path) else {
                continue;
            };
            routes += 1;
            let same = found
                .iter_mut()
                .filter(|a| {
                    dist_sq(a.gate.0, a.gate.1, gate.0, gate.1) < SAME_APPROACH_M * SAME_APPROACH_M
                })
                .min_by(|a, b| {
                    let d = |a: &BaseApproach| dist_sq(a.gate.0, a.gate.1, gate.0, gate.1);
                    d(a).total_cmp(&d(b))
                });
            match same {
                Some(a) => {
                    a.routes += 1;
                    a.from_enemy_hq |= enemy;
                }
                None => found.push(BaseApproach {
                    gate,
                    lane,
                    routes: 1,
                    from_enemy_hq: enemy,
                }),
            }
        }
        found.retain(|a| a.from_enemy_hq || a.routes as f32 >= MAIN_APPROACH_SHARE * routes as f32);
        found.sort_by_key(|a| std::cmp::Reverse(a.routes));
        found
    }

    /// Share of `approach` that an emplacement of `kind` at `(x, z)` facing `yaw` fires on.
    fn emplacement_reach(
        &self,
        kind: BaseDefenseKind,
        (x, z, yaw): (f32, f32, f32),
        approach: &BaseApproach,
    ) -> f32 {
        let (range, half_arc) = fire_sector(kind);
        let hit = approach
            .lane
            .iter()
            .filter(|&&(lx, lz)| {
                dist_sq(x, z, lx, lz) <= range * range
                    && wrap_angle((lx - x).patan2(lz - z) - yaw).abs() <= half_arc
                    // Hedgerows are sight blockers too.
                    && !self.sight_blocker_between(x, z, lx, lz)
            })
            .count();
        hit as f32 / approach.lane.len().max(1) as f32
    }

    /// Whether an emplacement of `pid`'s team guards `approach`.
    pub fn base_approach_covered(&self, pid: PlayerId, approach: &BaseApproach) -> bool {
        let Some(team) = self.players.get(pid as usize).map(|p| p.team) else {
            return false;
        };
        self.buildings
            .iter()
            .filter(|b| b.kind == BuildingKind::BaseBunker && b.team == team && b.hp > 0.0)
            .any(|b| {
                let kind = self
                    .players
                    .get(b.owner as usize)
                    .map_or(BaseDefenseKind::MgBunker, |p| {
                        BaseDefenseKind::for_faction(p.faction)
                    });
                self.emplacement_reach(kind, (b.x, b.z, b.yaw), approach) >= APPROACH_COVER_SHARE
            })
    }

    /// `pid`'s emplacements on the ways into its base.
    pub fn outer_base_defenses(&self, pid: PlayerId) -> usize {
        self.buildings
            .iter()
            .filter(|b| {
                b.owner == pid
                    && b.kind == BuildingKind::BaseBunker
                    && !self.m79_is_usf_inner_pillbox(b)
            })
            .count()
    }

    /// Whether a site the sim picks for `team` keeps its distance from every allied
    /// emplacement and HQ and does not aim into a neighbour.
    pub(crate) fn added_defense_site_ok(&self, team: u8, site: (f32, f32, f32)) -> bool {
        self.buildings
            .iter()
            .filter(|b| b.team == team && b.hp > 0.0)
            .all(|b| {
                let min = match b.kind {
                    BuildingKind::BaseBunker => ADDED_DEFENSE_SPACING_M,
                    BuildingKind::Hq => ADDED_DEFENSE_HQ_GAP_M,
                    _ => return true,
                };
                dist_sq(site.0, site.1, b.x, b.z) >= min * min
                    && (b.kind == BuildingKind::Hq
                        || !emplacements_face_each_other(site, (b.x, b.z, b.yaw)))
            })
    }

    /// Emplacements of `pid`'s team that stand round its base, an ally's included: two HQs
    /// side by side share them.
    fn base_defenses_round(&self, pid: PlayerId) -> usize {
        let Some(p) = self.players.get(pid as usize) else {
            return 0;
        };
        self.buildings
            .iter()
            .filter(|b| {
                b.team == p.team
                    && b.kind == BuildingKind::BaseBunker
                    && !self.m79_is_usf_inner_pillbox(b)
                    && dist_sq(b.x, b.z, p.hq_x, p.hq_z) <= APPROACH_FAR_M * APPROACH_FAR_M
            })
            .count()
    }

    /// Add the emplacements `pid`'s base is short of. Runs once every base is laid out.
    pub(crate) fn m80_supplement_base_defenses(&mut self, pid: PlayerId) {
        if self.players.get(pid as usize).is_none() {
            return;
        }
        // A map built in code (its base is no archive path) keeps its three fallback sites.
        if !self.map.vfs_base.contains('/') && self.outer_base_defenses(pid) >= MIN_BASE_DEFENSES {
            return;
        }
        self.refresh_sight_block_cache();
        let mut added = 0;
        // A new emplacement can turn a route a few metres, so the ways in are planned again
        // until nothing is missing.
        while added < MAX_ADDED_BASE_DEFENSES {
            let approaches = self.base_approaches(pid);
            let open: Vec<usize> = (0..approaches.len())
                .filter(|&i| !self.base_approach_covered(pid, &approaches[i]))
                .collect();
            let wanted = if !open.is_empty() {
                open
            } else if self.base_defenses_round(pid) < MIN_BASE_DEFENSES {
                (0..approaches.len()).collect()
            } else {
                break;
            };
            let Some(_) = wanted
                .into_iter()
                .find(|&i| self.add_emplacement_on(pid, &approaches[i], &approaches))
            else {
                break;
            };
            added += 1;
        }
    }

    /// Stand one more emplacement where it fires along `approach`. `false` when the base has
    /// no ground for it.
    fn add_emplacement_on(
        &mut self,
        pid: PlayerId,
        approach: &BaseApproach,
        all: &[BaseApproach],
    ) -> bool {
        let p = &self.players[pid as usize];
        let (hx, hz) = (p.hq_x, p.hq_z);
        let kind = BaseDefenseKind::for_faction(p.faction);
        let hq_sector = self.sector_at(hx, hz);
        let bearing = (approach.gate.0 - hx).patan2(approach.gate.1 - hz);
        // It aims down the far half of the approach, away from the HQ.
        let Some(&aim) = approach.lane.last() else {
            return false;
        };
        // In the HQ's own sector near the way in; a cramped base takes the ground round it.
        let site = [(hq_sector, 14i32), (hq_sector, 24), (None, 24)]
            .into_iter()
            .find_map(|(sector, spread)| {
                self.best_emplacement_site(pid, kind, approach, all, sector, (bearing, spread), aim)
            });
        let Some(site) = site else {
            return false;
        };
        self.push_base_defense(pid, site);
        true
    }

    /// The best `(x, z, yaw)` within `spread` steps of 0.07 rad of `bearing` from the HQ.
    #[allow(clippy::too_many_arguments)]
    fn best_emplacement_site(
        &self,
        pid: PlayerId,
        kind: BaseDefenseKind,
        approach: &BaseApproach,
        all: &[BaseApproach],
        sector: Option<u8>,
        (bearing, spread): (f32, i32),
        aim: (f32, f32),
    ) -> Option<(f32, f32, f32)> {
        let p = self.players.get(pid as usize)?;
        let (hx, hz) = (p.hq_x, p.hq_z);
        let r = building_obstacle_radius(BuildingKind::BaseBunker);
        let mut best: Option<(f32, (f32, f32, f32))> = None;
        for ring in 0..12 {
            let d = 21.0 + ring as f32 * 2.0;
            for step in -spread..=spread {
                let a = bearing + step as f32 * 0.07;
                let (x, z) = (hx + a.psin() * d, hz + a.pcos() * d);
                let yaw = (aim.0 - x).patan2(aim.1 - z);
                // Outward: never back over its own HQ.
                if wrap_angle(yaw - (x - hx).patan2(z - hz)).abs() > std::f32::consts::FRAC_PI_2 {
                    continue;
                }
                let lane_gap = all
                    .iter()
                    .flat_map(|a| a.lane.iter())
                    .map(|&(lx, lz)| dist_sq(x, z, lx, lz))
                    .fold(f32::MAX, f32::min)
                    .sqrt();
                if lane_gap < r + ROUTE_CLEARANCE_M
                    || !self.added_defense_site_ok(p.team, (x, z, yaw))
                    || !self.emplacement_ground_ok(x, z, r, sector)
                {
                    continue;
                }
                let reach = self.emplacement_reach(kind, (x, z, yaw), approach);
                if reach < APPROACH_COVER_SHARE {
                    continue;
                }
                // Full reach first, then close beside the route, about 30 m out.
                let score = reach * 40.0 - lane_gap - (d - 30.0).abs() * 0.5;
                if best.is_none_or(|(s, _)| score > s + 1e-4) {
                    best = Some((score, (x, z, yaw)));
                }
            }
        }
        best.map(|(_, site)| site)
    }

    /// Dry, open, off the road, in the HQ's sector, clear of buildings and module pads.
    fn emplacement_ground_ok(&self, x: f32, z: f32, r: f32, hq_sector: Option<u8>) -> bool {
        self.picked_site_clear(x, z)
            && (hq_sector.is_none() || self.sector_at(x, z) == hq_sector)
            && !self.negative_cover_at(x, z)
            && (0..8).all(|k| {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (ex, ez) = (x + a.psin() * (r + 0.4), z + a.pcos() * (r + 0.4));
                !self.nav.is_blocked_world(ex, ez)
                    && self.map.water_class_at(ex, ez) == poz2_map::WaterDepthClass::Dry
            })
            && self
                .base_modules
                .iter()
                .flat_map(|m| Self::m85_post_discs(m.kind, (m.x, m.z), self.base_front(m.owner)))
                .all(|(px, pz, _)| {
                    dist_sq(x, z, px, pz) >= (PAD_CLEARANCE_M + r) * (PAD_CLEARANCE_M + r)
                })
            && self
                .players
                .iter()
                .all(|p| dist_sq(x, z, p.hq_x, p.hq_z) >= 20.0 * 20.0)
    }
}

/// Where `path` (from the HQ outward) leaves the gate circle for good, and its stretch from
/// [`APPROACH_NEAR_M`] to [`APPROACH_FAR_M`]. `None` for a route that never gets that far.
#[allow(clippy::type_complexity)]
fn route_lane(hq: (f32, f32), path: &[(f32, f32)]) -> Option<((f32, f32), Vec<(f32, f32)>)> {
    let d = |p: (f32, f32)| dist_sq(p.0, p.1, hq.0, hq.1).sqrt();
    let mut pts = vec![hq];
    let mut from = hq;
    for &to in path {
        let n = (dist_sq(from.0, from.1, to.0, to.1).sqrt() / 2.0)
            .ceil()
            .max(1.0) as usize;
        for k in 1..=n {
            let t = k as f32 / n as f32;
            pts.push((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
        }
        from = to;
        if d(to) > APPROACH_FAR_M * 2.5 {
            break;
        }
    }
    let gate = pts.iter().rposition(|&p| d(p) <= APPROACH_GATE_M)?;
    if gate + 1 >= pts.len() {
        return None;
    }
    let inner = pts[..gate].iter().rposition(|&p| d(p) < APPROACH_NEAR_M)?;
    let outer = pts[gate..]
        .iter()
        .position(|&p| d(p) > APPROACH_FAR_M)
        .map_or(pts.len(), |i| gate + i);
    let lane = pts[inner + 1..outer].to_vec();
    (lane.len() >= 2).then_some((pts[gate], lane))
}
