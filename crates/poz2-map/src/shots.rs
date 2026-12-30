//! What stops a bullet although it is cover: tall walls, fences and gates, goods wagons,
//! barrel stacks, thick bushes (issue #162).
//!
//! Retail marks them with `line_of_sight_ext/is_shot_blocking` (`AttribArchive.sga`
//! 4.0.24336.0). [`crate::solids`] carries the flag for the props that are no cover, and the
//! sim asked only that table: infantry behind the tall concrete wall of Port of Hamburg
//! (`concrete_l_04`) shot straight through it. The table below is every other
//! `attrib/ebps/environment/**` and `attrib/ebps/gameplay/**` blueprint that has the flag and
//! closes the ground (`impass_ext/land`), except houses (`hold_ext`) and hedgerows
//! ([`crate::is_heavy_hedgerow`]), which have rules of their own. Smoke, the top of an arch
//! and a walkable staircase leave the ground open and are not in it.
//!
//! The flag alone decides, not the height and not `does_block_line_of_sight`. Sandbags, low
//! stone walls and everything else with `vaultable_ext` lack it: men shoot over them. So do
//! some tall pieces (`concrete_m_03`, `wroughtiron_brick_m_01`), and some that hide what is
//! behind them (`cement_industrial_pillar`).
//!
//! The box is `entity_blueprint_ext/simbox`, as in [`crate::solids`].
//!
//! `poz2-sim/src/combat/shot_blockers_tests.rs` checks every row against the installed game.
//! Regenerate the rows with
//! `SHOT_BLOCKER_TABLE=1 cargo test -p poz2-sim live_shot_blocker_table -- --nocapture`.

use crate::{CrushTier, PlacedEntity, RetailSolidProp, SolidFootprint};

