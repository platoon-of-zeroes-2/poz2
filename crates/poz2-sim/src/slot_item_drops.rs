//! Weapons a dying soldier leaves on the ground (BUG-680).
//!
//! Every retail `slot_item` file carries a `slot_item_bag.drop_rate`: the chance that the
//! weapon falls when its carrier does. A comrade takes it over otherwise. Most items have a
//! rate of 0 (StG 44, Thompson, PPSh-41, G43, FG 42, SVT-40, mine sweepers, medkits, every
//! vehicle round) and never leave their squad; the light machine guns, anti-tank weapons and
//! flamethrowers have the rates of [`RETAIL_DROP_RATES`].

use crate::protocol::SquadUpgrade;
use crate::{det_roll, stats, Squad, SquadId, TickerKind};

/// `(weapon stem, slot_item_bag.drop_rate)` of every multiplayer slot item that can fall.
/// Two items may hand out the same gun at different rates (the Guards' PTRS falls at 0.1,
/// the Assault Guards' and the Partisans' at 0.33): the row keeps the common package's.
pub const RETAIL_DROP_RATES: &[(&str, f32)] = &[
    ("guard_troop_ptrs_41_mp", 0.1),
    ("roks2_backpack_flamethrower_mp", 0.1),
    ("guard_troop_dp-28_light_machine_gun_moving_mp", 0.1),
    ("guard_troop_dp-28_light_machine_gun_mp", 0.1),
    ("riflemen_bar_30_06_light_machine_gun_mp", 0.2),
    ("penal_ptrs_41_mp", 0.2),
    ("tommy_flamethrower", 0.33),
    ("m9_bazooka_mp", 0.33),
    ("m9_bazooka_paratrooper_mp", 0.33),
    ("assault_engineer_flamethrower", 0.33),
    ("paratrooper_m1919a6_lmg_moving_no_prone_mp", 0.33),
    ("paratrooper_m1919a6_lmg_moving_mp", 0.33),
    ("riflemen_30cal_lmg_mp", 0.33),
    ("piat_launcher_mp", 0.33),
    ("commando_bren_lmg_moving_mp", 0.33),
    ("sapper_bren_light_machine_gun_mp", 0.33),
    ("tommy_bren_light_machine_gun_mp", 0.33),
    ("infantry_vickers_k_machine_gun_mp", 0.33),
    ("panzerbusche_39_mp", 0.33),
    ("panzerschreck_atw_mp", 0.33),
    ("panzerschreck_54_atw_mp", 0.33),
    ("ranger_panzerschreck_atw_mp", 0.33),
    ("pioneer_flamethrower_mp", 0.33),
    ("urban_assault_flamethrower_mp", 0.33),
    ("flamethrower_roks3_mp", 0.33),
    ("grenadier_mg42lmg_mp", 0.33),
    ("grenadier_mg42lmg_moving_mp", 0.33),
    ("grenadier_mg42lmg_moving_no_prone_mp", 0.33),
    ("partisan_mg42lmg_mp", 0.33),
    (
        "guard_troop_dp-28_light_machine_gun_moving_no_prone_mp",
        0.33,
    ),
    ("partisan_dp-28_light_machine_gun_mp", 0.33),
    ("obersoldaten_mg34_lmg_generic_mp", 0.33),
    ("obersoldaten_mg34_lmg_moving_mp", 0.33),
    ("obersoldaten_mg34_lmg_moving_no_prone_mp", 0.33),
];

/// The chance a fallen carrier leaves the weapon `stem` on the ground. A weapon that is not
/// a droppable retail slot item never falls.
pub fn retail_drop_rate(stem: &str) -> f32 {
    RETAIL_DROP_RATES
        .iter()
        .find(|(s, _)| *s == stem)
        .map_or(0.0, |(_, rate)| *rate)
}

/// What the weapon `stem` lies on the ground as: the handheld class whose picture and name
/// it shows. `None`: it never lies there.
pub fn ground_class(stem: &str) -> Option<SquadUpgrade> {
    if retail_drop_rate(stem) <= 0.0 {
        return None;
    }
    let has = |s: &str| stem.contains(s);
    Some(if has("flamethrower") {
        SquadUpgrade::Flamethrower
    } else if has("ptrs") || has("panzerbusche") {
        SquadUpgrade::Ptrs
    } else if has("panzerschreck") {
        SquadUpgrade::Panzerschreck
    } else if has("bazooka") {
        SquadUpgrade::Bazooka
    } else if has("piat") {
        SquadUpgrade::Piat
    } else if has("dp-28") {
        SquadUpgrade::Dp28
    } else if has("mg42") || has("mg34") {
        SquadUpgrade::Mg42Lmg
    } else if has("bren") || has("vickers_k") {
        SquadUpgrade::Bren
    } else {
        // The BAR and the US .30 cal light machine guns.
        SquadUpgrade::Bar
    })
}

