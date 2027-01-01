//! Milestone 64: Jaeger Infantry G43s and the Heavy Engineers' Vickers K per soldier
//! (BUG-217, BUG-218). Offline tests run on the built-in tables; the `live_m64_*` tests
//! read the installed `AttribArchive.sga` and return early without it.
use crate::*;
use crate::doctrine::DoctrineUnlock;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::commanders::commander_weapon_packages::*;
use poz2_rgd::{RgdTable, RgdValue};

fn world(db: ArmyStatsDb, army: Faction) -> SimWorld {
    let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        Faction::Soviet
    } else {
        Faction::Wehrmacht
    };
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 6464,
            players: vec![(0, army), (1, foe)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.munitions = 9000.0;
        p.resources.fuel = 9000.0;
        p.popcap_max = 900;
    }
    w
}

fn grant_jaeger(w: &mut SimWorld) {
    let row = DoctrineUnlock::JaegerLightInfantry
        .rows()
        .next()
        .expect("a retail commander grants it");
    w.players[0]
        .doctrine_unlocks
        .insert(row.rgd_path.to_string());
    w.players[0].command_points = w.players[0].command_points.max(2);
}

fn place(w: &mut SimWorld, id: SquadId) {
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z) = (0.0, 0.0);
    sq.target_pos = None;
    sq.waypoints.clear();
}

/// Buy and fit `upgrade`; the munitions paid.
fn buy(w: &mut SimWorld, id: SquadId, upgrade: CommanderSquadUpgrade) -> f32 {
    let offered = w.commander_unlocked_squad_upgrades(0, id);
    assert!(
        offered.contains(&upgrade),
        "{upgrade:?} offered: {offered:?}"
    );
    let mun0 = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquadCommander {
            squad_id: id,
            upgrade,
        }],
    );
    let paid = mun0 - w.players[0].resources.munitions;
    for _ in 0..(SIM_TICK_HZ as usize * 31) {
        w.step();
    }
    assert!(
        w.squads[&id].commander_upgrades.contains(&upgrade),
        "{upgrade:?} fitted"
    );
    paid
}

/// Everything a commander upgrade must leave alone on the squad's own rifle.
fn rifle(sq: &Squad) -> (String, f32, f32, f32, f32, f32) {
    let w = &sq.weapon;
    (
        w.name.clone(),
        w.damage,
        w.acc_near,
        w.acc_mid,
        w.acc_far,
        w.cooldown_secs,
    )
}

fn check_jaeger(w: &mut SimWorld, id: SquadId, p: &RetailJaegerPackage) {
    place(w, id);
    let before = w.squads[&id].clone();
    let paid = buy(w, id, CommanderSquadUpgrade::JaegerG43);
    assert_eq!(paid, p.cost_mun, "{}", p.upgrade_stem);
    let sq = &w.squads[&id];
    assert_eq!(
        rifle(sq),
        rifle(&before),
        "{}: the rifles keep their own numbers",
        p.upgrade_stem
    );
    let g43 = commander_slot_weapon(sq, CommanderSquadUpgrade::JaegerG43).expect("G43 slot weapon");
    assert_eq!(g43.weapon.weapon_stem, p.weapon_stem);
    assert_eq!(g43.carriers, p.carriers, "{}: G43 carriers", p.upgrade_stem);
    assert!(g43.fixed, "no drop_rate: the G43s stay with the squad");
    assert_eq!(g43.weapon.damage, 16.0);
    assert_eq!(
        (
            g43.weapon.range_near,
            g43.weapon.range_mid,
            g43.weapon.range_far
        ),
        (6.0, 18.0, 35.0)
    );
    assert_eq!(
        sq.weapon_slots_used,
        before.weapon_slots_used + p.slots,
        "{}: slots",
        p.upgrade_stem
    );
    let mut recount = sq.clone();
    recount.refresh_weapon_slots();
    assert_eq!(
        recount.weapon_slots_used, sq.weapon_slots_used,
        "a recount keeps the slots"
    );
    assert!((sq.target_size - before.target_size * p.received_accuracy_mult).abs() < 1e-4);
    assert!((sq.vision_radius - before.vision_radius * p.sight_mult).abs() < 1e-3);
}

