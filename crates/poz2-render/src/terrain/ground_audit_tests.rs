//! What the installed maps' frozen rivers and roads look like once built, and the same on
//! small maps made here.
use super::m20_ice_tests::basin_map;
use super::*;
use crate::garrison_render_tests::live_vfs;
use poz2_map::{TerrainSpline, TerrainSplinePoint, WaterMark};

/// Every multiplayer scenario of the installed game that `keep` wants, by name.
fn installed_maps(vfs: &Vfs, keep: impl Fn(&ScenarioMap) -> bool + Sync) -> Vec<ScenarioMap> {
    let bases: Vec<&str> = vfs
        .iter()
        .filter_map(|e| e.vfs_path.strip_suffix(".sgb"))
        .filter(|base| base.contains("/mp/") || base.contains("/pvp/"))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(base) = bases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    if let Ok(map) = ScenarioMap::load_from_vfs(vfs, &format!("{base}.sgb"))
                        && keep(&map)
                    {
                        found.lock().unwrap().push(map);
                    }
                }
            });
        }
    });
    let mut maps = found.into_inner().unwrap();
    maps.sort_by(|a, b| a.vfs_base.cmp(&b.vfs_base));
    maps
}

/// The corner of the grid at `(x, z)`.
fn corner_of(layout: &IceSheetLayout, x: f32, z: f32) -> (usize, usize) {
    let at = |v: f32, origin: f32| ((v - origin) / layout.cell_m).round() as usize;
    (at(x, layout.origin_x), at(z, layout.origin_z))
}

fn positions(mesh: &Mesh) -> &[[f32; 3]] {
    mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|a| a.as_float3()).expect("positions")
}

/// The sheet is one surface: each grid corner is drawn once, at one height, and no edge of a
/// cell is steep but where it goes into the bank.
fn assert_unbroken(name: &str, layout: &IceSheetLayout) {
    let mesh = build_ice_sheet_mesh(layout, |_| IceCellLook::Solid);
    let points = positions(&mesh);
    let drawn = (0..layout.plane.len()).filter(|&i| layout.is_drawn(i)).count();
    let indices: Vec<usize> = mesh.indices().expect("indices").iter().collect();
    assert_eq!(indices.len(), drawn * 6, "{name}: a cell of the ice is missing");
    let corners: HashSet<(i32, i32)> =
        points.iter().map(|p| ((p[0] * 8.0).round() as i32, (p[2] * 8.0).round() as i32)).collect();
    assert_eq!(corners.len(), points.len(), "{name}: the ice is torn");
    for t in indices.chunks(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (points[a], points[b]);
            if [a, b].iter().any(|p| layout.rim.contains_key(&corner_of(layout, p[0], p[2]))) {
                continue;
            }
            let slope = (a[1] - b[1]).abs() / (a[0] - b[0]).hypot(a[2] - b[2]);
            assert!(slope < 0.13, "{name}: a step of {slope} in the ice at {a:?}");
        }
    }
}

