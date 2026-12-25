//! Milestone 56 (BUG-109 .. BUG-120), simulation side.
//!
//! British base artillery is a 45-munition smoke marker thrown by a living spotter, not a
//! free button on the command post; the standing posts and commander 25-pounders answer. The Royal Engineer flamethrower closes to its own range
//! and fires the retail Tommy weapon. The Universal Carrier's Vickers K and Wasp are
//! entity upgrades (the squad card lists none). Anti-tank guns accelerate and turn at
//! the carriage rates in `moving_ext`, and map houses are hard obstacles on the nav grid.
//!
//! Lane C: [`SimWorld::dropped_weapon_at`] is the nearest dropped *slot* weapon (right-click
//! pickup is [`crate::SimCommand::PickupSlotItem`], distinct from [`crate::SimCommand::RecrewWeapon`]).
//! [`SimWorld::engineer_right_click_repair_target`] is the right-click repair gate.
//! The British mortar pit mesh is [`BRITISH_MORTAR_PIT_RGM`].

use crate::m23::{RetailUpgradeView, UpgradeLockReason};
use crate::m25_constructions::offline_retail_constructions;
use crate::squad_kits::{RetailSquadUpgradeSpec, UpgradeArchetype};
use crate::stats::{CoverMods, WeaponStats};
use crate::{
    BuildingKind, BuildingTech, Faction, PlayerId, Squad, SquadId, SquadRole, WorldBuilding,
    dist_sq,
};

/// Retail mesh of the British 3-inch mortar pit (`brit_3_inch_mortar_emplacement`).
pub const BRITISH_MORTAR_PIT_RGM: &str =
    "data/art/armies/british/structures/pit_mortar/pit_mortar.rgm";

/// `universal_carrier_vickers_k_package_upgrade_mp`: 60 munitions, 20 s, ui position 1.
pub const UC_VICKERS_STEM: &str = "universal_carrier_vickers_k_package_upgrade_mp";
/// `universal_carrier_wasp_package_upgrade_mp`: 75 munitions, 20 s, ui position 2.
pub const UC_WASP_STEM: &str = "universal_carrier_wasp_package_upgrade_mp";

pub const UC_VICKERS_COST_MUN: f32 = 60.0;
pub const UC_WASP_COST_MUN: f32 = 75.0;
pub const UC_UPGRADE_SECS: f32 = 20.0;

/// `qf_25lb_coordinated_fire_order_mp` / the officer and sniper orders: 45 munitions.
pub const BRITISH_HE_MUNITIONS: f32 = 45.0;
/// Infantry Section, Artillery Officer and sniper flare (`recharge_time` 80).
pub const BRITISH_HE_UNIT_RECHARGE_SECS: f32 = 80.0;
/// Commander 25-pounder with fire support (`qf_25lb_coordinated_fire_order_mp` 150).
pub const BRITISH_HE_SUPPORT_RECHARGE_SECS: f32 = 150.0;
/// Coordinated-fire marker reach (`ability_bag/range`) of each spotter.
pub const BRITISH_HE_SECTION_RANGE_M: f32 = 30.0;
pub const BRITISH_HE_OFFICER_RANGE_M: f32 = 40.0;
pub const BRITISH_HE_SNIPER_RANGE_M: f32 = 35.0;
pub const BRITISH_HE_ASSEMBLY_RANGE_M: f32 = 50.0;
pub const BRITISH_HE_SUPPORT_RANGE_M: f32 = 250.0;
/// Commander 25-pounder salvos (`qf_25lb_coordinated_fire_mp` `num_salvo`).
pub const BRITISH_HE_SALVOS: u32 = 6;

/// Extra metres baked around a house footprint so a soldier's body does not clip the wall.
pub const HOUSE_NAV_MARGIN_M: f32 = 0.35;

pub fn is_uc_upgrade_stem(stem: &str) -> bool {
    stem == UC_VICKERS_STEM || stem == UC_WASP_STEM
}

pub fn is_universal_carrier(sq: &Squad) -> bool {
    sq.role == SquadRole::ScoutVehicle
        && (sq.retail_squad.contains("universal_carrier")
            || sq
                .display_name
                .to_ascii_lowercase()
                .contains("universal carrier"))
}

pub(crate) fn flame_named(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("flame") || n.contains("flammen") || n.contains("roks") || n.contains("ronson")
}

fn flame_weapon_range(w: &WeaponStats) -> Option<f32> {
    if flame_named(&w.name) || flame_named(&w.weapon_stem) {
        Some(w.range_far)
    } else {
        None
    }
}

/// Range a squad should close to before it holds, when it carries a flamethrower that is
/// shorter than its rifle or Bren. A cannon tank with a flame secondary (Churchill
/// Crocodile) keeps its gun range; the flame still fires once the target is inside it.
pub fn flame_closing_range(sq: &Squad) -> Option<f32> {
    if sq.role.is_vehicle() {
        return flame_weapon_range(&sq.weapon);
    }
    let mut best: Option<f32> = None;
    for slot in &sq.slot_weapons {
        if let Some(r) = flame_weapon_range(&slot.weapon) {
            best = Some(best.map_or(r, |b: f32| b.min(r)));
        }
    }
    if sq.has_flamethrower && best.is_none() {
        best = Some(15.0);
    }
    best
}