/// BUG-217: Grenadiers' `light_infantry_package` hands two soldiers the retail
/// `jaeger_g43_rifle_mp` (one slot), received accuracy x0.9, and rules out the LMG 42.
#[test]
fn m64_grenadier_jaeger_package_arms_two_soldiers_with_g43s() {
    let mut w = world(ArmyStatsDb::defaults(), Faction::Wehrmacht);
    grant_jaeger(&mut w);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert_eq!(
        jaeger_package_for(&w.squads[&gren]),
        Some(&JAEGER_GRENADIER_PACKAGE)
    );
    check_jaeger(&mut w, gren, &JAEGER_GRENADIER_PACKAGE);
    let g43 = commander_slot_weapon(&w.squads[&gren], CommanderSquadUpgrade::JaegerG43).unwrap();
    assert!(
        (g43.weapon.acc_near - 0.633).abs() < 1e-3 && (g43.weapon.acc_far - 0.426).abs() < 1e-3
    );
    assert!(
        !w.squad_available_upgrades(gren)
            .contains(&SquadUpgrade::Mg42Lmg),
        "G43s or the LMG 42"
    );
}

/// BUG-217: Panzergrenadiers' package hands three soldiers `jaeger_panzergren_g43_rifle_mp`
/// (two slots, two free asked), sight x1.2, received accuracy untouched.
#[test]
fn m64_panzergrenadier_jaeger_package_arms_three_soldiers() {
    let mut w = world(ArmyStatsDb::defaults(), Faction::Wehrmacht);
    grant_jaeger(&mut w);
    let pg = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    assert_eq!(
        jaeger_package_for(&w.squads[&pg]),
        Some(&JAEGER_PANZERGRENADIER_PACKAGE)
    );
    check_jaeger(&mut w, pg, &JAEGER_PANZERGRENADIER_PACKAGE);
    let g43 = commander_slot_weapon(&w.squads[&pg], CommanderSquadUpgrade::JaegerG43).unwrap();
    assert!((g43.weapon.acc_near - 0.78).abs() < 1e-3 && (g43.weapon.acc_far - 0.61).abs() < 1e-3);
    // Two free slots asked: one carried weapon leaves too few.
    let mut w = world(ArmyStatsDb::defaults(), Faction::Wehrmacht);
    grant_jaeger(&mut w);
    let pg = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    place(&mut w, pg);
    {
        let sq = w.squads.get_mut(&pg).unwrap();
        sq.kit_item_slots = sq.weapon_slots_max.saturating_sub(1);
        sq.refresh_weapon_slots();
    }
    assert!(
        !w.commander_unlocked_squad_upgrades(0, pg)
            .contains(&CommanderSquadUpgrade::JaegerG43)
    );
}

/// BUG-218: Heavy Engineers put the retail Vickers K in one Royal Engineer's hands, add
/// +0.25 armour and double the construction rate; the Lee-Enfields keep their numbers. The
/// Vickers K fills one slot (JD-approved fix of the retail `slot_size` 0).
#[test]
fn m64_heavy_engineers_carry_one_vickers_k_in_one_slot() {
    let mut w = world(ArmyStatsDb::defaults(), Faction::British);
    let sap = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    place(&mut w, sap);
    assert!(
        !w.commander_unlocked_squad_upgrades(0, sap)
            .contains(&CommanderSquadUpgrade::HeavyEngineers)
    );
    w.players[0]
        .building_techs
        .insert(BuildingTech::BritishAnvilSpec);
    let before = w.squads[&sap].clone();
    let rate0 = w.squad_construct_rate(sap);
    assert_eq!(
        buy(&mut w, sap, CommanderSquadUpgrade::HeavyEngineers),
        60.0
    );
    let sq = &w.squads[&sap];
    assert_eq!(
        rifle(sq),
        rifle(&before),
        "the Lee-Enfields keep their own numbers"
    );
    let vk = commander_slot_weapon(sq, CommanderSquadUpgrade::HeavyEngineers).expect("Vickers K");
    assert_eq!(vk.weapon.weapon_stem, HEAVY_ENGINEER_VICKERS_K);
    assert_eq!(vk.carriers, 1);
    assert!(vk.fixed);
    assert_eq!(vk.weapon.damage, 6.0);
    assert_eq!(vk.weapon.range_far, 35.0);
    assert!((sq.armor_front - (before.armor_front + 0.25)).abs() < 1e-5);
    assert!(
        (sq.target_size - before.target_size).abs() < 1e-6,
        "armour, not received accuracy"
    );
    assert!((w.squad_construct_rate(sap) - rate0 * 2.0).abs() < 1e-5);
    assert_eq!(
        sq.weapon_slots_used,
        before.weapon_slots_used + HEAVY_ENGINEER_SLOT_SIZE
    );
    assert_eq!(HEAVY_ENGINEER_RETAIL_SLOT_SIZE, 0);
    assert_eq!(
        HEAVY_ENGINEER_SLOT_SIZE, 1,
        "BUG-218: the JD-approved deviation"
    );

    // With no slot free there is no room for the Vickers K (retail would still sell it).
    let mut w = world(ArmyStatsDb::defaults(), Faction::British);
    w.players[0]
        .building_techs
        .insert(BuildingTech::BritishAnvilSpec);
    let sap = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    place(&mut w, sap);
    {
        let sq = w.squads.get_mut(&sap).unwrap();
        sq.kit_item_slots = sq.weapon_slots_max;
        sq.refresh_weapon_slots();
    }
    assert!(
        !w.commander_unlocked_squad_upgrades(0, sap)
            .contains(&CommanderSquadUpgrade::HeavyEngineers)
    );
}

