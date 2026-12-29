//! BUG-677: railway cars and the other large cover props close the ground they stand on.
use poz2_map::portable_math::PortableMath;
use super::*;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::movement::solid_props_tests::ranked_pool;
use poz2_map::{PlacedEntity, RETAIL_LARGE_COVER_PROPS, large_cover_prop};
use std::collections::BTreeMap;

/// The flat test map with one flat car across the line between the two bases, laid along z.
fn map_with_flat_car(yaw: f32) -> poz2_map::ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    let (s, c) = yaw.psin_cos();
    let ent = PlacedEntity {
        id: 7001,
        ebp_name: "cargo_03".into(),
        basis_x: [c, 0.0, -s],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [s, 0.0, c],
        pos: [0.0, 0.0, 0.0],
    };
    let f = poz2_map::large_cover_footprint(&ent).unwrap();
    map.cover.objects.push(poz2_map::CoverObject {
        entity_id: ent.id,
        x: f.x,
        z: f.z,
        tangent_x: f.tangent_x,
        tangent_z: f.tangent_z,
        normal_x: -f.tangent_z,
        normal_z: f.tangent_x,
        half_len: f.half_len,
        half_depth: f.half_depth,
        level: 2,
        crush_tier: poz2_map::CrushTier::Uncrushable,
        hp: 450.0,
        max_hp: 450.0,
        ..Default::default()
    });
    map.placed_entities.push(ent);
    map
}

fn car_world(yaw: f32) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        map_with_flat_car(yaw),
        ArmyStatsDb::default(),
        &MatchSetup {
            seed: 3,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.squads.clear();
    w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
    w
}

#[test]
fn soldiers_walk_round_a_flat_railway_car_and_take_cover_beside_it() {
    for yaw in [0.0f32, 0.6, 1.4] {
        let mut w = car_world(yaw);
        let car = w.nav.solids()[0];
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        // Straight through the middle of the car's long side.
        let (nx, nz) = (-car.tangent_z, car.tangent_x);
        gameplay_tests::place(&mut w, id, nx * -14.0, nz * -14.0);
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: nx * 14.0,
                z: nz * 14.0,
                facing: None,
            }],
        );
        let mut arrived = false;
        for _ in 0..40 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            assert!(
                !car.contains(sq.x, sq.z, 0.0),
                "yaw {yaw}: squad in the car"
            );
            for &(mx, mz) in &sq.slot_offsets {
                let (x, z) = (sq.x + mx, sq.z + mz);
                assert!(
                    !car.contains(x, z, 0.0),
                    "yaw {yaw}: a man stands in the car at ({x}, {z})"
                );
            }
            arrived |= dist_sq(sq.x, sq.z, nx * 14.0, nz * 14.0) < 9.0;
        }
        assert!(arrived, "yaw {yaw}: the squad never got round the car");
        // Cover spots offered at the car lie beside it, never in it.
        let slots = w.preview_cover_slots(0.0, 0.0, 0.0, 5);
        assert!(!slots.is_empty());
        for s in slots {
            assert!(
                !car.contains(s.0, s.1, 0.0),
                "yaw {yaw}: cover spot in the car"
            );
        }
    }
}

#[test]
fn a_railway_car_shot_to_pieces_opens_the_ground() {
    let mut w = car_world(0.0);
    assert!(w.nav.is_blocked_world_for(0.0, 0.0, NavAgent::Infantry));
    w.terrain_blast(
        0.0,
        2.0,
        3.0,
        200.0,
        battlefield_terrain::TerrainBlastKind::Explosive,
        None,
    );
    assert_eq!(w.nav.solids().len(), 1, "450 hitpoints outlast one shell");
    for _ in 0..3 {
        w.terrain_blast(
            0.0,
            2.0,
            3.0,
            200.0,
            battlefield_terrain::TerrainBlastKind::Explosive,
            None,
        );
    }
    assert!(w.nav.solids().is_empty());
    assert!(!w.nav.is_blocked_world_for(0.0, 0.0, NavAgent::Infantry));
    assert!(w.destroyed_props.contains(&7001));
}

/// Every row is the installed blueprint's simbox, `impass_ext` closes the ground to all, and
/// no uncrushable prop retail counts as cover and closes the ground under is left out.
#[test]
fn live_the_large_prop_table_matches_the_archive() {
    let Some(l) = live() else { return };
    let folders = poz2_map::EbpFolderIndex::build(&l.vfs);
    let mut seen = 0;
    for (stem, path) in &l.ebps {
        if !(path.starts_with("attrib/ebps/environment/")
            || path.starts_with("attrib/ebps/gameplay/"))
        {
            continue;
        }
        let rgd = l.rgd(path);
        let root = &rgd.root;
        let flag = |k: &str| {
            root.get_path(&["impass_ext", k])
                .and_then(poz2_rgd::RgdValue::as_bool)
                .unwrap_or(false)
        };
        let half = |axis: &str, what: &str| {
            root.get_path(&["entity_blueprint_ext", "simbox", what, axis])
                .and_then(poz2_rgd::RgdValue::as_f32)
                .unwrap_or(0.0)
        };
        let closes = ["land", "light_crush", "medium_crush", "heavy_crush"]
            .iter()
            .all(|k| flag(k));
        let (hx, hz) = (half("x", "scale"), half("z", "scale"));
        if let Some(row) = large_cover_prop(stem) {
            seen += 1;
            assert!(closes, "{path}: not closed to everyone");
            for (got, want) in [
                (row.half_x, hx),
                (row.half_z, hz),
                (row.off_x, half("x", "offset")),
                (row.off_z, half("z", "offset")),
                (row.half_height, half("y", "scale")),
            ] {
                assert!((got - want).abs() < 2e-3, "{path}: {got} vs retail {want}");
            }
            continue;
        }
        let known = poz2_map::retail_solid_prop(stem).is_some()
            || poz2_map::is_dense_tree_clump(stem)
            || poz2_map::retail_wall_prop(stem).is_some()
            || ["wall_ext", "vaultable_ext", "hold_ext", "strategic_point_ext"]
                .iter()
                .any(|e| root.get(e).is_some())
            // Single trunks: a tank passes them by the crush table.
            || path.contains("/trees_");
        let is_cover = poz2_map::classify_cover_prop(stem, folders.folder_of(stem)).is_some();
        assert!(
            !closes || known || !is_cover || hx.max(hz) < 1.0,
            "{path}: a large cover prop ({hx} x {hz} m) soldiers walk through"
        );
    }
    assert_eq!(seen, RETAIL_LARGE_COVER_PROPS.len());
}

