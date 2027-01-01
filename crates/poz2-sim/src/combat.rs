//! Shooting: weapon files, fire cycles, suppression, damage modifiers and team weapons.

pub mod abandoned_weapons;
pub mod aim_and_sight_buffs;
pub mod at_gun_handling;
#[cfg(test)]
pub(crate) mod at_guns_and_beacons_tests;
#[cfg(test)]
mod at_gun_battle_tests;
pub mod attack_ground;
pub mod attack_stance;
#[cfg(test)]
mod attack_stance_tests;
pub mod burst_fire;
#[cfg(test)]
pub(crate) mod burst_fire_and_transport_tests;
pub mod captured_weapons;
pub mod close_quarters;
#[cfg(test)]
pub(crate) mod combat_audit_tests;
#[cfg(test)]
pub(crate) mod combat_matrix_tests;
#[cfg(test)]
pub(crate) mod contact_fire_tests;
pub mod cover_shredding;
pub mod defense_targeting;
pub mod flamethrowers;
pub mod fleeing_crew;
#[cfg(test)]
mod fleeing_crew_tests;
#[cfg(test)]
pub(crate) mod focus_fire_and_recrew_tests;
pub mod friendly_fire;
pub mod gun_footprints;
#[cfg(test)]
mod gun_setup_loop_tests;
#[cfg(test)]
mod gun_crew_and_sniper_tests;
pub mod handheld_at;
mod mortar_laying;
#[cfg(test)]
mod handheld_at_cadence_tests;
pub mod hmg_traverse;
#[cfg(test)]
pub(crate) mod light_armor_and_mortar_pit_tests;
pub mod live_slot_weapons;
pub mod minimum_range;
pub mod model_reach;
pub mod ordnance_classes;
pub mod pinned_infantry;
#[cfg(test)]
mod planted_guns_tests;
pub mod shot_blockers;
#[cfg(test)]
mod shot_blockers_tests;
pub mod situational_modifiers;
#[cfg(test)]
mod pickup_reaction_tests;
#[cfg(test)]
mod retail_unit_parity_tests;
#[cfg(test)]
pub(crate) mod situational_modifiers_tests;
pub mod snipers;
pub mod soldier_fire_cycles;
#[cfg(test)]
pub(crate) mod soldier_fire_cycle_tests;
pub mod structure_armor;
#[cfg(test)]
pub(crate) mod structure_armor_tests;
pub mod structure_guns;
pub mod suppression;
pub mod suppression_profile;
#[cfg(test)]
pub(crate) mod suppression_and_grenade_tests;
#[cfg(test)]
mod suppression_duel_tests;
#[cfg(test)]
mod blast_shape_tests;
#[cfg(test)]
mod squad_dps_tests;
pub mod target_choice;
pub mod turret_laying;
pub mod team_weapon_crews;
pub mod team_weapon_pack_up;
#[cfg(test)]
pub(crate) mod veterancy_and_ballistics_tests;
#[cfg(test)]
mod vehicle_flame_tests;
pub mod veterancy_progress;
pub mod weapon_profile;
#[cfg(test)]
mod weapon_profile_tests;
pub mod weapon_cycle;
pub mod weapon_handling;
#[cfg(test)]
mod weapon_handling_tests;
#[cfg(test)]
pub(crate) mod weapon_cycle_and_barrage_tests;
#[cfg(test)]
pub(crate) mod weapon_file_combat_tests;
pub mod weapon_pickups;
pub mod weapon_stem;
