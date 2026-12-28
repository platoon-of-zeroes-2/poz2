//! Picking up dropped slot weapons.
//!
//! * **Slot-weapon pickup.** Any infantry squad (not a team weapon or sniper) with a free
//!   hand and slot picks up a dropped LMG or launcher as one more carrier.
//! * **Reaction time.** A team weapon whose crew died lies there for
//!   [`PICKUP_REACTION_SECS`] before an AI orders anyone to it, and before a squad standing
//!   beside it crews it unasked. A player's own order is obeyed at once.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{Squad, SquadRole};

/// Seconds a dropped team weapon lies untouched unless a player orders someone to it.
pub const PICKUP_REACTION_SECS: f32 = 2.0;
/// [`PICKUP_REACTION_SECS`] in ticks.
pub const PICKUP_REACTION_TICKS: u32 = (PICKUP_REACTION_SECS * crate::SIM_TICK_HZ as f32) as u32;

impl crate::SimWorld {
    /// Write down when each dropped team weapon came to lie there; forget those gone.
    pub(crate) fn note_dropped_weapons(&mut self) {
        let lying = &self.dropped_weapons;
        self.dropped_weapon_ticks
            .retain(|id, _| lying.iter().any(|d| d.id == *id));
        for d in lying {
            self.dropped_weapon_ticks.entry(d.id).or_insert(self.tick);
        }
    }

    /// Ticks the dropped team weapon `id` has lain there.
    pub fn dropped_weapon_age(&self, id: u32) -> u32 {
        self.dropped_weapon_ticks
            .get(&id)
            .map_or(0, |t| self.tick.saturating_sub(*t).min(u64::from(u32::MAX)) as u32)
    }
}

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
