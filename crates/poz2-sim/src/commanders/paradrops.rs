//! Paratroopers who fall from the sky, and what kills them on landing.
//!
//! - BUG-127: paratroopers fall from the sky ([`crate::SimWorld::parachute_altitude_m`],
//!   [`crate::SimWorld::active_paratrooper_drops`]), land tighter beside a Pathfinder beacon
//!   and die landing on houses, rocks or trees.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{dist_sq, SIM_DT, SimWorld, SquadId, TeamId, TickerKind};

// ---------------------------------------------------------------------------------------
// BUG-127: paratroopers
// ---------------------------------------------------------------------------------------

/// `paratroopers_paradrop_mp` `paradrop_action/drop_height` (m).
pub const PARADROP_DROP_HEIGHT_M: f32 = 40.0;
/// `paradrop_action/entity_height_scatter` (20 m): soldiers leave the plane up to a quarter of
/// it above or below the drop height (35-45 m).
pub const PARADROP_HEIGHT_SCATTER_M: f32 = 20.0;
/// `paratrooper_mp` `paradrop_ext/drop_speed` (m/s).
pub const PARADROP_DROP_SPEED_MPS: f32 = 6.0;
/// `paradrop_action/group_landing_scatter_radius` (m).
pub const PARADROP_GROUP_SCATTER_M: f32 = 12.0;
/// `group_landing_scatter_addition/additional_scatter_near_entity` near an `airborne_beacon_mp`.
pub const PARADROP_BEACON_SCATTER_ADD_M: f32 = -11.9;
/// `scatter_type_line/length` (m): soldiers come down along the plane's line.
pub const PARADROP_LINE_LENGTH_M: f32 = 25.0;
/// Spacing (m) along the line beside a beacon: the stick lands as a squad.
pub const PARADROP_BEACON_SPACING_M: f32 = 2.0;
/// A soldier landing this close to a tree trunk is killed.
pub const PARADROP_TREE_HAZARD_M: f32 = 1.2;

/// One soldier under his parachute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParachuteModel {
    /// Index into the squad's soldiers when the drop began.
    pub model_index: usize,
    pub start_altitude_m: f32,
    /// Landing spot (world).
    pub land_x: f32,
    pub land_z: f32,
    /// Seconds from release to touchdown.
    pub fall_secs: f32,
    /// He lands on a house, rock or tree and dies.
    pub doomed: bool,
}

/// A squad of paratroopers coming down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParatrooperDrop {
    pub squad_id: SquadId,
    pub team: TeamId,
    /// Where the stick was aimed and the group's landing centre.
    pub target_x: f32,
    pub target_z: f32,
    pub centre_x: f32,
    pub centre_z: f32,
    /// The plane's heading along which the stick is spread (`atan2(dx, dz)`).
    pub heading: f32,
    pub near_beacon: bool,
    pub elapsed_secs: f32,
    pub models: Vec<ParachuteModel>,
}

impl ParatrooperDrop {
    /// Altitude (m) of soldier `i` now; `None` once he is down.
    pub fn altitude_of(&self, i: usize) -> Option<f32> {
        let m = self.models.iter().find(|m| m.model_index == i)?;
        (self.elapsed_secs < m.fall_secs)
            .then(|| m.start_altitude_m * (1.0 - self.elapsed_secs / m.fall_secs.max(0.01)))
    }

    fn done(&self) -> bool {
        self.models.iter().all(|m| self.elapsed_secs >= m.fall_secs)
    }
}

fn is_tree_stem(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let stem = n.rsplit(['/', '\\']).next().unwrap_or(&n);
    if [
        "stump",
        "log",
        "bush",
        "hedge",
        "branch",
        "leaves",
        "fallen",
        "trunk_pile",
    ]
    .iter()
    .any(|k| stem.contains(k))
    {
        return false;
    }
    [
        "tree", "oak", "pine", "birch", "spruce", "fir_", "poplar", "willow", "elm_", "beech",
        "linden", "maple", "chestnut", "larch", "aspen",
    ]
    .iter()
    .any(|k| stem.contains(k))
}

impl SimWorld {
    // ---- BUG-127 -----------------------------------------------------------------------

    /// Altitude (m) of soldier `model_idx` of `squad_id` under his parachute; `None` once
    /// he is on the ground (or the squad is not dropping).
    pub fn parachute_altitude_m(&self, squad_id: SquadId, model_idx: usize) -> Option<f32> {
        self.m57
            .drops
            .iter()
            .find(|d| d.squad_id == squad_id)?
            .altitude_of(model_idx)
    }

    /// Paratrooper squads still coming down.
    pub fn active_paratrooper_drops(&self) -> &[ParatrooperDrop] {
        &self.m57.drops
    }

    /// Whether `squad_id` is still under its parachutes (it cannot move or fire).
    pub fn is_paradropping(&self, squad_id: SquadId) -> bool {
        self.m57.drops.iter().any(|d| d.squad_id == squad_id)
    }

