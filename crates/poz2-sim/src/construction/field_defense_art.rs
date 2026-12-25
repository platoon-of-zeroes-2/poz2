//! Which model a field defense uses, and the markers it needs.
//!
//! - BUG-122: USF tank traps are Czech hedgehogs ([`HEDGEHOG_TANK_TRAP_RGM`]).
//! - BUG-132: the Sherman bulldozer barrier abilities need the dozer blade.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{Faction, FieldDefenseKind, Squad};

// ---------------------------------------------------------------------------------------
// BUG-122: Czech hedgehogs
// ---------------------------------------------------------------------------------------

/// `aef_tank_trap_mp` / `aef_tank_trap__construction__mp` animator
/// `environment\objects\defenses\metal\hedgehog_03\hedgehog_03` (500 HP, 30 s).
pub const HEDGEHOG_TANK_TRAP_RGM: &str =
    "data/art/environment/objects/defenses/metal/hedgehog_03/hedgehog_03.rgm";
/// `aef_tank_trap__construction__mp` `health_ext/hitpoints`.
pub const HEDGEHOG_TANK_TRAP_HP: f32 = 500.0;
/// `wg_sandbag_fence__construction__mp` animator `armies\west_german\structures\sandbag_fence`
/// (the Riflemen's sandbags, 240 HP, 90 s).
pub const RIFLEMEN_SANDBAG_RGM: &str =
    "data/art/armies/west_german/structures/sandbag_fence/sandbag_fence.rgm";

/// Retail model of a field defense `faction` builds, where it differs from the generic one
/// the renderer draws for its kind. US Forces tank traps are Czech hedgehogs, not the Soviet
/// concrete teeth.
pub fn field_defense_art_rgm(faction: Faction, kind: FieldDefenseKind) -> Option<&'static str> {
    match (faction, kind) {
        (Faction::UsForces, FieldDefenseKind::TankTrap) => Some(HEDGEHOG_TANK_TRAP_RGM),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// BUG-132: spawn markers
// ---------------------------------------------------------------------------------------

/// Squad marker the Sherman barrier abilities need (`sherman_bulldozer_construct_barrier_mp`,
/// `sherman_bulldozer_destroy_barrier_mp`). Granted by `m4a3_sherman_bulldozer_mp`'s spawn
/// actions or the `sherman_dozer_blade_mp` entity upgrade (50 MP / 20 F, needs
/// `sherman_assault_kit`); a stock M4A3 carries neither.
pub const DOZER_MARKER: &str = "dozer_upgrade_item_mp";
/// The entity upgrade that fits a dozer blade on a stock Sherman.
pub const DOZER_BLADE_UPGRADE: &str = "sherman_dozer_blade_mp";

/// Whether a `squad:` marker the kit does not list is met by `sq`: `Some` for markers only
/// some blueprints carry, `None` for the rest (they count as met).
pub fn spawn_marker_met(sq: &Squad, marker: &str, fitted: bool) -> Option<bool> {
    // Milestone 72 (BUG-361): the Sturmtiger's Reload button is for an empty tube.
    if marker == crate::abilities::ability_orders::STURMTIGER_EMPTY {
        return Some(fitted);
    }
    (marker == DOZER_MARKER).then(|| {
        fitted
            || sq.retail_squad.contains("bulldozer")
            || sq
                .installed_upgrades
                .iter()
                .any(|u| u == DOZER_BLADE_UPGRADE)
    })
}