/// A cancelled fit refunds the price and frees the slots it held.
#[test]
fn m64_cancelled_fit_frees_its_slots() {
    let mut w = world(ArmyStatsDb::defaults(), Faction::Wehrmacht);
    grant_jaeger(&mut w);
    let pg = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    place(&mut w, pg);
    let (used0, mun0) = (
        w.squads[&pg].weapon_slots_used,
        w.players[0].resources.munitions,
    );
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquadCommander {
            squad_id: pg,
            upgrade: CommanderSquadUpgrade::JaegerG43,
        }],
    );
    assert_eq!(
        w.squads[&pg].weapon_slots_used,
        used0 + 2,
        "held from the purchase on"
    );
    w.cancel_squad_upgrade(0, pg);
    assert_eq!(w.squads[&pg].weapon_slots_used, used0);
    assert_eq!(w.players[0].resources.munitions, mun0);
}

// ---- live archive -------------------------------------------------------------------------

fn bag(l: &Live, dir: &str, stem: &str, bag: &str) -> RgdTable {
    let suffix = format!("/{stem}.rgd");
    let path = l
        .vfs
        .iter()
        .find(|e| e.vfs_path.starts_with(dir) && e.vfs_path.ends_with(&suffix))
        .unwrap_or_else(|| panic!("{stem}"))
        .vfs_path
        .clone();
    l.rgd(&path)
        .root
        .get(bag)
        .and_then(RgdValue::as_table)
        .unwrap_or_else(|| panic!("{stem} {bag}"))
        .clone()
}

fn num(t: &RgdTable, p: &[&str]) -> Option<f32> {
    t.get_path(p)
        .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|i| i as f32)))
}

fn strings(t: &RgdTable, action: &str) -> Vec<String> {
    // Repeated `slot_item_add` keys, in file order.
    let Some(actions) = t.get("actions").and_then(RgdValue::as_table) else {
        return Vec::new();
    };
    actions
        .get_all(action)
        .filter_map(|v| {
            v.as_table()?
                .get("slot_item")
                .and_then(RgdValue::as_str)
                .map(str::to_string)
        })
        .collect()
}

fn modifier(t: &RgdTable, name: &str) -> Option<f32> {
    num(
        t,
        &[
            "actions",
            "apply_modifiers_action",
            "modifiers",
            name,
            "value",
        ],
    )
}