/// All ranked maps: every large prop on the playable ground closes its whole turned box to
/// soldiers, the compiled grid of the game closes the same cells to everyone, and no cover
/// spot lies inside one.
#[test]
fn live_no_soldier_stands_in_a_large_prop_on_the_ranked_maps() {
    let Some(l) = live() else { return };
    let pool = ranked_pool(&l.vfs);
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let counts = commanders::commander_cards_tests::each(&pool, |(path, stem)| {
        let map = ScenarioMap::load_from_vfs(&l.vfs, path).expect("load map");
        let (retail, _) = poz2_map::load_compiled_impass(&l.vfs, &map).expect("compiled grid");
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
        let names: BTreeMap<u32, String> = map
            .placed_entities
            .iter()
            .map(|e| (e.id, poz2_map::walls::prop_stem(&e.ebp_name)))
            .collect();
        let w = SimWorld::from_map_with_setup(
            map,
            l.db.clone(),
            &MatchSetup {
                seed: 1,
                players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
            },
        );
        let on_map = |x: f32, z: f32| x.abs() < pw * 0.5 - 1.0 && z.abs() < ph * 0.5 - 1.0;
        let mut wrong: Vec<String> = Vec::new();
        for ent in &w.map.placed_entities {
            let Some(f) = poz2_map::large_cover_footprint(ent) else {
                continue;
            };
            if !on_map(f.x, f.z) {
                continue;
            }
            let name = &names[&ent.id];
            *by_name.entry(name.clone()).or_default() += 1;
            // Half-metre samples over the box.
            let (n, m) = ((f.half_len * 2.0) as i32, (f.half_depth * 2.0) as i32);
            for i in -n..=n {
                for j in -m..=m {
                    let (a, c) = (i as f32 * 0.5, j as f32 * 0.5);
                    let x = f.x + f.tangent_x * a - f.tangent_z * c;
                    let z = f.z + f.tangent_z * a + f.tangent_x * c;
                    if on_map(x, z) && w.nav.foot_wall_at(x, z).is_none() {
                        wrong.push(format!("{stem}: {name} {} is open at ({x}, {z})", ent.id));
                    }
                }
            }
            let r = f.half_len.phypot(f.half_depth).ceil() as i32 + 1;
            for dz in -r..=r {
                for dx in -r..=r {
                    let (x, z) = (f.x.floor() + 0.5 + dx as f32, f.z.floor() + 0.5 + dz as f32);
                    if !f.contains(x, z, 0.0) {
                        continue;
                    }
                    let Some(cell) = retail.cell_world(x, z, pw, ph) else {
                        continue;
                    };
                    if poz2_map::compiled_cell_blocks(cell) < Some(poz2_map::CrushTier::Uncrushable)
                    {
                        wrong.push(format!(
                            "{stem}: retail leaves {name} {} open at ({x}, {z}): {cell:#04x}",
                            ent.id
                        ));
                    }
                }
            }
            // A prop walled in by closed ground (the rubble fields off the edge of the streets)
            // has no side a man could stand on.
            let open = |p: f32| {
                (0..24).any(|k| {
                    let (s, c) = (k as f32 * std::f32::consts::TAU / 24.0).psin_cos();
                    let (x, z) = (f.x + s * p, f.z + c * p);
                    on_map(x, z)
                        && !f.contains(x, z, 0.5)
                        && !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry)
                })
            };
            if !(1..=10).any(|p| open(p as f32)) {
                *by_name.entry("(walled in)".into()).or_default() += 1;
                continue;
            }
            // Nobody takes cover off the battlefield, and one heap of bricks among many on
            // Highway to Baku has room for two men on it only.
            if !w.is_inside_playable(f.x, f.z) || (stem == "highwaybaku" && ent.id == 10429) {
                continue;
            }
            for (x, z, ..) in w.preview_cover_slots(f.x, f.z, 0.0, 6) {
                if f.contains(x, z, 0.0) {
                    wrong.push(format!(
                        "{stem}: cover spot ({x}, {z}) in {name} {}: {f:?}",
                        ent.id
                    ));
                }
            }
        }
        (stem.clone(), by_name, wrong)
    });
    let mut total: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, by_name, _) in &counts {
        for (k, v) in by_name {
            *total.entry(k).or_default() += v;
        }
    }
    println!("large props on the ranked maps: {total:?}");
    let wrong: Vec<&String> = counts.iter().flat_map(|c| &c.2).collect();
    assert!(
        wrong.is_empty(),
        "{} wrong places, first: {:#?}",
        wrong.len(),
        &wrong[..wrong.len().min(12)]
    );
    let rails = counts
        .iter()
        .find(|c| c.0.contains("rails_and_metal"))
        .expect("Rails and Metal is ranked");
    println!("{}: {:?}", rails.0, rails.1);
    assert!(rails.1.keys().any(|k| k.starts_with("cargo_0")));
}
