//! Houses, trenches and fighting positions.

#[cfg(test)]
mod decorative_buildings_tests;
pub mod fighting_positions;
pub mod firing_positions;
pub mod garrison_entry;
pub mod garrison_facing;
pub(crate) mod garrison_fire_ports;
#[cfg(test)]
mod garrison_fire_ports_tests;
pub mod garrison_windows;
#[cfg(test)]
pub(crate) mod garrison_windows_tests;
pub mod house_breaches;
pub mod house_doors;
pub mod house_durability;
#[cfg(test)]
pub(crate) mod house_durability_tests;
pub mod house_footprints;
#[cfg(test)]
mod shared_garrison_tests;
pub mod walk_in_trenches;
