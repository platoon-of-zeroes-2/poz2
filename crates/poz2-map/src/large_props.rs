//! Large props soldiers cannot walk through although the game counts them as cover (BUG-677):
//! railway cars and engines, wrecked buses, fallen factory halls, rubble barricades, statues,
//! water towers, broken gun turrets.
//!
//! [`crate::solids`] lists the props that close the ground and are no cover. A cover prop kept
//! its own stamp instead, and the ones no name rule knew got a generic 3 x 2 m box soldiers
//! walk over like a crate: a squad stood inside a flat railway car. Every blueprint here has
//! `impass_ext/land` and all three crush flags (nothing drives through it), no wall, house or
//! capture point extension, and is at least 2 m long. Its box is `entity_blueprint_ext/simbox`,
//! the box the game stamps into the grid it paths on. Single tree trunks stay with
//! [`crate::crush`], stands of trees with [`crate::clumps`].
//!
//! The walkable twin of the flat car (`cargo_03_walkable`) has `impass_ext/land` off and a
//! `walkable_surface_ext`: soldiers climb on it in retail too, so it is not here.
//!
//! `poz2-sim/src/large_props_tests.rs` checks the table against the installed game and
//! every placed one against the compiled grid of the 44 ranked maps.

use crate::{CrushTier, PlacedEntity, RetailSolidProp, SolidFootprint};

/// `(stem, half_x, half_z, off_x, off_z, half_height)` in metres, sorted by stem.
#[rustfmt::skip]
pub const RETAIL_LARGE_COVER_PROPS: &[(&str, f32, f32, f32, f32, f32)] = &[
    ("barmaley_fountain_statue", 1.7, 1.7, 0.0, 0.0, 2.65),
    ("barricade_targettable", 4.1, 1.0, 0.0, 0.0, 1.2),
    ("belgian_gate_01", 1.958, 2.42, -0.004, 0.0, 1.69),
    ("belgian_gate_targettable", 1.958, 2.42, -0.004, 0.0, 1.69),
    ("building_rubble_l", 3.35, 2.5, 0.05, 0.0, 0.6),
    ("building_wall_01", 4.35, 0.28, 0.023, 0.007, 5.8),
    ("building_wall_02", 8.0, 0.5, 0.0, 0.0, 8.029),
    ("building_wall_03", 4.0, 0.45, 0.0, 0.0, 5.2),
    ("buried_bunker_wreck", 5.2, 6.8, 0.483, -0.614, 4.188),
    ("burnt_bus_01", 1.5, 4.2, 0.002, -0.025, 1.634),
    ("cargo_01", 1.65, 4.6, -0.009, -0.016, 2.468),
    ("cargo_02", 1.56, 3.8, 0.002, 0.102, 1.451),
    ("cargo_03", 1.563, 4.847, -0.024, -0.028, 0.7),
    ("castle_cornerpost", 1.2, 1.2, 0.0, 0.0, 5.75),
    ("castle_l_arch", 1.24, 1.055, 0.29, 0.002, 3.48),
    ("cathedral_wall_01", 6.292, 1.874, -0.048, 0.267, 10.579),
    ("cathedral_wall_02", 3.52, 2.037, -1.104, -0.205, 12.345),
    ("cemical_plant_wall", 3.9, 0.6, 0.0, 0.0, 6.908),
    ("courtyard_l_01", 2.213, 1.296, 0.269, 0.0, 3.963),
    ("dora_cargo_01", 1.607, 3.8, -0.008, 0.1, 1.35),
    ("factory_catwalk", 0.52, 1.16, -0.04, 0.03, 4.0),
    ("factory_l_02", 1.0, 9.263, -0.196, -1.136, 5.11),
    ("forest_heavy_barricade", 2.9, 1.658, 0.0, -0.36, 0.966),
    ("frozen_panzer_iv", 1.8, 3.25, 0.05, -0.2, 1.55),
    ("fuel_barrel_stack_01", 2.073, 2.103, 0.0, 0.002, 2.339),
    ("fuel_barrel_stack_02", 3.052, 2.071, -0.027, 0.0, 1.554),
    ("gate_left", 3.511, 0.643, 0.0, 0.0, 3.119),
    ("gate_right", 3.52, 0.65, 0.0, 0.04, 2.921),
    ("ibeam", 5.068, 0.186, 0.0, 0.0, 0.145),
    ("industrial_brick_debris_s_02", 3.625, 2.052, 0.134, -0.324, 1.394),
    ("industrial_debris_01", 1.75, 7.159, -0.291, -0.29, 1.234),
    ("industrial_debris_02", 3.782, 2.552, -0.09, 0.228, 1.234),
    ("industrial_debris_s_03", 3.45, 2.0, -0.128, -0.25, 0.88),
    ("kroll_opera_house_wall_01", 3.87, 0.366, 0.95, -0.05, 7.529),
    ("locomotive_steam", 1.4, 6.75, 0.002, 0.75, 2.2),
    ("medieval_wall_high_01", 7.778, 1.506, 0.235, -0.008, 3.112),
    ("medieval_wall_low_01", 6.085, 1.517, -0.295, 0.012, 2.735),
    ("mobile_radar", 1.377, 1.785, -0.397, -0.21, 1.746),
    ("mobile_radar_m11", 1.377, 1.785, -0.397, -0.21, 1.746),
    ("mp_trench_01", 4.817, 0.99, -0.022, -1.804, 1.952),
    ("pantherturm_wreck", 3.621, 4.766, 0.075, -0.342, 2.843),
    ("poznan_l_arch", 1.45, 1.15, 0.0, 0.0, 3.5),
    ("poznan_l_cornerpost", 1.2, 1.2, 0.0, 0.0, 5.75),
    ("poznan_l_cornerpost_02", 1.2, 1.2, 0.0, 0.0, 5.75),
    ("rectangle_plaster_01", 1.45, 1.0, 0.0, 0.0, 7.112),
    ("road_barrier", 2.8, 0.8, 0.0, 0.0, 2.151),
    ("rubble_barricade_double_01", 4.1, 1.0, 0.0, 0.0, 1.2),
    ("rubble_barricade_double_cnd", 4.1, 1.0, 0.0, 0.0, 1.2),
    ("rubble_barricade_double_convoy", 4.1, 1.0, 0.0, 0.0, 1.2),
    ("rubble_barricade_heavy_01", 1.832, 0.884, 0.135, -0.107, 1.232),
    ("rubble_barricade_heavy_02", 2.013, 0.684, 0.156, -0.084, 1.15),
    ("rubble_barricade_selectable", 4.1, 1.0, 0.0, 0.0, 1.2),
    ("soviet_tank_trap_01", 0.26, 1.1, 0.0, 0.25, 2.33),
    ("statue_lenin", 1.4, 1.4, 0.0, -0.34, 6.0),
    ("stone_debris_s_02", 3.625, 2.052, 0.134, -0.324, 1.394),
    ("stone_m_cornerpost", 1.2, 1.2, -0.023, 0.02, 5.75),
    ("town_l_01", 1.852, 1.852, -0.01, 0.017, 5.804),
    ("train_car", 1.5, 6.5, -0.01, 0.0, 2.187),
    ("train_engine", 1.7, 9.578, 0.0, 0.0, 2.659),
    ("uboat_bunker_entrance", 3.8, 2.2, 0.0, 0.282, 5.931),
    ("water_tower_01", 2.0, 2.0, 0.0, 0.0, 7.5),
];

