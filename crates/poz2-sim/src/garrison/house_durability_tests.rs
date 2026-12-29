//! BUG-301: map houses against the live archive, and what it takes to fell one.
use poz2_map::ScenarioMap;
use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;
use poz2_rgd::{RgdFile, RgdTable, RgdValue};

use crate::garrison::house_durability::HousePanels;
use crate::*;

fn num(t: &RgdTable, path: &[&str]) -> f32 {
    let v = t.get_path(path).unwrap_or_else(|| panic!("{path:?}"));
    v.as_f32()
        .or_else(|| v.as_i32().map(|n| n as f32))
        .unwrap_or_else(|| panic!("{path:?}"))
}

/// Houses `(stem, live hitpoints)` worked out by hand from the archive: panels x half x
/// panel health.
const KNOWN: [(&str, f32); 4] = [
    ("log_wooden_2x2x1_cottage_01", 35.0 * 160.0),
    ("plank_wooden_1x2x1_shed_01", 17.0 * 160.0),
    ("brick01_2x2_notchroof_01", 33.0 * 320.0),
    ("stone02_church_4x5x3_02", 77.0 * 560.0),
];

/// Every garrisonable building on every ranked map stands on exactly the panel health the
/// live archive gives it, at the live armor (0: no shell bounces off a house).
#[test]
fn bug301_ranked_map_houses_have_the_live_panel_health() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut checked = std::collections::BTreeMap::new();
    let mut houses = 0;
    let mut solid = Vec::new();
    for (name, _) in RETAIL_AUTOMATCH_LINEUP {
        let map =
            ScenarioMap::load_from_vfs(&lv.vfs, name).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let mut w = SimWorld::from_map(map, 3);
        w.enrich_world_buildings_from_vfs(&lv.vfs);
        for b in &w.world_buildings {
            houses += 1;
            let ebp = &w
                .map()
                .placed_entities
                .iter()
                .find(|e| e.id == b.entity_id)
                .expect("placed")
                .ebp_name;
            let stem = poz2_map::walls::prop_stem(ebp);
            let want = *checked.entry(stem.clone()).or_insert_with(|| {
                let suffix = format!("/{stem}.rgd");
                let root = lv
                    .vfs
                    .iter()
                    .filter(|e| {
                        e.vfs_path.starts_with("attrib/ebps/") && e.vfs_path.ends_with(&suffix)
                    })
                    .map(|e| {
                        RgdFile::parse(&lv.vfs.read(&e.vfs_path).unwrap())
                            .unwrap()
                            .root
                    })
                    .find(|r| r.get("hold_ext").is_some())
                    .unwrap_or_else(|| panic!("{stem}"));
                let health = num(&root, &["health_ext", "hitpoints"]);
                let armor = num(&root, &["health_ext", "armor"]);
                let Some(ext) = root
                    .get("building_destruction_ext")
                    .and_then(RgdValue::as_table)
                else {
                    solid.push((stem.clone(), health, armor));
                    return (health, 320.0, armor);
                };
                // What the sim used to stand every house on.
                assert_eq!((health, armor), (1000.0, 0.0), "{stem}");
                let info = ext
                    .get("building_info")
                    .and_then(RgdValue::as_str)
                    .expect("building_info");
                let health = match info {
                    "building_strength_very_weak" => 160.0,
                    "building_strength_normal" => 320.0,
                    "building_strength_strong" => 560.0,
                    other => panic!("{stem}: {other}"),
                };
                let panels = ext
                    .get("Building")
                    .and_then(RgdValue::as_table)
                    .expect("panels")
                    .entries
                    .iter();
                let panels = panels
                    .filter(|e| e.value.as_table().is_some_and(|t| t.get("verts").is_some()))
                    .count();
                assert_eq!(
                    num(
                        &root,
                        &["building_destruction_ext", "panel_death_percentage"]
                    ),
                    50.0,
                    "{stem}"
                );
                (panels.div_ceil(2) as f32 * health, health, armor)
            });
            assert_eq!((b.max_hp, b.hp), (want.0, want.0), "{name}: {stem}");
            let panels = w.house_panels(b.id);
            assert_eq!(panels.panel_health, want.1, "{stem}");
            assert_eq!(panels.armor, want.2, "{stem}");
            if panels.boxes.is_empty() {
                continue;
            }
            assert_eq!(
                panels.small_arms_immune,
                want.1 > 160.0,
                "{stem}: only log and thatch feel bullets"
            );
            assert_eq!(
                panels.flame_immune,
                want.1 > 320.0,
                "{stem}: stone does not burn down"
            );
        }
    }
    eprintln!("{houses} houses of {} blueprints", checked.len());
    for (stem, (hp, ..)) in &checked {
        eprintln!("  {stem}: {hp}");
    }
    assert!(checked.len() > 100, "{}", checked.len());
    for (stem, hp) in KNOWN {
        assert!(
            checked.get(stem).is_none_or(|c| c.0 == hp),
            "{stem}: {:?}",
            checked.get(stem)
        );
    }
    // The only structures without panels.
    solid.sort_by(|a, b| a.0.cmp(&b.0));
    let want = [
        ("boat_m_01", 200.0, 25.0),
        ("boat_stalingrad", 200.0, 25.0),
        ("buried_bunker", 700.0, 35.0),
        ("german_bunker", 1200.0, 35.0),
        ("industrial_tank_03", 800.0, 35.0),
        ("pantherturm", 700.0, 35.0),
        ("windmill_01", 2000.0, 0.0),
        ("wooden_bunker_01", 600.0, 35.0),
        ("wooden_guardpost_01", 1000.0, 0.0),
    ];
    assert_eq!(solid, want.map(|(s, hp, armor)| (s.to_string(), hp, armor)));
}

