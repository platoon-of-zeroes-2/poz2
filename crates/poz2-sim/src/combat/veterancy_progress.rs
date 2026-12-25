//! Experience toward a squad's next veterancy rank.
//!
//! * **Experience.** `tuning.rgd` `reward`: `deal_damage_xp_multiplier` 1.5,
//!   `take_damage_xp_multiplier` 0.5, `resource_multiplier` manpower 1 / fuel 5 /
//!   munitions 0. Every squad's rank thresholds are its own `squad_veterancy_ext`
//!   `experience_value` (Conscripts 480 / 960 / 1920, Grenadiers 560 / 1120 / 2240,
//!   Panzer IV 1950 / 3900 / 7800, Wehrmacht Sniper 720 / 1440 / 2880).
//! * **BUG-101** [`SimWorld::squad_vet_progress`] for the unit card's experience bar.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{SimWorld, Squad, SquadId};

// =======================================================================================
// BUG-101: veterancy progress
// =======================================================================================

/// A squad's experience against its current tier, for the unit card's bar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VetProgress {
    pub cur_xp: f32,
    /// Experience of the rank held (0 at rank 0) and of the next (`= tier_start` at max).
    pub tier_start_xp: f32,
    pub tier_end_xp: f32,
    /// Share of the way to the next rank, 1 at max.
    pub fraction_0_to_1: f32,
    pub vet_level: u8,
    pub max_vet: u8,
    pub is_max_vet: bool,
}

/// Experience a squad needs for rank `rank` (cumulative): its live `veterancy_rank` table,
/// or the retail defaults when the blueprint authors none.
pub fn vet_threshold(sq: &Squad, rank: u8) -> f32 {
    if rank == 0 {
        return 0.0;
    }
    sq.vet_ranks
        .iter()
        .find(|r| r.rank == rank)
        .map(|r| r.xp_required)
        .unwrap_or(match rank {
            1 => 800.0,
            2 => 1800.0,
            3 => 3600.0,
            4 => 4800.0,
            _ => 6400.0,
        })
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-101
    // -----------------------------------------------------------------------------------

    /// `squad_id`'s experience on its current tier (the unit card's gold bar).
    pub fn squad_vet_progress(&self, squad_id: SquadId) -> Option<VetProgress> {
        let sq = self.squads.get(&squad_id)?;
        let max_vet = sq.max_veterancy();
        let level = sq.vet_level.min(max_vet);
        let start = vet_threshold(sq, level);
        let is_max = level >= max_vet;
        let end = if is_max {
            start
        } else {
            vet_threshold(sq, level + 1)
        };
        let fraction = if is_max {
            1.0
        } else {
            ((sq.vet_xp - start) / (end - start).max(1.0)).clamp(0.0, 1.0)
        };
        Some(VetProgress {
            cur_xp: sq.vet_xp,
            tier_start_xp: start,
            tier_end_xp: end,
            fraction_0_to_1: fraction,
            vet_level: level,
            max_vet,
            is_max_vet: is_max,
        })
    }
}
