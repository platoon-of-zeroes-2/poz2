//! The Walk-in Trenches match rule.
//!
//! * **Walk-in trenches.** With [`crate::match_play::match_rules::MatchRules::walk_in_trenches`] on, an infantry
//!   squad that stops inside a finished, empty slit trench takes it as its fighting
//!   position: the centre snaps to the trench (its soldiers keep their places and walk
//!   into a line along the dug recess) and the fighting-position rule gives it Heavy cover
//!   all round. Off, nothing here runs.

use std::collections::BTreeSet;

use crate::{FieldDefenseKind, SimWorld, SquadId, SquadRole};

/// Half the dug length of a slit trench (m) a squad's centre may stand along, and how far
/// either side of its line.
pub const WALK_IN_HALF_LEN_M: f32 = 4.5;
pub const WALK_IN_SIDE_M: f32 = 2.0;
/// Soldiers stand at most this far apart along the trench (m).
pub const WALK_IN_SPACING_M: f32 = 1.15;
/// The dug recess the soldiers share (m): 7 men fill it.
pub const WALK_IN_LINE_M: f32 = 7.0;

impl SimWorld {
    /// Squads settled in a slit trench under the Walk-in Trenches rule (empty when off).
    pub(crate) fn m77_trench_seated(&self) -> BTreeSet<SquadId> {
        if !self.rules.walk_in_trenches {
            return BTreeSet::new();
        }
        self.m42
            .fighting_positions
            .iter()
            .filter(|(did, sid)| {
                crate::garrison::fighting_positions::is_slit_trench(self, **did)
                    && self.in_fighting_position(**sid)
                    && self.squads.get(sid).is_some_and(walk_in_idle)
            })
            .map(|(_, sid)| *sid)
            .collect()
    }

    /// Whether `sq` may walk into a slit trench (the trench `hold_ext`: infantry and
    /// machine-gun teams).
    fn m77_walk_in_taker(sq: &crate::Squad) -> bool {
        sq.models > 0
            && !sq.retreating
            && sq.garrisoned_in.is_none()
            && sq.boarded_in.is_none()
            && sq.role.is_infantry()
            && (!sq.role.is_team_weapon() || sq.role == SquadRole::MachineGun)
    }

    /// BUG-439: seat squads that stopped inside empty trenches, then settle every seated
    /// squad's soldiers along its trench.
    pub(crate) fn m77_step_walk_in_trenches(&mut self) {
        if !self.rules.walk_in_trenches {
            return;
        }
        let trenches: Vec<(u32, f32, f32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| {
                d.kind == FieldDefenseKind::SlitTrench
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
            })
            .map(|d| (d.id, d.x, d.z, d.yaw))
            .collect();
        for &(did, dx, dz, yaw) in &trenches {
            let held = self
                .m42
                .fighting_positions
                .get(&did)
                .is_some_and(|sid| self.squads.get(sid).is_some_and(|s| s.models > 0));
            if held {
                continue;
            }
            let (ax, az) = crate::defense_axis(yaw);
            let (nx, nz) = crate::defense_normal(yaw);
            let taker = self
                .squads
                .values()
                .filter(|s| Self::m77_walk_in_taker(s) && walk_in_idle(s))
                .filter(|s| self.fighting_position_of(s.id).is_none())
                .find(|s| {
                    let (rx, rz) = (s.x - dx, s.z - dz);
                    (rx * ax + rz * az).abs() <= WALK_IN_HALF_LEN_M
                        && (rx * nx + rz * nz).abs() <= WALK_IN_SIDE_M
                })
                .map(|s| s.id);
            if let Some(sid) = taker {
                self.m42.fighting_positions.insert(did, sid);
            }
        }
        // Settle: the centre snaps onto the trench (each soldier keeps his place), and the
        // men walk into a line along the recess.
        let seated: Vec<(u32, SquadId)> = self
            .m42
            .fighting_positions
            .iter()
            .map(|(d, s)| (*d, *s))
            .collect();
        for (did, sid) in seated {
            let Some(&(_, dx, dz, yaw)) = trenches.iter().find(|t| t.0 == did) else {
                continue;
            };
            let Some(sq) = self.squads.get_mut(&sid) else {
                continue;
            };
            if !walk_in_idle(sq) || !Self::m77_walk_in_taker(sq) {
                continue;
            }
            let (ax, az) = crate::defense_axis(yaw);
            let (rx, rz) = (sq.x - dx, sq.z - dz);
            if (rx * ax + rz * az).abs() > WALK_IN_HALF_LEN_M + 0.5
                || (rx * crate::defense_normal(yaw).0 + rz * crate::defense_normal(yaw).1).abs()
                    > WALK_IN_SIDE_M + 0.5
            {
                continue;
            }
            let shift = (dx - sq.x, dz - sq.z);
            if shift.0.abs() > 1e-4 || shift.1.abs() > 1e-4 {
                sq.x = dx;
                sq.z = dz;
                for slot in &mut sq.slot_offsets {
                    slot.0 -= shift.0;
                    slot.1 -= shift.1;
                }
            }
            let goal = trench_line_offsets(sq.models as usize, yaw);
            crate::set_formation_goal(sq, goal);
        }
    }
}

/// A squad standing still of its own accord: no walk, no retreat.
fn walk_in_idle(sq: &crate::Squad) -> bool {
    sq.target_pos.is_none() && sq.waypoints.is_empty() && !sq.retreating
}

/// Offsets from a trench's centre that put `models` soldiers in a line along its recess,
/// a hand's width either side of the line in turn.
pub fn trench_line_offsets(models: usize, yaw: f32) -> Vec<(f32, f32)> {
    let (ax, az) = crate::defense_axis(yaw);
    let (nx, nz) = crate::defense_normal(yaw);
    let n = models.max(1);
    let spacing = (WALK_IN_LINE_M / n as f32).min(WALK_IN_SPACING_M);
    (0..models)
        .map(|i| {
            let t = (i as f32 - (n as f32 - 1.0) / 2.0) * spacing;
            let side = if i % 2 == 0 { 0.18 } else { -0.18 };
            (ax * t + nx * side, az * t + nz * side)
        })
        .collect()
}
