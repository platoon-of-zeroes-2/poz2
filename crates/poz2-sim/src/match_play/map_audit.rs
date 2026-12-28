//! Milestone 62: what the ranked-map audit (`poz2 ranked-map-audit`) reads from a world.
//!
//! The audit loads every scenario of the retail ranked pool and asks the sim the questions
//! a match asks: can a squad stand here, can it leave this house, where does it step out.
//! These are read-only views of rules that live elsewhere, so the audit and a match can
//! never disagree about them.

use poz2_map::portable_math::PortableMath;
use crate::*;

/// One door of a map house, as [`SimWorld::garrison_doors`] reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GarrisonDoor {
    /// World `(x, z)` just outside the door: where a squad walks to board and steps out.
    pub approach: (f32, f32),
    /// A squad can stand there (on the map, walkable ground, outside every house and base
    /// structure, not inside a wall piece).
    pub open: bool,
}

impl SimWorld {
    /// Every door of house `building_id`, in [`WorldBuilding::door_approach_points`] order.
    pub fn garrison_doors(&self, building_id: u32) -> Vec<GarrisonDoor> {
        let Some(b) = self.world_buildings.iter().find(|b| b.id == building_id) else {
            return Vec::new();
        };
        let discs = self.structure_footprints();
        b.door_approach_points()
            .into_iter()
            .map(|approach| GarrisonDoor {
                approach,
                open: self.garrison_spot_open(approach.0, approach.1, &discs),
            })
            .collect()
    }

    /// Where a squad leaving house `building_id` for `toward` would be put: the open door
    /// nearest `toward`, else the first open spot round the walls.
    pub fn garrison_exit_spot(&self, building_id: u32, toward: (f32, f32)) -> Option<(f32, f32)> {
        self.garrison_connected_exit(building_id, toward)
            .or_else(|| self.garrison_door_exit_point(building_id, 0, Some(toward)))
            .or_else(|| self.garrison_exit_point(building_id))
    }
}

/// Milestone 62 (BUG-189): how far from a house's walls a squad may board, or be set down
/// on leaving, when no door can be stood at and walked to.
pub const GARRISON_WALL_REACH_M: f32 = 3.0;

/// Milestone 62 (BUG-189): ground this near a door's approach point is ground a squad
/// boards from: the door reach and stall slack a stopped squad always had
/// ([`GARRISON_DOOR_REACH_M`] + [`GARRISON_DOOR_STALL_SLACK_M`]), and a metre because
/// ground counts by the centre of its 2 m cell while a squad stands anywhere in it.
pub const GARRISON_DOOR_BOARD_M: f32 = GARRISON_DOOR_REACH_M + GARRISON_DOOR_STALL_SLACK_M + 1.0;

/// A squad that has stopped this close to its boarding spot ([`SimWorld::garrison_board_spot`])
/// is at the house: about one nav cell's diagonal.
pub(crate) const GARRISON_BOARD_ARRIVE_M: f32 = 1.6;

impl SimWorld {
    /// Milestone 62 (BUG-189): where a squad standing at `from` walks to board house `bid`.
    ///
    /// The door nearest the squad that it can really walk up to: ground it reaches lies
    /// within boarding range of the door ([`GARRISON_DOOR_BOARD_M`]). Before, the squad
    /// always made for the door nearest in a straight line, and when that one stood in
    /// water, behind a fence or against a cliff it stopped at the closest ground it could
    /// reach and gave the order up, although the house had a second door, or open ground
    /// against another wall. When no door can be walked to, the answer is the reachable
    /// ground nearest the squad within [`GARRISON_WALL_REACH_M`] of the walls. `None`:
    /// nothing of the house can be reached.
    pub(crate) fn garrison_board_spot(&self, bid: u32, from: (f32, f32)) -> Option<(f32, f32)> {
        let b = self.world_buildings.iter().find(|b| b.id == bid)?;
        let reach = self.nav.reach_from_for(from.0, from.1, NavAgent::Infantry);
        let discs = self.structure_footprints();
        let (door, ground) = self.garrison_ground(b, &reach, from)?;
        // A door a squad can stand at is walked to as before (the route ends on the
        // ground beside it); a blocked doorway is boarded from that ground.
        let walkable = door.is_some_and(|d| {
            self.garrison_spot_open(d.0, d.1, &discs)
                && self
                    .nav
                    .plan_start_world(d.0, d.1, NavAgent::Infantry)
                    .is_some_and(|(x, z)| reach.contains(x, z))
        });
        Some(if walkable {
            door.unwrap_or(ground)
        } else {
            ground
        })
    }

