//! Mortars, howitzers, rockets, their shells and the craters they leave.

pub mod base_artillery;
#[cfg(test)]
pub(crate) mod british_artillery_and_carrier_tests;
#[cfg(test)]
mod crater_cover_tests;
pub mod craters;
pub mod indirect_fire;
#[cfg(test)]
pub(crate) mod indirect_fire_tests;
pub mod lob_hulls;
#[cfg(test)]
mod lob_hulls_tests;
pub mod mortar_pit;
pub mod retail_barrages;
#[cfg(test)]
mod silent_barrage_tests;
pub mod shell_arcs;
pub mod shell_flight;
pub mod shelling_reveal;
#[cfg(test)]
mod shelling_reveal_tests;
