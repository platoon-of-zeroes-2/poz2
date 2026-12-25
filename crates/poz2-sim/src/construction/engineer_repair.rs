//! Retail repair rates of every engineer squad.
//!
//! * **Repair (BUG-243).** Every engineer repair ability runs a `delay` of 1 s whose
//!   `heal_action/amount` heals that many hit points per soldier:
//!   `soviet_repair_ability_mp` (Combat Engineers *and* Ostheer Pioneers) 1.6, +1.0 at
//!   veterancy 2, +0.3 with a minesweeper or the Breakthrough package;
//!   `aef_repair_ability_rear_echelon_mp` 1.6, +0.5 at vet 2;
//!   `brit_repair_ability_sappers_mp` 1.6, +0.5 at vet 2 (Heavy Engineers: the hub keeps
//!   the `construction_rate` x2 JD asked for); `brit_repair_ability_tommys_mp` 2.0;
//!   `west_german_repair_ability_mp` (Sturmpioneers) 2.0, +0.75 at vet 2. The sim used to
//!   heal a flat 18 HP/s per full squad, three times the retail 6.4 of four Engineers.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{Faction, SimWorld, Squad};

/// Retail per-soldier repair rate (HP/s) of `soviet_repair_ability_mp`,
/// `aef_repair_ability_rear_echelon_mp` and `brit_repair_ability_sappers_mp`.
pub const REPAIR_HP_PER_MAN_SEC: f32 = 1.6;
/// Retail per-soldier repair rate of `west_german_repair_ability_mp` and
/// `brit_repair_ability_tommys_mp`.
pub const REPAIR_HP_PER_MAN_SEC_FAST: f32 = 2.0;

/// The per-soldier veterancy-2 repair bonus of a faction's engineer repair ability.
pub fn repair_vet2_bonus(faction: Faction) -> f32 {
    match faction {
        Faction::Soviet | Faction::Wehrmacht => 1.0,
        Faction::Okw => 0.75,
        Faction::UsForces | Faction::British => 0.5,
    }
}

impl SimWorld {
    /// Hit points per second the engineer squad `sq` repairs a vehicle or building at:
    /// the retail per-soldier `heal_action/amount` times the soldiers left, with the
    /// veterancy-2 and minesweeper bonuses, and x2 for Heavy Engineers (BUG-243).
    pub fn engineer_repair_rate(&self, sq: &Squad) -> f32 {
        let faction = self
            .players
            .get(sq.owner as usize)
            .map(|p| p.faction)
            .unwrap_or(sq.origin_faction);
        // Line infantry mends at its own rate and learns nothing at veterancy 2: the
        // `heal_action/amount` of each squad's own ability (Milestone 72, BUG-360).
        let line = [
            ("conscript", 1.06),
            ("penal", 1.06),
            ("volksgrenadier", 1.25),
            ("panzer_grenadier", 1.4),
        ]
        .into_iter()
        .find(|(squad, _)| sq.retail_squad.starts_with(squad));
        if let Some((_, rate)) = line {
            return rate * sq.models as f32;
        }
        let mut per_man = if faction == Faction::Okw || sq.retail_squad.starts_with("tommy") {
            REPAIR_HP_PER_MAN_SEC_FAST
        } else {
            REPAIR_HP_PER_MAN_SEC
        };
        if sq.vet_level >= 2 {
            per_man += repair_vet2_bonus(faction);
        }
        if sq.has_minesweeper && matches!(faction, Faction::Soviet | Faction::Wehrmacht) {
            per_man += 0.3;
        }
        let mut rate = per_man * sq.models as f32;
        if sq
            .commander_upgrades
            .contains(&crate::CommanderSquadUpgrade::HeavyEngineers)
        {
            rate *= crate::HEAVY_ENGINEER_REPAIR_MULT;
        }
        rate
    }
}
