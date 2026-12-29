//! BUG-680: which weapons a dying soldier leaves on the ground.
use super::abilities::execution_audit_tests::{army_of, range_world, spawn};
use super::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::slot_item_drops::{RETAIL_DROP_RATES, RETAIL_SLOT_SIZES, retail_drop_rate};
use poz2_rgd::{RgdFile, RgdValue};
use std::collections::BTreeMap;

/// Every multiplayer `slot_item` of the archive against the table: its weapon falls at one
/// of the rates its items have, or never.
#[test]
fn live_slot_items_fall_at_their_retail_rate() {
    let Some(l) = live() else { return };
    let mut rates: BTreeMap<String, Vec<f32>> = BTreeMap::new();
    let mut items = 0;
    for e in l.vfs.iter() {
        let path = e.vfs_path.as_str();
        // Items with no `_mp` belong to the campaign, but for the two the armies share.
        if !path.starts_with("attrib/slot_item/") || path.contains("/pm/") {
            continue;
        }
        let stem = path.rsplit('/').next().unwrap_or("");
        if !stem.ends_with("_mp.rgd")
            && !matches!(
                stem,
                "tommy_flamethrower.rgd" | "assault_engineer_flamethrower.rgd"
            )
        {
            continue;
        }
        let file = RgdFile::parse(&l.vfs.read(path).unwrap()).unwrap();
        let bag = |keys: &[&str]| file.root.get_path(keys);
        let Some(weapon) = bag(&["slot_item_bag", "weapon", "weapon"])
            .and_then(RgdValue::as_str)
            .filter(|w| !w.is_empty())
        else {
            continue;
        };
        let rate = bag(&["slot_item_bag", "drop_rate"])
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0);
        items += 1;
        let weapon = weapon.rsplit(['/', '\\']).next().unwrap_or(weapon);
        rates.entry(weapon.to_string()).or_default().push(rate);
    }
    assert!(items > 150, "{items} slot items");
    let mut wrong = Vec::new();
    for (weapon, rates) in &rates {
        let ours = retail_drop_rate(weapon);
        if !rates.iter().any(|r| (r - ours).abs() < 0.005) {
            wrong.push(format!("{weapon}: {ours}, retail {rates:?}"));
        }
        if ours == 0.0 && rates.iter().any(|r| *r > 0.0) {
            wrong.push(format!("{weapon} never falls, retail {rates:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for (stem, _) in RETAIL_DROP_RATES {
        assert!(l.weapons.contains_key(*stem), "{stem} is no weapon file");
    }
}

/// The `slot_size` of every item that can fall, by its gun, for each gun that can lie on the
/// ground.
fn retail_slot_sizes(l: &Live) -> BTreeMap<&'static str, u8> {
    let mut sizes: BTreeMap<&'static str, u8> = BTreeMap::new();
    for e in l.vfs.iter().filter(|e| e.vfs_path.starts_with("attrib/slot_item/")) {
        let file = RgdFile::parse(&l.vfs.read(&e.vfs_path).unwrap()).unwrap();
        let bag = |keys: &[&str]| file.root.get_path(&[&["slot_item_bag"], keys].concat());
        let Some(gun) = bag(&["weapon", "weapon"]).and_then(RgdValue::as_str) else { continue };
        let gun = gun.rsplit(['/', '\\']).next().unwrap_or(gun);
        let Some(&(stem, _)) = RETAIL_DROP_RATES.iter().find(|(s, _)| *s == gun) else { continue };
        let number = |key: &str| bag(&[key]).and_then(RgdValue::as_f32).unwrap_or(0.0);
        if number("drop_rate") > 0.0 {
            let size = number("slot_size");
            assert_eq!(size, size.trunc(), "{}", e.vfs_path);
            let known = *sizes.entry(stem).or_insert(size as u8);
            assert_eq!(known, size as u8, "{}: two sizes for one gun", e.vfs_path);
        }
    }
    sizes
}

/// Prints [`RETAIL_SLOT_SIZES`].
#[test]
#[ignore = "generator: prints the table of slot sizes"]
fn print_retail_slot_sizes() {
    for (stem, size) in retail_slot_sizes(&live().expect("the installed game")) {
        println!("    ({stem:?}, {size}),");
    }
}

#[test]
fn live_every_gun_on_the_ground_fills_its_retail_slots() {
    let Some(l) = live() else { return };
    let table: BTreeMap<&str, u8> = RETAIL_SLOT_SIZES.iter().copied().collect();
    assert_eq!(table, retail_slot_sizes(&l));
    assert_eq!(table.len(), RETAIL_DROP_RATES.len(), "every gun that falls has a size");
}

#[test]
fn squad_weapons_that_belong_to_the_soldier_never_fall() {
    for stem in RETAIL_DROP_RATES.iter().map(|(s, _)| *s) {
        for kept in [
            "stg44", "stg_44", "thompson", "ppsh", "g43", "fg42", "svt", "mine", "medkit",
        ] {
            assert!(!stem.contains(kept), "{stem}");
        }
    }
}

/// What a squad is given before it dies.
#[derive(Debug, Clone, Copy)]
enum Handed {
    Package(SquadUpgrade),
    Weapon(&'static str),
}

/// Kill the soldiers of a squad one by one, `n` times over: how many weapons lay on the
/// ground, and how many the squads carried.
fn left_behind(l: &Live, stem: &str, weapon: Option<Handed>, n: u64) -> (usize, usize) {
    let (mut fell, mut carried) = (0, 0);
    for seed in 0..n {
        let mut w = range_world(&l.db, army_of(&l.db, stem), seed);
        // The rolls go by tick and squad, not by seed.
        w.tick += seed * 37;
        let id = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        let sq = w.squads.get_mut(&id).unwrap();
        match weapon {
            Some(Handed::Package(up)) => {
                crate::equip_slot_weapon(sq, up);
            }
            Some(Handed::Weapon(gun)) => {
                crate::slot_item_drops::equip_dropped_stem(sq, gun);
                assert!(!sq.slot_weapons.is_empty(), "{gun}");
            }
            None => {}
        }
        carried += sq
            .slot_weapons
            .iter()
            .map(|s| s.carriers as usize)
            .sum::<usize>();
        w.step();
        for _ in 0..12 {
            let Some(sq) = w.squads.get_mut(&id) else {
                break;
            };
            sq.model_hps.pop();
            sq.models = sq.model_hps.len() as u32;
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
            if sq.models == 0 {
                w.cleanup_dead_squads(vec![id]);
            }
            w.step();
        }
        fell += w.dropped_slot_items.len();
    }
    (fell, carried)
}

/// JD saw StG 44s lying about. A squad whose automatic rifles are its own leaves none.
#[test]
fn assault_rifles_and_submachine_guns_die_with_their_squad() {
    let Some(l) = live() else { return };
    for stem in [
        "panzer_grenadier_squad_mp",
        "obersoldaten_squad_mp",
        "volksgrenadier_squad_mp",
        "shock_troops_mp",
        "conscript_squad_mp",
        "assault_engineer_squad_mp",
        "penal_battalion_mp",
    ] {
        if l.db.squad_kits.contains_key(stem) && l.try_blueprint(stem).is_some() {
            assert_eq!(left_behind(&l, stem, None, 12).0, 0, "{stem}");
        }
    }
    for (stem, up) in [
        (
            "volksgrenadier_squad_mp",
            Handed::Package(SquadUpgrade::Stg44),
        ),
        (
            "conscript_squad_mp",
            Handed::Weapon("conscript_ppsh-41_sub_machine_gun_mp"),
        ),
        ("grenadier_squad_mp", Handed::Weapon("jaeger_g43_rifle_mp")),
    ] {
        assert_eq!(left_behind(&l, stem, Some(up), 12).0, 0, "{stem} {up:?}");
    }
}

/// Issue #128: a flamethrower off the ground used to arm the whole squad with one made-up
/// weapon in place of its own guns.
#[test]
fn a_picked_up_flamethrower_leaves_the_rifles_alone() {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 128,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, id, 0.0, 0.0);
    let (gun, damage) = {
        let sq = &w.squads[&id];
        (sq.weapon.name.clone(), sq.weapon.damage)
    };
    let used = w.squads[&id].weapon_slots_used;
    // The enemy Pioneers' own flamethrower, not the finder's army's.
    let stem = "pioneer_flamethrower_mp";
    w.drop_weapon_stem(stem, 2.0, 0.0);
    let item = w.dropped_slot_items[0].id;
    w.apply_commands(
        0,
        &[SimCommand::PickupSlotItem {
            squad_id: id,
            item_id: item,
        }],
    );
    for _ in 0..(5 * SIM_TICK_HZ) {
        w.step();
    }
    let sq = &w.squads[&id];
    assert!(sq.has_flamethrower, "picked up");
    assert_eq!((sq.weapon.name.clone(), sq.weapon.damage), (gun.clone(), damage));
    let carried: Vec<_> = sq
        .slot_weapons
        .iter()
        .map(|s| (s.weapon.weapon_stem.as_str(), s.carriers))
        .collect();
    assert_eq!(carried, [(stem, 1)]);
    assert_eq!(sq.weapon_slots_used, used + 1, "it fills one slot");
    let retail = crate::stats::retail_slot_weapon(stem).unwrap();
    let mine = &sq.slot_weapons[0].weapon;
    assert_eq!(
        (mine.damage, mine.aoe_radius, mine.range_far),
        (retail.damage, retail.aoe_radius, retail.range_far)
    );
    assert_eq!(
        crate::combat::flamethrowers::flame_closing_range(sq),
        Some(retail.range_far)
    );
    // Lost again, the squad is what it was; and one flamethrower lies there, not two.
    assert!(sq.unslotted_droppable_weapons().is_empty());
    let sq = w.squads.get_mut(&id).unwrap();
    crate::unequip_slot_weapon(sq, SquadUpgrade::Flamethrower);
    assert!(!sq.has_flamethrower && sq.slot_weapons.is_empty());
    assert_eq!((sq.weapon.name.clone(), sq.weapon.damage), (gun, damage));
    assert_eq!(sq.weapon_slots_used, used);
}

/// And its flame burns the men around the one it is aimed at, as every portable one does.
#[test]
fn a_carried_flamethrower_splashes() {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 128,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, id, 0.0, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    crate::combat::flamethrowers::carry_flamethrower(sq, "flamethrower_roks3_mp");
    // The flamethrower alone.
    sq.weapon.damage = 0.0;
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, foe, 0.0, 12.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let mut most = 0;
    for _ in 0..(12 * SIM_TICK_HZ) {
        // Shoulder to shoulder: the squad's own spacing is wider than the splash.
        let Some(f) = w.squads.get_mut(&foe) else { break };
        for (i, o) in f.slot_offsets.iter_mut().enumerate() {
            *o = (i as f32 * 0.8 - 1.6, 0.0);
        }
        let was = f.model_hps.clone();
        w.step();
        let Some(f) = w.squads.get(&foe) else { break };
        let burnt = f.model_hps.iter().zip(&was).filter(|(now, was)| now < was);
        most = most.max(burnt.count());
    }
    assert!(most >= 2, "{most} men burnt at once");
}

/// The flamethrower order for a squad without a retail card fits the retail weapon too.
#[test]
fn the_legacy_flamethrower_order_hands_out_the_retail_weapon() {
    for (army, stem) in [
        (Faction::Soviet, "flamethrower_roks3_mp"),
        (Faction::Wehrmacht, "pioneer_flamethrower_mp"),
    ] {
        let mut w = SimWorld::from_map_with_setup(
            gameplay_tests::test_map(false),
            ArmyStatsDb::defaults(),
            &MatchSetup {
                seed: 128,
                players: vec![(0, army), (1, Faction::UsForces)],
            },
        );
        let id = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        let gun = sq.weapon.name.clone();
        sq.pending_upgrade = Some(SquadUpgrade::Flamethrower);
        sq.upgrade_remaining_secs = SIM_DT;
        w.step();
        let sq = &w.squads[&id];
        assert!(sq.has_flamethrower);
        assert_eq!(sq.weapon.name, gun, "the others keep their guns");
        assert_eq!(sq.slot_weapons.len(), 1);
        let retail = crate::stats::retail_slot_weapon(stem).unwrap();
        let mine = &sq.slot_weapons[0];
        assert_eq!((mine.weapon.weapon_stem.as_str(), mine.carriers), (stem, 1));
        assert_eq!(
            (mine.weapon.damage, mine.weapon.aoe_radius, mine.weapon.range_far),
            (retail.damage, retail.aoe_radius, retail.range_far)
        );
    }
}

/// Issue #128 asked for it: every satchel on a squad card is thrown as far as its own retail
/// ability says, and so is the offline one.
#[test]
fn live_satchels_are_thrown_as_far_as_retail() {
    let Some(l) = live() else { return };
    let mut range = BTreeMap::new();
    for e in l.vfs.iter() {
        let path = e.vfs_path.as_str();
        let stem = path.rsplit('/').next().unwrap_or("");
        if path.starts_with("attrib/abilities/") && stem.contains("satchel") {
            let root = l.rgd(path).root;
            if let Some(r) = root.get_path(&["ability_bag", "range"]).and_then(RgdValue::as_f32) {
                range.insert(stem.trim_end_matches(".rgd").to_string(), r);
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for kit in l.db.squad_kits.values() {
        for a in kit.abilities.iter().filter(|a| a.stem.contains("satchel")) {
            assert_eq!(a.range_max, range[&a.stem], "{} {}", kit.sbps, a.stem);
            seen.insert(a.stem.clone());
        }
    }
    for stem in [
        "satchel_charge_throw_ability_mp",
        "satchel_charge_throw_ability_homing_mp",
        "pioneer_satchel_charge_throw_ability_mp",
        "cavalry_at_satchel_charge_homing_mp",
        "urban_assault_satchel_charge_throw_ability_mp",
    ] {
        assert!(seen.contains(stem), "{stem} is on no card: {seen:?}");
    }
    assert_eq!(SATCHEL_THROW_RANGE, range["satchel_charge_throw_ability_mp"]);
    assert_ne!(
        range["urban_assault_satchel_charge_throw_ability_mp"], SATCHEL_THROW_RANGE,
        "the urban one flies farther"
    );
}

#[test]
fn a_bar_or_a_panzerschreck_falls_now_and_then() {
    let Some(l) = live() else { return };
    for (stem, up) in [
        ("riflemen_squad_mp", SquadUpgrade::Bar),
        ("panzer_grenadier_squad_mp", SquadUpgrade::Panzerschreck),
        ("tommy_squad_mp", SquadUpgrade::Bren),
        ("grenadier_squad_mp", SquadUpgrade::Mg42Lmg),
    ] {
        let (fell, carried) = left_behind(&l, stem, Some(Handed::Package(up)), 40);
        let share = fell as f32 / carried as f32;
        assert!(
            (0.1..0.8).contains(&share),
            "{stem} {up:?}: {fell} of {carried}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Issue #109: weapon slots
// ---------------------------------------------------------------------------------------

fn slot_world(army: Faction, tick: u64) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 109,
            players: vec![(0, army), (1, Faction::Soviet)],
        },
    );
    w.tick += tick;
    w.players[0].resources.munitions = 1000.0;
    w
}

/// The Volksgrenadiers' package is two one-slot items with a retail `drop_rate` of 0: it
/// fills both slots, for as long as the squad lives, and leaves nothing behind.
#[test]
fn volks_stg44_package_fills_both_slots_and_never_falls() {
    for seed in 0..24 {
        let mut w = slot_world(Faction::Okw, seed * 37);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        gameplay_tests::place(&mut w, id, 0.0, 0.0);
        w.apply_commands(
            0,
            &[SimCommand::UpgradeSquad {
                squad_id: id,
                upgrade: SquadUpgrade::Stg44,
            }],
        );
        for _ in 0..(50 * SIM_TICK_HZ) {
            w.step();
        }
        let sq = &w.squads[&id];
        assert!(sq.has_upgrade(SquadUpgrade::Stg44));
        assert_eq!((sq.weapon_slots_used, sq.weapon_slots_max), (2, 2));
        assert_eq!(sq.slot_weapons.iter().map(|s| s.carriers).sum::<u32>(), 2);
        for left in (0..sq.models as usize).rev() {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.model_hps.truncate(left);
            sq.models = left as u32;
            if left == 0 {
                w.cleanup_dead_squads(vec![id]);
            }
            w.step();
            if let Some(sq) = w.squads.get(&id) {
                assert_eq!(sq.weapon_slots_used, 2, "{left} men left");
            }
        }
        assert!(w.dropped_slot_items.is_empty(), "seed {seed}");
    }
}

/// `required_free_slot_size` 2: with one slot filled the package is not for sale.
#[test]
fn a_two_slot_package_needs_two_free_slots() {
    for (army, role, stem, up) in [
        (Faction::Okw, SquadRole::LineInfantry, "volksgrenadier_squad_mp", SquadUpgrade::Stg44),
        (Faction::Soviet, SquadRole::EliteInfantry, "penal_battalion_mp", SquadUpgrade::Ptrs),
        (Faction::Soviet, SquadRole::EliteInfantry, "guards_troops_mp", SquadUpgrade::Dp28),
    ] {
        let mut w = slot_world(army, 0);
        let id = w.spawn_squad(0, role).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = stem.to_string();
        if stem.contains("guard") {
            sq.display_name = "Guards Rifle Infantry".to_string();
        }
        assert!(w.squad_available_upgrades(id).contains(&up), "{up:?}");
        w.squads.get_mut(&id).unwrap().weapon_slots_used = 1;
        assert!(!w.squad_available_upgrades(id).contains(&up), "{up:?} with one slot free");
    }
}

/// What a package asks for is what it holds once fitted.
#[test]
fn a_fitted_package_fills_the_slots_it_asks_for() {
    for up in [
        SquadUpgrade::Ptrs,
        SquadUpgrade::Dp28,
        SquadUpgrade::Mg42Lmg,
        SquadUpgrade::Panzerschreck,
        SquadUpgrade::Bar,
        SquadUpgrade::Bazooka,
        SquadUpgrade::Stg44,
        SquadUpgrade::Bren,
        SquadUpgrade::Piat,
    ] {
        let mut w = slot_world(Faction::Wehrmacht, 0);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        sq.squad_upgrades.push(up);
        crate::apply_special_weapon_upgrade(sq, up);
        sq.refresh_weapon_slots();
        assert_eq!(sq.weapon_slots_used, up.weapon_slots(), "{up:?}");
    }
}

/// The Conscripts' PTRS package (`conscript_ptrs_package`) holds one slot for its three
/// rifles; it used to hold none, so a picked-up machine gun joined them.
#[test]
fn the_conscript_ptrs_package_holds_its_slot() {
    use crate::combat::weapon_pickups::can_pick_up_slot_item as can;
    let mut w = slot_world(Faction::Soviet, 0);
    let row = DoctrineUnlock::ConscriptPtrs.rows().next().expect("a commander grants it");
    w.players[0].doctrine_unlocks.insert(row.rgd_path.to_string());
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, id, 0.0, 0.0);
    w.squads.get_mut(&id).unwrap().weapon_slots_max = 1;
    assert_eq!(w.squads[&id].weapon_slots_used, 0);
    assert!(can(&w.squads[&id], SquadUpgrade::Mg42Lmg), "before they buy it");
    let up = CommanderSquadUpgrade::ConscriptPtrs;
    w.apply_commands(0, &[SimCommand::UpgradeSquadCommander { squad_id: id, upgrade: up }]);
    assert_eq!(w.squads[&id].weapon_slots_used, up.weapon_slots(), "held while it is fitted");
    assert!(!can(&w.squads[&id], SquadUpgrade::Mg42Lmg), "while it is fitted");
    for _ in 0..(up.install_secs() as u32 + 2) * SIM_TICK_HZ {
        w.step();
    }
    let sq = &w.squads[&id];
    assert!(sq.commander_upgrades.contains(&up));
    assert_eq!(guns(sq).iter().map(|g| g.1).sum::<u32>(), 3, "{:?}", guns(sq));
    assert_eq!(sq.weapon_slots_used, up.weapon_slots());
    assert!(!can(sq, SquadUpgrade::Mg42Lmg), "no slot is left for a machine gun");
}

/// `sapper_vickers_k_light_machine_gun_mp` has no `drop_rate`, whatever the same gun from the
/// rack does: a wiped Heavy Engineer squad leaves none.
#[test]
fn a_weapon_that_never_leaves_its_squad_is_not_left_by_the_last_man() {
    let mut fell = [0, 0];
    for (i, fixed) in [(0, true), (1, false)] {
        for seed in 0..40 {
            let mut w = slot_world(Faction::British, seed * 37);
            let id = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
            let sq = w.squads.get_mut(&id).unwrap();
            crate::push_slot_weapon(sq, "infantry_vickers_k_machine_gun_mp", 1, None, None);
            sq.slot_weapons.last_mut().unwrap().fixed = fixed;
            let sq = w.squads[&id].clone();
            w.drop_weapons_of_wiped_squad(&sq);
            fell[i] += w.dropped_slot_items.len();
        }
    }
    assert_eq!(fell[0], 0);
    assert!(fell[1] > 0, "the rack's gun falls now and then");
}

// ---------------------------------------------------------------------------------------
// Who picks a weapon up
// ---------------------------------------------------------------------------------------

fn men(sq: &mut Squad, left: u32) {
    let hp = sq.hp_per_model;
    sq.model_hps.resize(left as usize, hp);
    sq.models = left;
}

fn guns(sq: &Squad) -> Vec<(String, u32)> {
    let all = sq.slot_weapons.iter();
    all.map(|s| (s.weapon.weapon_stem.clone(), s.carriers)).collect()
}

/// Lays `n` of the gun `stem` beside squad `id`, one after another, and orders it to take each.
/// How many it took.
fn pick_up(w: &mut SimWorld, id: SquadId, stem: &str, n: usize) -> usize {
    (0..n)
        .filter(|_| {
            w.dropped_slot_items.clear();
            w.drop_weapon_stem(stem, 0.5, 0.0);
            let item_id = w.dropped_slot_items[0].id;
            w.apply_commands(0, &[SimCommand::PickupSlotItem { squad_id: id, item_id }]);
            for _ in 0..SIM_TICK_HZ {
                w.step();
            }
            w.dropped_slot_items.is_empty()
        })
        .count()
}

/// A gun off the ground fills as many slots as its retail item, whoever dropped it. The guns
/// the sim's own packages hand out counted as one slot however many the squad held, so a squad
/// took one for every man.
#[test]
fn a_squad_takes_no_more_guns_than_it_has_slots() {
    for (stem, slots, taken, used) in [
        ("grenadier_mg42lmg_mp", 2, 2, 2),
        ("obersoldaten_mg34_lmg_moving_no_prone_mp", 2, 2, 2),
        ("guard_troop_ptrs_41_mp", 4, 4, 4),
        ("guard_troop_dp-28_light_machine_gun_mp", 4, 4, 4),
        ("riflemen_bar_30_06_light_machine_gun_mp", 2, 2, 2),
        ("panzerschreck_atw_mp", 2, 2, 2),
        // Two slots a gun.
        ("panzerschreck_54_atw_mp", 2, 1, 2),
        ("panzerschreck_54_atw_mp", 1, 0, 0),
        ("panzerbusche_39_mp", 3, 1, 2),
        ("panzerbusche_39_mp", 1, 0, 0),
    ] {
        let mut w = slot_world(Faction::Soviet, 0);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        gameplay_tests::place(&mut w, id, 0.0, 0.0);
        w.squads.get_mut(&id).unwrap().weapon_slots_max = slots;
        assert_eq!(pick_up(&mut w, id, stem, 5), taken, "{stem} into {slots} slots");
        let sq = &w.squads[&id];
        assert_eq!(sq.weapon_slots_used, used, "{stem} in {slots} slots");
        let carried: u32 = guns(sq).iter().map(|g| g.1).sum();
        assert_eq!(carried, taken as u32, "{stem}: {:?}", guns(sq));
    }
}

/// And gives back as many when it is lost: one of two machine guns gone, one slot is free.
#[test]
fn a_lost_gun_frees_its_own_slots_and_no_more() {
    for stem in [
        "grenadier_mg42lmg_mp",
        "obersoldaten_mg34_lmg_moving_no_prone_mp",
        "guard_troop_ptrs_41_mp",
    ] {
        let mut lost = 0;
        for seed in 0..12 {
            let mut w = slot_world(Faction::Soviet, seed * 37);
            let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            gameplay_tests::place(&mut w, id, 0.0, 0.0);
            w.squads.get_mut(&id).unwrap().weapon_slots_max = 2;
            assert_eq!(pick_up(&mut w, id, stem, 2), 2, "{stem}");
            // Two men, two guns; and then one of each.
            men(w.squads.get_mut(&id).unwrap(), 2);
            w.step();
            men(w.squads.get_mut(&id).unwrap(), 1);
            w.step();
            let sq = &w.squads[&id];
            let carried: u32 = guns(sq).iter().map(|g| g.1).sum();
            assert_eq!(u32::from(sq.weapon_slots_used), carried, "{stem}, seed {seed}");
            lost += 2 - carried;
        }
        assert!(lost > 0, "{stem}: some squad lost a gun");
    }
}

/// Three G43s that take no slot used to fill the hands of the last three men. One of them
/// lays his down for the machine gun, and three men fire three guns.
#[test]
fn the_jaeger_command_squad_picks_up_with_three_men_left() {
    let mut w = slot_world(Faction::Wehrmacht, 0);
    let id = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    gameplay_tests::place(&mut w, id, 0.0, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = "jaeger_officer_squad_mp".to_string();
    sq.slot_weapons.clear();
    SimWorld::outfit_jaeger_command_squad(sq);
    sq.weapon_slots_max = 1;
    men(sq, 3);
    sq.slot_weapon_models_seen = 3;
    let g43 = squads::jaeger_command_squad::JAEGER_G43_WEAPON.to_string();
    let lmg = retail_slot_loadout(SquadUpgrade::Mg42Lmg).unwrap().0.to_string();
    assert_eq!(guns(sq), [(g43.clone(), 3)]);
    let item = w.drop_slot_item(SquadUpgrade::Mg42Lmg, 0.5, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::PickupSlotItem {
            squad_id: id,
            item_id: item,
        }],
    );
    for _ in 0..SIM_TICK_HZ {
        w.step();
    }
    assert!(w.dropped_slot_items.is_empty(), "taken");
    assert_eq!(guns(&w.squads[&id]), [(g43.clone(), 2), (lmg.clone(), 1)]);
    // The next man to fall leaves one of each.
    men(w.squads.get_mut(&id).unwrap(), 2);
    w.step();
    assert_eq!(guns(&w.squads[&id]), [(g43.clone(), 1), (lmg.clone(), 1)]);
    // Not one G43 is lost (`drop_rate` 0): the men who join take them up.
    let armed = |w: &SimWorld| {
        let mut all = guns(&w.squads[&id]);
        all.sort();
        all
    };
    men(w.squads.get_mut(&id).unwrap(), 1);
    w.step();
    assert_eq!(armed(&w), [(lmg.clone(), 1)], "the last man has the machine gun");
    for (left, g43s) in [(2, 1), (3, 2), (4, 3), (5, 3)] {
        men(w.squads.get_mut(&id).unwrap(), left);
        w.step();
        assert_eq!(armed(&w), [(lmg.clone(), 1), (g43.clone(), g43s)], "{left} men");
    }
}

/// `squad_item_slot_ext.num_slots` 0, or every slot filled, whoever's button filled it.
#[test]
fn a_squad_without_slots_picks_up_nothing() {
    use crate::combat::weapon_pickups::can_pick_up_slot_item as can;
    let mut w = slot_world(Faction::Wehrmacht, 0);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.weapon_slots_max = 1;
    for up in [SquadUpgrade::Bren, SquadUpgrade::Flamethrower] {
        sq.weapon_slots_used = 0;
        assert!(can(sq, up));
        // A bought package that is still being fitted holds its slot.
        sq.weapon_slots_used = 1;
        assert!(!can(sq, up), "{up:?}: slot filled");
        sq.weapon_slots_used = 0;
        sq.weapon_slots_max = 0;
        assert!(!can(sq, up), "{up:?}: no slots");
        sq.weapon_slots_max = 1;
    }
}

/// The recon squads share the snipers' role but have two retail slots each.
#[test]
fn live_pathfinders_and_jaeger_light_infantry_pick_up_weapons_and_snipers_do_not() {
    let Some(l) = live() else { return };
    let index = l.vfs.iter().map(|e| e.vfs_path.as_str());
    let files: BTreeMap<&str, &str> = index
        .filter(|p| p.starts_with("attrib/sbps/"))
        .filter_map(|p| Some((p.rsplit('/').next()?.strip_suffix(".rgd")?, p)))
        .collect();
    let (mut takers, mut refusers) = (0, 0);
    for stem in [
        "pathfinder_squad_mp",
        "jaeger_light_infantry_recon_squad_mp",
        "sniper_team_mp",
        "sniper_squad_mp",
        "sniper_british_squad_mp",
    ] {
        let root = RgdFile::parse(&l.vfs.read(files[stem]).unwrap()).unwrap().root;
        let slots = root
            .get_path(&["squad_item_slot_ext", "num_slots"])
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0);
        let mut w = range_world(&l.db, army_of(&l.db, stem), 1);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        let sq = &w.squads[&id];
        assert_eq!(sq.role, SquadRole::Sniper, "{stem}");
        let free = slots > f32::from(sq.weapon_slots_used);
        let takes = crate::combat::weapon_pickups::can_pick_up_slot_item(sq, SquadUpgrade::Bren);
        assert_eq!(takes, free, "{stem}: {slots} slots");
        if takes { takers += 1 } else { refusers += 1 }
    }
    assert_eq!((takers, refusers), (2, 3));
}
