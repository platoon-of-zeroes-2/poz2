//! Milestone 64: the Jaeger Infantry G43 packages and the Heavy Engineers' Vickers K as
//! retail weapons in individual soldiers' hands.
//!
//! Until M64 both commander upgrades were multipliers on the whole squad's rifle (G43 x1.15
//! / x1.2 accuracy and x0.8 cooldown on every soldier; Vickers K x1.25 damage and x0.8
//! cooldown on every Lee-Enfield). Every number below is read from the installed game's
//! `AttribArchive.sga` (patch 4.0.24336.0); `commander_weapon_packages_tests` checks them against it.
//!
//! **Jaeger Light Infantry** (commander passive `jaeger_light_infantry`), strictly retail:
//!
//! | squad | upgrade | G43s (`slot_item_add`) | weapon | slots | price | modifier |
//! |---|---|---|---|---|---|---|
//! | Grenadiers | `light_infantry_package` | `jaeger_g43_rifle_item_mp` (size 0) + `jaeger_g43_rifle_item_slot_mp` (size 1) = 2 | `jaeger_g43_rifle_mp` | 1 | 60 mun, 30 s | received accuracy x0.9 |
//! | Panzergrenadiers | `light_infantry_panzergren_package` | 2 x `jaeger_panzergren_g43_rifle_item_slot_mp` (size 1) + `jaeger_panzergren_g43_rifle_item_mp` (size 0) = 3 | `jaeger_panzergren_g43_rifle_mp` | 2 | 50 mun, 30 s | sight x1.2 |
//! | Stormtroopers | `light_infantry_stormtrooper_package` | 3 x `jaeger_panzergren_g43_rifle_item_mp` (size 0) = 3 | `jaeger_panzergren_g43_rifle_mp` | 0 | 60 mun, 30 s | sight x1.2 |
//!
//! None of the G43 items has a `drop_rate`, so the rifles never leave the squad. The
//! Grenadier and Panzergrenadier packages need supplied territory (`required_in_territory
//! in_supply`; the Panzergrenadier one through `required_any_in_list` with a `stormtrooper`
//! in the loadout, which only Stormtroopers have, so Stormtroopers buy anywhere). The
//! Grenadier package excludes the LMG 42 (`grenadier_mg42_lmg_mp`), the Panzergrenadier
//! package asks two free slots, the Stormtrooper package excludes both Stormtrooper
//! anti-tank packages. Neither G43 has a sniping critical: they are plain 16-damage rifles.
//!
//! **Heavy Engineers** (Anvil `company_anvil_mp`; `sappers_heavy_squad_mp` on Royal
//! Engineers, `sappers_heavy_squad_recovery_mp` on Recovery Engineers; 60 mun, 30 s, supplied
//! territory): one `sapper_vickers_k_light_machine_gun_mp` (weapon
//! `infantry_vickers_k_machine_gun_mp`, the Infantry Section's weapon-rack Vickers K:
//! 6 damage, 6 rounds/s, 35 m), `armor_modifier` +0.25 (`addition`) and `construction_rate`
//! x2 on the squad.
//!
//! **The retail bug and the JD-approved deviation (BUG-218).** The Heavy Engineers' slot item
//! `sapper_vickers_k_light_machine_gun_mp` authors no `slot_size` (0), while the very same
//! weapon bought from the weapon rack (`vickers_k_light_machine_gun_mp`) has `slot_size` 1.
//! A Heavy Engineer squad therefore holds a Vickers K that fills none of its two slots and
//! can still pick up or buy two more weapons: three slot weapons in a two-slot squad (the
//! community's long-standing "Royals can use 4 slots" report). JD ruled (2026-12-14) that
//! this one may deviate from retail: here the Heavy Engineers' Vickers K fills one weapon
//! slot, as the weapon-rack Vickers K does, and the package asks one free slot. Weapon, damage,
//! carriers, price, armour and construction rate stay exactly retail; nothing else deviates.
//! The archive's unused `sapper_vickers_k_machine_gun_mp` (5 damage, set-up only) is not
//! fielded: no slot item names it.

