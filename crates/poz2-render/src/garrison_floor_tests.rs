//! BUG-300: garrisoned soldiers are measured from the drawn house. Whether each of them is
//! inside it, on every map, is `map_audit`'s job.
use std::sync::Arc;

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
