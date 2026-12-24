//! Milestone 75 (BUG-401): negative (red) cover is what the retail map paints in its
//! `TCVR` cover map, never every road. The live tests return early when the install is not
//! mounted.
use super::*;

fn mount() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

/// The raw `TCVR` body of a map: `(half-metre columns, rows, bytes)`.
fn tcvr(vfs: &poz2_vfs::Vfs, map: &ScenarioMap) -> (usize, usize, Vec<u8>) {
    let bytes = vfs.read(&format!("{}.sgb", map.vfs_base)).expect("sgb");
    let chunky = ChunkyFile::parse(&bytes).expect("chunky");
    let t = chunky
        .find_path(&["SCEN", "GEWD", "SMEG", "WRLD", "WLDI", "TCVR"])
        .expect("TCVR");
    let d = t.data;
    let tw = u32::from_le_bytes(d[4..8].try_into().unwrap()) as usize;
    let th = u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
    (tw * 2, th, d[12..12 + tw * th * 2].to_vec())
}

fn share(n: usize, of: usize) -> f32 {
    n as f32 / of.max(1) as f32
}

#[test]
fn m75_tcvr_bytes_name_their_type_cover_blueprints() {
    assert_eq!(tcvr_cover_cell(0), None, "unpainted");
    assert_eq!(tcvr_cover_cell(TCVR_HEAVY), Some(COVER_CELL_HEAVY));
    assert_eq!(tcvr_cover_cell(TCVR_LIGHT), Some(COVER_CELL_LIGHT));
    assert_eq!(tcvr_cover_cell(TCVR_NEGATIVE), Some(COVER_CELL_NEGATIVE));
    assert_eq!(tcvr_cover_cell(TCVR_WATER), Some(COVER_CELL_NEGATIVE));
    // Garrison, smoke and trench types are not ground the map paints for the sim.
    for v in [2, 3, 7, 8, 9, 96, 128] {
        assert_eq!(tcvr_cover_cell(v), None, "{v}");
    }
}

#[test]
fn m75_tcvr_seed_takes_the_painted_majority_of_each_cell() {
    // 2 x 2 source cells (4 x 2 half-metre bytes) onto a 2 x 1 grid.
    let mut data = vec![0u8; 12];
    data[0..4].copy_from_slice(&18u32.to_le_bytes());
    data[4..8].copy_from_slice(&2u32.to_le_bytes());
    data[8..12].copy_from_slice(&2u32.to_le_bytes());
    // Row 0: negative, negative | light, 0; row 1: negative, 0 | 0, 0.
    data.extend_from_slice(&[6, 6, 5, 0, 6, 0, 0, 0]);
    let mut cells = vec![0u8; 2];
    assert_eq!(seed_retail_tcvr_cover(&data, &mut cells, 2, 1), 1);
    assert_eq!(cells, vec![COVER_CELL_NEGATIVE, COVER_CELL_OPEN]);
    // Too short a chunk seeds nothing.
    assert_eq!(seed_retail_tcvr_cover(&data[..14], &mut cells, 2, 1), 0);
}

