//! A squad leaves a house through one door, a man at a time, unless wire shuts it.
//!
//! * **Doors (BUG-629, BUG-630).** A squad leaves a house through one door, a man every
//!   `hold_ext/unload_seconds`, and not through a door shut by barbed wire.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{dist_sq, FieldDefenseKind, SIM_DT, SimWorld, SquadId, TickerKind, WorldBuilding};
use crate::vehicles::vehicle_crush::GroundBox;

/// Where the `i`th man out of a door stands, seen from the first: a ring shoulder to shoulder.
pub(crate) fn door_spot(i: usize) -> (f32, f32) {
    if i == 0 {
        return (0.0, 0.0);
    }
    let ring = 1 + (i - 1) / 6;
    let turn = (i - 1) as f32 * std::f32::consts::TAU / 6.0;
    let r = ring as f32 * DOOR_SPACING_M;
    (turn.psin() * r, turn.pcos() * r)
}

/// A squad on its way out of a house: its men stand in the doorway until the last is out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Doorway {
    pub secs: f32,
    /// How many came out.
    pub(crate) models: u32,
    /// Where each man stands, seen from the squad's middle.
    pub(crate) men: Vec<(f32, f32)>,
}

// ---------------------------------------------------------------------------------------
// Doors
// ---------------------------------------------------------------------------------------

/// Seconds between two men who leave a house: `hold_ext/unload_seconds` of 344 of the 375
/// garrisonable blueprints (the rest say 0.5).
pub const DOOR_UNLOAD_SECS: f32 = 0.375;
/// Metres between two men in a doorway.
pub const DOOR_SPACING_M: f32 = 0.5;
/// A man needs this much room (m) beside a wire to get out of a door.
const WIRE_CLEARANCE_M: f32 = 0.35;

impl SimWorld {
    /// Every standing barbed wire: the map's own and what either side has finished.
    fn m86_wires(&self) -> Vec<GroundBox> {
        let built = self
            .field_defenses
            .iter()
            .filter(|d| {
                d.kind == FieldDefenseKind::BarbedWire && !d.destroyed && d.build_progress >= 0.999
            })
            .map(|d| self.built_defense_box(d));
        self.map_wires()
            .into_iter()
            .map(|w| w.shape)
            .chain(built)
            .collect()
    }

    /// BUG-630: the doors of `b` (as [`WorldBuilding::door_positions`]) nobody comes out of,
    /// because barbed wire lies across the step.
    pub fn wired_doors(&self, b: &WorldBuilding) -> Vec<bool> {
        let reach = b.half_w.phypot(b.half_d).max(b.radius) + 6.0;
        let wires: Vec<GroundBox> = self
            .m86_wires()
            .into_iter()
            .filter(|w| w.distance(b.x, b.z) <= reach)
            .collect();
        b.door_positions()
            .into_iter()
            .zip(b.door_approach_points())
            .map(|(door, step)| {
                // The way over the step: from the door to a pace beyond where a man stands
                // before it.
                let (dx, dz) = (step.0 - door.0, step.1 - door.1);
                (0..=6).any(|k| {
                    let t = k as f32 * 0.25;
                    let at = (door.0 + dx * t, door.1 + dz * t);
                    wires
                        .iter()
                        .any(|w| w.distance(at.0, at.1) < WIRE_CLEARANCE_M)
                })
            })
            .collect()
    }

    /// BUG-630: whether whoever is in house `bid` is shut in: every door it could leave by is
    /// wired.
    pub fn house_wired_shut(&self, bid: u32) -> bool {
        let Some(b) = self
            .world_buildings
            .iter()
            .find(|b| b.id == bid && !b.destroyed)
        else {
            return false;
        };
        let wired = self.wired_doors(b);
        if !wired.contains(&true) {
            return false;
        }
        wired.iter().all(|&w| w)
            || self
                .garrison_doorsteps(b, &self.structure_footprints())
                .iter()
                .all(Option::is_none)
    }

    /// BUG-630: tell whoever ordered the squad out of `bid` why it stays.
    pub(crate) fn m86_shut_in(&mut self, bid: u32) {
        if let Some((x, z)) = self
            .world_buildings
            .iter()
            .find(|b| b.id == bid)
            .map(|b| (b.x, b.z))
        {
            self.push_ticker(x, z, "DOORS WIRED SHUT!", TickerKind::Bounce);
        }
    }

    /// BUG-630: whether squad `sid` is in a house it cannot leave (asked after an order to
    /// leave it).
    pub(crate) fn is_shut_in(&self, sid: SquadId) -> bool {
        self.squads
            .get(&sid)
            .is_some_and(|s| s.garrisoned_in.is_some())
    }

    /// BUG-630: the step before the unwired door of `b` nearest `to`.
    pub(crate) fn m86_spawn_door(&self, b: &WorldBuilding, to: (f32, f32)) -> Option<(f32, f32)> {
        self.garrison_doorsteps(b, &self.structure_footprints())
            .into_iter()
            .flatten()
            .min_by(|p, q| dist_sq(p.0, p.1, to.0, to.1).total_cmp(&dist_sq(q.0, q.1, to.0, to.1)))
    }

    /// BUG-629: squad `sid` stands in the doorway until its last man is out.
    pub(crate) fn m86_hold_doorway(&mut self, sid: SquadId) {
        let Some(sq) = self.squads.get(&sid).filter(|s| s.models > 1) else {
            return;
        };
        let hold = Doorway {
            secs: DOOR_UNLOAD_SECS * (sq.models - 1) as f32,
            models: sq.models,
            men: sq.slot_offsets.clone(),
        };
        self.m86.doorways.insert(sid, hold);
    }

    /// BUG-629: the same for `men` commandos who come out of a house nobody saw them enter.
    pub(crate) fn m86_hold_spawn_door(&mut self, sid: SquadId, men: u32) {
        let hold = Doorway {
            secs: DOOR_UNLOAD_SECS * (men - 1) as f32,
            models: 1,
            men: (0..men as usize).map(door_spot).collect(),
        };
        self.m86.doorways.insert(sid, hold);
    }

    /// Whether squad `sid` is still coming out of a house.
    pub fn is_leaving_house(&self, sid: SquadId) -> bool {
        self.m86.doorways.contains_key(&sid)
    }

    /// Per tick after the movement: the men in a doorway stay in it, and the clock runs.
    pub(crate) fn m86_step_doorways(&mut self) {
        if self.m86.doorways.is_empty() {
            return;
        }
        let mut doorways = std::mem::take(&mut self.m86.doorways);
        doorways.retain(|id, d| {
            let Some(sq) = self
                .squads
                .get_mut(id)
                .filter(|s| s.models > 0 && s.garrisoned_in.is_none() && s.boarded_in.is_none())
            else {
                return false;
            };
            d.secs -= SIM_DT;
            if sq.models > d.models {
                // Commandos come out of nowhere, one after the other: their places are laid out.
                d.models = sq.models;
            } else if sq.models < d.models {
                // The fallen man's place goes to the back: the others keep theirs.
                (d.models, d.men) = (sq.models, sq.slot_offsets.clone());
            }
            for (o, at) in sq.slot_offsets.iter_mut().zip(&d.men) {
                *o = *at;
            }
            d.secs > 1e-4
        });
        self.m86.doorways = doorways;
    }
}
