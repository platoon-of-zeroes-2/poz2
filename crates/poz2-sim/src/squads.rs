//! The rosters and rules of particular squads.

pub(crate) mod ambush_camouflage;
pub mod capture_rates;
pub mod conditional_passives;
#[cfg(test)]
mod conditional_passives_tests;
pub mod crew_repair;
pub mod dismounted_crews;
pub mod infantry_sections;
pub(crate) mod jaeger_command_squad;
pub mod medic_runners;
#[cfg(test)]
pub(crate) mod order_and_army_rules_tests;
#[cfg(test)]
pub(crate) mod okw_veterancy_and_pace_tests;
pub mod retail_roster_tables;
#[cfg(test)]
pub(crate) mod roster_invariant_tests;
pub(crate) mod soviet_army_rules;
pub mod squad_merge;
pub mod squad_visual_states;
pub mod upgrade_queue;
#[cfg(test)]
pub(crate) mod unit_inventory_tests;
