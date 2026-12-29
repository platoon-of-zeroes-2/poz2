//! Issue #76: blasts wear map props down by their retail hitpoints.
use crate::*;
use poz2_map::{CoverObject, PlacedEntity, RETAIL_PROP_CRUSH, ScenarioMap};

const TRUCK: &str = "soviet_truck";
/// Damage of the 81 and 82 mm mortar shells, and of one of them on what it lands on.
const SHELL: f32 = 80.0;
const HIT: f32 = SHELL * 0.85;

/// A battlefield with one `stem` lying along x at the origin; its entity id.
fn world_with(stem: &str) -> (SimWorld, u32) {
    let mut map: ScenarioMap = gameplay_tests::test_map(false);
    let id = 9000 + map.placed_entities.len() as u32;
    map.placed_entities.push(PlacedEntity {
        id,
        ebp_name: stem.into(),
        basis_x: [0.0, 0.0, 1.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [-1.0, 0.0, 0.0],
        pos: [0.0; 3],
    });
    let class = poz2_map::classify_cover_prop(stem, None).expect("a cover prop");
    let (crush_tier, max_hp) = poz2_map::crush_profile_for_prop(stem, None);
    map.cover.objects.push(CoverObject {
        entity_id: id,
        destructible: class.destructible,
        half_len: class.half_len,
        half_depth: class.half_depth,
        level: class.level,
        crush_tier,
        hp: max_hp,
        max_hp,
        ..Default::default()
    });
    let w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 76,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    (w, id)
}

fn shell_at(w: &mut SimWorld, x: f32, z: f32, against_garrisons: f32) {
    let shape = stats::AoeProfile { near_mult: HIT / SHELL, ..Default::default() };
    w.apply_aoe_blast_with(x, z, 4.0, SHELL, 0.0, None, against_garrisons, shape);
}

fn hp(w: &SimWorld, id: u32) -> Option<f32> {
    let at = |o: &&CoverObject| o.entity_id == id;
    w.map.cover.objects.iter().find(at).map(|o| o.hp)
}

#[test]
fn a_parked_truck_outlasts_four_mortar_shells() {
    let (mut w, id) = world_with(TRUCK);
    let full = hp(&w, id).unwrap();
    for n in 1..=4 {
        shell_at(&mut w, 0.0, 0.0, 0.0);
        let left = hp(&w, id).unwrap_or_else(|| panic!("gone after {n}"));
        assert!((left - (full - HIT * n as f32)).abs() < 0.01, "{n}: {left}");
        assert!(!w.destroyed_props.contains(&id));
    }
    shell_at(&mut w, 0.0, 0.0, 0.0);
    assert_eq!(hp(&w, id), None);
    assert!(w.destroyed_props.contains(&id));
}

#[test]
fn a_burnt_delivery_truck_goes_on_the_third_shell() {
    let (mut w, id) = world_with("burnt_delivery_truck_01");
    shell_at(&mut w, 0.0, 0.0, 0.0);
    shell_at(&mut w, 0.0, 0.0, 0.0);
    assert!(hp(&w, id).is_some());
    shell_at(&mut w, 0.0, 0.0, 0.0);
    assert!(w.destroyed_props.contains(&id));
}

#[test]
fn a_prop_takes_a_shell_at_its_own_distance() {
    let (mut w, id) = world_with(TRUCK);
    let full = hp(&w, id).unwrap();
    let side = w.map.cover.objects.iter().find(|o| o.entity_id == id).unwrap().half_depth;
    shell_at(&mut w, 0.0, side + 4.2, 0.0);
    assert_eq!(hp(&w, id), Some(full), "out of the blast");
    shell_at(&mut w, 0.0, side + 2.0, 0.0);
    let left = hp(&w, id).unwrap();
    assert!((full - left - SHELL * 0.5).abs() < 0.5, "two metres off: {left}");
    // What a shell does extra to a garrison is no concern of a truck's.
    let (mut a, id) = world_with(TRUCK);
    shell_at(&mut a, 0.0, 0.0, SHELL * 1.6);
    assert_eq!(hp(&a, id), Some(full - HIT));
}

#[test]
fn armor_turns_some_shells_and_the_worlds_agree_on_which() {
    let (mut a, id) = world_with("map_object_stugiii_long");
    let (mut b, _) = world_with("map_object_stugiii_long");
    let (mut hits, mut last) = (0, hp(&a, id).unwrap());
    for _ in 0..8 {
        for w in [&mut a, &mut b] {
            w.step();
            shell_at(w, 0.0, 0.0, 0.0);
        }
        assert_eq!(hp(&a, id), hp(&b, id));
        assert_eq!(a.state_hash(), b.state_hash());
        let now = hp(&a, id).unwrap_or(0.0);
        hits += usize::from(now < last);
        last = now;
    }
    assert!((1..8).contains(&hits), "{hits} of 8 went through");
}

#[test]
fn an_invincible_boulder_stands_through_shells_and_a_satchel() {
    let (mut w, id) = world_with("boulder_cover_01");
    let kinds = [TerrainBlastKind::Explosive, TerrainBlastKind::Demolition];
    for kind in kinds {
        w.terrain_blast(0.0, 0.0, 6.0, 5_000.0, kind, None);
    }
    assert!(hp(&w, id).is_some());
}

#[test]
fn a_worn_prop_is_match_state() {
    let (mut w, id) = world_with(TRUCK);
    let whole = w.state_hash();
    shell_at(&mut w, 0.0, 0.0, 0.0);
    let worn = w.clone();
    let i = w.map.cover.objects.iter().position(|o| o.entity_id == id).unwrap();
    let o = &mut w.map_mut().cover.objects[i];
    o.hp = o.max_hp;
    assert_ne!(worn.state_hash(), w.state_hash(), "the hash knows its hitpoints");
    assert_ne!(whole, worn.state_hash());
}

/// [`RETAIL_PROP_CRUSH`] is what the installed game's blueprints say, row by row.
#[test]
fn live_prop_crush_table_matches_the_archive() {
    use crate::movement::prop_durability::{
        PropRowFacts, in_prop_table_scope, prop_row_source, retail_prop_facts,
    };
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let folders = poz2_map::EbpFolderIndex::build(&lv.vfs);
    let mut archive: BTreeMap<String, Vec<PropRowFacts>> = BTreeMap::new();
    for e in lv.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !in_prop_table_scope(p) {
            continue;
        }
        let Some(rgd) = lv.vfs.read(p).ok().and_then(|b| poz2_rgd::RgdFile::parse(&b).ok()) else {
            continue;
        };
        let stem = poz2_map::walls::prop_stem(p);
        if let Some(facts) = retail_prop_facts(&stem, &rgd.root, folders.folder_of(&stem)) {
            archive.entry(stem).or_default().push(facts);
        }
    }
    assert!(archive.len() > 1000);
    let rows: BTreeSet<&str> = RETAIL_PROP_CRUSH.iter().map(|r| r.0).collect();
    let missing: Vec<&String> = archive.keys().filter(|k| !rows.contains(k.as_str())).collect();
    assert!(missing.is_empty(), "no row for {missing:?}");
    for &(stem, tier, hp, armor, break_share) in RETAIL_PROP_CRUSH {
        let facts = archive.get(stem).unwrap_or_else(|| panic!("{stem}: not in the archive"));
        let row = PropRowFacts { tier, hp, armor, break_share };
        assert!(
            facts.contains(&row),
            "{stem}: {} vs {}",
            prop_row_source(stem, &row),
            prop_row_source(stem, &facts[0])
        );
    }
}

/// Every prop the ranked maps place that a shell can wear down has its retail row: none
/// lives on the hitpoints guessed for props the table lacks.
#[test]
fn live_every_ranked_cover_prop_has_retail_hitpoints() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let (mut placed, mut without) = (0, BTreeSet::new());
    for (path, ..) in crate::movement::solid_props_tests::ranked_pool(&lv.vfs) {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &path).expect("load map");
        let names: BTreeMap<u32, &str> = map
            .placed_entities
            .iter()
            .map(|e| (e.id, e.ebp_name.as_str()))
            .collect();
        for o in map.cover.objects.iter().filter(|o| o.destructible) {
            let Some(name) = names.get(&o.entity_id) else {
                continue;
            };
            placed += 1;
            match poz2_map::retail_crush_profile(name) {
                Some((tier, hp)) => assert_eq!((o.crush_tier, o.max_hp), (tier, hp), "{name}"),
                None => {
                    without.insert(poz2_map::walls::prop_stem(name));
                }
            }
        }
    }
    assert!(placed > 50_000, "{placed}");
    assert!(without.is_empty(), "{without:?}");
}