impl Squad {
    /// The stem `up` was handed out as, from the squad's own slot weapons when it has them.
    fn carried_stem(&self, up: SquadUpgrade) -> &str {
        self.slot_weapons
            .iter()
            .find(|s| s.upgrade == Some(up))
            .map(|s| s.weapon.weapon_stem.as_str())
            .or_else(|| crate::retail_slot_loadout(up).map(|(stem, _)| stem))
            .unwrap_or(match up {
                SquadUpgrade::Flamethrower => "flamethrower_roks3_mp",
                _ => "",
            })
    }

    /// Handheld weapons with no slot weapon of their own (the engineers' flamethrower
    /// package, which replaces the squad's gun).
    pub(crate) fn unslotted_droppable_weapons(&self) -> Vec<SquadUpgrade> {
        let flame_slot = self.slot_weapons.iter().any(is_flamethrower);
        self.droppable_weapons()
            .into_iter()
            .filter(|up| match up {
                SquadUpgrade::Flamethrower => !flame_slot,
                up => !self.slot_weapons.iter().any(|s| s.upgrade == Some(*up)),
            })
            .collect()
    }

    /// The retail chance that a fallen carrier of `up` leaves it on the ground.
    pub fn slot_weapon_drop_rate(&self, up: SquadUpgrade) -> f32 {
        retail_drop_rate(self.carried_stem(up))
    }
}

fn is_flamethrower(sw: &crate::SlotWeapon) -> bool {
    sw.weapon.weapon_stem.contains("flamethrower")
}

impl crate::SimWorld {
    /// Lay the weapon `stem` where its carrier fell.
    fn drop_weapon_stem(&mut self, stem: &str, x: f32, z: f32) {
        let Some(up) = ground_class(stem) else {
            return;
        };
        let id = self.drop_slot_item(up, x, z);
        // The ground item only knows its class: a weapon the class's package does not hand
        // out (an MG 34, a .30 cal) keeps its own stem beside it.
        if up != SquadUpgrade::Flamethrower
            && crate::retail_slot_loadout(up).is_none_or(|(s, _)| s != stem)
        {
            self.dropped_item_stems.insert(id, stem.to_string());
        }
    }

    /// The exact weapon the ground item `id` is, when its class's package hands out another.
    /// Forgets items that are gone.
    pub(crate) fn take_dropped_item_stem(&mut self, id: u32) -> Option<String> {
        let stem = self.dropped_item_stems.remove(&id);
        let live = &self.dropped_slot_items;
        self.dropped_item_stems
            .retain(|k, _| live.iter().any(|i| i.id == *k));
        stem
    }

    /// A squad's last soldiers fell: each weapon they carried falls at its retail rate.
    pub(crate) fn drop_weapons_of_wiped_squad(&mut self, sq: &Squad) {
        let mut stems: Vec<String> = Vec::new();
        for sw in &sq.slot_weapons {
            for _ in 0..sw.carriers {
                stems.push(sw.weapon.weapon_stem.clone());
            }
        }
        for up in sq.unslotted_droppable_weapons() {
            stems.push(sq.carried_stem(up).to_string());
        }
        for (i, stem) in stems.iter().enumerate() {
            if det_roll(self.tick, sq.id, 0x510d + i as u32 * 7) < retail_drop_rate(stem) {
                // Side by side, so each can be clicked.
                self.drop_weapon_stem(stem, sq.x + i as f32 * 0.8, sq.z);
            }
        }
    }