    /// The soldiers of a freshly spawned airborne squad `sid` leave the plane over
    /// `(x, z)`: each gets a height, a fall time at the retail drop speed and a landing spot
    /// along the plane's line, tight beside a Pathfinder beacon.
    pub(crate) fn m57_begin_paradrop(&mut self, sid: SquadId, x: f32, z: f32) {
        let Some((owner, team, models, hx, hz)) = self.squads.get(&sid).map(|s| {
            let hq = self
                .players
                .get(s.owner as usize)
                .map(|p| (p.hq_x, p.hq_z))
                .unwrap_or((0.0, 0.0));
            (s.owner, s.team, s.models as usize, hq.0, hq.1)
        }) else {
            return;
        };
        if models == 0 {
            return;
        }
        let near_beacon = self.radio_beacons.iter().any(|b| {
            b.owner == owner
                && b.is_built()
                && dist_sq(b.x, b.z, x, z) <= PARADROP_GROUP_SCATTER_M * PARADROP_GROUP_SCATTER_M
        });
        let group_r = if near_beacon {
            (PARADROP_GROUP_SCATTER_M + PARADROP_BEACON_SCATTER_ADD_M).max(0.0)
        } else {
            PARADROP_GROUP_SCATTER_M
        };
        let (ur, ua) = (self.next_rand_f32(), self.next_rand_f32());
        let r = group_r * ur.sqrt();
        let a = ua * std::f32::consts::TAU;
        let (cx, cz) = (x + r * a.psin(), z + r * a.pcos());
        // The plane flies in from the owner's base side.
        let heading = (x - hx).patan2(z - hz);
        let (fx, fz) = (heading.psin(), heading.pcos());
        let line = if near_beacon {
            PARADROP_BEACON_SPACING_M * (models.saturating_sub(1)) as f32
        } else {
            PARADROP_LINE_LENGTH_M
        };
        let trees: Vec<(f32, f32)> = self
            .map
            .placed_entities
            .iter()
            .filter(|e| {
                dist_sq(e.pos[0], e.pos[2], cx, cz) <= (line + 6.0).powi(2)
                    && is_tree_stem(&e.ebp_name)
            })
            .map(|e| (e.pos[0], e.pos[2]))
            .collect();
        let mut drop_models = Vec::with_capacity(models);
        for i in 0..models {
            let t = if models > 1 {
                i as f32 / (models - 1) as f32 - 0.5
            } else {
                0.0
            };
            let side = (self.next_rand_f32() - 0.5) * if near_beacon { 1.0 } else { 3.0 };
            let land_x = cx + fx * t * line + fz * side;
            let land_z = cz + fz * t * line - fx * side;
            let alt = PARADROP_DROP_HEIGHT_M
                + (self.next_rand_f32() - 0.5) * PARADROP_HEIGHT_SCATTER_M * 0.5;
            let blocked = self.nav.is_blocked_world(land_x, land_z)
                || self.nav.is_house_world(land_x, land_z);
            let on_tree = trees.iter().any(|&(tx, tz)| {
                dist_sq(tx, tz, land_x, land_z) <= PARADROP_TREE_HAZARD_M * PARADROP_TREE_HAZARD_M
            });
            drop_models.push(ParachuteModel {
                model_index: i,
                start_altitude_m: alt,
                land_x,
                land_z,
                fall_secs: alt / PARADROP_DROP_SPEED_MPS,
                doomed: blocked || on_tree,
            });
        }
        if let Some(sq) = self.squads.get_mut(&sid) {
            sq.x = cx;
            sq.z = cz;
            sq.facing_yaw = heading;
            sq.target_pos = None;
            sq.waypoints.clear();
            sq.cur_speed = 0.0;
            for m in &drop_models {
                if let Some(slot) = sq.slot_offsets.get_mut(m.model_index) {
                    *slot = (m.land_x - cx, m.land_z - cz);
                }
                if let Some(slot) = sq.slot_goal_offsets.get_mut(m.model_index) {
                    *slot = (m.land_x - cx, m.land_z - cz);
                }
            }
        }
        self.m57.drops.push(ParatrooperDrop {
            squad_id: sid,
            team,
            target_x: x,
            target_z: z,
            centre_x: cx,
            centre_z: cz,
            heading,
            near_beacon,
            elapsed_secs: 0.0,
            models: drop_models,
        });
    }

    pub(crate) fn step_m57_paradrops(&mut self) {
        let mut landed_deaths: Vec<(SquadId, Vec<usize>, f32, f32)> = Vec::new();
        for d in &mut self.m57.drops {
            let before = d.elapsed_secs;
            d.elapsed_secs += SIM_DT;
            let mut dead: Vec<usize> = d
                .models
                .iter()
                .filter(|m| m.doomed && before < m.fall_secs && d.elapsed_secs >= m.fall_secs)
                .map(|m| m.model_index)
                .collect();
            if !dead.is_empty() {
                dead.sort_unstable();
                landed_deaths.push((d.squad_id, dead, d.centre_x, d.centre_z));
            }
        }
        for (sid, dead, x, z) in landed_deaths {
            if let Some(sq) = self.squads.get_mut(&sid) {
                // Remove from the back so the earlier indices stay valid.
                for &i in dead.iter().rev() {
                    crate::kill_model_at(sq, i);
                }
            }
            self.push_ticker(x, z, "PARATROOPER LOST ON LANDING", TickerKind::Critical);
            // The survivors' indices shift down past each death.
            if let Some(d) = self.m57.drops.iter_mut().find(|d| d.squad_id == sid) {
                for m in &mut d.models {
                    let shift = dead.iter().filter(|&&k| k < m.model_index).count();
                    if dead.contains(&m.model_index) {
                        m.model_index = usize::MAX;
                    } else {
                        m.model_index -= shift;
                    }
                }
                d.models.retain(|m| m.model_index != usize::MAX);
            }
        }
        let squads = &self.squads;
        self.m57
            .drops
            .retain(|d| !d.done() && squads.get(&d.squad_id).is_some_and(|s| s.models > 0));
    }
}

#[cfg(test)]
mod tree_name_tests {
    use super::*;

    #[test]
    fn tree_names() {
        assert!(is_tree_stem("tree_oak_summer_01"));
        assert!(is_tree_stem("pine_tall_02"));
        assert!(!is_tree_stem("tree_stump_01"));
        assert!(!is_tree_stem("hedge_row_01"));
    }
}
