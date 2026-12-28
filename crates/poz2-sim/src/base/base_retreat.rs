//! Retreats that end in the open yard in front of the base.
//!
//! * **Retreat (BUG-479).** A squad retreating to its own HQ ran for the HQ's centre: past
//!   (British: through) the weapon racks in the front yard and on to the wall. It now runs
//!   for a clear spot in the open yard in front of the base ([`SimWorld::base_muster_point`])
//!   and its retreat is over [`RETREAT_MUSTER_RADIUS_M`] from that spot, or once it is
//!   [`RETREAT_HQ_RIM_M`] from the HQ's own wall (a squad coming home round the back).

use poz2_map::portable_math::PortableMath;
use crate::*;

// ---------------------------------------------------------------------------------------
// BUG-479: the base entrance
// ---------------------------------------------------------------------------------------

/// A retreat home is over this close to the squad's muster spot (m).
pub const RETREAT_MUSTER_RADIUS_M: f32 = 5.0;
/// A retreat home is over this close to the HQ's own wall, from any side (m).
pub const RETREAT_HQ_RIM_M: f32 = 6.0;
/// Clear ground between a muster spot and a structure or weapon rack (m).
const MUSTER_CLEARANCE_M: f32 = 2.5;
/// How far in front of the HQ's centre the muster spots start (m), with no rack in front.
const MUSTER_FORWARD_M: f32 = 9.5;
/// Side offsets (m) of the muster spots, nearest the HQ's axis first, and the further rows
/// tried when the first is built over.
const MUSTER_SIDES_M: [f32; 5] = [0.0, 4.0, -4.0, 8.0, -8.0];
const MUSTER_ROWS_M: [f32; 3] = [0.0, 2.5, 5.0];
/// A spot another own squad stands on or runs for is left to it when a free one exists (m).
const MUSTER_SPACING_M: f32 = 3.0;

/// A way that ends this near the middle of the base (m) leads home: the headquarters itself is
/// solid, and a route to it ends at the nearest open cell.
const HOME_REACHED_M: f32 = 24.0;

/// Whether `path` ends within `reach` of `goal`.
fn gets_there(path: &[(f32, f32)], goal: (f32, f32), reach: f32) -> bool {
    path.last()
        .is_some_and(|end| dist_sq(end.0, end.1, goal.0, goal.1) <= reach * reach)
}

impl SimWorld {
    /// BUG-479: the open spot in front of `player_id`'s HQ, on the enemy side of any weapon
    /// rack, that a squad `squad_id` retreating home runs for. `None` without an HQ or with
    /// no clear ground there.
    pub fn base_muster_point(&self, player_id: PlayerId, squad_id: SquadId) -> Option<(f32, f32)> {
        let hq = self
            .buildings
            .iter()
            .find(|b| b.owner == player_id && b.kind == BuildingKind::Hq)?;
        let (fx, fz) = (hq.yaw.psin(), hq.yaw.pcos());
        let (rx, rz) = (fz, -fx);
        // Weapon racks are no obstacle to the nav grid: keep off their footprints here.
        let racks: Vec<(f32, f32, f32)> = self
            .base_modules
            .iter()
            .filter(|m| m.kind.building().is_none())
            .map(|m| (m.x, m.z, crate::base::british_base::british_module_radius(m.kind)))
            .collect();
        // The first row lies past every rack that stands before this HQ.
        let first = racks
            .iter()
            .filter_map(|&(x, z, r)| {
                let (dx, dz) = (x - hq.x, z - hq.z);
                let (side, fwd) = (dx * rx + dz * rz, dx * fx + dz * fz);
                let before = side.abs() < building_obstacle_radius(BuildingKind::Hq) + r;
                (before && (0.0..20.0).contains(&fwd)).then_some(fwd + r + MUSTER_CLEARANCE_M)
            })
            .fold(MUSTER_FORWARD_M, f32::max);
        let mut discs = self.structure_footprints();
        discs.extend(racks);
        let (half_w, half_h) = (self.playable_width * 0.49, self.playable_height * 0.49);
        let clear = |x: f32, z: f32| {
            x.abs() <= half_w
                && z.abs() <= half_h
                && !motion_blocked(&self.nav, &discs, x, z, MUSTER_CLEARANCE_M, NavAgent::Infantry)
        };
        let taken = |x: f32, z: f32| {
            let near = |p: (f32, f32)| dist_sq(x, z, p.0, p.1) < MUSTER_SPACING_M * MUSTER_SPACING_M;
            self.m84.musters.iter().any(|(id, &p)| *id != squad_id && near(p))
                || self.squads.values().any(|s| {
                    s.owner == player_id
                        && s.id != squad_id
                        && s.models > 0
                        && s.target_pos.is_none()
                        && near((s.x, s.z))
                })
        };
        let spots: Vec<(f32, f32)> = MUSTER_ROWS_M
            .into_iter()
            .flat_map(|row| MUSTER_SIDES_M.into_iter().map(move |side| (side, first + row)))
            .map(|(side, fwd)| (hq.x + rx * side + fx * fwd, hq.z + rz * side + fz * fwd))
            .filter(|&(x, z)| clear(x, z))
            .collect();
        spots
            .iter()
            .copied()
            .find(|&(x, z)| !taken(x, z))
            .or_else(|| spots.first().copied())
    }

