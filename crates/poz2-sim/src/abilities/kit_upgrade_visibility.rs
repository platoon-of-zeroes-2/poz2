//! Which slot-weapon upgrades a squad's card shows.
//!
//! - Slot weapons (LMGs, AT rifles) drop when their carrier dies (retail `slot_item`
//!   `drop_rate`), and the single-weapon replacement upgrades show only then
//!   ([`SimWorld::kit_upgrade_hidden`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{SimWorld, Squad};
use crate::squad_kits::{RetailSquadKit, RetailSquadUpgradeSpec};
use crate::stats::{self};

// ---------------------------------------------------------------------------------------
// 8. Slot weapons drop, and the replacement upgrades
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// Soldiers of `sq` carrying the slot weapon kit upgrade `u` grants.
    pub fn kit_upgrade_owned_carriers(sq: &Squad, u: &RetailSquadUpgradeSpec) -> u32 {
        let Some(name) = stats::retail_slot_weapon(&u.weapon_stem).map(|w| w.name) else {
            return 0;
        };
        sq.slot_weapons
            .iter()
            .filter(|w| w.weapon.name == name)
            .map(|w| w.carriers)
            .sum()
    }

    /// Whether a kit upgrade button is hidden (Milestone 35, JD's playtest): of the two
    /// retail variants that share one button (a full package and its single-weapon
    /// replacement, `guard_ptrs_package_2_mp` / `guard_ptrs_package_1_mp`), the package
    /// shows only while the squad carries none of that weapon (retail `required_slot_item`
    /// `max_owned` 0, or `required_free_slot_size` 2) and the replacement only while it
    /// carries fewer than a full package after a drop (`min_owned` = `max_owned` 1, or
    /// exactly one free slot). Guards spawn with both PTRS-41, so neither PTRS button
    /// shows until one is dropped.
    pub fn kit_upgrade_hidden(
        sq: &Squad,
        kit: &RetailSquadKit,
        u: &RetailSquadUpgradeSpec,
    ) -> bool {
        let sibling = kit.upgrades.iter().find(|o| {
            o.stem != u.stem
                && o.archetype == u.archetype
                && o.ui_pos_raw == u.ui_pos_raw
                && !o.grants_slot_items.is_empty()
                && o.grants_slot_items.first() == u.grants_slot_items.first()
                && o.slot_item_size != u.slot_item_size
        });
        let Some(sibling) = sibling else {
            return false;
        };
        let owned = Self::kit_upgrade_owned_carriers(sq, u);
        let full = u32::from(u.slot_item_size.max(sibling.slot_item_size));
        if u.slot_item_size < sibling.slot_item_size {
            !(owned >= 1 && owned < full)
        } else {
            owned > 0
        }
    }
}

/// Whether a kit upgrade stem is a single-weapon replacement (bought again after a drop).
pub fn is_replacement_stem(stem: &str) -> bool {
    stem.ends_with("_1_mp") || stem.contains("rebuy")
}
