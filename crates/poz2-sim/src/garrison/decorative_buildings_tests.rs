//! Which houses of a map soldiers may enter: the ones retail gives a hold, and no others.
use crate::*;
use std::collections::HashSet;

fn prop(id: u32, ebp_name: &str, x: f32) -> poz2_map::PlacedEntity {
    poz2_map::PlacedEntity {
        id,
        ebp_name: ebp_name.into(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [x, 0.0, 0.0],
    }
}

/// With no game files at hand the verdict is the retail one too: a firewood shed, a log pile
/// for a house and a Churchill wreck are scenery, a guard post without a house's name is not.
#[test]
fn scenery_named_like_a_house_has_no_hold_without_the_archive() {
    let scenery = [
        "firewood_shed",
        "outhouse_rural",
        "house_construction_log_pile",
        "building_corner_01",
        "concrete_bunker_02",
        "wrecked_british_churchill",
    ];
    let holds = [
        "log_wooden_1x2x1_shed_01",
        "plank_wooden_2x3x1_cottage_01",
        "wooden_guardpost_01",
    ];
    let placed: Vec<_> = scenery
        .iter()
        .chain(&holds)
        .enumerate()
        .map(|(i, name)| prop(i as u32 + 1, name, i as f32 * 40.0))
        .collect();
    let found: Vec<u32> = gather_world_buildings(&placed)
        .iter()
        .map(|b| b.entity_id)
        .collect();
    assert_eq!(found, vec![7, 8, 9]);
}

/// Every ranked map: what the archive gives a hold is a house ([`poz2_map::CLOSED_HOUSES`]
/// aside), nothing else is, and the
/// tables of a match without the archive agree. On Oka River that leaves the firewood sheds,
/// the outhouses and the log piles as solid cover, and no squad can be sent into one.
#[test]
fn live_only_props_with_a_retail_hold_are_garrisonable_on_the_ranked_pool() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let index = ebp_rgd_index(&lv.vfs);
    let mut has_hold: HashMap<String, bool> = HashMap::new();
    let mut oka = 0;
    for m in poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
    {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let is_oka = m.scenario_path.contains("okariver");
        let mut w = SimWorld::from_map(map, 3);
        w.enrich_world_buildings_from_vfs(&lv.vfs);
        let houses: HashSet<u32> = w.world_buildings.iter().map(|b| b.entity_id).collect();
        for e in &w.map().placed_entities {
            let stem = ebp_stem(&e.ebp_name);
            // The archive gives the small thatched cottage a hold; it is kept shut (PT-05).
            let shut = poz2_map::CLOSED_HOUSES.contains(&stem.as_str());
            let retail = !shut && *has_hold.entry(stem.clone()).or_insert_with(|| {
                index.get(&stem).is_some_and(|paths| {
                    paths
                        .iter()
                        .any(|p| read_hold_blueprint(&lv.vfs, p, &stem).is_some())
                })
            });
            assert_eq!(
                houses.contains(&e.id),
                retail,
                "{}: {stem}",
                m.scenario_path
            );
            assert_eq!(is_garrisonable_structure(&e.ebp_name), retail, "{stem}");
            if is_oka
                && ["firewood_shed", "outhouse_rural", "house_construction_log_pile"]
                    .contains(&stem.as_str())
            {
                oka += 1;
                assert!(!houses.contains(&e.id), "{stem} on Oka River");
                assert!(
                    poz2_map::retail_cover_level(&stem).is_some(),
                    "{stem} is still cover"
                );
            }
        }
    }
    assert!(oka >= 10, "Oka River's scenery sheds: {oka}");
}
