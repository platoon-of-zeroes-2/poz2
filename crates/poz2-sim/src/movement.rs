//! How soldiers and squads get around.

pub mod battlefield_arrivals;
pub mod deep_water;
pub mod elbow_floor;
#[cfg(test)]
mod elbow_floor_tests;
pub(crate) mod giving_way;
pub mod infantry_flow;
#[cfg(test)]
pub(crate) mod infantry_flow_tests;
pub mod infantry_gait;
#[cfg(test)]
pub(crate) mod infantry_gait_tests;
#[cfg(test)]
pub(crate) mod infantry_way_finding_tests;
#[cfg(test)]
pub(crate) mod late_game_stuck_tests;
pub mod map_border;
#[cfg(test)]
mod map_border_tests;
#[cfg(test)]
pub(crate) mod move_probe;
#[cfg(test)]
pub(crate) mod movement_and_crush_tests;
#[cfg(test)]
pub(crate) mod path_bench;
#[cfg(test)]
mod path_bench_tests;
pub mod prop_durability;
#[cfg(test)]
mod prop_durability_tests;
pub mod solid_props;
#[cfg(test)]
pub(crate) mod solid_props_tests;
#[cfg(test)]
pub(crate) mod stuck_retreat_tests;
pub mod travel_progress;
#[cfg(test)]
pub(crate) mod water_and_snares_tests;
