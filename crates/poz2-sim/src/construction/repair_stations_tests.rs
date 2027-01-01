//! Medic and repair stations as their files have them: how many soldiers, how far and how fast.

use crate::attendants::AttendantSource;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::construction::repair_stations::{live_stations, offline_table};
use crate::stats::RgdPathIndex;
use crate::*;

/// The OKW Mechanized Regiment HQ with Repair Pioneers at `(0, 0)`, and a tank at a tenth of
/// its health `x` metres east of it.
fn mechanized_hq(x: f32) -> (SimWorld, AttendantSource, SquadId) {
    let setup = MatchSetup { seed: 3, players: vec![(0, Faction::Okw), (1, Faction::Soviet)] };
    let mut w = SimWorld::from_map_with_setup(gameplay_tests::test_map(false), ArmyStatsDb::defaults(), &setup);
    let kind = BuildingKind::SupportDepot;
    w.buildings.push(PlacedBuilding {
        id: 900,
        owner: 0,
        team: w.players[0].team,
        kind,
        x: 0.0,
        z: 0.0,
        yaw: 0.0,
        hp: building_max_hp(kind),
        max_hp: building_max_hp(kind),
        fire_cooldown: 0.0,
        build_progress: 1.0,
        build_time_secs: 1.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    w.players[0].building_techs.insert(BuildingTech::OkwRepairPioneers);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    gameplay_tests::place(&mut w, tank, x, 0.0);
    let sq = w.squads.get_mut(&tank).unwrap();
    sq.order = OrderKind::None;
    sq.hold_fire = true;
    let hp = sq.hp_per_model * 0.1;
    sq.model_hps.fill(hp);
    sq.current_model_hp = hp;
    (w, AttendantSource::Building(900), tank)
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn health(w: &SimWorld, id: SquadId) -> f32 {
    w.squads[&id].total_hp()
}

/// Three pioneers, three hit points a second each.
#[test]
fn the_mechanized_headquarters_mends_nine_a_second() {
    let (mut w, hq, tank) = mechanized_hq(9.0);
    steps(&mut w, 6.0);
    assert_eq!(w.attendants_of(hq).count(), 3);
    assert!(w.attendants_of(hq).all(|a| a.working));
    let was = health(&w, tank);
    steps(&mut w, 5.0);
    assert!((health(&w, tank) - was - 45.0).abs() < 0.5, "{}", health(&w, tank) - was);
}

/// They walk as far as 40 m, and no further.
#[test]
fn the_mechanized_headquarters_reaches_forty_metres() {
    for (x, reached) in [(36.0, true), (44.0, false)] {
        let (mut w, _, tank) = mechanized_hq(x);
        let was = health(&w, tank);
        steps(&mut w, 20.0);
        assert_eq!(health(&w, tank) > was, reached, "{x} m out");
    }
}

/// A tank that is being shot at is left alone until the fight is over.
#[test]
fn repair_pioneers_wait_for_the_fight_to_end() {
    let (mut w, _, tank) = mechanized_hq(9.0);
    let was = health(&w, tank);
    for _ in 0..8 * SIM_TICK_HZ {
        let now = w.tick;
        w.squads.get_mut(&tank).unwrap().last_combat_tick = Some(now);
        w.step();
    }
    assert_eq!(health(&w, tank), was, "in combat");
    steps(&mut w, 12.0);
    assert!(health(&w, tank) > was, "out of it");
}

/// The engineers of the British Advanced Assembly are the only ones who do not wait.
#[test]
fn stations_are_read_for_the_army_that_owns_them() {
    let db = ArmyStatsDb::defaults();
    let of = |ebp: &str, f| db.repair_station(ebp, f).unwrap();
    assert!(!of("brit_forward_hq_repair_mp", Faction::British).spares_combat);
    let others = db.repair_stations.iter().filter(|(ebp, _)| *ebp != "brit_forward_hq_repair_mp");
    assert!(others.flat_map(|(_, races)| races.values()).all(|s| s.spares_combat));
    // One house, two stations: the Wehrmacht's Forward Supply Station mends vehicles, the
    // Soviet forward headquarters men.
    let house = |f| of("command_hq", f).kind;
    assert_eq!(house(Faction::Wehrmacht), AttendantKind::RepairPioneer);
    assert_eq!(house(Faction::Soviet), AttendantKind::Medic);
    assert_eq!(of("heavy_armor_support_mp", Faction::Okw).radius_m, 25.0);
}

#[test]
fn live_repair_stations_match_the_embedded_table() {
    let Some(l) = live() else { return };
    assert_eq!(live_stations(&l.vfs, &RgdPathIndex::build(&l.vfs)), offline_table());
    assert_eq!(l.db.repair_stations, offline_table());
}

#[test]
#[ignore = "rewrites src/retail_repair_stations.json from the installed game"]
fn regenerate_repair_stations() {
    let Some(l) = live() else { return };
    let rows: Vec<String> = live_stations(&l.vfs, &RgdPathIndex::build(&l.vfs))
        .iter()
        .map(|(ebp, races)| format!("\"{ebp}\":{}", serde_json::to_string(races).unwrap()))
        .collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/retail_repair_stations.json");
    std::fs::write(path, format!("{{\n{}\n}}\n", rows.join(",\n"))).unwrap();
}

/// `brit_forward_hq_repair_mp` takes `commonwealth_emplacements` beside vehicles: a damaged
/// 17-pounder near the assembly is mended, a vehicle that needs it first.
#[test]
fn the_advanced_assembly_mends_gun_pits_too() {
    let setup = MatchSetup { seed: 3, players: vec![(0, Faction::British), (1, Faction::Okw)] };
    let mut w = SimWorld::from_map_with_setup(gameplay_tests::test_map(false), ArmyStatsDb::defaults(), &setup);
    let finished = crate::combat::at_guns_and_beacons_tests::finished_defense;
    let hq = crate::construction::emplacements_and_repair_tests::forward_assembly(&mut w, 0.0, 0.0);
    w.m72.cards.assemblies.insert(hq, 0.0);
    w.squads.clear();
    let gun = finished(&mut w, 0, FieldDefenseKind::SeventeenPounder, 14.0, 0.0, 0.0);
    let wall = finished(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, 12.0, 0.0);
    for d in w.field_defenses.iter_mut().filter(|d| d.id != hq) {
        d.hp = d.max_hp * 0.2;
    }
    let hp = |w: &SimWorld, id: u32| w.field_defenses.iter().find(|d| d.id == id).unwrap().hp;
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    gameplay_tests::place(&mut w, tank, -14.0, 0.0);
    let sq = w.squads.get_mut(&tank).unwrap();
    (sq.order, sq.hold_fire) = (OrderKind::None, true);
    let full = sq.hp_per_model;
    sq.model_hps.fill(full - 60.0);
    let (pit, sand) = (hp(&w, gun), hp(&w, wall));
    steps(&mut w, 5.0);
    assert_eq!(hp(&w, gun), pit, "the tank first");
    steps(&mut w, 35.0);
    assert_eq!(health(&w, tank), full);
    assert!(hp(&w, gun) > pit + 50.0, "{} of {pit}", hp(&w, gun));
    assert_eq!(hp(&w, wall), sand, "sandbags are no emplacement");
}

/// A Medical Bunker at `(0, 0)` and squads of Grenadiers `(x, z, wounded men)` around it.
fn medic_bunker(db: ArmyStatsDb, squads: &[(f32, f32, usize)]) -> (SimWorld, AttendantSource, Vec<SquadId>) {
    let setup = MatchSetup { seed: 3, players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)] };
    let mut w = SimWorld::from_map_with_setup(gameplay_tests::test_map(false), db, &setup);
    w.squads.clear();
    let finished = crate::combat::at_guns_and_beacons_tests::finished_defense;
    let id = finished(&mut w, 0, FieldDefenseKind::Bunker, 0.0, 0.0, 0.0);
    w.field_defenses.iter_mut().find(|d| d.id == id).unwrap().bunker_upgrade = BunkerUpgrade::Medic;
    let men = squads
        .iter()
        .map(|&(x, z, wounded)| {
            let men = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            gameplay_tests::place(&mut w, men, x, z);
            let sq = w.squads.get_mut(&men).unwrap();
            (sq.order, sq.hold_fire, sq.last_combat_tick) = (OrderKind::None, true, None);
            sq.model_hps.iter_mut().take(wounded).for_each(|hp| *hp = 1.0);
            men
        })
        .collect();
    (w, AttendantSource::FieldDefense(id), men)
}

/// What a second of the bunker's care gives `id`, once its medics have had time to get there.
fn mended_a_second(w: &mut SimWorld, id: SquadId) -> f32 {
    steps(w, 4.0);
    let was = health(w, id);
    steps(w, 2.0);
    (health(w, id) - was) / 2.0
}

/// The bunker heals as its files say, read here a second time and not through the loader: so
/// many medics, each so much a second for one man, and the weak aura each of them carries for
/// every man around him, which does not add up.
#[test]
fn live_a_medic_bunker_heals_at_the_rate_of_its_files() {
    use crate::stats::read_rgd;
    use poz2_rgd::{RgdTable, RgdValue};
    fn find<'a>(t: &'a RgdTable, key: &str) -> Option<&'a RgdValue> {
        t.get(key).or_else(|| t.entries.iter().filter_map(|e| e.value.as_table()).find_map(|s| find(s, key)))
    }
    fn regen(t: &RgdTable) -> Option<f32> {
        let here = t.get("health_regeneration_modifier").and_then(RgdValue::as_table);
        here.and_then(|m| m.get("value")?.as_f32())
            .or_else(|| t.entries.iter().filter_map(|e| e.value.as_table()).find_map(regen))
    }
    let Some(l) = live() else { return };
    let root = |stem: &str| read_rgd(&l.vfs, &l.ebps[stem]).unwrap().root;
    let bunker = root("bunker_mp");
    let station = bunker.get("repair_station_ext").and_then(RgdValue::as_table).unwrap();
    let medics = find(station, "number_of_engineers").and_then(RgdValue::as_f32).unwrap();
    let medic = root(find(station, "engineer_to_spawn").and_then(RgdValue::as_str).unwrap());
    let rate = medic.get_path(&["repair_engineer_ext", "repair_rate"]).and_then(RgdValue::as_f32).unwrap();
    let aura = l.vfs.iter().find(|e| e.vfs_path.ends_with("aura/healing_aura_medics_mp.rgd")).unwrap();
    let aura = regen(&read_rgd(&l.vfs, &aura.vfs_path).unwrap().root).unwrap() * SIM_TICK_HZ as f32;

    let (mut w, src, men) = medic_bunker(l.db.clone(), &[(6.0, 0.0, 4)]);
    let soldiers = w.squads[&men[0]].models as f32;
    assert!(soldiers > medics, "a man more than there are medics");
    let got = mended_a_second(&mut w, men[0]);
    assert_eq!(w.attendants_of(src).filter(|a| a.working).count() as f32, medics);
    let files = medics * rate + soldiers * aura;
    assert!((got - files).abs() < 0.05, "{got} a second, {files} by the files");
}

/// Nobody has two medics: a lone wounded man gets one, and the others go to the next squad.
#[test]
fn a_bunker_medic_tends_one_man() {
    const RATE: f32 = 5.0;
    const AURA: f32 = 0.6;
    let (mut w, src, men) = medic_bunker(ArmyStatsDb::defaults(), &[(6.0, 0.0, 1)]);
    let got = mended_a_second(&mut w, men[0]);
    assert!((got - RATE - AURA).abs() < 0.05, "{got}");
    assert_eq!(w.attendants_of(src).filter(|a| a.working).count(), 1);

    let (mut w, src, men) = medic_bunker(ArmyStatsDb::defaults(), &[(6.0, 0.0, 1), (-9.0, 0.0, 2)]);
    let far = mended_a_second(&mut w, men[1]);
    assert!((far - 2.0 * (RATE + AURA)).abs() < 0.05, "{far}");
    assert_eq!(w.attendants_of(src).filter(|a| a.working).count(), 3);
}
