//! What engineers build, repair, lay and clear.

#[cfg(test)]
mod barbed_wire_tests;
pub mod bridges;
#[cfg(test)]
mod build_menu_tests;
pub mod build_sites;
#[cfg(test)]
pub(crate) mod caches_mines_and_modules_tests;
#[cfg(test)]
pub(crate) mod construction_and_breach_tests;
pub mod construction_markers;
#[cfg(test)]
pub(crate) mod construction_markers_tests;
pub mod construction_orders;
pub mod construction_rates;
pub mod defense_blueprints;
#[cfg(test)]
pub(crate) mod defense_blueprints_tests;
pub mod emplacement_abilities;
pub mod emplacement_brace;
pub mod emplacement_rows;
#[cfg(test)]
pub(crate) mod emplacements_and_repair_tests;
pub mod engineer_constructions;
#[cfg(test)]
pub(crate) mod engineer_constructions_tests;
pub mod engineer_repair;
pub mod field_defense_art;
#[cfg(test)]
mod ice_placement_tests;
pub mod mine_profile;
#[cfg(test)]
mod mine_profile_tests;
pub mod mine_sweeping;
pub(crate) mod minefields;
pub mod okw_supply_trucks;
pub mod remembered_mines;
pub mod repair_stations;
#[cfg(test)]
mod repair_stations_tests;
pub mod resource_caches;
pub mod retail_constructions;
pub mod right_click_targets;
pub mod sandbag_lines;
#[cfg(test)]
mod soviet_sandbag_tests;
pub mod wire_placement;