    /// Soldiers lost since the last check may have carried a slot weapon (Milestone 35): a
    /// dead carrier's weapon falls at its retail rate and lies on the ground, a comrade picks
    /// it up otherwise. A droppable weapon nobody is left to hold is gone from the squad
    /// either way. Weapons with a rate of 0 stay with the squad (BUG-680).
    pub(crate) fn step_slot_weapon_losses(&mut self) {
        let tick = self.tick;
        let ids: Vec<SquadId> = self.squads.keys().copied().collect();
        for id in ids {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            let seen = sq.slot_weapon_models_seen;
            let walked_off = matches!(
                sq.order,
                crate::OrderKind::RecrewWeapon(_) | crate::OrderKind::Merge(_)
            );
            if sq.models >= seen || sq.slot_weapons.is_empty() || sq.role.is_vehicle() || walked_off
            {
                sq.slot_weapon_models_seen = sq.models;
                continue;
            }
            // Weapons that never leave the squad stay out of the roll; their holders only
            // shrink the room the droppable weapons have.
            let stays =
                |w: &crate::SlotWeapon| w.fixed || retail_drop_rate(&w.weapon.weapon_stem) <= 0.0;
            let fixed: u32 = sq
                .slot_weapons
                .iter()
                .filter(|w| stays(w))
                .map(|w| w.carriers)
                .sum();
            let slots_before = sq.weapon_slots_used;
            let mut alive = seen;
            let mut lost = 0u32;
            let mut fallen: Vec<String> = Vec::new();
            for i in 0..(seen - sq.models) {
                let carriers: u32 = sq
                    .slot_weapons
                    .iter()
                    .filter(|w| !stays(w))
                    .map(|w| w.carriers)
                    .sum();
                if carriers == 0 || alive == 0 {
                    break;
                }
                let r_carrier = det_roll(tick, id, 0x5107 + i * 3);
                let r_pick = det_roll(tick, id, 0x5108 + i * 3);
                let r_drop = det_roll(tick, id, 0x5109 + i * 3);
                alive -= 1;
                let was_carrier = r_carrier < carriers as f32 / (alive + 1) as f32;
                let overloaded =
                    carriers > alive.saturating_sub(fixed.min(alive.saturating_sub(1)));
                if !was_carrier && !overloaded {
                    continue;
                }
                // Which carried weapon (weighted by carriers).
                let mut pick = (r_pick * carriers as f32) as u32;
                let mut wi = None;
                for (j, w) in sq.slot_weapons.iter().enumerate() {
                    if stays(w) {
                        continue;
                    }
                    wi = Some(j);
                    if pick < w.carriers {
                        break;
                    }
                    pick -= w.carriers;
                }
                let Some(w) = wi.map(|j| &mut sq.slot_weapons[j]) else {
                    break;
                };
                let falls = r_drop < retail_drop_rate(&w.weapon.weapon_stem);
                if !falls && !overloaded {
                    continue;
                }
                w.carriers = w.carriers.saturating_sub(1);
                w.item_slots = w.item_slots.min(w.carriers.min(255) as u8);
                lost += 1;
                if falls {
                    fallen.push(w.weapon.weapon_stem.clone());
                }
            }
            let emptied: Vec<SquadUpgrade> = sq
                .slot_weapons
                .iter()
                .filter(|w| w.carriers == 0)
                .filter_map(|w| w.upgrade)
                .collect();
            let had_flame = sq.slot_weapons.iter().any(is_flamethrower);
            for up in emptied {
                crate::unequip_slot_weapon(sq, up);
            }
            sq.slot_weapons.retain(|w| w.carriers > 0);
            if had_flame && !sq.slot_weapons.iter().any(is_flamethrower) {
                sq.has_flamethrower = false;
            }
            sq.slot_weapon_models_seen = sq.models;
            if lost == 0 {
                continue;
            }
            sq.weapon_slots_used = slots_before.saturating_sub(lost.min(255) as u8);
            let (x, z) = (sq.x, sq.z);
            // A replacement bought before may be bought again.
            if let Some(state) = self.m23.squads.get_mut(&id) {
                state
                    .installed_kit_upgrades
                    .retain(|s| !crate::abilities::kit_upgrade_visibility::is_replacement_stem(s));
            }
            if fallen.is_empty() {
                self.push_ticker(x, z, "WEAPON LOST", TickerKind::Critical);
            }
            for (i, stem) in fallen.iter().enumerate() {
                self.drop_weapon_stem(stem, x + i as f32 * 0.8, z);
            }
        }
    }

    /// The handheld weapons without a slot weapon entry fall the same way: each lost soldier
    /// was the carrier with a chance of one in the squad's strength.
    pub(crate) fn step_slot_item_losses(
        &mut self,
        before: &std::collections::BTreeMap<SquadId, u32>,
    ) {
        let mut drops: Vec<(SquadId, SquadUpgrade, f32, f32)> = Vec::new();
        for (&sid, &prev) in before {
            let Some(sq) = self.squads.get(&sid) else {
                continue;
            };
            if sq.models == 0
                || sq.models >= prev
                || matches!(
                    sq.order,
                    crate::OrderKind::RecrewWeapon(_) | crate::OrderKind::Merge(_)
                )
            {
                continue;
            }
            let mut carried = sq.unslotted_droppable_weapons();
            for lost in 0..(prev - sq.models) {
                let Some(&up) = carried.last() else {
                    break;
                };
                let holder = det_roll(self.tick, sid, 0x2800 + lost * 2)
                    < carried.len() as f32 / (prev - lost) as f32;
                let rate = sq.slot_weapon_drop_rate(up);
                if holder && det_roll(self.tick, sid, 0x2801 + lost * 2) < rate {
                    carried.pop();
                    drops.push((sid, up, sq.x, sq.z));
                }
            }
        }
        for (sid, up, x, z) in drops {
            if let Some(sq) = self.squads.get_mut(&sid) {
                crate::lose_one_slot_weapon(sq, up);
            }
            self.drop_slot_item(up, x, z);
        }
    }
}

/// Fit a weapon off the ground that is not the one its class's package hands out.
pub(crate) fn equip_dropped_stem(sq: &mut Squad, stem: &str) -> &'static str {
    let models = sq.models.max(1);
    let had = sq
        .slot_weapons
        .iter_mut()
        .find(|s| s.weapon.weapon_stem == stem);
    if let Some(sw) = had {
        sw.carriers = (sw.carriers + 1).min(models);
        sw.item_slots = sw.item_slots.saturating_add(1);
    } else if stats::retail_slot_weapon(stem).is_some() {
        crate::push_slot_weapon(sq, stem, 1, None, None);
        if let Some(sw) = sq.slot_weapons.last_mut() {
            sw.item_slots = 1;
        }
    }
    sq.refresh_weapon_slots();
    "WEAPON EQUIPPED"
}