/// Tommy flamethrower (`attrib/weapon/british/flame_throwers/tommy_flamethrower.rgd`):
/// 16 damage, range 20, heavy cover damage ×2.0, light ×1.25. The commander flame sections
/// carry it; Royal Engineers fire [`sapper_flamethrower`].
pub fn tommy_flamethrower(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "Tommy Flamethrower".to_string();
    w.weapon_stem = "tommy_flamethrower".to_string();
    w.projectile_stem = "portable_flamethrowers_mp".to_string();
    w.damage = 16.0;
    w.range_near = 7.0;
    w.range_mid = 12.0;
    w.range_far = 20.0;
    w.acc_near = 1.0;
    w.acc_mid = 1.0;
    w.acc_far = 1.0;
    w.pen_near = 2.5;
    w.pen_mid = 2.5;
    w.pen_far = 2.5;
    w.cooldown_secs = 1.5;
    w.reload_secs = 2.5;
    w.mag_size = 7;
    w.rounds_per_burst = 1;
    w.burst_duration_secs = 1.0;
    w.burst_rate_of_fire = 1.0;
    w.aim_time_secs = 0.125;
    w.moving_acc_mult = 0.5;
    w.moving_cooldown_mult = 1.0;
    w.disable_moving_firing = true;
    w.aoe_radius = 2.0;
    w.is_cannon = false;
    w.is_mortar = false;
    w.suppression_per_shot = 0.02;
    w.cover_table.heavy = CoverMods::new(1.0, 2.0, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.25, 0.5);
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.0);
    w
}

/// Stem of the weapon British sappers fire once `sapper_flamethrower` is fitted. The
/// upgrade adds slot item `assault_engineer_flamethrower`
/// (`attrib/slot_item/aef/flame_weapon/assault_engineer_flamethrower.rgd`), whose weapon is
/// `attrib/weapon/aef/flame_throwers/assault_engineer_flamethrower.rgd`. It is not the
/// Tommy flamethrower (heavy cover ×2.0), which only the commander flame sections carry.
pub const SAPPER_FLAMETHROWER_WEAPON: &str = "assault_engineer_flamethrower";

/// The Royal Engineer flamethrower: the live `assault_engineer_flamethrower` slot weapon
/// when the archive was read (`live`), else its retail numbers (16 damage, range 20,
/// cooldown 1.25-1.75, reload 2-3 every 5-6 bursts, heavy cover damage ×1.25, garrison
/// ×1.25, light ×1.0, no firing on the move).
pub fn sapper_flamethrower(base: &WeaponStats, live: Option<WeaponStats>) -> WeaponStats {
    if let Some(mut w) = live.filter(|w| w.range_far > 1.0 && w.damage > 0.0) {
        w.name = "Flamethrower".to_string();
        w.weapon_stem = SAPPER_FLAMETHROWER_WEAPON.to_string();
        return w;
    }
    let mut w = tommy_flamethrower(base);
    w.name = "Flamethrower".to_string();
    w.weapon_stem = SAPPER_FLAMETHROWER_WEAPON.to_string();
    w.cover_table.heavy = CoverMods::new(1.0, 1.25, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.0, 0.5);
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.5);
    w
}

pub fn vickers_k_weapon(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "Vickers K".to_string();
    w.weapon_stem = "vickers_k_universal_carrier".to_string();
    w.damage = 4.0;
    w.range_near = 0.0;
    w.range_mid = 20.0;
    // `range.max` 40 is how far it fires; `distance.far` 35 only starts the far band.
    w.range_far = 40.0;
    w.range_far_band = 35.0;
    w.acc_near = 0.60;
    w.acc_mid = 0.55;
    w.acc_far = 0.50;
    w.pen_near = 2.6;
    w.pen_mid = 2.5;
    w.pen_far = 2.4;
    w.cooldown_secs = 1.375;
    w.reload_secs = 4.35;
    w.mag_size = 10;
    w.rounds_per_burst = 8;
    w.burst_duration_secs = 0.625;
    w.burst_rate_of_fire = 12.0;
    w.aoe_radius = 2.0;
    w.is_cannon = false;
    w.is_mortar = false;
    w.disable_moving_firing = false;
    w.moving_acc_mult = 0.6;
    w.moving_cooldown_mult = 0.25;
    w.cover_table.heavy = CoverMods::new(0.5, 0.5, 0.1);
    w.cover_table.light = CoverMods::new(0.5, 1.0, 0.5);
    w.cover_table.garrison = CoverMods::new(0.55, 0.5, 0.0);
    w.cover_table.negative = CoverMods::new(1.25, 1.25, 1.5);
    w
}

