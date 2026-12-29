//! Picking up dropped slot weapons.
//!
//! * **Slot-weapon pickup.** Any infantry squad (not a team weapon or sniper) with a free
//!   weapon slot and a hand for it picks up a dropped LMG or launcher as one more carrier.
//! * **Reaction time.** A team weapon whose crew died lies there for
//!   [`PICKUP_REACTION_SECS`] before an AI orders anyone to it, and before a squad standing
//!   beside it crews it unasked. A player's own order is obeyed at once.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::commanders::commander_weapon_packages::commander_upgrade_slots;
use crate::slot_item_drops::retail_slot_size;
use crate::{DroppedSlotItem, SlotWeapon, Squad};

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

    /// Whether `sq` can take the handheld weapon `item` off the ground.
    pub fn slot_item_fits(&self, sq: &Squad, item: &DroppedSlotItem) -> bool {
        let stem = self.dropped_item_stems.get(&item.id).map(String::as_str);
        can_pick_up(
            sq,
            item.upgrade,
            stem.unwrap_or_else(|| class_stem(sq, item.upgrade)),
        )
    }
}

// ------------------------------------------------------------------ slot pickups

/// Handheld weapons a squad may carry when its retail `max_weapon_slots` is unknown.
pub const DEFAULT_PICKUP_SLOT_CAP: u32 = 2;

/// Whether `sw` is a gun some of `sq`'s soldiers are issued in place of the squad's own, and
/// so takes none of its weapon slots: the Jaeger Command Squad's G43s
/// (`jaeger_g43_rifle_item_mp`: `slot_size` 0, `drop_rate` 0), an officer's pistol.
fn is_issued(sq: &Squad, sw: &SlotWeapon) -> bool {
    sw.fixed
        && sw.item_slots == 0
        && sw
            .commander_upgrade
            .is_none_or(|up| commander_upgrade_slots(sq, up) == 0)
}

/// [`can_pick_up`] for the gun `upgrade`'s own package hands out.
pub fn can_pick_up_slot_item(sq: &Squad, upgrade: crate::SquadUpgrade) -> bool {
    can_pick_up(sq, upgrade, class_stem(sq, upgrade))
}

/// The gun the package `upgrade` hands `sq`.
fn class_stem(sq: &Squad, upgrade: crate::SquadUpgrade) -> &'static str {
    crate::retail_slot_loadout(upgrade).map_or_else(
        || crate::combat::flamethrowers::army_flamethrower(sq.origin_faction),
        |(stem, _)| stem,
    )
}

/// Whether `sq` can pick up the dropped gun `stem` of the class `upgrade`: an infantry squad
/// (not a team weapon, sniper or passenger) with the weapon slots left that the gun fills
/// (retail `squad_item_slot_ext.num_slots`: none for sniper teams and medics, two for the
/// Pathfinders and Jaeger Light Infantry that share the snipers' role) and a soldier whose
/// hands are free or hold an issued gun he can lay down for it. A gun that fills no slot
/// still wants one free.
fn can_pick_up(sq: &Squad, upgrade: crate::SquadUpgrade, stem: &str) -> bool {
    if !sq.role.is_infantry()
        || sq.role.is_team_weapon()
        || sq.is_true_sniper()
        || sq.boarded_in.is_some()
        || sq.models == 0
        || sq.free_weapon_slots() < retail_slot_size(stem).max(1)
    {
        return false;
    }
    if upgrade == crate::SquadUpgrade::Flamethrower {
        return !sq.has_flamethrower && !sq.has_minesweeper;
    }
    let hands: u32 = sq
        .slot_weapons
        .iter()
        .filter(|s| !is_issued(sq, s))
        .map(|s| s.carriers)
        .sum();
    hands < sq.models
}

/// Nobody fires two guns: with more weapons than soldiers, the men who carry one that takes
/// a slot lay their issued guns down. The guns stay with the squad ([`Squad::laid_down`]), for
/// no issued gun is ever lost, and are taken up as soon as there are hands for them again.
pub(crate) fn lay_down_issued_weapons(sq: &mut Squad) {
    for gun in std::mem::take(&mut sq.laid_down) {
        let same = |s: &&mut SlotWeapon| {
            (s.fixed, s.commander_upgrade) == (gun.fixed, gun.commander_upgrade)
                && s.weapon.weapon_stem == gun.weapon.weapon_stem
        };
        match sq.slot_weapons.iter_mut().find(same) {
            Some(s) => s.carriers += gun.carriers,
            None => sq.slot_weapons.push(gun),
        }
    }
    let issued: Vec<bool> = sq.slot_weapons.iter().map(|s| is_issued(sq, s)).collect();
    let taken: u32 = sq
        .slot_weapons
        .iter()
        .zip(&issued)
        .filter(|(_, issued)| !**issued)
        .map(|(s, _)| s.carriers)
        .sum();
    if taken == 0 {
        return;
    }
    let mut hands = sq.models.saturating_sub(taken);
    for (s, _) in sq
        .slot_weapons
        .iter_mut()
        .zip(&issued)
        .filter(|(_, issued)| **issued)
    {
        let held = s.carriers.min(hands);
        if held < s.carriers {
            sq.laid_down.push(SlotWeapon {
                carriers: s.carriers - held,
                ..s.clone()
            });
        }
        s.carriers = held;
        hands -= held;
    }
    sq.slot_weapons.retain(|s| s.carriers > 0);
}
