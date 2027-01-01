//! What one soldier for a depleted squad costs (issue #104): the simulation's own terms
//! ([`ArmyStatsDb::reinforce_terms`]) for a squad that is on no map.

use std::collections::HashMap;

use poz2_sim::stats::{ArmyStatsDb, ReinforceTerms, UnitBlueprintStats};
use poz2_sim::{Faction, SquadRole};

use super::ARMIES;

fn price_of(stats: &ArmyStatsDb, army: Faction, unit: &UnitBlueprintStats) -> ReinforceTerms {
    stats.reinforce_terms(army, &unit.retail_squad, unit.role)
}

/// One soldier for a gun an army took from another: the simulation mans it with the army's own
/// crew of that kind of weapon, whoever walked over to it.
pub(super) fn crew_terms(stats: &ArmyStatsDb) -> HashMap<(Faction, SquadRole), ReinforceTerms> {
    let guns = [SquadRole::MachineGun, SquadRole::AtGun, SquadRole::Mortar];
    let all = ARMIES.iter().flat_map(|(army, _)| guns.map(|role| (*army, role)));
    all.map(|(army, role)| ((army, role), price_of(stats, army, stats.get_for_faction(army, role)))).collect()
}
