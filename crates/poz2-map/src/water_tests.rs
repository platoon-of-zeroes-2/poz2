//! Milestone 79 (BUG-444, BUG-445): shallow water is Negative (red) cover; deep water is
//! classified deep so the sim can close it.
use crate::{
    COVER_CELL_HEAVY, COVER_CELL_NEGATIVE, COVER_CELL_OPEN, CoverGrid, DEEP_WATER_DEPTH_M,
    Heightfield, SHALLOW_WATER_MIN_DEPTH_M, ScenarioInfo, ScenarioMap, WaterDepthClass,
    WaterMark, classify_water_depth,
};

/// 64 x 32 m map: deep pool (ground 9.0 m) west of x = -16, a shallow ford (9.6 m) from
/// -16 to 0, dry ground (11 m) east of 0. Water plane 10.0 m.
fn ford_map(name: &str) -> ScenarioMap {
    let (vw, vh) = (65usize, 33usize);
    let mut heights = vec![0.0f32; vw * vh];
    for z in 0..vh {
        for x in 0..vw {
            let wx = -32.0 + x as f32;
            heights[z * vw + x] = if wx < -16.0 {
                9.0
            } else if wx < 0.0 {
                9.6
            } else {
                11.0
            };
        }
    }
    let map = ScenarioMap {
        vfs_base: name.into(),
        info: ScenarioInfo {
            scenario_name: name.into(),
            max_players: 2,
            playable_width: 64.0,
            playable_height: 32.0,
            points: Vec::new(),
        },
        heightfield: Heightfield {
            width: vw,
            height: vh,
            cell_size: 1.0,
            heights,
            min_height: 9.0,
            max_height: 11.0,
        },
        impass: None,
        territory: None,
        cover: CoverGrid {
            width: 32,
            height: 16,
            cells: vec![COVER_CELL_OPEN; 32 * 16],
            objects: Vec::new(),
        },
        placed_entities: Vec::new(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    };
    map.set_water_marks(vec![WaterMark {
        x: -24.0,
        y: 10.0,
        z: 0.0,
    }]);
    map
}

#[test]
fn m79_water_depth_classes_follow_the_retail_thresholds() {
    assert_eq!(classify_water_depth(None), WaterDepthClass::Dry);
    assert_eq!(classify_water_depth(Some(0.03)), WaterDepthClass::Dry);
    assert_eq!(
        classify_water_depth(Some(SHALLOW_WATER_MIN_DEPTH_M + 0.01)),
        WaterDepthClass::Shallow
    );
    assert_eq!(classify_water_depth(Some(DEEP_WATER_DEPTH_M)), WaterDepthClass::Shallow);
    assert_eq!(
        classify_water_depth(Some(DEEP_WATER_DEPTH_M + 0.01)),
        WaterDepthClass::Deep
    );
}

#[test]
fn m79_ford_is_shallow_pool_is_deep_bank_is_dry() {
    let map = ford_map("m79-synthetic-ford-classes");
    assert_eq!(map.water_class_at(-26.0, 0.0), WaterDepthClass::Deep);
    assert!(map.is_deep_water(-26.0, 0.0));
    assert_eq!(map.water_class_at(-8.0, 0.0), WaterDepthClass::Shallow);
    assert!(!map.is_deep_water(-8.0, 0.0));
    assert_eq!(map.water_class_at(16.0, 0.0), WaterDepthClass::Dry);
}

/// BUG-444: the ford's open cells turn red; dry ground stays open; a sandbag cell in the
/// ford keeps its green cover.
#[test]
fn m79_shallow_water_is_negative_cover_and_keeps_positive_cover() {
    let mut map = ford_map("m79-synthetic-ford-cover");
    let (pw, ph) = (64.0, 32.0);
    let sandbag = map.cover.cell_index_at_world(-9.0, 1.0, pw, ph).unwrap();
    map.cover.cells[sandbag] = COVER_CELL_HEAVY;
    let stamped = map.stamp_shallow_water_negative_cover();
    assert!(stamped > 0, "the ford stamps red cells");
    assert!(map.cover.is_negative_cover_at_world(-8.0, -6.0, pw, ph), "shallow ford");
    assert!(map.cover.is_negative_cover_at_world(-4.0, 6.0, pw, ph), "shallow ford");
    assert_eq!(
        map.cover.cover_cell_at_world(-9.0, 1.0, pw, ph),
        COVER_CELL_HEAVY,
        "sandbags in the ford keep heavy cover"
    );
    assert!(!map.cover.is_negative_cover_at_world(16.0, 0.0, pw, ph), "dry ground");
    assert_eq!(map.cover.cover_cell_at_world(16.0, 0.0, pw, ph), COVER_CELL_OPEN);
    // Stamping again changes nothing.
    assert_eq!(map.stamp_shallow_water_negative_cover(), 0);
    assert_eq!(map.cover.cells.iter().filter(|&&c| c == COVER_CELL_NEGATIVE).count(), stamped);
}

/// Issue #118: a squad on a bridge was in the open water below it. The river under the deck
/// paints no red cover; the river beside the bridge does.
#[test]
fn water_under_a_bridge_deck_paints_no_red_cover() {
    let (pw, ph) = (64.0, 32.0);
    let red = |map: &ScenarioMap, x: f32, z: f32| map.cover.is_negative_cover_at_world(x, z, pw, ph);
    // From the dry bank at x = 0 out over the ford, its deck level with the bank.
    let mut map = ford_map("m79-synthetic-ford-bridge");
    map.placed_entities.push(crate::PlacedEntity {
        id: 5,
        ebp_name: "bridge_15_01".into(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [-8.0, 11.1 - 3.89, 0.0],
    });
    assert!(map.stamp_shallow_water_negative_cover() > 0);
    for x in [-15.0, -9.0, -3.0] {
        assert!(!red(&map, x, 1.0), "on the deck at {x}");
        assert!(red(&map, x, 9.0), "in the ford at {x}");
    }
    // The same deck sunk under the water keeps nobody dry.
    let mut sunk = ford_map("m79-synthetic-ford-sunk-bridge");
    sunk.placed_entities = map.placed_entities.clone();
    sunk.placed_entities[0].pos[1] = 9.8 - 3.89;
    sunk.stamp_shallow_water_negative_cover();
    assert!(red(&sunk, -9.0, 1.0));
}