pub fn wasp_weapon(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "Wasp Flamethrower".to_string();
    w.weapon_stem = "universal_carrier_ronson_flamethrower_system_mp".to_string();
    w.projectile_stem = "churchill_vehicle_flamethrowers_mp".to_string();
    w.damage = 10.0;
    w.range_near = 10.0;
    w.range_mid = 20.0;
    w.range_far = 30.0;
    w.acc_near = 1.0;
    w.acc_mid = 1.0;
    w.acc_far = 1.0;
    w.pen_near = 2.5;
    w.pen_mid = 2.5;
    w.pen_far = 2.5;
    w.cooldown_secs = 2.5;
    w.reload_secs = 4.5;
    w.mag_size = 7;
    w.rounds_per_burst = 1;
    w.burst_duration_secs = 2.0;
    w.aoe_radius = 2.0;
    w.is_cannon = false;
    w.is_mortar = false;
    w.disable_moving_firing = false;
    w.moving_acc_mult = 0.5;
    // Live `tp_*` rows: only garrison cover takes extra damage (×1.25).
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.heavy = CoverMods::new(1.0, 1.0, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.0, 0.5);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.5);
    w
}

/// The spec the pending-upgrade timer installs. The Carrier's squad card does not list
/// these, so the kit lookup would drop the timer without fitting the weapon.
pub fn uc_upgrade_spec(stem: &str) -> Option<RetailSquadUpgradeSpec> {
    let (display, icon, ui, mun, weapon) = match stem {
        UC_VICKERS_STEM => (
            "Vickers K Machine Gun",
            "Icons_upgrades_icon_upgrade_british_vickers",
            1u32,
            UC_VICKERS_COST_MUN,
            "vickers_k_universal_carrier",
        ),
        UC_WASP_STEM => (
            "Wasp Flamethrower",
            "Icons_upgrades_icon_upgrade_british_wasp",
            2,
            UC_WASP_COST_MUN,
            "universal_carrier_ronson_flamethrower_system_mp",
        ),
        _ => return None,
    };
    Some(RetailSquadUpgradeSpec {
        stem: stem.to_string(),
        display_name: display.to_string(),
        icon_name: icon.to_string(),
        ui_pos_raw: ui,
        cost_mun: mun,
        time_secs: UC_UPGRADE_SECS,
        archetype: UpgradeArchetype::Other,
        weapon_stem: weapon.to_string(),
        ..RetailSquadUpgradeSpec::default()
    })
}

/// Fit a finished Carrier package. Vickers K goes on the empty hardpoint 2 (the Bren on
/// hardpoint 1 stays). Wasp replaces hardpoint 1 (the Bren), adds 1.2 armour and switches
/// the `variant` animator to `flamer`. The stem in `installed_upgrades` turns the troop
/// hold off ([`crate::Squad`] transport checks).
pub fn apply_uc_package(sq: &mut Squad, stem: &str) {
    match stem {
        UC_VICKERS_STEM => {
            if sq
                .slot_weapons
                .iter()
                .any(|s| s.weapon.weapon_stem == "vickers_k_universal_carrier")
            {
                return;
            }
            let weapon = vickers_k_weapon(&sq.weapon);
            let mag = weapon.mag_size.max(1);
            sq.slot_weapons.push(crate::SlotWeapon {
                upgrade: None,
                commander_upgrade: None,
                weapon,
                carriers: 1,
                cooldown_secs: 0.0,
                mag_remaining: mag,
                fixed: false,
                item_slots: 0,
            });
        }
        UC_WASP_STEM => {
            if sq.weapon.weapon_stem == "universal_carrier_ronson_flamethrower_system_mp" {
                return;
            }
            sq.weapon = wasp_weapon(&sq.weapon);
            sq.armor_front += 1.2;
            sq.armor_rear += 1.2;
            let state = crate::m36::AnimatorState {
                machine: "variant".to_string(),
                state: "flamer".to_string(),
            };
            if !sq
                .retail_visuals
                .upgrade_states
                .iter()
                .any(|(u, s)| u == stem && s.state == "flamer")
            {
                sq.retail_visuals
                    .upgrade_states
                    .push((stem.to_string(), state));
            }
        }
        _ => {}
    }
}

/// One British high-explosive call: the spotter's clock and the guns that answer it.
///
/// Retail chain (`AttribArchive.sga`, 4.0.24336.0): a spotter throws a coordinated-fire
/// smoke marker (`brit_smoke_marker_coordinated_fire_mp`). On detonation it fires every
/// owned entity holding one of three hidden abilities (`ui_position` -1, never a button):
/// the Platoon Command Post's `qf_25lb_coordinated_fire_base_mp` (`num_salvo` 4), the
/// Company Command Post's `qf_25lb_coordinated_fire_base_2_mp` (5) and each commander
/// 25-pounder's `qf_25lb_coordinated_fire_mp` (6). With `company_anvil_mp` it also calls
/// four off-map `qf_25lb_howitzer_coordinated_airburst_shell_mp` (radius 20).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BritishHeMission {
    /// The shortest recharge among the living spotters (80 s or 150 s).
    pub recharge_secs: f32,
    /// 25-pounder shells from the posts and commander howitzers.
    pub gun_shells: u32,
    /// Anvil off-map airbursts.
    pub airburst_shells: u32,
}