#[test]
fn every_winter_river_of_the_installed_maps_is_one_sheet_of_ice() {
    let Some(vfs) = live_vfs() else { return };
    let maps = installed_maps(&vfs, |map| scenario_uses_ice(&vfs, map) || map_is_winter(map));
    let mut frozen_by_paint = Vec::new();
    for map in &maps {
        let name = map.vfs_base.rsplit('/').next().unwrap_or("");
        let uses_ice = scenario_uses_ice(&vfs, map);
        let paint = map.painted_ice();
        let marks = map.water_marks();
        let Some(ice) = winter_ice_layout(map, uses_ice, paint.as_deref()) else {
            let wet = flood_water_cells(map).basins.len();
            assert_eq!(wet, 0, "{name}: water on a winter map, and no ice");
            continue;
        };
        let water = flood_water_cells(map);
        let mut painted_alone = 0;
        let (mut bare, mut open, mut sunk) = (0, 0, 0);
        let unpainted = winter_ice_layout(map, uses_ice, None);
        for i in 0..ice.plane.len() {
            let (x, z) = ice.cell_center(i);
            let Some(plane) = nearest_water_plane(&marks, x, z) else { continue };
            let ground = map.heightfield.sample_world(x, z);
            open += usize::from(water.plane_at(x, z).is_some() && plane - ground > ICE_MIN_DEPTH_M && !ice.is_frozen(i));
            if plane - ground < ICE_CORE_DEPTH_M {
                continue;
            }
            let painted = paint.as_deref().is_some_and(|p| p.at(x, z));
            bare += usize::from(painted && !ice.is_frozen(i));
            sunk += usize::from(ice.is_frozen(i) && ice.surface_at(x, z).unwrap() < ground);
            painted_alone += usize::from(painted && unpainted.as_ref().is_none_or(|u| !u.is_frozen(i)));
        }
        assert_eq!(bare, 0, "{name}: cells the map paints as ice show the river bed");
        assert_eq!(open, 0, "{name}: open water between the ice");
        assert!(sunk * 100 <= ice.frozen_count(), "{name}: {sunk} cells of the ice ran under the ground");
        assert_unbroken(name, &ice);
        // The water that lies under the ice must not come through it.
        let mut sheets = build_water_sheets(map);
        keep_water_under_ice(&mut sheets, &ice);
        for p in sheets.iter().flat_map(|s| &s.positions) {
            if let Some(surface) = ice.surface_at(p[0], p[2]) {
                assert!(p[1] < surface - 0.02, "{name}: water over the ice at {p:?}");
            }
        }
        if painted_alone > 0 {
            frozen_by_paint.push(name);
        }
    }
    // The rivers of issue #107, where the maps are installed.
    for stem in ["4p_rzhev_frontline", "6p_rzhev_frontline"] {
        let installed = maps.iter().any(|m| m.vfs_base.ends_with(stem));
        assert!(!installed || frozen_by_paint.contains(&stem), "{stem}: no river without a mark? {frozen_by_paint:?}");
    }
}

/// How far the rim of the drawn sheet hangs over the ground: the worst place, how many of its
/// corners show a face over 3 cm high, and how many there are.
fn rim_over_ground(map: &ScenarioMap, ice: &IceSheetLayout) -> (f32, usize, usize) {
    let (mut worst, mut shown, mut all) = (f32::MIN, 0, 0);
    for row in 1..ice.rows {
        for col in 1..ice.cols {
            let cells = [(1, 1), (0, 1), (1, 0), (0, 0)].map(|(dc, dr)| ice.index(col - dc, row - dr));
            if !cells.iter().any(|&i| ice.is_drawn(i)) || cells.iter().all(|&i| ice.is_ice(i)) {
                continue;
            }
            let (x, z) = (ice.origin_x + col as f32 * ice.cell_m, ice.origin_z + row as f32 * ice.cell_m);
            let over = ice.surface_at(x, z).unwrap() - map.heightfield.sample_world(x, z);
            worst = worst.max(over);
            shown += usize::from(over > 0.03);
            all += 1;
        }
    }
    (worst, shown, all)
}

/// The sheet runs into its banks. It ended in a staircase of square cells wherever the bank is
/// nearly level with the water, as at the ford of 6p_rzhev.
#[test]
fn no_frozen_river_of_the_installed_maps_ends_in_a_staircase() {
    let Some(vfs) = live_vfs() else { return };
    for map in installed_maps(&vfs, |map| scenario_uses_ice(&vfs, map) || map_is_winter(map)) {
        let name = map.vfs_base.rsplit('/').next().unwrap_or("");
        let paint = map.painted_ice();
        let Some(ice) = winter_ice_layout(&map, scenario_uses_ice(&vfs, &map), paint.as_deref()) else { continue };
        let (worst, shown, all) = rim_over_ground(&map, &ice);
        assert!(all == 0 || worst <= 0.0, "{name}: {shown} of {all} corners of the rim in the air, {worst:.2} m at most");
    }
}

/// [`basin_map`] with a second pool beside the first, off its water mark.
fn two_pools() -> ScenarioMap {
    let mut map = basin_map("snow_01");
    let n = map.heightfield.width;
    for row in 0..n {
        for col in 0..n {
            let (x, z) = (col as f32 * 2.0 - 32.0, row as f32 * 2.0 - 32.0);
            if (18.0..=28.0).contains(&x) && z.abs() <= 8.0 {
                map.heightfield.heights[row * n + col] = -1.5;
            }
        }
    }
    map
}

fn mark(x: f32, y: f32) -> WaterMark {
    WaterMark { x, y, z: 0.0 }
}

