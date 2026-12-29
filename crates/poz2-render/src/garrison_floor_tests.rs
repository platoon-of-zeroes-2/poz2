//! BUG-300: garrisoned soldiers are measured from the drawn house. Whether each of them is
//! inside it, on every map, is `map_audit`'s job.
use std::sync::Arc;

use bevy::prelude::*;
use poz2_art::RgmModel;
use poz2_map::PlacedEntity;
use poz2_sim::ArmyStatsDb;

use crate::garrison_render_tests::{live_vfs, load_live_map};
use crate::props::{self, PropBounds};

/// The drawn bounds and mesh of placed house `inst`.
fn bounds_of(model: &RgmModel, inst: &PlacedEntity) -> Option<PropBounds> {
    let (lo, hi) = props::model_aabb(model);
    let full = props::placed_prop_bounds(inst, lo, hi)?;
    let (min, max) = props::house_wall_bounds(model, lo, hi);
    let shell = Some(props::HouseShell::new(Arc::new(props::model_triangles(model))));
    Some(PropBounds { min, max, walled: (min, max) != (lo, hi), shell, ..full })
}

/// Soldiers are measured from the drawn house, not the terrain at its centre: Resistance's
/// factory is cut 2.4 m into a slope, which put its whole garrison on the roof.
#[test]
fn bug300_soldiers_stand_on_the_houses_own_floor() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skip BUG-300 floor height: CoH2 install missing");
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let live = load_live_map(&vfs, &db, "2p_coh2_resistance");
    let (b, inst) = live
        .world
        .world_buildings
        .iter()
        .find_map(|b| {
            let inst = live.map.placed_entities.iter().find(|p| p.id == b.entity_id)?;
            inst.ebp_name.contains("brick01_3x1_02").then_some((b, inst))
        })
        .expect("the factory");
    let mut drawn = props::PropMeshBounds::default();
    drawn.by_entity.insert(b.entity_id, bounds_of(&live.props.models[&inst.ebp_name], inst).expect("placed"));
    let floor = crate::house_floor_y(&live.world, b, Some(&drawn));
    let terrain = crate::house_floor_y(&live.world, b, None);
    assert!(terrain - floor > 2.0, "terrain {terrain:.2}, drawn floor {floor:.2}");
    assert!((floor - inst.pos[1]).abs() < 0.2, "the model's own origin");
}

/// The Pantherturm is as low as an open boat, but retail puts its men inside the bunker: under
/// its roof, not on top of the turret.
#[test]
fn pantherturm_crews_stand_inside_the_bunker() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skip the Pantherturm: CoH2 install missing");
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    for map in ["bayeux", "bocage"] {
        let scenario = poz2_map::RETAIL_AUTOMATCH_LINEUP.iter().find(|(m, _)| m.contains(map)).expect("a retail map").0;
        let live = load_live_map(&vfs, &db, scenario);
        let mut men = 0;
        for b in &live.world.world_buildings {
            let Some(inst) = live.map.placed_entities.iter().find(|p| p.id == b.entity_id) else { continue };
            if !inst.ebp_name.contains("pantherturm") {
                continue;
            }
            let pb = bounds_of(&live.props.models[&inst.ebp_name], inst).expect("placed");
            assert!(pb.shell.as_ref().unwrap().open_deck(), "as low as a boat");
            assert!(!crate::stands_on_deck(b, &pb));
            for w in b.window_slots() {
                let wall = crate::garrison_wall_window(b, w, Some(&pb));
                assert!(w.authored && w.y_offset < -0.5, "{map}: slot {} is dug in, at {}", w.slot, w.y_offset);
                assert_eq!(wall.y_offset, w.y_offset, "{map}: slot {} keeps its floor", w.slot);
                let chest = crate::garrison_figure_pose(&wall, pb.transform.translation.y, 0.0, 0.0, 0.0).translation;
                assert!(pb.hit(chest, Vec3::Y).is_some(), "{map}: slot {} is on the roof", w.slot);
                men += 1;
            }
        }
        assert!(men > 0, "{map} has a manned Pantherturm");
    }
}

/// A low open hull is a boat until a retail slot marker says where its men stand.
#[test]
fn a_low_hull_with_retail_slots_is_no_boat() {
    let quad = |y: f32| {
        let c = [(-4.0, -2.0), (4.0, -2.0), (4.0, 2.0), (-4.0, 2.0)].map(|(x, z)| Vec3::new(x, y, z));
        [[c[0], c[1], c[2]], [c[0], c[2], c[3]]]
    };
    let shell = props::HouseShell::new(Arc::new(quad(1.0).to_vec()));
    let pb = PropBounds {
        min: Vec3::new(-4.0, 0.0, -2.0),
        max: Vec3::new(4.0, 1.0, 2.0),
        walled: false,
        shell: Some(shell),
        transform: Transform::IDENTITY,
    };
    let mut b = poz2_sim::WorldBuilding::default();
    assert!(crate::stands_on_deck(&b, &pb));
    b.window_markers.push(poz2_sim::GarrisonSlotMarker::default());
    assert!(!crate::stands_on_deck(&b, &pb));
}

/// The men of a dug-in bunker look out of its firing slits. Their slots lie a metre and more
/// under the ground; lifted onto it, they faced the concrete over the slit, or stood on the roof.
#[test]
fn dug_in_bunker_crews_look_out_of_the_firing_slits() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skip the dug-in bunkers: CoH2 install missing");
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    for (map, bunker) in [("mill_road", "german_bunker"), ("arnhem", "buried_bunker")] {
        let scenario = poz2_map::RETAIL_AUTOMATCH_LINEUP.iter().find(|(m, _)| m.contains(map)).expect("a retail map").0;
        let live = load_live_map(&vfs, &db, scenario);
        let mut men = 0;
        for b in &live.world.world_buildings {
            let Some(inst) = live.map.placed_entities.iter().find(|p| p.id == b.entity_id) else { continue };
            if !inst.ebp_name.contains(bunker) {
                continue;
            }
            let pb = bounds_of(&live.props.models[&inst.ebp_name], inst).expect("placed");
            for w in b.window_slots().into_iter().filter(|w| w.y_offset < -0.5) {
                let wall = crate::garrison_wall_window(b, w, Some(&pb));
                let chest = crate::garrison_figure_pose(&wall, pb.transform.translation.y, 0.0, 0.0, 0.0).translation;
                assert!(pb.hit(chest, Vec3::Y).is_some(), "{bunker}: slot {} is on the roof", w.slot);
                // Somewhere from his chest to his eyes the way ahead is open.
                let (nx, nz) = wall.normal();
                let ahead = |up: f32| pb.hit(chest + Vec3::Y * up, Vec3::new(nx, 0.0, nz));
                let slit = (0..30).any(|k| ahead(k as f32 * 0.02).is_none_or(|d| d > 4.0));
                assert!(slit, "{bunker}: slot {} looks at a wall", w.slot);
                men += 1;
            }
        }
        assert!(men > 0, "{map} has a dug-in {bunker}");
    }
}