/// The M64 rows are exactly what the installed game's upgrade and slot item files say.
#[test]
fn live_m64_jaeger_and_heavy_engineer_rows_match_the_archive() {
    let Some(l) = live() else { return };
    for p in JAEGER_PACKAGES {
        let u = bag(&l, "attrib/upgrade/", p.upgrade_stem, "upgrade_bag");
        assert_eq!(
            num(&u, &["time_cost", "cost", "munition"]),
            Some(p.cost_mun),
            "{}",
            p.upgrade_stem
        );
        assert_eq!(num(&u, &["time_cost", "time_seconds"]), Some(p.secs));
        assert_eq!(
            strings(&u, "slot_item_add"),
            p.slot_items,
            "{}",
            p.upgrade_stem
        );
        assert_eq!(
            num(
                &u,
                &[
                    "requirements",
                    "required_slot_item_size",
                    "required_free_slot_size"
                ]
            )
            .unwrap_or(0.0),
            f32::from(p.free_slots_needed)
        );
        assert_eq!(
            modifier(&u, "received_accuracy_modifier").unwrap_or(1.0),
            p.received_accuracy_mult
        );
        assert_eq!(
            modifier(&u, "sight_radius_modifier").unwrap_or(1.0),
            p.sight_mult
        );
        let mut slots = 0.0;
        for item in p.slot_items {
            let s = bag(&l, "attrib/slot_item/", item, "slot_item_bag");
            assert_eq!(
                s.get_path(&["weapon", "weapon"]).and_then(RgdValue::as_str),
                Some(p.weapon_stem),
                "{item}"
            );
            assert_eq!(
                num(&s, &["drop_rate"]).unwrap_or(0.0),
                0.0,
                "{item} never drops"
            );
            slots += num(&s, &["slot_size"]).unwrap_or(0.0);
        }
        assert_eq!(slots, f32::from(p.slots), "{}", p.upgrade_stem);
        assert_eq!(p.carriers as usize, p.slot_items.len());
        // The squad lists the package.
        let sbps = bag(&l, "attrib/sbps/", p.squad, "squad_upgrade_ext");
        let listed: Vec<&str> = sbps
            .get("upgrades")
            .and_then(RgdValue::as_table)
            .map(|t| t.get_all("upgrade").filter_map(RgdValue::as_str).collect())
            .unwrap_or_default();
        assert!(
            listed.contains(&p.upgrade_stem),
            "{} lists {}: {listed:?}",
            p.squad,
            p.upgrade_stem
        );
    }
    for stem in ["sappers_heavy_squad_mp", "sappers_heavy_squad_recovery_mp"] {
        let u = bag(&l, "attrib/upgrade/", stem, "upgrade_bag");
        assert_eq!(num(&u, &["time_cost", "cost", "munition"]), Some(60.0));
        assert_eq!(num(&u, &["time_cost", "time_seconds"]), Some(30.0));
        assert_eq!(strings(&u, "slot_item_add"), [HEAVY_ENGINEER_SLOT_ITEM]);
        assert_eq!(
            modifier(&u, "armor_modifier"),
            Some(crate::commanders::commander_weapon_packages::HEAVY_ENGINEER_ARMOR_ADD)
        );
        assert_eq!(
            modifier(&u, "construction_rate"),
            Some(crate::HEAVY_ENGINEER_REPAIR_MULT)
        );
        assert_eq!(
            num(
                &u,
                &[
                    "requirements",
                    "required_slot_item_size",
                    "required_free_slot_size"
                ]
            ),
            None
        );
    }
    // The retail bug: the Heavy Engineers' item fills no slot, the weapon rack's item with the
    // very same weapon fills one.
    let heavy = bag(
        &l,
        "attrib/slot_item/",
        HEAVY_ENGINEER_SLOT_ITEM,
        "slot_item_bag",
    );
    let rack = bag(
        &l,
        "attrib/slot_item/",
        "vickers_k_light_machine_gun_mp",
        "slot_item_bag",
    );
    assert_eq!(
        heavy
            .get_path(&["weapon", "weapon"])
            .and_then(RgdValue::as_str),
        Some(HEAVY_ENGINEER_VICKERS_K)
    );
    assert_eq!(
        rack.get_path(&["weapon", "weapon"])
            .and_then(RgdValue::as_str),
        Some(HEAVY_ENGINEER_VICKERS_K)
    );
    assert_eq!(
        num(&heavy, &["slot_size"]).unwrap_or(0.0),
        f32::from(HEAVY_ENGINEER_RETAIL_SLOT_SIZE)
    );
    assert_eq!(
        num(&rack, &["slot_size"]),
        Some(f32::from(HEAVY_ENGINEER_SLOT_SIZE))
    );
    assert_eq!(num(&heavy, &["drop_rate"]).unwrap_or(0.0), 0.0);
}

