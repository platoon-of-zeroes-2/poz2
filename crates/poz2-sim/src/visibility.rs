//! What a team can see.

pub mod building_memory;
#[cfg(test)]
mod building_memory_tests;
pub mod camouflage;
#[cfg(test)]
pub(crate) mod camouflage_and_experience_tests;
pub mod fog_of_war;
pub mod sight_files;
#[cfg(test)]
mod sight_files_tests;
pub mod squad_camouflage;
#[cfg(test)]
mod squad_camouflage_tests;
pub mod static_vision;
pub mod true_sight;
#[cfg(test)]
pub(crate) mod true_sight_tests;
