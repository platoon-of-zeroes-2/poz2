//! BUG-288: structures against live armor, hit points and weapon penetration.
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::vehicles::bulletins_and_crush_tests::{clear_field, field, world};
use crate::combat::structure_armor::{
    building_stats, defense_received_damage, defense_stats, StructureTarget,
};
use poz2_rgd::{RgdTable, RgdValue};

/// Product (`mult`) or sum of every modifier named `name` under `t`.
fn modifiers(t: &RgdTable, name: &str, out: &mut Vec<f32>) {
    if t.entries
        .iter()
        .any(|e| e.value.as_str().is_some_and(|s| s.contains(name)))
        && let Some(v) = t.get("value").and_then(RgdValue::as_f32)
    {
        out.push(v);
    }
    for e in &t.entries {
        if let Some(c) = e.value.as_table() {
            modifiers(c, name, out);
        }
    }
}

/// `(unfinished armor, finished armor, target size, unfinished damage, finished damage, types)`.
fn archive(l: &Live, stem: &str) -> (f32, f32, f32, f32, f32, Vec<String>) {
    let root = l
        .rgd(
            l.ebps
                .get(stem)
                .unwrap_or_else(|| panic!("{stem}: no blueprint")),
        )
        .root;
    let sum = |path: &str, name: &str| {
        let mut v = Vec::new();
        if let Some(t) = root.get(path).and_then(RgdValue::as_table) {
            modifiers(t, name, &mut v);
        }
        v
    };
    let f = |p: &[&str]| root.get_path(p).and_then(RgdValue::as_f32).unwrap_or(0.0);
    let armor = f(&["health_ext", "armor"]);
    let bonus: f32 = sum("construction_ext", "armor_modifier").iter().sum();
    let placed: f32 = sum("action_apply_ext", "received_damage_modifier")
        .iter()
        .product();
    let done: f32 = sum("construction_ext", "received_damage_modifier")
        .iter()
        .product();
    let mut types = Vec::new();
    if let Some(t) = root.get("type_ext").and_then(RgdValue::as_table) {
        fn strings(t: &RgdTable, out: &mut Vec<String>) {
            for e in &t.entries {
                if let Some(s) = e.value.as_str() {
                    out.push(s.to_ascii_lowercase());
                }
                if let Some(c) = e.value.as_table() {
                    strings(c, out);
                }
            }
        }
        strings(t, &mut types);
    }
    (
        armor,
        armor + bonus,
        f(&["combat_ext", "target_size"]).max(f(&["health_ext", "target_size"])),
        placed,
        placed * done,
        types,
    )
}