#[test]
fn ice_on_a_nearly_level_bank_goes_under_it() {
    // The ground lies two centimetres under the plane beyond the pool: too little to freeze.
    let mut map = basin_map("snow_01");
    map.heightfield.heights.iter_mut().filter(|h| **h == 0.0).for_each(|h| *h = -0.32);
    let ice = ice_sheet_layout_from_marks(&map, &[mark(0.0, -0.3)], None).expect("ice");
    let (worst, _, all) = rim_over_ground(&map, &ice);
    assert!(all > 20 && worst < 0.0 && worst > -0.05, "{worst} over {all} corners");
    assert_eq!(ice.surface_at(0.0, 0.0), Some(-0.3 + ICE_SURFACE_LIFT_M), "the pool itself stays level");
}

/// The ford of 6p_rzhev: its groove, a hand's width deep and three cells across, was a staircase
/// of white squares over the road.
#[test]
fn a_shallow_groove_holds_a_drift_and_a_shallow_pond_ice() {
    let mut map = basin_map("snow_01");
    let n = map.heightfield.width;
    for row in 0..n {
        for col in 0..n {
            let (x, z) = (col as f32 * 2.0 - 32.0, row as f32 * 2.0 - 32.0);
            let groove = (18.0..=22.0).contains(&x);
            let pond = (-30.0..=-16.0).contains(&x) && (-30.0..=-16.0).contains(&z);
            if groove || pond {
                map.heightfield.heights[row * n + col] = -0.43;
            }
        }
    }
    let everywhere = PaintedIce::new(64, 64, [64.0, 64.0], vec![true; 64 * 64]);
    let ice = ice_sheet_layout_from_marks(&map, &[mark(0.0, -0.3)], Some(&everywhere)).expect("ice");
    let cell = |x: f32, z: f32| ice.cell_at(x, z).unwrap();
    assert!(ice.is_drawn(cell(0.5, 0.5)) && ice.is_drawn(cell(-23.0, -23.0)), "the lake and the pond are ice");
    let groove = cell(20.5, 0.5);
    assert!(ice.is_frozen(groove) && !ice.is_drawn(groove), "the groove is frozen under its snow");

    let snow = build_ice_snow_mesh(&ice, |_| IceCellLook::Solid);
    let Some(bevy::render::mesh::VertexAttributeValues::Float32x4(colours)) = snow.attribute(Mesh::ATTRIBUTE_COLOR) else {
        panic!("colours")
    };
    let drift: Vec<(f32, f32)> =
        positions(&snow).iter().zip(colours).filter(|(p, _)| p[0] > 14.0).map(|(p, c)| (p[0], c[3])).collect();
    assert!(drift.iter().any(|&(x, cover)| x == 20.0 && cover > 0.8), "snow in the groove: {drift:?}");
    assert!(drift.iter().all(|&(x, cover)| (18.0..=22.0).contains(&x) || cover == 0.0), "none at its edge: {drift:?}");

    let mut water = [WaterSheet {
        positions: vec![[20.0, -0.3, 0.0], [0.0, -0.3, 0.0]],
        normals: Vec::new(),
        uvs: Vec::new(),
        colors: Vec::new(),
        indices: Vec::new(),
    }];
    keep_water_under_ice(&mut water, &ice);
    assert!(water[0].positions[0][1] < -0.43, "no water shows in the groove");
    assert_eq!(water[0].positions[1][1], -0.3, "nor does the lake's sink");
}

/// Ice painted over `x` from `from` on.
fn painted_from(from: i32) -> PaintedIce {
    let cells = (0..64 * 64).map(|i| i % 64 - 32 >= from).collect();
    PaintedIce::new(64, 64, [64.0, 64.0], cells)
}

#[test]
fn a_pool_cut_off_from_its_mark_freezes_where_the_map_paints_ice() {
    let map = two_pools();
    let marks = [mark(0.0, -0.3)];
    let at = |ice: &IceSheetLayout, x: f32| ice.is_frozen(ice.cell_at(x, 0.0).unwrap());
    let bare = ice_sheet_layout_from_marks(&map, &marks, None).expect("ice");
    assert!(at(&bare, 0.0) && !at(&bare, 23.0), "nothing says the second pool holds water");
    let painted = ice_sheet_layout_from_marks(&map, &marks, Some(&painted_from(12))).expect("ice");
    assert!(at(&painted, 0.0) && at(&painted, 23.0));
    assert!(!at(&painted, 14.0), "paint on the dry bank between them is no ice");
    assert_unbroken("two pools", &painted);
}