use crate::protocol::{CommanderSquadUpgrade, SquadRole, SquadUpgrade};
use crate::{SlotWeapon, Squad};

/// Retail `slot_item_bag/ui_info/icon_name` of every G43 slot item.
pub const GEWEHR_43_ICON: &str = "Icons_weapons_weapon_gewehr43";

/// PT-28: the weapon icon of a retail G43 by its weapon stem: the Jaeger Light Infantry's
/// `jaeger_light_recon_g43`, the Ostheer packages' `jaeger_g43_rifle_mp` and
/// `jaeger_panzergren_g43_rifle_mp`, the Panzerfusiliers' `panzerfusilier_g43`. `None` for any
/// other weapon.
pub fn gewehr_43_icon(weapon_stem: &str) -> Option<&'static str> {
    weapon_stem.contains("g43").then_some(GEWEHR_43_ICON)
}

impl crate::squad_kits::RetailSquadUpgradeSpec {
    /// PT-28: the icon of the rifle this upgrade hands out, for a card or a banner that shows
    /// the weapon and not the package's badge ([`Self::icon_name`]).
    pub fn weapon_icon(&self) -> Option<&'static str> {
        gewehr_43_icon(&self.weapon_stem)
    }
}

impl Squad {
    /// PT-28: whether somebody in the squad carries a Gewehr 43.
    pub fn carries_gewehr_43(&self) -> bool {
        gewehr_43_icon(&self.weapon.weapon_stem).is_some()
            || (self.slot_weapons.iter())
                .any(|w| gewehr_43_icon(&w.weapon.weapon_stem).is_some())
    }
}

/// One retail Jaeger Light Infantry package.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailJaegerPackage {
    /// `attrib/upgrade/german/commander/ability/<stem>.rgd`.
    pub upgrade_stem: &'static str,
    /// The retail squad (`sbps`) that lists it in `squad_upgrade_ext`.
    pub squad: &'static str,
    /// The slot items its `slot_item_add` actions hand out, in file order.
    pub slot_items: &'static [&'static str],
    /// `slot_item_bag.weapon.weapon` of every item.
    pub weapon_stem: &'static str,
    /// Soldiers who carry a G43 (one per item).
    pub carriers: u32,
    /// Weapon slots the items fill (sum of `slot_size`).
    pub slots: u8,
    /// `required_slot_item_size.required_free_slot_size`.
    pub free_slots_needed: u8,
    pub cost_mun: f32,
    pub secs: f32,
    /// `received_accuracy_modifier` (`multiplication`, squad).
    pub received_accuracy_mult: f32,
    /// `sight_radius_modifier` (`multiplication`, squad).
    pub sight_mult: f32,
    /// `required_in_territory in_supply`.
    pub needs_supply: bool,
}

pub const JAEGER_GRENADIER_PACKAGE: RetailJaegerPackage = RetailJaegerPackage {
    upgrade_stem: "light_infantry_package",
    squad: "grenadier_squad_mp",
    slot_items: &["jaeger_g43_rifle_item_mp", "jaeger_g43_rifle_item_slot_mp"],
    weapon_stem: "jaeger_g43_rifle_mp",
    carriers: 2,
    slots: 1,
    free_slots_needed: 0,
    cost_mun: 60.0,
    secs: 30.0,
    received_accuracy_mult: 0.9,
    sight_mult: 1.0,
    needs_supply: true,
};

