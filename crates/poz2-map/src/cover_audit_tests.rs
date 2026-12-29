//! Milestone 75 (BUG-401): negative (red) cover is what the retail map paints in its
//! `TCVR` cover map, never every road. The live tests return early when the install is not
//! mounted.
use super::*;

fn mount() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

/// The body of a map's `TCVR` chunk, as the file has it.
fn tcvr_body(vfs: &poz2_vfs::Vfs, vfs_base: &str) -> Vec<u8> {
    let bytes = vfs.read(&format!("{vfs_base}.sgb")).expect("sgb");
    let chunky = ChunkyFile::parse(&bytes).expect("chunky");
    let t = chunky.find_path(&["SCEN", "GEWD", "SMEG", "WRLD", "WLDI", "TCVR"]).expect("TCVR");
    t.data.to_vec()
}

/// What a map paints: `(columns, rows, bytes)`, a metre each, rows from engine `-Z`. Decoded
/// here on its own, so the reader of the game is checked and not repeated.
fn tcvr(vfs: &poz2_vfs::Vfs, map: &ScenarioMap) -> (usize, usize, Vec<u8>) {
    let d = tcvr_body(vfs, &map.vfs_base);
    let cols = u32::from_le_bytes(d[4..8].try_into().unwrap()) as usize;
    let rows = u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
    let cells = d[12..12 + cols * rows].chunks(cols).rev().flatten().copied().collect();
    (cols, rows, cells)
}

/// A `TCVR` body: both grids, rows as the file has them.
fn tcvr_chunk(cols: usize, ground: &[u8], under: &[u8]) -> Vec<u8> {
    let head = |n: usize| (n as u32).to_le_bytes();
    let rows = ground.len() / cols;
    let mut data = 18u32.to_le_bytes().to_vec();
    for grid in [ground, under] {
        data.extend(head(cols));
        data.extend(head(rows));
        data.extend_from_slice(grid);
    }
    data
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
    // 4 x 2 painted metres onto a 2 x 1 grid; the ground under them is painted another way.
    let data = tcvr_chunk(4, &[6, 0, 0, 0, 6, 6, 5, 0], &[5; 8]);
    let mut cells = vec![0u8; 2];
    assert_eq!(seed_retail_tcvr_cover(&data, &mut cells, 2, 1), 1);
    assert_eq!(cells, vec![COVER_CELL_NEGATIVE, COVER_CELL_OPEN]);
    // A chunk cut short in its first grid seeds nothing.
    assert_eq!(seed_retail_tcvr_cover(&data[..19], &mut cells, 2, 1), 0);
    assert_eq!(seed_retail_tcvr_cover(&data[..10], &mut cells, 2, 1), 0);
}

/// One byte a metre, the file's first row at the engine's far end, and only the first grid.
#[test]
fn the_painted_cover_map_is_two_planes_of_metre_cells_with_relic_rows() {
    let mut ground = [0u8; 12];
    ground[1] = TCVR_HEAVY;
    let data = tcvr_chunk(4, &ground, &[TCVR_WATER; 12]);
    let grid = crate::type_cover::read_type_cover(&data).expect("two grids");
    assert_eq!((grid.cols, grid.rows), (4, 3));
    let painted: Vec<usize> = (0..12).filter(|&i| grid.cells[i] != 0).collect();
    assert_eq!(painted, [2 * 4 + 1], "second column of the last engine row");
    let mut cells = vec![0u8; 12];
    assert_eq!(seed_retail_tcvr_cover(&data, &mut cells, 4, 3), 1);
    assert_eq!(cells[2 * 4 + 1], COVER_CELL_HEAVY);
}