#[test]
fn the_ice_of_two_water_levels_meets_in_a_gentle_slope() {
    // One river under two marks, the east one a metre higher.
    let mut map = basin_map("snow_01");
    map.heightfield.heights.fill(-3.0);
    let marks = [mark(-20.0, -1.0), mark(20.0, 0.0)];
    let ice = ice_sheet_layout_from_marks(&map, &marks, None).expect("ice");
    assert_eq!(ice.frozen_count(), ice.plane.len());
    assert_unbroken("two levels", &ice);
    let y = |x: f32| ice.surface_at(x, 0.0).unwrap() - ICE_SURFACE_LIFT_M;
    assert_eq!(y(-10.0), -1.0, "the lower reach stays where its banks are");
    assert!((y(30.0) - 0.0).abs() < 0.01, "and so does the higher one farther up");
    assert!(y(6.0) > y(2.0) && y(12.0) > y(6.0));
    let mut water = [WaterSheet {
        positions: vec![[-10.0, -1.0, 0.0], [2.0, 0.0, 0.0], [30.0, 0.0, 0.0]],
        normals: Vec::new(),
        uvs: Vec::new(),
        colors: Vec::new(),
        indices: Vec::new(),
    }];
    keep_water_under_ice(&mut water, &ice);
    for p in &water[0].positions {
        assert!(p[1] < ice.surface_at(p[0], p[2]).unwrap() - 0.02, "{p:?}");
    }
    assert_eq!(water[0].positions[0][1], -1.0);
}

#[test]
fn units_stand_on_ice_the_simulation_knows_nothing_of() {
    use crate::ice_surface::SurfaceHeight;
    let mut map = two_pools();
    map.vfs_base = "test/two_pools".into();
    let ice = ice_sheet_layout_from_marks(&map, &[mark(0.0, -0.3)], Some(&painted_from(12))).expect("ice");
    let setup = poz2_sim::MatchSetup {
        seed: 5,
        players: vec![(0, poz2_sim::Faction::Soviet), (1, poz2_sim::Faction::Wehrmacht)],
    };
    let world = poz2_sim::SimWorld::from_map_with_setup(map, poz2_sim::ArmyStatsDb::defaults(), &setup);
    let bed = world.surface_at(23.0, 0.0);
    assert!(bed < -1.4, "no ice there for the simulation: {bed}");
    show_ice(world.map(), &ice);
    assert!((world.surface_at(23.0, 0.0) - (-0.3 + ICE_SURFACE_LIFT_M)).abs() < 1e-4, "on the ice");
    assert_eq!(world.surface_at(14.0, 0.0), world.height_at(14.0, 0.0), "the bank between is no ice");
}

fn road(length: f32) -> TerrainSpline {
    let point = |x: f32| TerrainSplinePoint { x, z: 20.0, width: 4.0, y_offset: 0.0 };
    TerrainSpline { texture_stem: "road".into(), tex_scale: 32.0, points: vec![point(-length * 0.5), point(length * 0.5)] }
}

/// The middle of the road at `x`: its colour and opacity as drawn.
fn drawn_at(map: &ScenarioMap, spline: &TerrainSpline, ramp: &[StripKey], x: f32) -> [f32; 4] {
    let geom = build_painted_ribbon(map, spline, 512, ramp).expect("a road");
    let mut colors: Vec<[f32; 4]> = geom.alpha.iter().map(|&a| [1.0, 1.0, 1.0, a]).collect();
    tint_ribbon(&mut colors, &geom.uvs, ramp);
    let near = |i: &usize| (geom.positions[*i][0] - x).abs() + (geom.uvs[*i][0] - 0.5).abs() * 4.0;
    let best = (0..colors.len()).min_by(|a, b| near(a).total_cmp(&near(b))).expect("vertices");
    assert!((geom.positions[best][0] - x).abs() < 0.3, "no row of vertices at {x}");
    colors[best]
}

#[test]
fn a_road_comes_and_goes_as_its_own_ramp_says() {
    let map = basin_map("mud_01");
    let spline = road(40.0);
    let key = |at, a| StripKey { at, rgba: [0.7, 0.6, 0.5, a] };
    let ramp = [key(0.0, 0.0), key(0.31, 0.9), key(0.62, 0.4), key(1.0, 0.0)];
    for (at, opacity) in [(0.0, 0.0), (0.31, 0.9), (0.62, 0.4), (1.0, 0.0)] {
        let [r, g, b, a] = drawn_at(&map, &spline, &ramp, at * 40.0 - 20.0);
        assert!((a - opacity).abs() < 0.02, "at {at}: {a}, not {opacity}");
        assert!((r - 0.7).abs() < 0.01 && (g - 0.6).abs() < 0.01 && (b - 0.5).abs() < 0.01, "{r} {g} {b}");
    }
    // A strip that is written without a ramp is laid as it is, and only its ends are soft.
    assert_eq!(drawn_at(&map, &spline, &[], 0.0), [1.0; 4]);
    assert!(drawn_at(&map, &spline, &[], -20.0)[3] < 0.01);
}