pub const JAEGER_PANZERGRENADIER_PACKAGE: RetailJaegerPackage = RetailJaegerPackage {
    upgrade_stem: "light_infantry_panzergren_package",
    squad: "panzer_grenadier_squad_mp",
    slot_items: &[
        "jaeger_panzergren_g43_rifle_item_slot_mp",
        "jaeger_panzergren_g43_rifle_item_slot_mp",
        "jaeger_panzergren_g43_rifle_item_mp",
    ],
    weapon_stem: "jaeger_panzergren_g43_rifle_mp",
    carriers: 3,
    slots: 2,
    free_slots_needed: 2,
    cost_mun: 50.0,
    secs: 30.0,
    received_accuracy_mult: 1.0,
    sight_mult: 1.2,
    needs_supply: true,
};

pub const JAEGER_STORMTROOPER_PACKAGE: RetailJaegerPackage = RetailJaegerPackage {
    upgrade_stem: "light_infantry_stormtrooper_package",
    squad: "stormtrooper_squad_mp",
    slot_items: &[
        "jaeger_panzergren_g43_rifle_item_mp",
        "jaeger_panzergren_g43_rifle_item_mp",
        "jaeger_panzergren_g43_rifle_item_mp",
    ],
    weapon_stem: "jaeger_panzergren_g43_rifle_mp",
    carriers: 3,
    slots: 0,
    free_slots_needed: 0,
    cost_mun: 60.0,
    secs: 30.0,
    received_accuracy_mult: 1.0,
    sight_mult: 1.2,
    // `required_any_in_list`: in supply, or a `stormtrooper` in the loadout (always true).
    needs_supply: false,
};

pub const JAEGER_PACKAGES: [RetailJaegerPackage; 3] = [
    JAEGER_GRENADIER_PACKAGE,
    JAEGER_PANZERGRENADIER_PACKAGE,
    JAEGER_STORMTROOPER_PACKAGE,
];

/// The Jaeger package `sq` buys: by its retail squad, else by role (Grenadiers for line
/// infantry, Panzergrenadiers for elite infantry) for the offline worlds.
pub fn jaeger_package_for(sq: &Squad) -> Option<&'static RetailJaegerPackage> {
    if let Some(p) = JAEGER_PACKAGES.iter().find(|p| sq.retail_squad == p.squad) {
        return Some(p);
    }
    if !sq.retail_squad.is_empty() && sq.retail_squad.starts_with("stormtrooper") {
        return Some(&JAEGER_PACKAGES[2]);
    }
    match sq.role {
        SquadRole::LineInfantry => Some(&JAEGER_PACKAGES[0]),
        SquadRole::EliteInfantry => Some(&JAEGER_PACKAGES[1]),
        _ => None,
    }
}

/// `sappers_heavy_squad_mp` / `sappers_heavy_squad_recovery_mp` slot item.
pub const HEAVY_ENGINEER_SLOT_ITEM: &str = "sapper_vickers_k_light_machine_gun_mp";
/// Weapon of [`HEAVY_ENGINEER_SLOT_ITEM`] (the weapon-rack Vickers K's own weapon).
pub const HEAVY_ENGINEER_VICKERS_K: &str = "infantry_vickers_k_machine_gun_mp";
/// One soldier carries it (one `slot_item_add`).
pub const HEAVY_ENGINEER_VICKERS_CARRIERS: u32 = 1;
/// Retail `slot_size` of [`HEAVY_ENGINEER_SLOT_ITEM`]: none authored, so 0 (the bug).
pub const HEAVY_ENGINEER_RETAIL_SLOT_SIZE: u8 = 0;
/// JD-approved deviation (BUG-218): the Vickers K fills one slot, as the weapon-rack
/// `vickers_k_light_machine_gun_mp` (`slot_size` 1) carrying the same weapon does.
pub const HEAVY_ENGINEER_SLOT_SIZE: u8 = 1;
/// Retail `armor_modifier` (`addition`, squad, exclusive).
pub const HEAVY_ENGINEER_ARMOR_ADD: f32 = 0.25;

