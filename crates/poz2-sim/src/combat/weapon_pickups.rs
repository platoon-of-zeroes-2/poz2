//! Picking up dropped slot weapons.
//!
//! * **Slot-weapon pickup.** Any infantry squad (not a team weapon or sniper) with a free
//!   hand and slot picks up a dropped LMG or launcher as one more carrier.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{Squad, SquadRole};

// ------------------------------------------------------------------ slot pickups

/// Handheld weapons a squad may carry when its retail `max_weapon_slots` is unknown.
pub const DEFAULT_PICKUP_SLOT_CAP: u32 = 2;

/// Slot weapons the squad's soldiers hold (carriers of every slot weapon).
pub fn held_slot_carriers(sq: &Squad) -> u32 {
    sq.slot_weapons.iter().map(|s| s.carriers).sum()
}

/// Whether `sq` can pick up a dropped `upgrade` weapon: an infantry squad (not a team
/// weapon, sniper or passenger) with a soldier whose hands are free and a slot left.
pub fn can_pick_up_slot_item(sq: &Squad, upgrade: crate::SquadUpgrade) -> bool {
    if !sq.role.is_infantry()
        || sq.role.is_team_weapon()
        || sq.role == SquadRole::Sniper
        || sq.boarded_in.is_some()
        || sq.models == 0
    {
        return false;
    }
    if upgrade == crate::SquadUpgrade::Flamethrower {
        return !sq.has_flamethrower && !sq.has_minesweeper && sq.has_free_weapon_slot();
    }
    let cap = if sq.weapon_slots_max > 0 {
        u32::from(sq.weapon_slots_max)
    } else {
        DEFAULT_PICKUP_SLOT_CAP
    };
    let held = held_slot_carriers(sq);
    // Milestone 63: a weapon the squad is fielded with and never drops fills its retail
    // `slot_size` (the Jaeger Command G43s none, the two FG 42 one), not one slot a carrier.
    let slots: u32 = sq
        .slot_weapons
        .iter()
        .map(|s| {
            if s.fixed {
                u32::from(s.item_slots)
            } else {
                s.carriers
            }
        })
        .sum();
    slots < cap && held < sq.models
}