/// `(hitpoints, shells)` a house on the live map `map` takes from `sbps`'s own gun, fired
/// from 30 m away and bursting on the house, before it falls.
fn shells_to_fell(
    lv: &crate::combat::veterancy_and_ballistics_tests::Live,
    map: &str,
    house: &str,
    sbps: &str,
) -> (f32, usize) {
    let map = ScenarioMap::load_from_vfs(&lv.vfs, map).unwrap();
    let setup = MatchSetup {
        seed: 3,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
    };
    let mut w = SimWorld::from_map_with_setup(map, lv.db.clone(), &setup);
    w.enrich_world_buildings_from_vfs(&lv.vfs);
    let id = w
        .world_buildings
        .iter()
        .find(|b| {
            w.map()
                .placed_entities
                .iter()
                .any(|e| e.id == b.entity_id && e.ebp_name.contains(house))
        })
        .unwrap_or_else(|| panic!("{house}"))
        .id;
    let b = w
        .world_buildings
        .iter()
        .find(|b| b.id == id)
        .unwrap()
        .clone();
    let gun = crate::vehicles::bulletins_and_crush_tests::field(&mut w, 0, sbps, b.x + 30.0, b.z + 4.0);
    let weapon = w.squads[&gun].weapon.clone();
    let source = DamageSource::from_squad(&w.squads[&gun]);
    let mut shots = 0;
    while !w
        .world_buildings
        .iter()
        .find(|b| b.id == id)
        .unwrap()
        .destroyed
        && shots < 1000
    {
        w.note_blast_shell(&weapon);
        let shell = w.m70.blast_shell.take();
        w.blast_houses(
            b.x,
            b.z,
            weapon.aoe_radius,
            weapon.damage,
            &weapon.aoe,
            shell,
            Some(&source),
        );
        shots += 1;
    }
    (b.max_hp, shots)
}

/// Four tank shells used to fell any house. Now a log cottage outlasts a tank's whole
/// engagement, and stone outlasts logs.
#[test]
fn bug301_houses_stand_up_to_tank_shells() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let fell = |map: &str, house: &str, sbps: &str| {
        let (hp, n) = shells_to_fell(&lv, map, house, sbps);
        eprintln!("{map} {house} ({hp} HP): {n} shells of {sbps}");
        n
    };
    let cottage = fell("langres", "cottage", "t_34_76_squad_mp");
    fell("langres", "shed", "t_34_76_squad_mp");
    let church = fell("vilshanka", "church", "t_34_76_squad_mp");
    assert!((12..=80).contains(&cottage), "{cottage} shells");
    assert!(church > cottage, "{church} against {cottage}");
}

fn test_house(w: &mut SimWorld, panels: HousePanels) {
    let hp = panels.hitpoints().unwrap_or(WORLD_BUILDING_HP);
    w.world_buildings.push(WorldBuilding {
        id: 7,
        entity_id: 900_007,
        radius: 5.7,
        half_w: 4.0,
        half_d: 4.0,
        hp,
        max_hp: hp,
        num_slots: 12,
        num_squad_slots: 2,
        ..Default::default()
    });
    w.m70.houses.insert(7, panels);
}

/// Four walls of four 2 m panels, 3 m high.
fn four_walls(health: f32, small_arms_immune: bool, flame_immune: bool) -> HousePanels {
    let mut boxes = Vec::new();
    for k in 0..4 {
        let (a, b) = (k as f32 * 2.0 - 4.0, k as f32 * 2.0 - 2.0);
        for wall in [-4.0f32, 4.0] {
            boxes.push([a, 0.0, wall, b, 3.0, wall]);
            boxes.push([wall, 0.0, a, wall, 3.0, b]);
        }
    }
    HousePanels {
        panel_health: health,
        small_arms_immune,
        flame_immune,
        boxes,
        ..Default::default()
    }
}