/// Weapon slots `upgrade` fills on `sq` once fitted. Field upgrades keep their own count
/// ([`CommanderSquadUpgrade::weapon_slots`]).
pub fn commander_upgrade_slots(sq: &Squad, upgrade: CommanderSquadUpgrade) -> u8 {
    match upgrade {
        CommanderSquadUpgrade::JaegerG43 => jaeger_package_for(sq).map_or(0, |p| p.slots),
        CommanderSquadUpgrade::HeavyEngineers => HEAVY_ENGINEER_SLOT_SIZE,
        other => other.weapon_slots(),
    }
}

/// Free weapon slots `sq` needs to buy `upgrade` (beyond the slots it fills).
pub fn commander_upgrade_free_slots_needed(sq: &Squad, upgrade: CommanderSquadUpgrade) -> u8 {
    match upgrade {
        // Retail asks none from Grenadiers, two from Panzergrenadiers; the sim cannot hand
        // out an item that fills more slots than are free, so it asks at least that many.
        CommanderSquadUpgrade::JaegerG43 => {
            jaeger_package_for(sq).map_or(0, |p| p.free_slots_needed.max(p.slots))
        }
        CommanderSquadUpgrade::HeavyEngineers => HEAVY_ENGINEER_SLOT_SIZE,
        other => other.weapon_slots(),
    }
}

/// Retail `(manpower, munitions, fuel)` of `upgrade` for `sq`.
pub fn commander_upgrade_cost(sq: &Squad, upgrade: CommanderSquadUpgrade) -> (f32, f32, f32) {
    match upgrade {
        CommanderSquadUpgrade::JaegerG43 => jaeger_package_for(sq)
            .map_or(upgrade.cost_for_role(sq.role), |p| (0.0, p.cost_mun, 0.0)),
        _ => upgrade.cost_for_role(sq.role),
    }
}

/// Whether the retail requirements of a Jaeger package or Heavy Engineers beside the price,
/// the commander and free slots hold: supply where retail asks it, and the exclusions.
pub fn commander_upgrade_retail_gate(
    sq: &Squad,
    upgrade: CommanderSquadUpgrade,
    in_supply: bool,
) -> bool {
    match upgrade {
        CommanderSquadUpgrade::JaegerG43 => {
            let Some(p) = jaeger_package_for(sq) else {
                return false;
            };
            if p.needs_supply && !in_supply {
                return false;
            }
            match p.upgrade_stem {
                "light_infantry_package" => !sq.has_upgrade(SquadUpgrade::Mg42Lmg),
                // `stormtrooper_panzerschreck_mp`, `stormtrooper_antitank_package_mp`.
                "light_infantry_stormtrooper_package" => {
                    !sq.has_upgrade(SquadUpgrade::Panzerschreck)
                }
                _ => true,
            }
        }
        CommanderSquadUpgrade::HeavyEngineers => in_supply,
        _ => true,
    }
}

fn push_fixed_slot_weapon(
    sq: &mut Squad,
    stem: &str,
    carriers: u32,
    upgrade: CommanderSquadUpgrade,
) {
    let n = sq.slot_weapons.len();
    crate::push_slot_weapon(sq, stem, carriers, None, Some(upgrade));
    if let Some(sw) = sq.slot_weapons.get_mut(n) {
        // No `drop_rate` on any of these items: the weapon never leaves the squad.
        sw.fixed = true;
    }
}

/// Fit a finished Jaeger package: the retail G43s in `carriers` soldiers' hands and the
/// package's squad modifier. The ticker text.
pub(crate) fn fit_jaeger_package(sq: &mut Squad) -> &'static str {
    let Some(p) = jaeger_package_for(sq).copied() else {
        return "JAEGER G43 PACKAGE";
    };
    push_fixed_slot_weapon(
        sq,
        p.weapon_stem,
        p.carriers,
        CommanderSquadUpgrade::JaegerG43,
    );
    sq.target_size *= p.received_accuracy_mult;
    sq.vision_radius *= p.sight_mult;
    "JAEGER G43 PACKAGE"
}