/// Platoon Command Post salvos (`qf_25lb_coordinated_fire_base_mp`).
pub const BRITISH_PLATOON_POST_SALVOS: u32 = 4;
/// Company Command Post salvos (`qf_25lb_coordinated_fire_base_2_mp`).
pub const BRITISH_COMPANY_POST_SALVOS: u32 = 5;
/// Anvil off-map airbursts (`brit_smoke_marker_coordinated_fire_mp` `off_map_artillery`).
pub const BRITISH_ANVIL_AIRBURSTS: u32 = 4;
/// Anvil airburst `radius` of the off-map call.
pub const BRITISH_ANVIL_AIRBURST_SPREAD_RADIUS_M: f32 = 20.0;
/// `qf_25lb_howitzer_coordinated_airburst_shell_mp` `area_effect/area_info/radius`.
pub const BRITISH_ANVIL_AIRBURST_BLAST_M: f32 = 10.0;

/// Whether a squad may throw the coordinated-fire marker: alive, not retreating, not
/// pinned (`required_not required_in_state pinned`).
fn spotter_ready(sq: &Squad, player_id: PlayerId) -> bool {
    sq.owner == player_id
        && sq.models > 0
        && !sq.retreating
        && sq.garrisoned_in.is_none()
        && !sq.is_pinned()
}

/// One living British high-explosive spotter: where it stands, how far it may throw the
/// coordinated-fire marker (`ability_bag/range`) and its recharge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BritishHeSpotter {
    pub x: f32,
    pub z: f32,
    pub range_m: f32,
    pub recharge_secs: f32,
}

/// Every living British high-explosive spotter of `player_id`. Live abilities:
/// - Infantry Section with `tommy_pyrotechnics_supplies`
///   (`qf_25lb_coordinated_fire_order_officer_mp`: 45 MU, 80 s, range 30);
/// - Artillery Officer `air_support_officer_squad_mp`
///   (`qf_25lb_coordinated_fire_order_officer_no_smoke_mp`: 45 MU, 80 s, range 40);
/// - British sniper `sniper_british_squad_mp` (`qf_25lb_coordinated_fire_order_sniper_mp`:
///   45 MU, 80 s, range 35);
/// - a finished Forward Assembly `brit_forward_hq_mp`
///   (`qf_25lb_coordinated_fire_order_fwd_hq_mp`: 45 MU, 80 s, range 50);
/// - a commander 25-pounder with `qf_25lb_fire_support_mp`
///   (`qf_25lb_coordinated_fire_order_mp`: 45 MU, 150 s, range 250).
///
/// The 3-inch mortar pit is not a spotter: its abilities are its own mortar barrages.
pub fn british_he_spotters(world: &crate::SimWorld, player_id: PlayerId) -> Vec<BritishHeSpotter> {
    let mut out = Vec::new();
    let british = world
        .players
        .get(player_id as usize)
        .is_some_and(|p| p.faction == Faction::British);
    if !british {
        return out;
    }
    for sq in world.squads.values() {
        if !spotter_ready(sq, player_id) {
            continue;
        }
        let range = if sq.retail_squad.starts_with("air_support_officer") {
            Some(BRITISH_HE_OFFICER_RANGE_M)
        } else if sq.retail_squad.starts_with("sniper_british") || sq.role == SquadRole::Sniper {
            Some(BRITISH_HE_SNIPER_RANGE_M)
        } else if sq
            .installed_upgrades
            .iter()
            .any(|u| u == "tommy_pyrotechnics_supplies")
        {
            Some(BRITISH_HE_SECTION_RANGE_M)
        } else {
            None
        };
        if let Some(range_m) = range {
            out.push(BritishHeSpotter {
                x: sq.x,
                z: sq.z,
                range_m,
                recharge_secs: BRITISH_HE_UNIT_RECHARGE_SECS,
            });
        }
        if is_commander_25_pounder(sq)
            && sq
                .installed_upgrades
                .iter()
                .any(|u| u == "qf_25lb_fire_support_mp")
        {
            out.push(BritishHeSpotter {
                x: sq.x,
                z: sq.z,
                range_m: BRITISH_HE_SUPPORT_RANGE_M,
                recharge_secs: BRITISH_HE_SUPPORT_RECHARGE_SECS,
            });
        }
    }
    for d in &world.field_defenses {
        let assembly = d.owner == player_id
            && !d.destroyed
            && d.hp > 0.0
            && d.build_progress >= 0.999
            && world.retail_placed.get(&d.id).is_some_and(|p| {
                p.ebp == "brit_forward_hq_mp" || p.ebp == "brit_forward_hq_commander_mp"
            });
        if assembly {
            out.push(BritishHeSpotter {
                x: d.x,
                z: d.z,
                range_m: BRITISH_HE_ASSEMBLY_RANGE_M,
                recharge_secs: BRITISH_HE_UNIT_RECHARGE_SECS,
            });
        }
    }
    out
}