#[test]
fn live_bug288_structure_armor_size_and_received_damage_match_the_archive() {
    let Some(l) = live() else { return };
    use BuildingKind as B;
    use Faction as F;
    let mut bad = Vec::new();
    for (faction, kind, stem) in [
        (F::Wehrmacht, B::Hq, "german_hq_mp"),
        (F::Soviet, B::Hq, "hq_mp"),
        (F::Okw, B::Hq, "west_german_hq_mp"),
        (F::British, B::Hq, "british_hq_truck_mp"),
        (F::UsForces, B::Hq, "rifle_command_mp"),
        (F::Wehrmacht, B::Barracks, "bereich_festung_mp"),
        (F::Wehrmacht, B::SupportDepot, "dolch_aktionen_mp"),
        (F::Wehrmacht, B::MotorPool, "hintere_panzerwerk_mp"),
        (F::Wehrmacht, B::TankDepot, "schweres_kriegswerk_mp"),
        (F::Soviet, B::Barracks, "barracks_mp"),
        (F::Soviet, B::SupportDepot, "weapon_support_center_mp"),
        (F::Soviet, B::MotorPool, "motorpool_mp"),
        (F::Soviet, B::TankDepot, "tank_depot_mp"),
        (F::Okw, B::Barracks, "heavy_armor_support_mp"),
        (F::Okw, B::SupportDepot, "light_armor_support_mp"),
        (F::Okw, B::MotorPool, "infantry_support_mp"),
        (F::British, B::Barracks, "british_building_1_mp"),
        (F::British, B::MotorPool, "british_building_2_mp"),
        (F::UsForces, B::Barracks, "armored_rifle_command_mp"),
        (F::UsForces, B::SupportDepot, "company_weapons_pool_mp"),
        (F::UsForces, B::MotorPool, "armor_command_mp"),
        (
            F::Wehrmacht,
            B::BaseBunker,
            "axis_bunker_starting_position_mp",
        ),
        (
            F::British,
            B::BaseBunker,
            "british_bunker_starting_position_mp",
        ),
        (F::UsForces, B::BaseBunker, "aef_mg_nest_perimeter_mp"),
        (F::Soviet, B::BaseBunker, "machine_gun_nest_mp"),
        (F::Okw, B::BaseBunker, "flak_emplacement_base"),
    ] {
        let (raw, done, size, placed_dmg, done_dmg, types) = archive(&l, stem);
        let (armor, target_size, received, ours) = building_stats(faction, kind, true);
        if (armor, target_size, received) != (done, size, done_dmg) {
            bad.push(format!("{stem}: finished {armor}/{target_size}/{received}, archive {done}/{size}/{done_dmg}"));
        }
        if !matches!(kind, B::Hq | B::BaseBunker) {
            let (armor, _, received, _) = building_stats(faction, kind, false);
            if (armor, received) != (raw, placed_dmg) {
                bad.push(format!(
                    "{stem}: unfinished {armor}/{received}, archive {raw}/{placed_dmg}"
                ));
            }
        }
        // `flak_emplacement_base` is a team weapon, not a defence building.
        if kind != B::BaseBunker {
            for t in ours {
                if !types.iter().any(|x| x == t) {
                    bad.push(format!("{stem}: no type {t}"));
                }
            }
            if types.iter().any(|t| t == "production_building")
                != ours.contains(&"production_building")
            {
                bad.push(format!("{stem}: production_building"));
            }
        }
    }
    use FieldDefenseKind as K;
    for (faction, kind, stem) in [
        (F::Wehrmacht, K::Bunker, "bunker_mp"),
        (F::Okw, K::Bunker, "bunker_westgerman_mp"),
        (F::UsForces, K::Bunker, "fighting_position_mp"),
        (F::British, K::Bofors, "brit_bofors_40mm_autocannon_mp"),
        (F::British, K::SeventeenPounder, "brit_17_pounder_pit_mp"),
        (
            F::British,
            K::MortarPit,
            "brit_3_inch_mortar_emplacement_commander_mp",
        ),
        (F::Wehrmacht, K::Pak43, "pak43_88mm_at_gun_mp"),
        (F::Wehrmacht, K::SlitTrench, "slit_trench_german_mp"),
        (F::British, K::SlitTrench, "slit_trench_mp"),
        (F::Soviet, K::FuelCache, "observation_post_fuel_mp"),
        (F::Wehrmacht, K::MunitionsCache, "munition_post_german_mp"),
        (F::Soviet, K::Sandbags, "sand_bag_soviet_mp"),
        (F::British, K::Sandbags, "british_sandbag_fence_mp"),
        (F::Soviet, K::BarbedWire, "barbed_wire_fence_mp"),
        (F::UsForces, K::TankTrap, "aef_tank_trap_mp"),
    ] {
        let (raw, done, size, placed_dmg, done_dmg, types) = archive(&l, stem);
        let (armor, target_size, ours) = defense_stats(faction, kind, true);
        let (unbuilt, ..) = defense_stats(faction, kind, false);
        let received = (
            defense_received_damage(kind, false),
            defense_received_damage(kind, true),
        );
        if (unbuilt, armor, target_size) != (raw, done, size) || received != (placed_dmg, done_dmg)
        {
            bad.push(format!("{stem}: {unbuilt}/{armor}/{target_size} {received:?}, archive {raw}/{done}/{size} ({placed_dmg}, {done_dmg})"));
        }
        for t in ours {
            if !types.iter().any(|x| x == t) {
                bad.push(format!("{stem}: no type {t}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} drift from the archive:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// An enemy building of `kind` at (40, 20), alone with whoever is fielded.
fn put_building(w: &mut SimWorld, kind: BuildingKind, finished: bool) -> BuildingId {
    let hp = building_max_hp_for_faction(w.players[1].faction, kind);
    let id = w.next_building_id;
    w.next_building_id += 1;
    w.buildings.push(PlacedBuilding {
        id,
        owner: 1,
        team: 1,
        kind,
        x: 40.0,
        z: 20.0,
        yaw: 0.0,
        hp,
        max_hp: hp,
        fire_cooldown: 0.0,
        build_progress: if finished { 1.0 } else { 0.5 },
        build_time_secs: 0.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    id
}

/// Seconds `sbps` takes to bring down a `kind` of `foe` from 25 m, capped at `cap`; the second
/// value is the share of its health gone.
fn seconds_to_raze(
    l: &Live,
    army: Faction,
    sbps: &str,
    foe: Faction,
    kind: BuildingKind,
    finished: bool,
    cap: f32,
) -> (f32, f32) {
    let mut w = world(army, foe);
    w.stats = l.db.clone();
    let gun = field(&mut w, 0, sbps, 40.0, -10.0);
    clear_field(&mut w, &[gun]);
    let id = put_building(&mut w, kind, finished);
    let max = w.buildings.iter().find(|b| b.id == id).unwrap().max_hp;
    w.apply_commands(
        0,
        &[SimCommand::AttackBuilding {
            squad_id: gun,
            building_id: id,
        }],
    );
    let ticks = (cap * SIM_TICK_HZ as f32) as u32;
    for t in 0..ticks {
        // A site nobody works on neither grows nor decays here.
        w.step();
        match w.buildings.iter().find(|b| b.id == id) {
            Some(b) if b.hp > 0.0 => {}
            _ => return (t as f32 * SIM_DT, 1.0),
        }
    }
    let hp = w.buildings.iter().find(|b| b.id == id).unwrap().hp;
    (cap, 1.0 - hp / max)
}

#[test]
fn live_bug288_an_ostwind_takes_retail_time_to_raze_a_base() {
    let Some(l) = live() else { return };
    let raze = |kind, finished| {
        seconds_to_raze(
            &l,
            Faction::Wehrmacht,
            "ostwind_squad_mp",
            Faction::Soviet,
            kind,
            finished,
            300.0,
        )
        .0
    };
    let (barracks, hq, site) = (
        raze(BuildingKind::Barracks, true),
        raze(BuildingKind::Hq, true),
        raze(BuildingKind::Barracks, false),
    );
    eprintln!("Ostwind: barracks {barracks:.1} s, HQ {hq:.1} s, unfinished barracks {site:.1} s");
    // 8 rounds of 40 in 3.3 s and a 5 s reload: 1500 HP is at least 37.5 hits, 5 magazines.
    assert!((34.0..60.0).contains(&barracks), "barracks {barracks}");
    // Target size 5: a quarter of the rounds strike, the rest burst on the walls.
    assert!((85.0..180.0).contains(&hq), "HQ {hq}");
    assert!(
        site < barracks * 0.65,
        "a site takes double: {site} against {barracks}"
    );
}

#[test]
fn live_bug288_rifles_bounce_off_a_finished_building_and_guns_do_not() {
    let Some(l) = live() else { return };
    let share = |army, sbps: &str, finished| {
        seconds_to_raze(
            &l,
            army,
            sbps,
            Faction::Wehrmacht,
            BuildingKind::Barracks,
            finished,
            40.0,
        )
    };
    let rifles = share(Faction::Soviet, "conscript_squad_mp", true);
    assert!(
        rifles.1 < 0.02,
        "conscripts took {:.2} of a finished building",
        rifles.1
    );
    let site = share(Faction::Soviet, "conscript_squad_mp", false);
    assert!(site.1 > 0.2, "rifles do hurt a site: {:.2}", site.1);
    let t34 = share(Faction::Soviet, "t_34_76_squad_mp", true);
    eprintln!(
        "40 s on a barracks: T-34 {:.2}, site under rifles {:.2}",
        t34.1, site.1
    );
    assert!((0.3..=1.0).contains(&t34.1), "T-34 {:.2}", t34.1);
}

fn barracks_target() -> StructureTarget {
    let (armor, target_size, received_damage, types) =
        building_stats(Faction::Soviet, BuildingKind::Barracks, true);
    StructureTarget {
        armor,
        target_size,
        received_damage,
        types,
        x: 0.0,
        z: 0.0,
        radius: 3.8,
    }
}

#[test]
fn live_bug288_structure_dps_table() {
    let Some(l) = live() else { return };
    let t = barracks_target();
    let dps = |sbps: &str| {
        let bp =
            l.db.retail_unit_blueprint(sbps)
                .unwrap_or_else(|| panic!("{sbps}"));
        SimWorld::structure_dps(&bp.weapon, &t, 25.0)
    };
    let ostwind = dps("ostwind_squad_mp");
    assert!((33.0..40.0).contains(&ostwind), "Ostwind {ostwind}");
    for tank in [
        "panzer_iv_squad_mp",
        "m4a3_sherman_squad_mp",
        "t_34_76_squad_mp",
        "cromwell_mk4_75mm_squad_mp",
    ] {
        let d = dps(tank);
        eprintln!("{tank}: {d:.1}");
        assert!((15.0..45.0).contains(&d), "{tank} {d}");
    }
    assert_eq!(dps("conscript_squad_mp"), 0.0);
}

#[test]
fn bug288_a_blast_reaches_a_building_by_its_wall_and_hurts_emplacements() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    clear_field(&mut w, &[]);
    let id = put_building(&mut w, BuildingKind::Barracks, true);
    let hp = |w: &SimWorld| w.buildings.iter().find(|b| b.id == id).unwrap().hp;
    let full = hp(&w);
    let source = DamageSource::labeled(0, "Off-map 152 mm", SquadRole::Mortar, false);
    // 4 m blast, 3.8 m footprint: 9 m from the centre never touches the wall.
    w.apply_aoe_blast(49.0, 20.0, 4.0, 200.0, 0.0, Some(&source), 0.0);
    assert_eq!(hp(&w), full, "a near miss");
    w.apply_aoe_blast(43.0, 20.0, 4.0, 200.0, 0.0, Some(&source), 0.0);
    let dealt = full - hp(&w);
    assert!((dealt - 200.0).abs() < 1.0, "against the wall: {dealt}");
    // Live: the 105 mm class deals three quarters to production buildings.
    let heavy = DamageSource::labeled(0, "105mm Off-map Barrage", SquadRole::Mortar, false);
    let before = hp(&w);
    w.apply_aoe_blast(43.0, 20.0, 4.0, 200.0, 0.0, Some(&heavy), 0.0);
    assert!((before - hp(&w) - 150.0).abs() < 1.0, "{}", before - hp(&w));

    let mut bofors = crate::vehicles::bulletins_and_crush_tests::built(
        8801,
        Faction::British,
        FieldDefenseKind::Bofors,
        60.0,
        -40.0,
    );
    (bofors.hp, bofors.max_hp) = (1000.0, 1000.0);
    w.field_defenses.push(bofors);
    let mortar = DamageSource::labeled(0, "82 mm mortar", SquadRole::Mortar, true);
    w.apply_aoe_blast(60.0, -40.0, 4.0, 80.0, 0.0, Some(&mortar), 0.0);
    let left = w.field_defenses.iter().find(|d| d.id == 8801).unwrap().hp;
    // Twice the shell: `received_damage_modifier` of the Bofors (BUG-628, M86).
    assert!(
        (left - 840.0).abs() < 1.0,
        "a mortar shell on a Bofors: {left}"
    );
}