    /// Route `squad_id`'s retreat from `(sx, sz)` to `home` (its
    /// [`Self::retreat_destination`]): the spot it runs for and the path. Only a retreat to
    /// the player's own HQ musters in the yard; rally points, the Major, a Forward Assembly
    /// and the Battlegroup HQ are run for as before.
    pub(crate) fn m84_retreat_route(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        (sx, sz): (f32, f32),
        home: (f32, f32),
    ) -> ((f32, f32), Vec<(f32, f32)>) {
        self.m84.musters.remove(&squad_id);
        let own_hq = self
            .players
            .get(player_id as usize)
            .is_some_and(|p| (p.hq_x, p.hq_z) == home);
        if own_hq && let Some(spot) = self.base_muster_point(player_id, squad_id) {
            let path = self.nav.find_path_for(sx, sz, spot.0, spot.1, false);
            // A path that stops short means the yard is cut off from here: run for the HQ.
            if self.walks_there((sx, sz), &path, spot, RETREAT_MUSTER_RADIUS_M) {
                self.m84.musters.insert(squad_id, spot);
                return (spot, path);
            }
        }
        let path = self.nav.find_path_for(sx, sz, home.0, home.1, false);
        if self.walks_there((sx, sz), &path, home, HOME_REACHED_M) {
            return (home, path);
        }
        // BUG-613 (M85): a yard fenced all round, and it came in over the fence. Its retreat
        // ended at the fence, as if it were home. It goes out the way it came.
        let climbs = self
            .squads
            .get(&squad_id)
            .is_some_and(Self::squad_can_vault);
        if !climbs {
            return (home, path);
        }
        let over = |to: (f32, f32)| {
            self.nav
                .find_path_for(sx, sz, to.0, to.1, NavAgent::InfantryVaulting)
        };
        let yard = self
            .base_muster_point(player_id, squad_id)
            .filter(|_| own_hq);
        let way = yard
            .map(|spot| (spot, over(spot)))
            .filter(|(spot, way)| gets_there(way, *spot, RETREAT_MUSTER_RADIUS_M));
        if let Some((spot, way)) = way {
            self.m84.musters.insert(squad_id, spot);
            self.hop_home(squad_id);
            return (spot, way);
        }
        let way = over(home);
        if gets_there(&way, home, HOME_REACHED_M) {
            self.hop_home(squad_id);
            return (home, way);
        }
        (home, path)
    }

    /// Whether `path` from `from` ends within `reach` of `goal` on foot. In a yard of a few
    /// metres the planner leads straight at the goal, through the fence (BUG-613).
    fn walks_there(
        &self,
        from: (f32, f32),
        path: &[(f32, f32)],
        goal: (f32, f32),
        reach: f32,
    ) -> bool {
        let shut_in = || {
            self.nav
                .pocket_exit(from.0, from.1, NavAgent::Infantry)
                .is_some()
        };
        gets_there(path, goal, reach) && !(path.len() == 1 && shut_in())
    }

    /// `squad_id` goes home over the walls, also when it was to walk round them for a while
    /// after a hop it found no room for.
    fn hop_home(&mut self, squad_id: SquadId) {
        self.m60.hops_home.insert(squad_id);
        self.m60.vault_ban.remove(&squad_id);
    }

    /// End the retreat of every squad that has reached the yard of its own HQ.
    pub(crate) fn m84_step_retreat_arrivals(&mut self) {
        if self.m84.musters.is_empty() {
            return;
        }
        let squads = &self.squads;
        self.m84
            .musters
            .retain(|id, _| squads.get(id).is_some_and(|s| s.retreating && s.models > 0));
        let home: Vec<SquadId> = self
            .m84
            .musters
            .iter()
            .filter(|&(id, &(mx, mz))| {
                let s = &self.squads[id];
                let rim = building_obstacle_radius(BuildingKind::Hq) + RETREAT_HQ_RIM_M;
                dist_sq(s.x, s.z, mx, mz) <= RETREAT_MUSTER_RADIUS_M * RETREAT_MUSTER_RADIUS_M
                    || self
                        .players
                        .get(s.owner as usize)
                        .is_some_and(|p| dist_sq(s.x, s.z, p.hq_x, p.hq_z) <= rim * rim)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in home {
            self.m84.musters.remove(&id);
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.waypoints.clear();
                arrive_squad(sq);
            }
        }
    }
}