/// Recharge of the quickest living British high-explosive spotter anywhere, or `None`
/// when nobody can call the 25-pounders (see [`british_he_spotters`]).
pub fn british_he_caster_recharge(world: &crate::SimWorld, player_id: PlayerId) -> Option<f32> {
    british_he_spotters(world, player_id)
        .iter()
        .map(|s| s.recharge_secs)
        .reduce(f32::min)
}

/// Recharge of the quickest spotter whose marker reaches `(x, z)`, or `None`.
pub fn british_he_spotter_recharge_at(
    world: &crate::SimWorld,
    player_id: PlayerId,
    x: f32,
    z: f32,
) -> Option<f32> {
    british_he_spotters(world, player_id)
        .iter()
        .filter(|s| dist_sq(s.x, s.z, x, z) <= s.range_m * s.range_m)
        .map(|s| s.recharge_secs)
        .reduce(f32::min)
}

/// A commander 25-pounder howitzer (`brit_25_pounder_howitzer_squad_mp`).
pub fn is_commander_25_pounder(sq: &Squad) -> bool {
    sq.retail_squad.contains("25_pounder_howitzer")
}

/// Whether `player_id`'s British command post `kind` is researched, built and whole.
pub fn british_post_standing(
    world: &crate::SimWorld,
    player_id: PlayerId,
    kind: crate::m22::BaseModuleKind,
) -> bool {
    world.has_building_tech(player_id, kind.tech())
        && kind.building().is_some_and(|b| {
            world
                .buildings
                .iter()
                .any(|pb| pb.owner == player_id && pb.kind == b && pb.is_complete() && pb.hp > 0.0)
        })
}

/// The guns that would answer a high-explosive call from `player_id`, with `recharge_secs`
/// as given. `None` when no gun stands.
fn british_he_guns(
    world: &crate::SimWorld,
    player_id: PlayerId,
    recharge_secs: f32,
) -> Option<BritishHeMission> {
    use crate::m22::BaseModuleKind as K;
    let mut gun_shells = 0;
    if british_post_standing(world, player_id, K::BritishPlatoonPost) {
        gun_shells += BRITISH_PLATOON_POST_SALVOS;
    }
    if british_post_standing(world, player_id, K::BritishCompanyPost) {
        gun_shells += BRITISH_COMPANY_POST_SALVOS;
    }
    let howitzers = world
        .squads
        .values()
        .filter(|s| s.owner == player_id && s.models > 0 && is_commander_25_pounder(s))
        .count() as u32;
    gun_shells += howitzers * BRITISH_HE_SALVOS;
    let airburst_shells = if world.has_building_tech(player_id, BuildingTech::BritishAnvilSpec) {
        BRITISH_ANVIL_AIRBURSTS
    } else {
        0
    };
    (gun_shells + airburst_shells > 0).then_some(BritishHeMission {
        recharge_secs,
        gun_shells,
        airburst_shells,
    })
}

/// The high-explosive call `player_id` could make with any living spotter, ignoring
/// where it stands: `None` when no spotter lives or no gun would answer.
pub fn british_he_mission(
    world: &crate::SimWorld,
    player_id: PlayerId,
) -> Option<BritishHeMission> {
    let recharge = british_he_caster_recharge(world, player_id)?;
    british_he_guns(world, player_id, recharge)
}

/// The high-explosive call on `(x, z)`: some living spotter's marker must reach it.
pub fn british_he_mission_at(
    world: &crate::SimWorld,
    player_id: PlayerId,
    x: f32,
    z: f32,
) -> Option<BritishHeMission> {
    let recharge = british_he_spotter_recharge_at(world, player_id, x, z)?;
    british_he_guns(world, player_id, recharge)
}

fn platoon_open(world: &crate::SimWorld, player_id: PlayerId) -> bool {
    world.has_building_tech(player_id, BuildingTech::BritishPlatoonPost)
        || world
            .buildings
            .iter()
            .any(|b| b.owner == player_id && b.kind == BuildingKind::Barracks && b.is_complete())
}

impl crate::SimWorld {
    /// Buy a Universal Carrier package (retail `universal_carrier_*_package_upgrade_mp`):
    /// 60 or 75 munitions, a finished Platoon Command Post (`required_structure
    /// british_building_1_mp`), and neither package fitted or queued (`required_entity_upgrade
    /// is_present false include_queued true`). The 20 s timer then fits the weapon, and on
    /// completion `enable_hold_action switch_on false` turns the troop hold off.
    pub(crate) fn m56_buy_uc_upgrade(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        stem: &str,
    ) -> bool {
        if !is_uc_upgrade_stem(stem) {
            return false;
        }
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.owner != player_id || sq.models == 0 || sq.retreating || !is_universal_carrier(sq) {
            return false;
        }
        if sq.pending_upgrade.is_some() || sq.pending_commander_upgrade.is_some() {
            return false;
        }
        if sq.installed_upgrades.iter().any(|s| is_uc_upgrade_stem(s)) {
            return false;
        }
        if self
            .m23
            .squads
            .get(&squad_id)
            .is_some_and(|s| s.pending_kit_upgrade.is_some())
        {
            return false;
        }
        // BUG-115 (M58): both packages need supplied territory.
        if !platoon_open(self, player_id) || self.upgrade_out_of_supply(sq, stem) {
            return false;
        }
        let cost = if stem == UC_WASP_STEM {
            UC_WASP_COST_MUN
        } else {
            UC_VICKERS_COST_MUN
        };
        let cost = cost
            * self.bulletin_target_mult(player_id, stem, crate::BulletinStat::UpgradeMunitionCost);
        if self
            .players
            .get(player_id as usize)
            .is_none_or(|p| p.resources.munitions < cost)
        {
            self.note_resource_denied(player_id, 0.0, cost, 0.0, 0);
            return false;
        }
        self.players[player_id as usize].resources.munitions -= cost;
        self.m23
            .squads
            .entry(squad_id)
            .or_default()
            .pending_kit_upgrade = Some((stem.to_string(), UC_UPGRADE_SECS, UC_UPGRADE_SECS));
        true
    }