#[test]
fn every_road_of_the_installed_maps_has_its_ramp() {
    let Some(vfs) = live_vfs() else { return };
    let (mut strips, mut tinted, mut ends) = (0, 0, 0);
    for map in installed_maps(&vfs, |map| !map.terrain_splines.is_empty()) {
        let ramps = ScenarioPaint::of(&vfs, &map).ramps(&map.terrain_splines);
        for (spline, ramp) in map.terrain_splines.iter().zip(&ramps) {
            assert!(!ramp.is_empty(), "{}: {} at {:?} lost its ramp", map.vfs_base, spline.texture_stem, spline.points.first());
            strips += 1;
            tinted += usize::from(ramp.iter().any(|k| k.rgba[..3].iter().any(|&c| c < 0.9)));
            ends += usize::from(ramp[0].rgba[3] < 0.05 && ramp[ramp.len() - 1].rgba[3] < 0.05);
        }
    }
    assert!(strips == 0 || tinted > 0 && ends > 0, "{strips} strips, {tinted} tinted, {ends} with soft ends");
}

/// Issue #121: the port's smooth roads lay there as pink-white slabs cut off square.
#[test]
fn the_roads_of_hamburg_end_softly_and_are_no_paler_than_the_map_says() {
    let Some(vfs) = live_vfs() else { return };
    let Ok(map) = ScenarioMap::load_from_vfs(&vfs, "8p_port_of_hamburg") else { return };
    let ramps = ScenarioPaint::of(&vfs, &map).ramps(&map.terrain_splines);
    let mut seen = 0;
    for (spline, ramp) in map.terrain_splines.iter().zip(&ramps) {
        let fades = ramp.len() > 2 && ramp[0].rgba[3] == 0.0 && ramp[ramp.len() - 1].rgba[3] == 0.0;
        let Some(geom) = build_painted_ribbon(&map, spline, 512, ramp).filter(|_| fades) else { continue };
        let mut colors: Vec<[f32; 4]> = geom.alpha.iter().map(|&a| [1.0, 1.0, 1.0, a]).collect();
        tint_ribbon(&mut colors, &geom.uvs, ramp);
        let far = geom.uvs.iter().map(|uv| uv[1]).fold(0.0, f32::max);
        let most: [f32; 4] = std::array::from_fn(|k| ramp.iter().map(|key| key.rgba[k]).fold(0.0, f32::max));
        for (uv, c) in geom.uvs.iter().zip(&colors) {
            assert!((0..4).all(|k| c[k] <= most[k] + 1e-3), "{}: {c:?} over {most:?}", spline.texture_stem);
            if uv[1] < 1e-4 || uv[1] > far - 1e-4 {
                assert!(c[3] < 0.02, "{}: a square end, {c:?}", spline.texture_stem);
            }
        }
        seen += 1;
    }
    assert!(seen > 20, "{seen} roads fade out at both ends");
}