/// How far (m) past the box the cover of a large prop reaches: men along its sides.
pub const LARGE_PROP_COVER_SKIRT_M: f32 = 1.5;

/// The box of `ebp_name` when it is a large prop that is cover and closes the ground.
///
/// `hp` is 0: its hitpoints are the cover object's, and the box goes when that breaks.
pub fn large_cover_prop(ebp_name: &str) -> Option<RetailSolidProp> {
    let stem = crate::walls::prop_stem(ebp_name);
    let i = RETAIL_LARGE_COVER_PROPS
        .binary_search_by(|row| row.0.cmp(stem.as_str()))
        .ok()?;
    let (stem, half_x, half_z, off_x, off_z, half_height) = RETAIL_LARGE_COVER_PROPS[i];
    Some(RetailSolidProp {
        stem,
        half_x,
        half_z,
        off_x,
        off_z,
        half_height,
        tier: CrushTier::Uncrushable,
        hp: 0.0,
        shot_blocking: false,
        sight_blocking: false,
    })
}

/// The ground a placed large prop closes, its tangent along the longer side.
pub fn large_cover_footprint(ent: &PlacedEntity) -> Option<SolidFootprint> {
    let f = large_cover_prop(&ent.ebp_name)?.footprint(ent);
    if f.half_len >= f.half_depth {
        return Some(f);
    }
    Some(SolidFootprint {
        tangent_x: -f.tangent_z,
        tangent_z: f.tangent_x,
        half_len: f.half_depth,
        half_depth: f.half_len,
        ..f
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_and_overlaps_no_other_rule() {
        assert!(RETAIL_LARGE_COVER_PROPS.windows(2).all(|w| w[0].0 < w[1].0));
        for (stem, hx, hz, ..) in RETAIL_LARGE_COVER_PROPS {
            assert!(hx.max(*hz) >= 1.0 && hx.min(*hz) > 0.0, "{stem}");
            assert!(crate::retail_solid_prop(stem).is_none(), "{stem}");
            assert!(!crate::is_dense_tree_clump(stem), "{stem}");
        }
    }

    #[test]
    fn a_flat_car_is_a_box_along_its_length() {
        let mut ent = PlacedEntity {
            id: 1,
            ebp_name: "environment/art_ambient/objects/railroads/cargo_03".into(),
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
            pos: [10.0, 0.0, 20.0],
        };
        let f = large_cover_footprint(&ent).expect("a large prop");
        assert!(f.half_len > 4.8 && f.half_depth < 1.6);
        assert!(f.contains(10.0, 24.5, 0.0) && !f.contains(14.5, 20.0, 0.0));
        // Turned a quarter: the car lies along x.
        (ent.basis_x, ent.basis_z) = ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        let f = large_cover_footprint(&ent).expect("a large prop");
        assert!(f.contains(14.5, 20.0, 0.0) && !f.contains(10.0, 24.5, 0.0));
        ent.ebp_name = "cargo_03_walkable".into();
        assert!(large_cover_footprint(&ent).is_none());
    }
}
