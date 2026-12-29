//! Movement and placement rules: infantry stepping out of a moving light vehicle's lane,
//! the stuck-retreat cancel, the garrison exit ring, off-map entry points on open ground,
//! the impassable capture-point flag, and the off-map strike and drop target rules.

use poz2_map::portable_math::PortableMath;
use crate::protocol::AbilityResolution;
use crate::*;

/// A retreating squad that gains less than this many metres...
pub const RETREAT_STUCK_PROGRESS_M: f32 = 1.5;
/// ...over this many seconds gives up the retreat.
pub const RETREAT_STUCK_SECS: f32 = 35.0;
/// Radius of the impassable, coverless disc at the foot of every capture-point flag.
pub const CAPTURE_FLAG_OBSTACLE_M: f32 = 1.0;
/// Light vehicles (those that cannot crush) at or above this speed clear infantry out of
/// their lane.
pub const LIGHT_VEHICLE_SIDESTEP_MIN_SPEED: f32 = 1.0;
/// Metres a second infantry sidesteps out of a light vehicle's lane.
pub const LIGHT_VEHICLE_SIDESTEP_SPEED: f32 = 3.0;
/// Half-width of the lane in front of a light vehicle that infantry step out of.
pub const LIGHT_VEHICLE_LANE_HALF_WIDTH_M: f32 = 2.2;
/// Radius around an HQ treated as its base sector on maps with no territory data.
pub const HQ_SECTOR_FALLBACK_RADIUS_M: f32 = 35.0;

/// Rings and directions the garrison exit search tries before giving up.
const GARRISON_EXIT_RINGS: usize = 8;
const GARRISON_EXIT_RING_STEP_M: f32 = 1.5;
const GARRISON_EXIT_DIRECTIONS: usize = 16;
/// Spacing of the candidates along a map edge, and the clearance a vehicle needs there.
const OFFMAP_EDGE_STEP_M: f32 = 4.0;
pub(crate) const OFFMAP_ENTRY_CLEARANCE_M: f32 = 2.5;

/// Ring (m) around a capture point that capture orders fan out on: well inside the 10 m
/// capture circle, clear of the flag disc.
pub const CAPTURE_FAN_RADIUS_M: f32 = 4.5;

/// A per-squad spot on a ring of `ring_m` around `(cx, cz)`.
///
/// Squads step around the ring by the golden angle of their id, and alternate between the
/// full ring and 60% of it, so three or four squads sent to the same flag or front each
/// get their own spot instead of piling onto one coordinate. Deterministic: the same squad
/// always gets the same spot.
pub fn fan_out_slot(cx: f32, cz: f32, squad_id: SquadId, ring_m: f32) -> (f32, f32) {
    const GOLDEN_ANGLE: f32 = 2.399_963;
    let angle = (squad_id % 64) as f32 * GOLDEN_ANGLE;
    let r = if squad_id.is_multiple_of(2) {
        ring_m
    } else {
        ring_m * 0.6
    };
    (cx + angle.psin() * r, cz + angle.pcos() * r)
}

/// Why a targeted off-map ability refuses the clicked point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoctrineTargetBlock {
    /// The point is under fog of war for the caster's team.
    FogOfWar,
    /// The point is inside an HQ base sector the ability may not hit.
    BaseSector,
}

impl DoctrineTargetBlock {
    /// Ticker text shown at the refused point.
    pub fn ticker_text(self) -> &'static str {
        match self {
            Self::FogOfWar => "TARGET MUST BE VISIBLE!",
            Self::BaseSector => "CANNOT TARGET A BASE SECTOR!",
        }
    }
}

/// How an off-map ability reaches its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OffmapTarget {
    /// Barrages, bombing and strafing runs: no fog, no HQ sector of either side.
    Strike,
    /// Paradrops, supply and mine drops: no fog, no enemy HQ sector.
    Drop,
    /// Directional smoke bombing runs (`stuka_smoke_bomb`, `stuka_smoke_bomb_okw`): retail
    /// `can_target_in_fow` true with no `require_visible`, so fog is fine; no HQ sector of
    /// either side.
    SmokeRun,
}