/// Issue #118: every bridge of the installed maps meets its banks, and whoever may walk along
/// it stands on its deck. `german_industry_test_map` shows off five that lead nowhere.
#[test]
fn live_every_bridge_deck_of_the_installed_maps_meets_its_banks() {
    let Some(vfs) = live_vfs() else { return };
    let is_bridge = |e: &poz2_map::PlacedEntity| poz2_sim::construction::bridges::retail_bridge(&e.ebp_name).is_some();
    let mut seen = 0;
    for map in installed_maps(&vfs, |map| map.placed_entities.iter().any(is_bridge)) {
        let name = map.vfs_base.rsplit('/').next().unwrap_or("");
        if name.contains("german_industry_test_map") {
            continue;
        }
        let half = [map.info.playable_width * 0.5, map.info.playable_height * 0.5];
        let decks = map.decks();
        let nav = poz2_sim::NavGrid::from_map(&map);
        for ent in map.placed_entities.iter().filter(|e| is_bridge(e)) {
            let mesh = poz2_map::retail_walk_deck(&ent.ebp_name).unwrap_or_else(|| panic!("{}", ent.ebp_name));
            let along = |v: &[f32; 3]| -v[0];
            let ends = mesh.vertices.iter().map(along).fold([f32::MAX, f32::MIN], |[a, b], v| [a.min(v), b.max(v)]);
            let lowest = mesh.vertices.iter().map(|v| v[1]).fold(f32::MAX, f32::min) * ent.basis_y[1] + ent.pos[1];
            let at = |d: f32| (ent.pos[0] + ent.basis_x[0] * d, ent.pos[2] + ent.basis_x[2] * d);
            let inside = |(x, z): (f32, f32)| x.abs() < half[0] && z.abs() < half[1];
            if !ends.iter().all(|&d| inside(at(d))) {
                continue;
            }
            seen += 1;
            assert!(decks.entity_ids().any(|id| id == ent.id), "{name}: {} at {:?} meets no bank", ent.ebp_name, ent.pos);
            for k in 0..=40 {
                let d = ends[0] + 0.2 + (ends[1] - ends[0] - 0.4) * k as f32 / 40.0;
                let (x, z) = at(d);
                if nav.is_blocked_world_for(x, z, poz2_sim::NavAgent::Infantry) {
                    continue;
                }
                let deck = decks.height_at(x, z, |_| true).unwrap_or(f32::MIN);
                let surface = deck.max(map.heightfield.sample_world(x, z));
                assert!(surface > lowest - 0.6, "{name}: {} has a hole at ({x}, {z}): {surface}, not {lowest}", ent.ebp_name);
            }
        }
    }
    assert!(seen > 20, "{seen} bridges");
}

/// Issue #118 as reported: units crossed the port's bridges ten metres down, in the canal.
#[test]
fn live_units_cross_hamburg_bridges_on_the_deck() {
    use crate::ice_surface::SurfaceHeight;
    let Some(vfs) = live_vfs() else { return };
    for name in ["6p_port_of_hamburg", "8p_port_of_hamburg"] {
        let Ok(map) = ScenarioMap::load_from_vfs(&vfs, &format!("{name}.sgb")) else { continue };
        let setup = poz2_sim::MatchSetup {
            seed: 5,
            // Friends on both banks: the guns of an enemy base reach one of the bridges.
            players: vec![(0, poz2_sim::Faction::Soviet), (0, poz2_sim::Faction::Soviet)],
        };
        let mut world = poz2_sim::SimWorld::from_map_with_setup(map, poz2_sim::ArmyStatsDb::defaults(), &setup);
        world.squads.clear();
        world.continue_after_victory = true;
        assert!(!world.bridges.is_empty(), "{name}");
        for bridge in world.bridges.clone() {
            let [from, to] = bridge.ends();
            let past = |a: (f32, f32), b: (f32, f32)| {
                let n = (a.0 - b.0).hypot(a.1 - b.1);
                (a.0 + (a.0 - b.0) / n * 5.0, a.1 + (a.1 - b.1) / n * 5.0)
            };
            let (start, goal) = (past(from, to), past(to, from));
            let nav = world.nav_grid();
            if [start, goal].iter().any(|p| nav.is_blocked_world_for(p.0, p.1, poz2_sim::NavAgent::Infantry)) {
                continue;
            }
            let id = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).unwrap();
            let squad = world.squads.get_mut(&id).unwrap();
            (squad.x, squad.z) = start;
            world.apply_commands(0, &[poz2_sim::SimCommand::Move { squad_id: id, x: goal.0, z: goal.1, facing: None }]);
            let bank = world.height_at(start.0, start.1).min(world.height_at(goal.0, goal.1));
            let mut on_it = 0;
            for _ in 0..60 * poz2_sim::SIM_TICK_HZ {
                world.step();
                let squad = world.squads.get(&id).unwrap_or_else(|| panic!("{name}: lost on {bridge:?}, {on_it} ticks out"));
                let (x, z) = (squad.x, squad.z);
                if bridge.contains(x, z) {
                    on_it += 1;
                    let y = world.surface_at(x, z);
                    assert!(y > bank - 0.6, "{name}: {y} on a bridge whose banks lie at {bank}");
                    assert!(!world.negative_cover_at(x, z), "{name}: in the water at ({x}, {z})");
                }
                if (x - goal.0).hypot(z - goal.1) < 3.0 {
                    break;
                }
            }
            assert!(on_it > 20, "{name}: the squad went another way round {}", bridge.ebp);
            world.squads.remove(&id);
        }
    }
}
