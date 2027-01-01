//! What squads can do on command: kits, buttons, thrown and planted charges.

pub mod ability_effects;
#[cfg(test)]
pub(crate) mod ability_effects_tests;
pub mod ability_orders;
pub mod at_snares;
pub mod bulletin_effects;
pub mod command_card;
pub(crate) mod demo_charges;
#[cfg(test)]
pub(crate) mod execution_audit_tests;
pub mod firefly_tulips;
pub mod grenade_aim;
pub mod grenade_volleys;
pub mod hatch_grenades;
pub(crate) mod heal_auras;
#[cfg(test)]
mod heal_auras_tests;
pub mod hidden_explosives;
pub mod kit_upgrade_visibility;
pub mod laid_shots;
pub mod radio_beacons;
pub mod ramming;
pub mod satchel_charges;
pub mod smoke_throws;
pub mod squad_kit_actions;
pub mod squad_kit_barrages;
pub mod squad_kit_card;
#[cfg(test)]
pub(crate) mod squad_kit_tests;
pub mod target_priority_toggles;
pub(crate) mod target_weak_point;
pub(crate) mod tripwire_flares;
pub mod upgrade_effects;