/// `(stem, half_x, half_z, off_x, off_z)` in metres, sorted by stem.
#[rustfmt::skip]
pub const RETAIL_SHOT_BLOCKERS: &[(&str, f32, f32, f32, f32)] = &[
    ("axis_hq_capturable", 7.964, 5.942, 0.004, 1.333),
    ("brick_rubble_wall_piece_01", 2.348, 0.296, 0.001, -0.001),
    ("brick_rubble_wall_piece_02", 2.472, 0.365, 0.0, 0.021),
    ("brick_rubble_wall_piece_03", 1.786, 0.317, 0.002, -0.027),
    ("brick_rubble_wall_piece_04", 2.528, 0.295, -0.001, 0.0),
    ("brickbuildingwall_01", 2.0, 0.8, 0.006, -0.307),
    ("brickwall_l_01", 0.991, 0.274, 0.002, 0.002),
    ("building_ruinedwall_01", 1.35, 0.2, -0.292, 0.086),
    ("building_wall_01", 4.35, 0.28, 0.023, 0.007),
    ("building_wall_02", 8.0, 0.5, 0.0, 0.0),
    ("building_wall_03", 4.0, 0.45, 0.0, 0.0),
    ("bush_row_09_snow_fall_sb", 3.121, 1.821, -0.11, 0.181),
    ("bush_row_09_snow_sb", 3.3, 1.5, 0.0, 0.2),
    ("bush_row_09_summer_sb", 3.3, 1.5, 0.0, 0.0),
    ("cargo_01", 1.65, 4.6, -0.009, -0.016),
    ("cargo_02", 1.56, 3.8, 0.002, 0.102),
    ("castle_cornerpost", 1.2, 1.2, 0.0, 0.0),
    ("castle_l_arch", 1.24, 1.055, 0.29, 0.002),
    ("castle_m_arch", 0.91, 0.92, -0.006, 0.0),
    ("castle_m_brick", 1.5, 0.82, 0.0, 0.0),
    ("castle_t_wall_01", 0.756, 0.73, 0.014, -0.03),
    ("castle_wall_turret", 0.75, 0.351, 0.0, 0.0),
    ("cathedral_wall_01", 6.292, 1.874, -0.048, 0.267),
    ("cathedral_wall_02", 3.52, 2.037, -1.104, -0.205),
    ("cemical_plant_wall", 3.9, 0.6, 0.0, 0.0),
    ("concrete_l_04", 2.092, 0.177, -0.092, -0.004),
    ("concrete_m_01", 2.174, 0.211, 0.082, 0.004),
    ("courtyard_l_01", 2.213, 1.296, 0.269, 0.0),
    ("dora_cargo_01", 1.607, 3.8, -0.008, 0.1),
    ("factory_l_02", 1.0, 9.263, -0.196, -1.136),
    ("fence_tall_01", 1.546, 0.268, 0.031, -0.013),
    ("fence_tall_02", 1.555, 0.405, -0.02, 0.084),
    ("fence_tall_gate", 1.682, 0.242, 0.142, 0.049),
    ("fence_tall_post", 0.148, 0.162, -0.007, 0.023),
    ("fence_wall_01", 1.756, 0.223, -0.011, -0.001),
    ("fortress_support_wall", 3.01, 0.98, -0.028, -0.078),
    ("fortress_wall_test_sp", 1.923, 0.536, 0.0, 0.002),
    ("fuel_barrel_stack_01", 2.073, 2.103, 0.0, 0.002),
    ("fuel_barrel_stack_02", 3.052, 2.071, -0.027, 0.0),
    ("hangar_wall_01", 4.985, 0.096, 0.0, 0.0),
    ("hawker_typhoon_aircraft_parked_targettable", 3.75, 5.364, 0.0, -1.437),
    ("haystack_l_02", 3.13, 3.1, 0.0, 0.0),
    ("high_plain_l_01", 1.923, 0.536, 0.0, 0.002),
    ("kroll_opera_house_wall_01", 3.87, 0.366, 0.95, -0.05),
    ("locomotive_steam", 1.4, 6.75, 0.002, 0.75),
    ("logstack_l_01", 3.8, 4.0, 0.09, 0.0),
    ("mausoleum_l_01", 1.659, 1.537, -0.002, -0.011),
    ("mausoleum_m_01", 1.69, 1.247, 0.042, 0.11),
    ("mausoleum_m_02", 1.707, 0.949, -0.014, -0.007),
    ("medieval_wall_high_01", 7.778, 1.506, 0.235, -0.008),
    ("medieval_wall_low_01", 6.085, 1.517, -0.295, 0.012),
    ("poznan_l_arch", 1.45, 1.15, 0.0, 0.0),
    ("poznan_l_brick", 3.0, 1.0, 0.0, 0.0),
    ("poznan_l_cornerpost", 1.2, 1.2, 0.0, 0.0),
    ("poznan_l_cornerpost_02", 1.2, 1.2, 0.0, 0.0),
    ("poznan_m_brick", 1.556, 0.82, -0.056, 0.0),
    ("rectangle_plaster_01", 1.45, 1.0, 0.0, 0.0),
    ("ruinedwall_01", 1.35, 0.2, -0.292, 0.086),
    ("ruinedwall_02", 1.888, 0.599, -0.25, -0.194),
    ("ruinedwall_03", 1.95, 1.8, 0.0, 0.0),
    ("ruinedwall_04", 3.4, 0.2, 0.0, -0.037),
    ("scrub_bush_red_m_01", 1.35, 2.41, 0.0, 0.0),
    ("solid_wood_gate_l", 0.991, 0.122, 0.043, -0.001),
    ("statue_lenin", 1.4, 1.4, 0.0, -0.34),
    ("stone_m_01", 1.556, 0.82, -0.056, 0.0),
    ("stone_m_cornerpost", 1.2, 1.2, -0.023, 0.02),
    ("stuka_aircraft_parked", 7.75, 6.364, 0.0, -1.437),
    ("stuka_aircraft_parked_targettable", 3.75, 5.364, 0.0, -1.437),
    ("support_medieval_castle", 3.0, 2.763, 0.0, -1.418),
    ("tall_brick", 1.556, 0.82, -0.056, 0.0),
    ("tall_left_01", 2.284, 0.942, -0.28, -0.024),
    ("tall_plain_l_01", 2.916, 0.558, 0.0, 0.0),
    ("tall_plaster", 1.556, 0.82, -0.056, 0.0),
    ("thick_bramble_01", 1.35, 2.41, 0.0, 0.0),
    ("town_l_01", 1.852, 1.852, -0.01, 0.017),
    ("train_car", 1.5, 6.5, -0.01, 0.0),
    ("train_engine", 1.7, 9.578, 0.0, 0.0),
    ("turbine_large_01", 3.0, 1.6, 0.11, -0.713),
    ("uboat_bunker_entrance", 3.8, 2.2, 0.0, 0.282),
    ("water_tower_01", 2.0, 2.0, 0.0, 0.0),
];