/// Bought in live worlds, every package hands out the live retail weapon file, to as many
/// soldiers as retail, and the squad's own rifles are untouched.
#[test]
fn live_m64_bought_packages_carry_the_live_weapons() {
    let Some(l) = live() else { return };
    for p in JAEGER_PACKAGES {
        let mut w = world(l.db.clone(), Faction::Wehrmacht);
        grant_jaeger(&mut w);
        let id = w.spawn_blueprint(0, l.blueprint(p.squad)).expect("spawns");
        w.squads.get_mut(&id).unwrap().retail_squad = p.squad.to_string();
        check_jaeger(&mut w, id, &p);
        let live_w = crate::stats::decode_retail_weapon(&l.vfs, p.weapon_stem).unwrap();
        let got = &commander_slot_weapon(&w.squads[&id], CommanderSquadUpgrade::JaegerG43)
            .unwrap()
            .weapon;
        assert_eq!(
            (
                got.damage,
                got.acc_near,
                got.acc_mid,
                got.acc_far,
                got.cooldown_secs,
                got.reload_secs,
                got.mag_size
            ),
            (
                live_w.damage,
                live_w.acc_near,
                live_w.acc_mid,
                live_w.acc_far,
                live_w.cooldown_secs,
                live_w.reload_secs,
                live_w.mag_size
            ),
            "{}",
            p.weapon_stem
        );
        // The kit table the M63 inventory reads agrees on what the package hands out.
        if let Some(spec) =
            l.db.squad_kits
                .get(p.squad)
                .and_then(|k| k.upgrade(p.upgrade_stem))
        {
            assert_eq!(
                (u32::from(spec.weapons_granted), spec.slots_taken),
                (p.carriers, p.slots),
                "{}",
                p.upgrade_stem
            );
            assert_eq!(spec.weapon_stem, p.weapon_stem);
        }
    }
    for stem in ["sapper_squad_mp", "sapper_squad_recovery_mp"] {
        let mut w = world(l.db.clone(), Faction::British);
        w.players[0]
            .building_techs
            .insert(BuildingTech::BritishAnvilSpec);
        let id = w.spawn_blueprint(0, l.blueprint(stem)).expect("spawns");
        w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
        place(&mut w, id);
        let before = w.squads[&id].clone();
        buy(&mut w, id, CommanderSquadUpgrade::HeavyEngineers);
        let sq = &w.squads[&id];
        assert_eq!(rifle(sq), rifle(&before), "{stem}");
        let vk = &commander_slot_weapon(sq, CommanderSquadUpgrade::HeavyEngineers)
            .unwrap()
            .weapon;
        let live_w = crate::stats::decode_retail_weapon(&l.vfs, HEAVY_ENGINEER_VICKERS_K).unwrap();
        assert_eq!(
            serde_json::to_value(vk).unwrap(),
            serde_json::to_value(&live_w).unwrap(),
            "{stem}"
        );
        assert_eq!(
            sq.weapon_slots_used,
            before.weapon_slots_used + 1,
            "{stem}: one slot (BUG-218)"
        );
        assert!(
            (sq.armor_front - before.armor_front - 0.25).abs() < 1e-5,
            "{stem}"
        );
    }
}

/// The Grenadier card's retail kit button for `light_infantry_package` runs the same
/// per-soldier fit as the commander tile, and the button shows its state.
#[test]
fn live_m64_kit_button_runs_the_per_soldier_fit() {
    let Some(l) = live() else { return };
    let mut w = world(l.db.clone(), Faction::Wehrmacht);
    grant_jaeger(&mut w);
    let id = w
        .spawn_blueprint(0, l.blueprint("grenadier_squad_mp"))
        .expect("spawns");
    w.squads.get_mut(&id).unwrap().retail_squad = "grenadier_squad_mp".to_string();
    place(&mut w, id);
    let view = |w: &SimWorld| {
        w.squad_retail_upgrades(id)
            .into_iter()
            .find(|v| v.spec.stem == "light_infantry_package")
            .expect("listed")
    };
    assert_eq!(view(&w).locked_reason, None);
    let mun0 = w.players[0].resources.munitions;
    assert!(w.purchase_squad_kit_upgrade(0, id, "light_infantry_package"));
    assert_eq!(mun0 - w.players[0].resources.munitions, 60.0);
    assert!(view(&w).in_progress);
    assert!(
        !w.purchase_squad_kit_upgrade(0, id, "light_infantry_package"),
        "once"
    );
    for _ in 0..(SIM_TICK_HZ as usize * 31) {
        w.step();
    }
    assert!(view(&w).installed);
    let sq = &w.squads[&id];
    assert!(
        sq.commander_upgrades
            .contains(&CommanderSquadUpgrade::JaegerG43)
    );
    assert_eq!(
        commander_slot_weapon(sq, CommanderSquadUpgrade::JaegerG43).map(|s| s.carriers),
        Some(2)
    );
    assert_eq!(
        sq.slot_weapons
            .iter()
            .filter(|s| s.weapon.weapon_stem == "jaeger_g43_rifle_mp")
            .count(),
        1,
        "one set of G43s"
    );
}