/// Fit finished Heavy Engineers: one Vickers K (filling one slot, BUG-218) and +0.25 armour.
/// `construction_rate` x2 is read where the squad builds and repairs.
pub(crate) fn fit_heavy_engineers(sq: &mut Squad) -> &'static str {
    push_fixed_slot_weapon(
        sq,
        HEAVY_ENGINEER_VICKERS_K,
        HEAVY_ENGINEER_VICKERS_CARRIERS,
        CommanderSquadUpgrade::HeavyEngineers,
    );
    sq.armor_front += HEAVY_ENGINEER_ARMOR_ADD;
    sq.armor_rear += HEAVY_ENGINEER_ARMOR_ADD;
    "HEAVY ENGINEERS"
}

/// The slot weapon a fitted commander upgrade put in the squad, if any.
pub fn commander_slot_weapon(sq: &Squad, upgrade: CommanderSquadUpgrade) -> Option<&SlotWeapon> {
    sq.slot_weapons
        .iter()
        .find(|s| s.commander_upgrade == Some(upgrade))
}

/// The commander upgrade a retail kit button stands for: the squad cards list the Jaeger
/// packages and Heavy Engineers in `squad_upgrade_ext`, and both buttons run the one
/// per-soldier fit here.
pub fn commander_upgrade_for_kit_stem(stem: &str) -> Option<CommanderSquadUpgrade> {
    if JAEGER_PACKAGES.iter().any(|p| p.upgrade_stem == stem) {
        return Some(CommanderSquadUpgrade::JaegerG43);
    }
    matches!(
        stem,
        "sappers_heavy_squad_mp" | "sappers_heavy_squad_recovery_mp"
    )
    .then_some(CommanderSquadUpgrade::HeavyEngineers)
}

impl crate::SimWorld {
    /// A kit button of a Jaeger package or Heavy Engineers: bought through the commander
    /// path ([`Self::upgrade_squad_commander`]). Whether the fit started (or finished).
    pub(crate) fn m64_buy_kit_as_commander(
        &mut self,
        player_id: crate::PlayerId,
        squad_id: crate::SquadId,
        upgrade: CommanderSquadUpgrade,
    ) -> bool {
        if !self
            .commander_unlocked_squad_upgrades(player_id, squad_id)
            .contains(&upgrade)
        {
            return false;
        }
        self.upgrade_squad_commander(player_id, squad_id, upgrade);
        self.squads.get(&squad_id).is_some_and(|s| {
            s.commander_upgrades.contains(&upgrade)
                || s.pending_commander_upgrade
                    .is_some_and(|(u, _)| u == upgrade)
        })
    }

    /// The kit view of a Jaeger package or Heavy Engineers follows the commander path's
    /// state: fitted, being fitted, or locked when that path does not offer it.
    pub(crate) fn m64_patch_kit_view(&self, sq: &Squad, view: &mut crate::RetailUpgradeView) {
        let Some(upgrade) = commander_upgrade_for_kit_stem(&view.spec.stem) else {
            return;
        };
        view.installed = sq.commander_upgrades.contains(&upgrade);
        let pending = sq.pending_commander_upgrade.filter(|(u, _)| *u == upgrade);
        view.in_progress = pending.is_some();
        view.progress = if view.installed {
            1.0
        } else if let Some((_, left)) = pending {
            (1.0 - left / upgrade.install_secs().max(1e-3)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if view.installed || view.in_progress {
            view.locked_reason = None;
        } else if view.locked_reason.is_none()
            && !self
                .commander_unlocked_squad_upgrades(sq.owner, sq.id)
                .contains(&upgrade)
        {
            view.locked_reason = Some(
                if sq.free_weapon_slots() < commander_upgrade_free_slots_needed(sq, upgrade) {
                    crate::UpgradeLockReason::Slots
                } else {
                    crate::UpgradeLockReason::Tech
                },
            );
        }
    }
}
