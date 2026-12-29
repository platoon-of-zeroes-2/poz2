//! Tanks, cars and carriers: driving, crushing, criticals, wrecks and their guns.

#[cfg(test)]
pub(crate) mod bulletins_and_crush_tests;
pub mod crew_veterancy;
#[cfg(test)]
mod crew_veterancy_tests;
pub(crate) mod convoy_spacing;
#[cfg(test)]
pub(crate) mod convoy_spacing_tests;
pub mod howitzer_motor_carriage;
#[cfg(test)]
pub(crate) mod ice_and_hedgerows_tests;
pub mod kv8_weapons;
#[cfg(test)]
mod kv8_weapons_tests;
pub mod quad_halftrack;
#[cfg(test)]
mod quad_halftrack_tests;
#[cfg(test)]
pub(crate) mod queued_orders_and_wrecks_tests;
#[cfg(test)]
pub(crate) mod secondary_weapons_and_visuals_tests;
pub mod sherman_ammo;
pub mod tank_hulls;
#[cfg(test)]
pub(crate) mod tank_hulls_and_sections_tests;
pub mod tank_smoke;
pub mod transports;
#[cfg(test)]
pub(crate) mod transports_and_stances_tests;
pub mod universal_carrier;
pub mod vehicle_crew_repair;
pub mod vehicle_criticals;
#[cfg(test)]
pub(crate) mod vehicle_criticals_and_cover_tests;
pub mod vehicle_crush;
pub mod vehicle_crush_table;
pub mod vehicle_crushing;
pub(crate) mod vehicle_drive;
#[cfg(test)]
pub(crate) mod vehicle_drive_tests;
pub mod vehicle_facing;
pub mod vehicle_secondary_weapons;
pub mod vehicle_wrecks;
#[cfg(test)]
pub(crate) mod wrecks_and_rubble_tests;
