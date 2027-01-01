//! Retail repair rates of every squad that can mend a vehicle.
//!
//! Every repair ability runs a `delay` of 1 s whose `heal_action`s ([`crate::squad_kits::HealStep`])
//! each heal that many hit points per soldier (BUG-243): a base, more at veterancy 2, more with
//! a mine detector or a repair package. They are read from the squad's own ability, not from
//! its army: the US Assault Engineers use the Soviet one.

use crate::squad_kits::AbilityArchetype;
use crate::{SimWorld, Squad};

/// The `heal_action/amount` of most engineers, for a squad with no card.
const REPAIR_HP_PER_MAN_SEC: f32 = 1.6;

impl SimWorld {
    /// Hit points per second the squad `sq` repairs a vehicle or building at: what its own
    /// repair ability heals per soldier, times the soldiers left, and x2 for Heavy Engineers
    /// (the hub's choice, BUG-243, in place of the 0.525 more a man of the files).
    pub fn engineer_repair_rate(&self, sq: &Squad) -> f32 {
        let kit = self.squad_kit(sq);
        let ability = kit.and_then(|k| {
            k.abilities.iter().find(|a| a.archetype == AbilityArchetype::Repair && !a.heals.is_empty())
        });
        let per_man = ability.map_or(REPAIR_HP_PER_MAN_SEC, |a| {
            a.heals
                .iter()
                .filter(|h| sq.vet_level >= h.vet)
                .filter(|h| !asks_for_heavy_engineers(&h.requires))
                .filter(|h| self.requirement_met(sq, kit, &h.requires).is_ok())
                .map(|h| h.hp)
                .sum()
        });
        let heavy = sq.commander_upgrades.contains(&crate::CommanderSquadUpgrade::HeavyEngineers);
        per_man * sq.models as f32 * if heavy { crate::HEAVY_ENGINEER_REPAIR_MULT } else { 1.0 }
    }
}

fn asks_for_heavy_engineers(r: &crate::requirements::Requirement) -> bool {
    use crate::requirements::Requirement as R;
    let heavy = |u: &str| matches!(u, "sappers_heavy_squad_mp" | "sappers_heavy_squad_recovery_mp");
    r.parts().iter().any(|r| matches!(r, R::Squad(u) if heavy(u)))
}