fn flat(panels: HousePanels) -> SimWorld {
    let mut w = crate::vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.clear();
    test_house(&mut w, panels);
    w
}

#[test]
fn bug301_blasts_hurt_only_the_panels_they_reach() {
    let hp = |w: &SimWorld| w.world_buildings[0].hp;
    let aoe = stats::AoeProfile::default();
    let mut w = flat(four_walls(320.0, true, false));
    assert_eq!(hp(&w), 8.0 * 320.0);
    // Out of the shell's own radius: nothing (it used to reach 5.5 m past the house).
    w.blast_houses(0.0, 8.0, 2.5, 160.0, &aoe, None, None);
    assert_eq!(hp(&w), 2560.0);
    // Against one wall: more than one panel's worth, far less than the house.
    w.blast_houses(0.0, 4.2, 2.5, 160.0, &aoe, None, None);
    let lost = 2560.0 - hp(&w);
    assert!((160.0..=4.0 * 160.0).contains(&lost), "{lost}");
    // A panel never loses more than it holds, whatever hits it.
    let before = hp(&w);
    w.blast_houses(1.0, 4.2, 0.5, 5000.0, &aoe, None, None);
    assert_eq!(before - hp(&w), 320.0);
    assert_ne!(
        w.world_buildings[0].breached_faces & garrison::house_breaches::BREACH_NORTH,
        0,
        "and the wall it went through is open"
    );
    // Under the minimum damage: nothing.
    let before = hp(&w);
    w.blast_houses(1.0, 4.2, 2.5, 9.0, &aoe, None, None);
    assert_eq!(hp(&w), before);
}

#[test]
fn bug301_bullets_and_flame_respect_the_panels_immunities() {
    let plaster = flat(four_walls(320.0, true, false));
    assert_eq!(plaster.small_arms_on_house(Some(7), 16.0, 100.0), 0.0);
    assert_eq!(plaster.flame_on_house(7, 32.0), 32.0);
    let mut log = flat(HousePanels {
        min_damage: 5.0,
        ..four_walls(160.0, false, false)
    });
    assert!(log.small_arms_on_house(Some(7), 16.0, 100.0) > 0.0);
    assert_eq!(
        log.small_arms_on_house(Some(7), 4.0, 100.0),
        0.0,
        "under the minimum damage"
    );
    let stone = flat(four_walls(560.0, true, true));
    assert_eq!(stone.flame_on_house(7, 32.0), 0.0);
    // Damage without a live figure keeps its share of the house.
    let full = log.world_buildings[0].hp;
    log.wear_house(7, 250.0, None);
    assert_eq!(log.world_buildings[0].hp, full * 0.75);
}

/// A shell into an occupied house bursts on the wall facing the gun, a mortar's on the roof.
#[test]
fn bug301_shells_land_on_the_wall_facing_the_gun() {
    let mut w = flat(four_walls(320.0, true, false));
    let gun = crate::vehicles::bulletins_and_crush_tests::field(&mut w, 0, "t_34_76_squad_mp", 30.0, 0.0);
    let source = DamageSource::from_squad(&w.squads[&gun]);
    let full = w.world_buildings[0].hp;
    w.blast_houses(
        0.0,
        0.0,
        1.0,
        400.0,
        &stats::AoeProfile::default(),
        None,
        Some(&source),
    );
    assert!(
        w.world_buildings[0].hp < full,
        "the shell hit the wall, not the empty middle"
    );
    assert_eq!(w.world_buildings[0].breached_faces, garrison::house_breaches::BREACH_EAST);
}

/// A bunker has armor instead of panels: rifle grenades glance off what an anti-tank shell
/// goes through.
#[test]
fn bug301_bunkers_keep_their_armor() {
    let lost = |pen: f32| {
        let mut w = flat(HousePanels::solid(35.0));
        let full = w.world_buildings[0].hp;
        for _ in 0..20 {
            w.blast_houses_with(4.0, 0.0, 1.0, None, &|_| pen, &|_| 10.0);
        }
        full - w.world_buildings[0].hp
    };
    assert_eq!(lost(100.0), 200.0);
    assert!(lost(3.5) < 100.0, "{}", lost(3.5));
    assert_eq!(
        flat(HousePanels::solid(35.0)).small_arms_on_house(Some(7), 16.0, 100.0),
        0.0
    );
}