    /// The ground of `reach` a squad boards house `b` from, or is set down on: the cell
    /// nearest a door within [`GARRISON_DOOR_BOARD_M`] of it (doors tried nearest `from`
    /// first; returned with that door's approach point), else the cell nearest `from`
    /// within [`GARRISON_WALL_REACH_M`] of the walls.
    #[allow(
        clippy::type_complexity,
        reason = "tuple result, destructured at its few call sites"
    )]
    pub(crate) fn garrison_ground(
        &self,
        b: &WorldBuilding,
        reach: &crate::pathing::NavReach,
        from: (f32, f32),
    ) -> Option<(Option<(f32, f32)>, (f32, f32))> {
        let discs = self.structure_footprints();
        let stand = |x: f32, z: f32| {
            !self.nav.is_foot_wall_world(x, z)
                && !self.map.is_underwater(x, z, 0.7)
                && !discs
                    .iter()
                    .any(|&(cx, cz, r)| dist_sq(x, z, cx, cz) < (r + 0.5) * (r + 0.5))
        };
        // BUG-630 (M86): a wired door is not walked up to while another is open.
        let wired = self.wired_doors(b);
        let shut = wired.iter().all(|&w| w);
        let mut doors: Vec<(f32, f32)> = b
            .door_approach_points()
            .into_iter()
            .zip(wired)
            .filter(|&(_, w)| shut || !w)
            .map(|(d, _)| d)
            .collect();
        doors.sort_by(|a, c| {
            dist_sq(a.0, a.1, from.0, from.1).total_cmp(&dist_sq(c.0, c.1, from.0, from.1))
        });
        for door in doors {
            let ground = self
                .nav
                .best_reach_cell(reach, door, GARRISON_DOOR_BOARD_M, |x, z| {
                    stand(x, z).then(|| dist_sq(x, z, door.0, door.1))
                });
            if let Some(ground) = ground {
                return Some((Some(door), ground));
            }
        }
        let (hw, hd) = b.footprint_half_extents();
        let radius = hw.phypot(hd) + GARRISON_WALL_REACH_M;
        self.nav
            .best_reach_cell(reach, (b.x, b.z), radius, |x, z| {
                (stand(x, z) && b.footprint_contains(x, z, GARRISON_WALL_REACH_M))
                    .then(|| dist_sq(x, z, from.0, from.1))
            })
            .map(|g| (None, g))
    }

    /// Milestone 62 (BUG-189): where a squad leaving house `bid` for `goal` is set down.
    ///
    /// The door nearest `goal` whose doorstep ([`Self::garrison_doorsteps`]) is connected
    /// to `goal` on foot. Before, any door a squad could stand at would do, so a squad
    /// stepped out into a fenced yard or onto a bank cut off by water and could not walk
    /// on to where it was sent. With no such door, the ground a squad coming from `goal`
    /// would board from ([`Self::garrison_ground`]). `None` when the house has neither
    /// (the caller falls back to any doorstep, then the rings round the walls).
    pub(crate) fn garrison_connected_exit(&self, bid: u32, goal: (f32, f32)) -> Option<(f32, f32)> {
        let b = self.world_buildings.iter().find(|b| b.id == bid)?;
        let reach = self.nav.reach_from_for(goal.0, goal.1, NavAgent::Infantry);
        let discs = self.structure_footprints();
        let mut doors: Vec<(f32, f32)> = self
            .garrison_doorsteps(b, &discs)
            .into_iter()
            .flatten()
            .collect();
        doors.sort_by(|a, c| {
            dist_sq(a.0, a.1, goal.0, goal.1).total_cmp(&dist_sq(c.0, c.1, goal.0, goal.1))
        });
        // A doorstep counts by the cell a walk from it starts on: with a fence running
        // past the door, that is the cell on the house's side of the fence.
        doors
            .into_iter()
            .find(|&(x, z)| {
                self.nav
                    .plan_start_world(x, z, NavAgent::Infantry)
                    .is_some_and(|(cx, cz)| reach.contains(cx, cz))
            })
            // BUG-630 (M86): with a door wired shut the way out is another door, not the wall.
            .or_else(|| {
                if self.wired_doors(b).contains(&true) {
                    return None;
                }
                self.garrison_ground(b, &reach, goal)
                    .map(|(_, ground)| ground)
            })
    }

    /// Milestone 62 (BUG-190): where a squad is set down in front of each door of `b`
    /// (same order as [`WorldBuilding::door_positions`]); `None` for a door with no ground
    /// to stand on.
    ///
    /// The doorstep is the door's approach point, [`GARRISON_DOOR_STANDOFF_M`] off the
    /// wall. On a house that stands at an angle to the nav grid that point can lie in a
    /// cell the house's own footprint blocks, and a squad standing on a house cell is
    /// refused every step ([`try_slide_commit`], BUG-118): it came out of the door and
    /// never moved again. So the doorstep moves out along the door's line, half a metre
    /// at a time, to the first spot on open ground. It may go 6 m when the ground by the
    /// door is in a flooded basin (BUG-389): a ford is fine, a channel 1 m deep is not.
    pub(crate) fn garrison_doorsteps(
        &self,
        b: &WorldBuilding,
        discs: &[(f32, f32, f32)],
    ) -> Vec<Option<(f32, f32)>> {
        let wired = self.wired_doors(b);
        b.door_positions()
            .into_iter()
            .zip(b.door_approach_points())
            .zip(wired)
            .map(|((door, step), wired)| {
                // BUG-630 (M86): barbed wire across the step shuts the door.
                if wired {
                    return None;
                }
                let (mut dx, mut dz) = (step.0 - door.0, step.1 - door.1);
                if dx.phypot(dz) < 0.2 {
                    (dx, dz) = (step.0 - b.x, step.1 - b.z);
                }
                let len = dx.phypot(dz).max(1e-3);
                (0..=12)
                    .map(|k| {
                        (
                            step.0 + dx / len * 0.5 * k as f32,
                            step.1 + dz / len * 0.5 * k as f32,
                        )
                    })
                    .find(|&(x, z)| {
                        self.garrison_spot_open(x, z, discs)
                        && !self.nav.is_blocked_world_for(x, z, NavAgent::Infantry)
                        && !self.nav.is_foot_wall_world(x, z)
                        && !self.map.is_underwater(x, z, 0.7)
                        // Room to walk on: a sliver between the house and a crate beside
                        // the door is ground to stand on and nothing more.
                        && self
                            .nav
                            .plan_start_world(x, z, NavAgent::Infantry)
                            .is_some_and(|c| self.nav.leg_clear_for((x, z), c, NavAgent::Infantry))
                    })
            })
            .collect()
    }

    /// Whether a squad standing at `from` can get into house `building_id` at all: it
    /// reaches ground at a door or against the walls. `false` for a set piece ringed by
    /// water or cliffs. For the audit.
    pub fn garrison_reachable_from(&self, building_id: u32, from: (f32, f32)) -> bool {
        self.garrison_board_spot(building_id, from).is_some()
    }

    /// A squad can stand at `(x, z)` beside a house: on the map, on ground infantry walk,
    /// clear of base structures and outside every standing house. The rule a door's
    /// doorstep is held to; for the audit.
    pub fn can_stand_beside_houses(&self, x: f32, z: f32) -> bool {
        self.garrison_spot_open(x, z, &self.structure_footprints())
    }
}

impl SimWorld {
    /// The live navigation grid: terrain, standing props, wall pieces and house footprints
    /// as the planner sees them this tick. Read-only.
    pub fn nav_grid(&self) -> &NavGrid {
        &self.nav
    }
}

impl SimWorld {
    /// Every disc `(x, z, radius)` the per-tick detour pass keeps squad `squad_id`'s route
    /// out of when it is on foot: base structures, rubble, capture flags and map houses
    /// (the house it is ordered into excepted). For traces and audits.
    pub fn foot_keep_out_discs(&self, squad_id: SquadId) -> Vec<(f32, f32, f32)> {
        let discs = self.structure_footprints();
        let houses = self.house_foot_discs();
        crate::garrison::house_footprints::foot_discs(
            &discs,
            &houses,
            self.pending_garrison.get(&squad_id).copied(),
        )
    }
}