impl SimWorld {
    /// A gun on wheels is moved sideways out of the lane of a moving vehicle: any gun out of a
    /// light vehicle that cannot crush, and (Milestone 49) a friendly one out of a friendly
    /// tank that can (enemies of a crusher dodge it in `step_tank_crush_and_dodge` instead).
    /// The lane is behind a reversing hull, so a tank backing away never shoves anyone, and a
    /// stalled or spinning hull clears no lane. A gun goes to the side that has room for
    /// the whole sidestep ([`LIGHT_VEHICLE_LANE_HALF_WIDTH_M`] plus a body), so nobody is
    /// pressed into a wall or hedgerow beside the road; with room on neither side it takes
    /// whichever single step is open.
    ///
    /// Milestone 85 (BUG-586): men on foot were moved like this too, the whole squad as one
    /// block. They make way themselves now (`giving_way`).
    pub(crate) fn step_light_vehicle_sidestep(&mut self) {
        // (vehicle id, team, crusher, x, z, drive dir x, drive dir z, speed)
        #[allow(
            clippy::type_complexity,
            reason = "local snapshot tuple, used only in this function"
        )]
        let movers: Vec<(SquadId, TeamId, bool, f32, f32, f32, f32, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.role.is_vehicle()
                    && s.models > 0
                    && s.boarded_in.is_none()
                    && s.cur_speed >= LIGHT_VEHICLE_SIDESTEP_MIN_SPEED
                    // Milestone 34: a vehicle spinning in place against a wall clears no lane.
                    && !s.wheels_spinning()
            })
            .map(|s| {
                let yaw = if crate::vehicles::vehicle_facing::drives_reversed(s) {
                    wrap_angle(s.facing_yaw + std::f32::consts::PI)
                } else {
                    s.facing_yaw
                };
                (
                    s.id,
                    s.team,
                    s.can_crush_infantry(),
                    s.x,
                    s.z,
                    yaw.psin(),
                    yaw.pcos(),
                    s.cur_speed,
                )
            })
            .collect();
        if movers.is_empty() {
            return;
        }
        let discs = self.structure_footprints();
        let nav = &self.nav;
        let bounds = self.playable_bounds_share(0.49);
        let open = |x: f32, z: f32| {
            bounds.contains(x, z)
                && !motion_blocked(nav, &discs, x, z, 0.5, NavAgent::Infantry)
        };
        // Room to run `dist` m along `dir` from `(x, z)`.
        let room = |x: f32, z: f32, dir: (f32, f32), dist: f32| {
            let steps = (dist / 0.75).ceil().max(1.0) as i32;
            (1..=steps).all(|k| {
                let d = (k as f32 * 0.75).min(dist);
                open(x + dir.0 * d, z + dir.1 * d)
            })
        };
        for sq in self.squads.values_mut() {
            if sq.role != SquadRole::AtGun
                || sq.models == 0
                || sq.garrisoned_in.is_some()
                || sq.boarded_in.is_some()
                || is_dodging(sq)
                || squad_dodge_mult(sq) <= 0.0
            {
                continue;
            }
            for &(vid, vteam, crusher, vx, vz, dx, dz, speed) in &movers {
                if vid == sq.id || (crusher && vteam != sq.team) {
                    continue;
                }
                let (rx, rz) = (sq.x - vx, sq.z - vz);
                let fwd = rx * dx + rz * dz;
                let side = rx * (-dz) + rz * dx;
                let ahead = 3.0 + speed * 1.5;
                if !(-1.0..=ahead).contains(&fwd) || side.abs() >= LIGHT_VEHICLE_LANE_HALF_WIDTH_M {
                    continue;
                }
                let left = (-dz, dx);
                let right = (dz, -dx);
                let prefer_left = if side.abs() > 0.05 {
                    side > 0.0
                } else {
                    sq.id % 2 == 0
                };
                let (first, second) = if prefer_left {
                    (left, right)
                } else {
                    (right, left)
                };
                // How far each way the centre still has to go to leave the lane, plus a body.
                let need = |dir: (f32, f32)| {
                    let along = if dir == left { side } else { -side };
                    (LIGHT_VEHICLE_LANE_HALF_WIDTH_M - along).max(0.0) + 0.5
                };
                let step = LIGHT_VEHICLE_SIDESTEP_SPEED * SIM_DT;
                let order = if room(sq.x, sq.z, first, need(first))
                    || !room(sq.x, sq.z, second, need(second))
                {
                    [first, second]
                } else {
                    [second, first]
                };
                for dir in order {
                    let (nx, nz) = (sq.x + dir.0 * step, sq.z + dir.1 * step);
                    if open(nx, nz) {
                        sq.x = nx;
                        sq.z = nz;
                        break;
                    }
                }
                break;
            }
        }
    }

    /// Cancel a retreat that has made less than [`RETREAT_STUCK_PROGRESS_M`] of progress in
    /// [`RETREAT_STUCK_SECS`], so a squad wedged on the way home can be ordered again.
    pub(crate) fn step_retreat_progress(&mut self) {
        let mut cancelled: Vec<(f32, f32)> = Vec::new();
        for sq in self.squads.values_mut() {
            if !sq.retreating
                || sq.models == 0
                || sq.garrisoned_in.is_some()
                || sq.boarded_in.is_some()
            {
                sq.retreat_anchor = None;
                sq.retreat_stuck_secs = 0.0;
                continue;
            }
            let (ax, az) = *sq.retreat_anchor.get_or_insert((sq.x, sq.z));
            if dist_sq(sq.x, sq.z, ax, az) >= RETREAT_STUCK_PROGRESS_M * RETREAT_STUCK_PROGRESS_M {
                sq.retreat_anchor = Some((sq.x, sq.z));
                sq.retreat_stuck_secs = 0.0;
                continue;
            }
            sq.retreat_stuck_secs += SIM_DT;
            if sq.retreat_stuck_secs >= RETREAT_STUCK_SECS {
                sq.retreating = false;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.order = OrderKind::None;
                sq.cur_speed = 0.0;
                sq.retreat_anchor = None;
                sq.retreat_stuck_secs = 0.0;
                cancelled.push((sq.x, sq.z));
            }
        }
        for (x, z) in cancelled {
            self.push_ticker(x, z, "RETREAT CANCELLED", TickerKind::Bounce);
        }
    }

    /// Where a squad leaving map building `bid` steps out: the first open spot on rings
    /// growing out from the walls, south door (+z) first.
    pub(crate) fn garrison_exit_point(&self, bid: u32) -> Option<(f32, f32)> {
        let b = self.world_buildings.iter().find(|b| b.id == bid)?;
        let discs = self.structure_footprints();
        let bounds = self.playable_bounds_share(0.49);
        let first = (b.x, b.z + b.radius + WORLD_BUILDING_EXIT_PAD);
        let open = |x: f32, z: f32| {
            bounds.contains(x, z)
                && !motion_blocked(&self.nav, &discs, x, z, 0.5, NavAgent::Infantry)
                && !self.world_buildings.iter().any(|wb| {
                    !wb.destroyed
                        && wb.radius > 0.0
                        && dist_sq(x, z, wb.x, wb.z) < wb.radius * wb.radius
                })
        };
        for ring in 0..GARRISON_EXIT_RINGS {
            let r = b.radius + WORLD_BUILDING_EXIT_PAD + ring as f32 * GARRISON_EXIT_RING_STEP_M;
            for k in 0..GARRISON_EXIT_DIRECTIONS {
                let a = k as f32 * std::f32::consts::TAU / GARRISON_EXIT_DIRECTIONS as f32;
                let (x, z) = (b.x + a.psin() * r, b.z + a.pcos() * r);
                if open(x, z) {
                    return Some((x, z));
                }
            }
        }
        Some(first)
    }

    /// The ground an off-map arrival can really cover from the HQ of `pid`: what a
    /// squad on foot reaches and what a wheeled vehicle reaches. Milestone 62 (BUG-185):
    /// the entry point used to be tested against [`NavGrid::reach_from`], which counts
    /// every crushable prop as open, so a pocket behind a hedgerow that only a heavy tank
    /// crushes passed as "connected to the HQ" and whatever arrived there never got out.
    ///
    /// Milestone 85 (BUG-499): from before its door, not from its middle. A full US Forces
    /// base leaves a car no way round its headquarters, so nothing counted as connected to
    /// it, every authored entry point was refused, and what arrived came in at the nearest
    /// point of the map's edge, whatever stood there.
    pub(crate) fn arrival_reach(&self, pid: PlayerId) -> [crate::pathing::NavReach; 2] {
        let hq = self
            .players
            .get(pid as usize)
            .map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
        [NavAgent::Infantry, NavAgent::Wheeled].map(|agent| {
            let (x, z) = self.m85_before_hq(pid, hq, agent);
            self.nav.reach_from_for(x, z, agent)
        })
    }

    /// The line off-map arrivals come in at: 4 m inside the battlefield
    /// ([`Self::playable_bounds`]), less on a very small one.
    pub(crate) fn offmap_entry_bounds(&self) -> poz2_map::PlayableBounds {
        let b = self.playable_bounds();
        let least = (b.max_x - b.min_x).min(b.max_z - b.min_z);
        b.inset(4.0f32.min(least * 0.05))
    }

    /// An off-map entry point on the map edge behind `player_id`'s HQ that is passable, clear
    /// of buildings, rubble and structures, and connected to the HQ by ground. Edges are tried
    /// nearest first, each from the point level with the HQ outwards.
    pub(crate) fn find_offmap_entry_point(&self, player_id: PlayerId) -> Option<(f32, f32)> {
        let p = self.players.get(player_id as usize)?;
        let (hx, hz) = (p.hq_x, p.hq_z);
        let bounds = self.playable_bounds();
        let edge = self.offmap_entry_bounds();
        let (cx, cz) = edge.clamp(hx, hz);
        let (rows, cols) = ((edge.min_z, edge.max_z), (edge.min_x, edge.max_x));
        let [west, east, north, south] = bounds.edges_from(hx, hz);
        // (fixed coordinate is x?, fixed value, start along the edge, edge ends, distance)
        let mut edges = [
            (true, edge.min_x, cz, rows, west.0.abs()),
            (true, edge.max_x, cz, rows, east.0.abs()),
            (false, edge.min_z, cx, cols, north.0.abs()),
            (false, edge.max_z, cx, cols, south.0.abs()),
        ];
        edges.sort_by(|a, b| a.4.total_cmp(&b.4));
        let reach = self.arrival_reach(player_id);
        let discs = self.vehicle_footprints();
        let clear = |x: f32, z: f32| -> bool {
            if !reach.iter().all(|r| r.contains(x, z)) || self.point_on_rubble(x, z) {
                return false;
            }
            let ring_blocked = (0..8).any(|k| {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (px, pz) = (
                    x + a.psin() * OFFMAP_ENTRY_CLEARANCE_M,
                    z + a.pcos() * OFFMAP_ENTRY_CLEARANCE_M,
                );
                bounds.contains(px, pz) && self.nav.is_blocked_world(px, pz)
            });
            !ring_blocked
                && !self.nav.is_blocked_world(x, z)
                && !discs.iter().any(|&(dx, dz, r)| {
                    let rr = r + OFFMAP_ENTRY_CLEARANCE_M;
                    dist_sq(x, z, dx, dz) < rr * rr
                })
        };
        for (fixed_x, fixed, start, (first, last), _) in edges {
            let steps = ((last - first) / OFFMAP_EDGE_STEP_M).ceil() as i32;
            for k in 0..=steps {
                // 0, +1, -1, +2, -2, ... steps away from the point level with the HQ.
                let n = (k + 1) / 2;
                let sign = if k % 2 == 1 { 1.0 } else { -1.0 };
                let along = start + sign * n as f32 * OFFMAP_EDGE_STEP_M;
                if along < first || along > last {
                    continue;
                }
                let (x, z) = if fixed_x {
                    (fixed, along)
                } else {
                    (along, fixed)
                };
                if clear(x, z) {
                    return Some((x, z));
                }
            }
        }
        None
    }

    /// Footprint discs of every capture-point flag: [`CAPTURE_FLAG_OBSTACLE_M`] of solid pole.
    pub(crate) fn capture_flag_discs(&self) -> impl Iterator<Item = (f32, f32, f32)> + '_ {
        self.points
            .iter()
            .map(|p| (p.x, p.z, CAPTURE_FLAG_OBSTACLE_M))
    }

    /// The flag pole gives no cover: clear the cover cells under every capture-point flag.
    pub(crate) fn clear_capture_flag_cover(&mut self) {
        let (pw, ph) = (self.playable_width, self.playable_height);
        let points: Vec<(f32, f32)> = self.points.iter().map(|p| (p.x, p.z)).collect();
        let grid = &mut self.map_mut().cover;
        if grid.width == 0 || grid.height == 0 || grid.cells.len() < grid.width * grid.height {
            return;
        }
        let cell_w = pw / grid.width as f32;
        let cell_h = ph / grid.height as f32;
        for (px, pz) in points {
            let r = CAPTURE_FLAG_OBSTACLE_M;
            let x0 = (((px - r + pw * 0.5) / cell_w).floor().max(0.0)) as usize;
            let x1 = (((px + r + pw * 0.5) / cell_w).floor().max(0.0) as usize).min(grid.width - 1);
            let z0 = (((pz - r + ph * 0.5) / cell_h).floor().max(0.0)) as usize;
            let z1 =
                (((pz + r + ph * 0.5) / cell_h).floor().max(0.0) as usize).min(grid.height - 1);
            for cz in z0..=z1 {
                for cx in x0..=x1 {
                    // The pole's own cover goes; an open road under it stays Negative.
                    let cell = &mut grid.cells[cz * grid.width + cx];
                    if *cell != poz2_map::COVER_CELL_NEGATIVE {
                        *cell = poz2_map::COVER_CELL_OPEN;
                    }
                }
            }
        }
    }

    /// True when `(x, z)` lies in the base sector of an HQ; with `of_team` set, only HQs of
    /// players on that team count.
    pub fn point_in_hq_sector(&self, x: f32, z: f32, of_team: Option<TeamId>) -> bool {
        let (pw, ph) = (self.playable_width, self.playable_height);
        let terr = self.map.territory.as_ref();
        self.players
            .iter()
            .filter(|p| of_team.is_none_or(|t| p.team == t))
            .any(|p| {
                let hq_sector = terr.map(|t| t.sector_at_world(p.hq_x, p.hq_z, pw, ph));
                match (terr, hq_sector) {
                    (Some(t), Some(s)) if s != 0 => t.sector_at_world(x, z, pw, ph) == s,
                    _ => {
                        dist_sq(x, z, p.hq_x, p.hq_z)
                            <= HQ_SECTOR_FALLBACK_RADIUS_M * HQ_SECTOR_FALLBACK_RADIUS_M
                    }
                }
            })
    }

    fn offmap_target_block(
        &self,
        player_id: PlayerId,
        target: OffmapTarget,
        x: f32,
        z: f32,
    ) -> Option<DoctrineTargetBlock> {
        let team = self.players.get(player_id as usize)?.team;
        if target != OffmapTarget::SmokeRun && !self.is_point_visible_to_team(team, x, z) {
            return Some(DoctrineTargetBlock::FogOfWar);
        }
        let in_base = match target {
            OffmapTarget::Strike | OffmapTarget::SmokeRun => self.point_in_hq_sector(x, z, None),
            OffmapTarget::Drop => self
                .players
                .iter()
                .filter(|p| p.team != team)
                .any(|p| self.point_in_hq_sector(x, z, Some(p.team))),
        };
        in_base.then_some(DoctrineTargetBlock::BaseSector)
    }

    /// Why slot `slot` of `player_id`'s locked-in commander may not be aimed at `(x, z)`,
    /// or `None`. Barrages and air strikes refuse fog and every HQ sector; paradrops,
    /// supply drops and mine drops refuse fog and the enemy HQ sector.
    pub fn retail_ability_target_block(
        &self,
        player_id: PlayerId,
        slot: u8,
        x: f32,
        z: f32,
    ) -> Option<DoctrineTargetBlock> {
        let commander = self.active_retail_commander(player_id)?;
        let row = *commander.doctrine().get(slot as usize)?;
        if row.is_smoke_plane_run() {
            return self.offmap_target_block(player_id, OffmapTarget::SmokeRun, x, z);
        }
        let target = match row.effect() {
            DoctrineEffect::Barrage { .. } => OffmapTarget::Strike,
            DoctrineEffect::CallIn {
                entry: CallInEntry::Drop,
                ..
            }
            | DoctrineEffect::Supply { .. }
            | DoctrineEffect::Mines { .. } => OffmapTarget::Drop,
            _ => return None,
        };
        self.offmap_target_block(player_id, target, x, z)
    }

    /// [`Self::retail_ability_target_block`] for the legacy [`CommanderAbilityKind`] path.
    pub fn commander_ability_target_block(
        &self,
        player_id: PlayerId,
        ability: CommanderAbilityKind,
        x: f32,
        z: f32,
    ) -> Option<DoctrineTargetBlock> {
        use CommanderAbilityKind as K;
        let target = match ability {
            K::HeavyMortarBarrage | K::IncendiaryBarrage | K::Il2SturmovikRun => {
                OffmapTarget::Strike
            }
            K::CallInParatroopers
            | K::ParadropAtGun
            | K::ParadropMg
            | K::Fallschirmjager
            | K::AirborneAssault
            | K::SupplyDrop => OffmapTarget::Drop,
            _ if matches!(
                ability.resolution(),
                Some(AbilityResolution::Artillery { .. })
            ) =>
            {
                OffmapTarget::Strike
            }
            _ => return None,
        };
        self.offmap_target_block(player_id, target, x, z)
    }
}
