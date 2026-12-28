//! Main bases: buildings, posts, bunkers, retreats, training and reinforcing.

pub mod base_bunkers;
pub(crate) mod base_modules;
#[cfg(test)]
pub(crate) mod base_research_tests;
pub mod base_retreat;
#[cfg(test)]
pub(crate) mod base_retreat_tests;
pub mod base_territory;
#[cfg(test)]
pub(crate) mod base_territory_and_bunker_tests;
pub(crate) mod base_yards;
#[cfg(test)]
pub(crate) mod base_yards_tests;
pub mod british_base;
#[cfg(test)]
pub(crate) mod british_base_tests;
pub mod british_company_tanks;
#[cfg(test)]
pub(crate) mod british_yard_tests;
pub mod building_exits;
pub mod bunker_upgrades;
pub mod commander_roster;
pub mod forward_assembly;
pub mod king_tiger_call_in;
pub mod rally_points;
pub mod reinforcement_points;
pub mod spawn_exits;
#[cfg(test)]
pub(crate) mod spawn_exits_tests;
pub mod start_positions;
pub mod usf_base;
#[cfg(test)]
pub(crate) mod usf_base_and_paradrop_tests;