/// JD's playtest maps paint no negative cover at all, so the sim shows none; maps that do
/// paint it get it where it is painted, and the roads are not red.
#[test]
fn live_m75_negative_cover_matches_the_retail_painted_cover_map() {
    let Some(vfs) = mount() else { return };
    // (map, painted negative or water in retail)
    for (stem, painted) in [
        ("(2-4)_langres/langres", false),
        ("4p_minsk_pocket_frontline", true),
        ("8p_redball_express", true),
        ("8p_coh2_city_17_spring_frontline", true),
        ("2p_kholodnaya_ferma_spring_frontline", true),
        ("2p_faymonville_approach", true),
    ] {
        let map = ScenarioMap::load_from_vfs(&vfs, stem).expect(stem);
        let (w, h, body) = tcvr(&vfs, &map);
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let g = &map.cover;
        let red_retail = body
            .iter()
            .filter(|&&v| v == TCVR_NEGATIVE || v == TCVR_WATER)
            .count();
        assert_eq!(red_retail > 0, painted, "{stem}: {red_retail} painted");
        // Every red cell of the grid stands on painted negative or water ground, or (M79,
        // BUG-444) on shallow water the map does not paint.
        let mut red = 0usize;
        let mut red_painted = 0usize;
        let mut red_wet = 0usize;
        for gz in 0..g.height {
            for gx in 0..g.width {
                if g.cells[gz * g.width + gx] != COVER_CELL_NEGATIVE {
                    continue;
                }
                red += 1;
                let (wx, wz) = (
                    (gx as f32 + 0.5) / g.width as f32 * pw - pw * 0.5,
                    (gz as f32 + 0.5) / g.height as f32 * ph - ph * 0.5,
                );
                let cx = (((wx + pw * 0.5) / pw * w as f32) as usize).min(w - 1);
                let cz = (((wz + ph * 0.5) / ph * h as f32) as usize).min(h - 1);
                // A painted byte within one metre of the cell centre.
                let near = (cz.saturating_sub(2)..(cz + 3).min(h)).any(|z| {
                    (cx.saturating_sub(4)..(cx + 5).min(w)).any(|x| {
                        let v = body[z * w + x];
                        v == TCVR_NEGATIVE || v == TCVR_WATER
                    })
                });
                if near {
                    red_painted += 1;
                } else if map.water_class_at(wx, wz) != crate::WaterDepthClass::Dry {
                    red_wet += 1;
                }
            }
        }
        assert_eq!(red_painted + red_wet, red, "{stem}: red cells off painted ground");
        let red = red_painted;
        // Red covers about the painted area (a 2 m cell needs half of it painted).
        let painted_m2 = red_retail as f32 * 0.5;
        let red_m2 = red as f32 * (pw / g.width as f32) * (ph / g.height as f32);
        assert!(
            red_m2 <= painted_m2 * 1.2 + 8.0,
            "{stem}: {red_m2} m2 red, {painted_m2} m2 painted"
        );
        if painted {
            assert!(red_m2 >= painted_m2 * 0.5, "{stem}: {red_m2} of {painted_m2} m2");
        }
        // Road ribbons are not red by themselves: no more of their centre points are red
        // than of the whole map's playable ground, give or take.
        let mut road_pts = 0usize;
        let mut road_red = 0usize;
        for sp in map
            .terrain_splines
            .iter()
            .filter(|s| is_negative_cover_road_stem(&s.texture_stem))
        {
            for p in &sp.points {
                if p.x.abs() >= pw * 0.5 || p.z.abs() >= ph * 0.5 {
                    continue;
                }
                road_pts += 1;
                if g.is_negative_cover_at_world(p.x, p.z, pw, ph) {
                    road_red += 1;
                }
            }
        }
        let map_red = share(red, g.cells.len());
        assert!(
            share(road_red, road_pts) <= map_red * 3.0 + 0.05,
            "{stem}: {road_red}/{road_pts} road points red, map {map_red}"
        );
    }
}

/// On Red Ball Express the painted water lies in the river: the cover map is read in
/// engine row order.
#[test]
fn live_m75_red_ball_painted_water_lies_under_the_river() {
    let Some(vfs) = mount() else { return };
    let map = ScenarioMap::load_from_vfs(&vfs, "8p_redball_express").expect("red ball");
    let water = map.water_height().expect("one river plane");
    let (pw, ph) = (map.info.playable_width, map.info.playable_height);
    let (mut wet, mut n) = (0usize, 0usize);
    for gz in 0..map.cover.height {
        for gx in 0..map.cover.width {
            if map.cover.cells[gz * map.cover.width + gx] != COVER_CELL_NEGATIVE {
                continue;
            }
            n += 1;
            let wx = (gx as f32 + 0.5) / map.cover.width as f32 * pw - pw * 0.5;
            let wz = (gz as f32 + 0.5) / map.cover.height as f32 * ph - ph * 0.5;
            if map.heightfield.sample_world(wx, wz) < water {
                wet += 1;
            }
        }
    }
    assert!(n > 200, "{n} red cells");
    assert!(share(wet, n) > 0.9, "{wet}/{n} red cells under water");
}