/// A placed prop that stops direct fire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotBlockerBox {
    pub footprint: SolidFootprint,
    /// Soldiers cannot stand in the box: it is a wall piece, a large cover prop or a solid
    /// prop. A bush or a haystack is walked into, and shot out of.
    pub closed: bool,
    /// A piece of a wall ([`crate::retail_wall_prop`]), laid end to end with others.
    pub wall: bool,
}

/// The box `ent` stops direct fire with, when its blueprint has `is_shot_blocking`. Houses
/// and hedgerows answer `None`.
pub fn retail_shot_blocker(ent: &PlacedEntity) -> Option<ShotBlockerBox> {
    let wall = crate::retail_wall_prop(&ent.ebp_name).is_some();
    if let Some(prop) = crate::standing_solid_prop(&ent.ebp_name) {
        return prop.shot_blocking.then(|| ShotBlockerBox {
            footprint: prop.footprint(ent),
            closed: true,
            wall,
        });
    }
    let stem = crate::walls::prop_stem(&ent.ebp_name);
    let i = RETAIL_SHOT_BLOCKERS
        .binary_search_by(|row| row.0.cmp(stem.as_str()))
        .ok()?;
    let (stem, half_x, half_z, off_x, off_z) = RETAIL_SHOT_BLOCKERS[i];
    let prop = RetailSolidProp {
        stem,
        half_x,
        half_z,
        off_x,
        off_z,
        half_height: 0.0,
        tier: CrushTier::Uncrushable,
        hp: 0.0,
        shot_blocking: true,
        sight_blocking: false,
    };
    Some(ShotBlockerBox {
        footprint: prop.footprint(ent),
        closed: wall || crate::large_cover_prop(&ent.ebp_name).is_some(),
        wall,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(stem: &str) -> PlacedEntity {
        PlacedEntity {
            id: 1,
            ebp_name: format!("environment/art_ambient/objects/walls/{stem}"),
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
            pos: [0.0; 3],
        }
    }

    #[test]
    fn the_table_is_sorted_and_overlaps_no_other_rule() {
        assert!(RETAIL_SHOT_BLOCKERS.windows(2).all(|w| w[0].0 < w[1].0));
        for (stem, hx, hz, ..) in RETAIL_SHOT_BLOCKERS {
            assert!(*hx > 0.0 && *hz > 0.0, "{stem}");
            assert!(crate::standing_solid_prop(stem).is_none(), "{stem}");
            assert!(!crate::is_heavy_hedgerow(stem), "{stem}");
        }
    }

    #[test]
    fn nothing_men_climb_over_stops_shots() {
        for (stem, .., vaultable) in crate::RETAIL_WALL_PROPS {
            assert!(
                !vaultable || retail_shot_blocker(&at(stem)).is_none(),
                "{stem} is low cover"
            );
        }
    }

    #[test]
    fn tall_walls_stop_shots_and_low_cover_does_not() {
        for stem in [
            "concrete_l_04",
            "concrete_m_01",
            "fence_tall_01",
            "fence_tall_02",
            "fence_wall_01",
            "brickwall_l_01",
            "building_wall_01",
            "tall_plaster",
            "train_car",
            "container_l_01",
            "movement_blocker_shot_block_only",
        ] {
            let b = retail_shot_blocker(&at(stem)).unwrap_or_else(|| panic!("{stem}"));
            assert!(b.closed, "{stem}");
        }
        assert!(!retail_shot_blocker(&at("scrub_bush_red_m_01")).unwrap().closed);
        for stem in [
            "sandbag_wall_01",
            "stone_low_rough",
            "low_brick_wall_01",
            "rough_m_01",
            "concrete_m_04",
            "fence_01",
            "brick_rubble_pile",
            // Tall, yet retail shoots past them.
            "concrete_m_03",
            "cement_industrial_pillar",
            "movement_blocker",
            "wild_hedge_01",
        ] {
            assert!(retail_shot_blocker(&at(stem)).is_none(), "{stem}");
        }
    }
}