    /// Vickers K and Wasp buttons of a Universal Carrier (empty for every other squad; the
    /// Carrier's squad card lists neither, so they are not shown twice). The other package
    /// reads [`UpgradeLockReason::MutuallyExclusive`] once one is fitted or being fitted.
    pub(crate) fn m56_uc_upgrade_views(&self, sq: &Squad) -> Vec<RetailUpgradeView> {
        if !is_universal_carrier(sq) {
            return Vec::new();
        }
        let pending = self
            .m23
            .squads
            .get(&sq.id)
            .and_then(|s| s.pending_kit_upgrade.clone())
            .filter(|(s, _, _)| is_uc_upgrade_stem(s));
        let other_pending = self
            .m23
            .squads
            .get(&sq.id)
            .is_some_and(|s| s.pending_kit_upgrade.is_some());
        let fitted = sq
            .installed_upgrades
            .iter()
            .find(|s| is_uc_upgrade_stem(s))
            .cloned();
        let tech = platoon_open(self, sq.owner) && !self.upgrade_out_of_supply(sq, UC_VICKERS_STEM);
        let mun = self
            .players
            .get(sq.owner as usize)
            .map(|p| p.resources.munitions)
            .unwrap_or(0.0);
        [UC_VICKERS_STEM, UC_WASP_STEM]
            .into_iter()
            .filter_map(|stem| {
                let spec = uc_upgrade_spec(stem)?;
                let in_progress = pending.as_ref().is_some_and(|(s, _, _)| s == stem);
                let installed = fitted.as_deref() == Some(stem);
                let progress = if installed {
                    1.0
                } else if let Some((_, left, total)) =
                    pending.as_ref().filter(|(s, _, _)| s == stem)
                {
                    (1.0 - left / total.max(1e-3)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let locked_reason = if installed || in_progress {
                    None
                } else if fitted.is_some()
                    || pending.is_some()
                    || other_pending
                    || sq.pending_upgrade.is_some()
                    || sq.pending_commander_upgrade.is_some()
                {
                    Some(UpgradeLockReason::MutuallyExclusive)
                } else if !tech {
                    Some(UpgradeLockReason::Tech)
                } else if mun < spec.cost_mun {
                    Some(UpgradeLockReason::Resources)
                } else {
                    None
                };
                Some(RetailUpgradeView {
                    spec,
                    installed,
                    in_progress,
                    progress,
                    locked_reason,
                })
            })
            .collect()
    }

    /// Stamp every intact map house onto the nav grid as a hard footprint (the rotated
    /// footprint plus [`HOUSE_NAV_MARGIN_M`]). Replaces the previous house mask, so a
    /// destroyed house opens again. Doors are not cut: a garrison order walks to the door
    /// outside the wall and [`eject_squad_from_houses`] lets that squad in. Cheap when
    /// nothing changed: the mask is rebaked only when the set of intact houses differs
    /// from the last bake.
    pub fn bake_house_nav(&mut self) {
        let mut sig: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self.world_buildings.iter().filter(|b| !b.destroyed) {
            let (hw, hd) = b.footprint_half_extents();
            for word in [
                b.id,
                b.x.to_bits(),
                b.z.to_bits(),
                b.footprint_yaw.to_bits(),
                hw.to_bits(),
                hd.to_bits(),
            ] {
                sig = (sig ^ u64::from(word)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        sig ^= self.world_buildings.len() as u64;
        if self.m56_house_nav_sig == Some(sig) && self.nav.house_mask_len() == self.nav.cell_count()
        {
            return;
        }
        let obbs: Vec<(f32, f32, f32, f32, f32)> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .map(|b| {
                let (hw, hd) = b.footprint_half_extents();
                (
                    b.x,
                    b.z,
                    hw + HOUSE_NAV_MARGIN_M,
                    hd + HOUSE_NAV_MARGIN_M,
                    b.footprint_yaw,
                )
            })
            .collect();
        self.nav.set_house_obbs(&obbs);
        self.m56_house_nav_sig = Some(sig);
    }

    /// Nearest dropped slot weapon within `radius` of `(x, z)`, as its id.
    ///
    /// This is a handheld slot item ([`crate::DroppedSlotItem`]), not a decrewed team
    /// weapon. Lane C sends [`crate::SimCommand::PickupSlotItem`] with this id. Recrewing
    /// a team weapon stays [`crate::SimCommand::RecrewWeapon`].
    pub fn dropped_weapon_at(&self, x: f32, z: f32, radius: f32) -> Option<u32> {
        let r2 = radius * radius;
        self.dropped_slot_items
            .iter()
            .filter(|i| i.ttl_ticks > 0 && dist_sq(i.x, i.z, x, z) <= r2)
            .min_by(|a, b| dist_sq(a.x, a.z, x, z).total_cmp(&dist_sq(b.x, b.z, x, z)))
            .map(|i| i.id)
    }

    /// Whether a right click on `target_vehicle_id` should repair instead of doing anything
    /// else (boarding, following, moving). True when some selected squad can repair
    /// ([`Self::can_squad_repair_vehicles`]: engineers, US vehicle crews, repair-kit
    /// Volksgrenadiers, trained conscripts and penals) and the target is a damaged friendly
    /// vehicle, or a damaged friendly building when no squad has that id. A full-health
    /// transport returns false, so boarding wins. Field defenses have no repair command
    /// and always return false. [`Self::engineer_right_click_repair_commands`] gives the
    /// orders to send.
    pub fn engineer_right_click_repair_target(
        &self,
        squad_ids: &[SquadId],
        target_vehicle_id: SquadId,
    ) -> bool {
        !self
            .engineer_right_click_repair_commands(squad_ids, target_vehicle_id)
            .is_empty()
    }

    /// The orders a right-click repair sends: one [`crate::SimCommand::RepairVehicle`] per
    /// selected squad that can repair, for a damaged friendly vehicle; or one
    /// [`crate::SimCommand::ConstructBuilding`] per engineer (`SquadRole::Pioneer`), for a
    /// damaged friendly building. Empty when the click should not repair.
    pub fn engineer_right_click_repair_commands(
        &self,
        squad_ids: &[SquadId],
        target_vehicle_id: SquadId,
    ) -> Vec<crate::SimCommand> {
        let repairers: Vec<&Squad> = squad_ids
            .iter()
            .filter(|&&id| id != target_vehicle_id)
            .filter_map(|id| self.squads.get(id))
            .filter(|s| s.models > 0 && !s.retreating && s.garrisoned_in.is_none())
            .filter(|s| self.can_squad_repair_vehicles(s.id))
            .collect();
        let Some(team) = repairers.first().map(|s| s.team) else {
            return Vec::new();
        };
        if let Some(target) = self.squads.get(&target_vehicle_id) {
            let damaged = target.team == team
                && target.models > 0
                && target.role.is_vehicle()
                && target.total_hp() + 0.5 < target.max_hp();
            if !damaged {
                return Vec::new();
            }
            return repairers
                .iter()
                .filter(|s| s.team == team)
                .map(|s| crate::SimCommand::RepairVehicle {
                    squad_id: s.id,
                    target_squad_id: target_vehicle_id,
                })
                .collect();
        }
        let building = self.buildings.iter().find(|b| {
            b.id == target_vehicle_id && b.team == team && b.hp > 0.0 && b.hp + 0.5 < b.max_hp
        });
        if building.is_none() {
            return Vec::new();
        }
        repairers
            .iter()
            .filter(|s| s.team == team && s.role == SquadRole::Pioneer)
            .map(|s| crate::SimCommand::ConstructBuilding {
                squad_id: s.id,
                building_id: target_vehicle_id,
            })
            .collect()
    }
}

/// The ground a house keeps men on foot off: its footprint and [`HOUSE_NAV_MARGIN_M`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HouseBox {
    pub id: u32,
    pub at: (f32, f32),
    /// Sine and cosine of its yaw.
    turn: (f32, f32),
    pub half: (f32, f32),
}

impl HouseBox {
    pub(crate) fn of(b: &WorldBuilding) -> Self {
        let (hw, hd) = b.footprint_half_extents();
        Self {
            id: b.id,
            at: (b.x, b.z),
            turn: b.footprint_yaw.sin_cos(),
            half: (hw + HOUSE_NAV_MARGIN_M, hd + HOUSE_NAV_MARGIN_M),
        }
    }

    fn local(&self, p: (f32, f32)) -> (f32, f32) {
        let (dx, dz) = (p.0 - self.at.0, p.1 - self.at.1);
        let (s, c) = self.turn;
        (dx * c + dz * s, dz * c - dx * s)
    }

    fn world(&self, p: (f32, f32)) -> (f32, f32) {
        let (s, c) = self.turn;
        (self.at.0 + p.0 * c - p.1 * s, self.at.1 + p.0 * s + p.1 * c)
    }

    pub(crate) fn holds(&self, p: (f32, f32)) -> bool {
        let (x, z) = self.local(p);
        x.abs() <= self.half.0 && z.abs() <= self.half.1
    }

    /// How far (m) `p` is from its walls; negative within them.
    pub(crate) fn gap(&self, p: (f32, f32)) -> f32 {
        let (x, z) = self.local(p);
        let (ox, oz) = (
            x.abs() - self.half.0 + HOUSE_NAV_MARGIN_M,
            z.abs() - self.half.1 + HOUSE_NAV_MARGIN_M,
        );
        if ox.max(oz) <= 0.0 {
            ox.max(oz)
        } else {
            ox.max(0.0).hypot(oz.max(0.0))
        }
    }

    /// The direction from the nearest spot of its walls to `p`, or out through it.
    pub(crate) fn away(&self, p: (f32, f32)) -> (f32, f32) {
        let (x, z) = self.local(p);
        let (ox, oz) = (
            x.abs() - self.half.0 + HOUSE_NAV_MARGIN_M,
            z.abs() - self.half.1 + HOUSE_NAV_MARGIN_M,
        );
        let (dx, dz) = if ox.max(oz) > 0.0 {
            (ox.max(0.0), oz.max(0.0))
        } else if ox > oz {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        };
        let far = dx.hypot(dz).max(1e-6);
        let (dx, dz) = (dx.copysign(x) / far, dz.copysign(z) / far);
        let (s, c) = self.turn;
        (dx * c - dz * s, dx * s + dz * c)
    }

    /// It lies within `reach` metres of `p`, or a little farther.
    pub(crate) fn near(&self, p: (f32, f32), reach: f32) -> bool {
        (self.at.0 - p.0).hypot(self.at.1 - p.1) < reach + self.half.0.hypot(self.half.1)
    }

    /// The straight way `a → b` leads through it.
    pub(crate) fn hit_by(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        crate::pathing::segment_in_box(self.local(a), self.local(b), self.half)
    }

    /// The corners of its walls.
    pub(crate) fn walls(&self) -> [(f32, f32); 4] {
        self.corners(-HOUSE_NAV_MARGIN_M)
    }

    /// The corners of its walls, `out` metres farther out.
    pub(crate) fn walls_out(&self, out: f32) -> [(f32, f32); 4] {
        self.corners(out - HOUSE_NAV_MARGIN_M)
    }

    /// Its corners, `out` metres farther out.
    pub(crate) fn corners(&self, out: f32) -> [(f32, f32); 4] {
        let (x, z) = (self.half.0 + out, self.half.1 + out);
        [(x, z), (x, -z), (-x, -z), (-x, z)].map(|p| self.world(p))
    }

    /// Where the house puts a man who stands at `p`: out by the nearest wall.
    pub(crate) fn outside(&self, p: (f32, f32)) -> (f32, f32) {
        if !self.holds(p) {
            return p;
        }
        let (x, z) = self.local(p);
        let (hx, hz) = (
            self.half.0 + HOUSE_PUSH_EPS_M,
            self.half.1 + HOUSE_PUSH_EPS_M,
        );
        let exits = [(hx - x, 0.0), (-hx - x, 0.0), (0.0, hz - z), (0.0, -hz - z)];
        let far = |e: &(f32, f32)| e.0 * e.0 + e.1 * e.1;
        let by = exits
            .into_iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap_or((0.0, 0.0));
        self.world((x + by.0, z + by.1))
    }
}

/// A house puts a man this far (m) outside the ground it keeps him off.
const HOUSE_PUSH_EPS_M: f32 = 0.05;

/// Push a squad centre and its soldier slots out of every intact house footprint.
/// `skip_house` is the house the squad is walking in to garrison.
pub(crate) fn eject_squad_from_houses(
    sq: &mut Squad,
    houses: &[WorldBuilding],
    skip_house: Option<u32>,
) {
    if sq.garrisoned_in.is_some() || sq.models == 0 {
        return;
    }
    for _ in 0..4 {
        let mut moved = false;
        for b in houses {
            if b.destroyed || skip_house == Some(b.id) {
                continue;
            }
            if push_out_of_house(&mut sq.x, &mut sq.z, b) {
                moved = true;
            }
            let mut clear = |(cx, cz): (f32, f32), slots: &mut [(f32, f32)]| {
                for slot in slots {
                    let mut wx = cx + slot.0;
                    let mut wz = cz + slot.1;
                    if push_out_of_house(&mut wx, &mut wz, b) {
                        *slot = (wx - cx, wz - cz);
                        moved = true;
                    }
                }
            };
            clear((sq.x, sq.z), &mut sq.slot_offsets);
            if let Some(round) = crate::m85_gait::places_lie_round(sq) {
                clear(round, &mut sq.slot_goal_offsets);
            }
        }
        if !moved {
            break;
        }
    }
}

fn push_out_of_house(x: &mut f32, z: &mut f32, b: &WorldBuilding) -> bool {
    let (ground, at) = (HouseBox::of(b), (*x, *z));
    if !ground.holds(at) {
        return false;
    }
    (*x, *z) = ground.outside(at);
    true
}

/// Mortar pit, 17-pounder and Bofors rows the sapper menu already carries.
pub fn british_emplacement_row(
    ebp: &str,
) -> Option<crate::m25_constructions::RetailConstructionRow> {
    offline_retail_constructions()
        .iter()
        .find(|r| r.spec.ebp == ebp)
        .cloned()
}