/// Some maps paint no negative cover at all, so the sim shows none; maps that do paint it get
/// it where it is painted, on their roads as anywhere else.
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
                // A painted byte within two metres of the cell centre.
                let near = (cz.saturating_sub(2)..(cz + 3).min(h)).any(|z| {
                    (cx.saturating_sub(2)..(cx + 3).min(w)).any(|x| {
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
        let painted_m2 = red_retail as f32 * (pw / w as f32) * (ph / h as f32);
        let red_m2 = red as f32 * (pw / g.width as f32) * (ph / g.height as f32);
        assert!(
            red_m2 <= painted_m2 * 1.2 + 8.0,
            "{stem}: {red_m2} m2 red, {painted_m2} m2 painted"
        );
        if painted {
            assert!(red_m2 >= painted_m2 * 0.5, "{stem}: {red_m2} of {painted_m2} m2");
        }
        // Road ribbons are not red by themselves: a road's centre is red where retail paints
        // the ground round it, and nowhere else.
        let mut road_pts = 0usize;
        for sp in map.terrain_splines.iter().filter(|s| is_negative_cover_road_stem(&s.texture_stem)) {
            for p in &sp.points {
                if p.x.abs() >= pw * 0.5 || p.z.abs() >= ph * 0.5 {
                    continue;
                }
                road_pts += 1;
                if !g.is_negative_cover_at_world(p.x, p.z, pw, ph) {
                    continue;
                }
                let (col, row) = (
                    ((p.x / pw + 0.5) * w as f32) as usize,
                    ((p.z / ph + 0.5) * h as f32) as usize,
                );
                let painted_near = (row.saturating_sub(3)..(row + 4).min(h)).any(|z| {
                    (col.saturating_sub(3)..(col + 4).min(w))
                        .any(|x| matches!(body[z * w + x], TCVR_NEGATIVE | TCVR_WATER))
                });
                let wet = [-2.0, 0.0, 2.0].iter().any(|dx| {
                    [-2.0, 0.0, 2.0]
                        .iter()
                        .any(|dz| map.water_class_at(p.x + dx, p.z + dz) != crate::WaterDepthClass::Dry)
                });
                assert!(painted_near || wet, "{stem}: red road at ({}, {}) on unpainted ground", p.x, p.z);
            }
        }
        assert!(road_pts > 0, "{stem}: no road");
    }
}

/// Every multiplayer map of the installed game: the `.sgb` stems of its `TCVR` owners.
fn official_bases(vfs: &poz2_vfs::Vfs) -> Vec<String> {
    let mut bases: Vec<String> = vfs
        .iter()
        .filter_map(|e| e.vfs_path.strip_suffix(".sgb"))
        .filter(|base| base.contains("/mp/") || base.contains("/pvp/"))
        .map(str::to_string)
        .collect();
    bases.sort_unstable();
    bases
}

#[test]
fn live_every_official_map_has_two_cover_planes() {
    let Some(vfs) = mount() else { return };
    let bases = official_bases(&vfs);
    assert!(bases.len() > 50, "{} maps", bases.len());
    for base in bases {
        let d = tcvr_body(&vfs, &base);
        let number = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize;
        let n = number(4) * number(8);
        assert_eq!(d.len(), 12 + n + 8 + n, "{base}");
        assert_eq!((number(12 + n), number(16 + n)), (number(4), number(8)), "{base}");
    }
}

/// Painted water lies under the water planes: the grid is read the right way round and at the
/// right scale. Read with half-metre columns only one cell in seven did.
#[test]
fn live_painted_water_lies_under_the_water_plane() {
    let Some(vfs) = mount() else { return };
    let (mut wet, mut all, mut maps) = (0usize, 0usize, 0usize);
    for base in official_bases(&vfs) {
        let Ok(map) = ScenarioMap::load_from_vfs(&vfs, &format!("{base}.sgb")) else { continue };
        if map.water_marks().is_empty() {
            continue;
        }
        let grid = crate::type_cover::read_type_cover(&tcvr_body(&vfs, &base)).expect("grid");
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let (mut n, mut under) = (0usize, 0usize);
        for (i, _) in grid.cells.iter().enumerate().filter(|(_, v)| **v == TCVR_WATER) {
            let x = ((i % grid.cols) as f32 + 0.5) / grid.cols as f32 * pw - pw * 0.5;
            let z = ((i / grid.cols) as f32 + 0.5) / grid.rows as f32 * ph - ph * 0.5;
            n += 1;
            under += usize::from(map.water_plane_at(x, z).is_some_and(|y| map.heightfield.sample_world(x, z) < y));
        }
        if n > 200 {
            (wet, all, maps) = (wet + under, all + n, maps + 1);
        }
    }
    assert!(maps > 20, "{maps} maps with painted water");
    // Two abandoned drafts in the archives paint their water on ground that was raised since.
    assert!(share(wet, all) > 0.9, "{wet}/{all} painted water cells under the water plane");
}

/// Issue #124: every prop on a map carries its blueprint's cover flags, and every cover cell
/// a prop stamped lies within the reach it names (`halo_m`), so a man on it is judged by it.
#[test]
fn live_stamped_cover_cells_belong_to_a_prop() {
    let Some(vfs) = mount() else { return };
    let (mut one_sided, mut all_round) = (0, 0);
    for stem in ["(2-4)_langres/langres", "2p_faymonville_approach"] {
        let map = ScenarioMap::load_from_vfs(&vfs, stem).expect(stem);
        let names: HashMap<u32, &str> =
            map.placed_entities.iter().map(|e| (e.id, e.ebp_name.as_str())).collect();
        for o in &map.cover.objects {
            let name = names[&o.entity_id];
            assert_eq!((o.directional, o.shoot_through), retail_cover_sides(name), "{name}");
            if o.directional {
                one_sided += 1;
            } else {
                all_round += 1;
            }
        }
        let (gw, gh) = (map.cover.width, map.cover.height);
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let mut painted = vec![0u8; gw * gh];
        seed_retail_tcvr_cover(&tcvr_body(&vfs, &map.vfs_base), &mut painted, gw, gh);
        let mut stamped = 0;
        for (i, cell) in map.cover.cells.iter().enumerate() {
            if !matches!(*cell, COVER_CELL_LIGHT | COVER_CELL_HEAVY) || *cell == painted[i] {
                continue;
            }
            stamped += 1;
            let x = ((i % gw) as f32 + 0.5) * pw / gw as f32 - pw * 0.5;
            let z = ((i / gw) as f32 + 0.5) * ph / gh as f32 - ph * 0.5;
            let owned = map.cover.objects.iter().any(|o| {
                let (dx, dz) = (x - o.x, z - o.z);
                let along = dx * o.tangent_x + dz * o.tangent_z;
                let across = dx * o.normal_x + dz * o.normal_z;
                along.abs() <= o.half_len + o.halo_m + 0.05
                    && across.abs() <= o.half_depth + o.halo_m + 0.05
            });
            assert!(owned, "{stem}: nobody's cover at ({x}, {z})");
        }
        assert!(stamped > 200, "{stem}: {stamped} stamped cells");
    }
    assert!(one_sided > 100 && all_round > 5, "{one_sided} one-sided, {all_round} all round");
}
