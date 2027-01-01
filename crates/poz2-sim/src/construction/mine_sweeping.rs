//! Minesweepers that disarm mines on their own.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use crate::*;
use crate::protocol::FieldDefenseKind;

/// Mines within this reach of a working sweeper are disarmed (m).
pub const MINE_DISARM_RANGE_M: f32 = 6.0;
/// A sweeper walking faster than this keeps sweeping but does not disarm (m/s).
pub const MINE_DISARM_MAX_SPEED_MPS: f32 = 1.5;
/// Veterancy experience for each disarmed mine (sim choice).
pub const MINE_DISARM_XP: f32 = 4.0;

/// A mine a sweeper is disarming.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MineDisarm {
    /// Field defense id, or `None` for an S-mine square at `(x, z)`.
    pub defense_id: Option<u32>,
    pub x: f32,
    pub z: f32,
    pub progress_secs: f32,
}

impl SimWorld {
    /// Minesweepers ([`crate::Squad::has_minesweeper`]) disarm the nearest enemy mine within
    /// [`MINE_DISARM_RANGE_M`] (wire within [`crate::WIRE_CUT_RADIUS`]) over
    /// its `defuse_seconds` ([`crate::WIRE_CUT_SECS`]) while standing or walking slowly. The mine is removed
    /// without going off and the squad earns [`MINE_DISARM_XP`].
    pub(crate) fn m44_step_minesweepers(&mut self) {
        let sweepers: Vec<(SquadId, TeamId, f32, f32, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.has_minesweeper && s.models > 0 && !s.retreating && s.garrisoned_in.is_none()
            })
            .map(|s| (s.id, s.team, s.x, s.z, s.cur_speed))
            .collect();
        let live: BTreeSet<SquadId> = sweepers.iter().map(|s| s.0).collect();
        self.m44.mine_disarms.retain(|id, _| live.contains(id));
        for (sid, team, sx, sz, speed) in sweepers {
            if let Some(s) = self.squads.get_mut(&sid) {
                s.sweep_timer_secs = (s.sweep_timer_secs - SIM_DT).max(0.0);
            }
            if speed > MINE_DISARM_MAX_SPEED_MPS {
                self.m44.mine_disarms.remove(&sid);
                continue;
            }
            // Keep the mine already being disarmed while it is still there and in reach.
            let keep = self
                .m44
                .mine_disarms
                .get(&sid)
                .is_some_and(|d| match d.defense_id {
                    Some(id) => self.field_defenses.iter().any(|f| {
                        f.id == id
                            && !f.destroyed
                            && dist_sq(f.x, f.z, sx, sz)
                                <= MINE_DISARM_RANGE_M * MINE_DISARM_RANGE_M
                    }),
                    None => dist_sq(d.x, d.z, sx, sz) <= MINE_DISARM_RANGE_M * MINE_DISARM_RANGE_M,
                });
            if !keep {
                let next = self
                    .field_defenses
                    .iter()
                    .filter(|d| !d.destroyed && d.team != team)
                    .filter(|d| match d.kind {
                        FieldDefenseKind::LandMine | FieldDefenseKind::TellerMine => {
                            dist_sq(d.x, d.z, sx, sz) <= MINE_DISARM_RANGE_M * MINE_DISARM_RANGE_M
                        }
                        FieldDefenseKind::BarbedWire => {
                            dist_sq(d.x, d.z, sx, sz) <= WIRE_CUT_RADIUS * WIRE_CUT_RADIUS
                        }
                        _ => false,
                    })
                    .min_by(|a, b| dist_sq(a.x, a.z, sx, sz).total_cmp(&dist_sq(b.x, b.z, sx, sz)))
                    .map(|d| MineDisarm {
                        defense_id: Some(d.id),
                        x: d.x,
                        z: d.z,
                        progress_secs: 0.0,
                    })
                    .or_else(|| {
                        self.smine_square_near(team, sx, sz, MINE_DISARM_RANGE_M)
                            .map(|(x, z)| MineDisarm {
                                defense_id: None,
                                x,
                                z,
                                progress_secs: 0.0,
                            })
                    });
                match next {
                    Some(d) => {
                        self.m44.mine_disarms.insert(sid, d);
                    }
                    None => {
                        self.m44.mine_disarms.remove(&sid);
                        continue;
                    }
                }
            }
            let takes = self.disarm_secs(sid);
            let done = {
                let d = self.m44.mine_disarms.get_mut(&sid).expect("disarm");
                d.progress_secs += SIM_DT;
                d.progress_secs >= takes - 1e-4
            };
            if !done {
                continue;
            }
            let d = self.m44.mine_disarms.remove(&sid).expect("disarm");
            let cleared = match d.defense_id {
                Some(id) => self
                    .field_defenses
                    .iter_mut()
                    .find(|f| f.id == id && !f.destroyed)
                    .map(|f| {
                        f.destroyed = true;
                        f.hp = 0.0;
                        (f.kind, f.x, f.z)
                    }),
                None => self
                    .sweep_smine_square(team, d.x, d.z, 1.0)
                    .map(|(x, z)| (FieldDefenseKind::SMineField, x, z)),
            };
            let Some((kind, x, z)) = cleared else {
                continue;
            };
            if let Some(s) = self.squads.get_mut(&sid) {
                s.sweep_timer_secs = takes;
            }
            let label = if kind == FieldDefenseKind::BarbedWire {
                "WIRE CUT"
            } else {
                self.award_squad_vet_xp(sid, MINE_DISARM_XP);
                "MINE CLEARED"
            };
            self.push_ticker(x, z, label, TickerKind::Xp);
        }
    }

    /// How long the sweeper `sid` needs for what it is lifting: the mine's `defuse_seconds`,
    /// [`crate::WIRE_CUT_SECS`] for wire.
    fn disarm_secs(&self, sid: SquadId) -> f32 {
        let lifting = self.m44.mine_disarms.get(&sid).and_then(|d| d.defense_id);
        match lifting.and_then(|id| self.field_defenses.iter().find(|f| f.id == id)) {
            Some(f) if f.kind == FieldDefenseKind::BarbedWire => WIRE_CUT_SECS,
            Some(f) => self.mine_profile(f).defuse_secs,
            None => self.stats.retail_mine(Faction::Wehrmacht, FieldDefenseKind::SMineField, None).defuse_secs,
        }
    }

    /// Centre of an enemy S-mine square within `radius` of `(x, z)` that still holds mines.
    fn smine_square_near(&self, team: TeamId, x: f32, z: f32, radius: f32) -> Option<(f32, f32)> {
        let mut best: Option<(f32, (f32, f32))> = None;
        for d in &self.field_defenses {
            if d.destroyed || d.team == team || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            for (i, &mines) in d.square_mines.iter().enumerate() {
                if mines == 0 {
                    continue;
                }
                let (cx, cz) = crate::construction::minefields::smine_square_center(d.x, d.z, d.yaw, i as u8);
                let d2 = dist_sq(cx, cz, x, z);
                if d2 <= radius * radius && best.is_none_or(|b| d2 < b.0) {
                    best = Some((d2, (cx, cz)));
                }
            }
        }
        best.map(|b| b.1)
    }
}
