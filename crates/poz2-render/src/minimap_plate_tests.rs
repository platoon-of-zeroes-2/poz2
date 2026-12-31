//! The painted map lies on the ground it shows: where the playable rect sits in each kind of
//! retail picture, and an audit of the automatch lineup on an installed game.

use super::{LETTERBOX_RGB, MapLayout, PlateRect, PlateSource, build_base, map_markers, retail_plate};
use crate::building_texture_audit::modded_vfs;
use poz2_map::{RgbaImage, ScenarioMap, decode_minimap_tga};

const OKA_WINTER: &str = "4p_coh2_okariver_frontline";

fn mp(stem: &str) -> String {
    format!("data/scenarios/mp/{stem}/{stem}")
}

/// The four maps on screen, by the two layouts they are drawn from: the bezel of the Classic
/// and Compact HUD (coarse and sharp), and the tactical map, which the second monitor shows too.
fn layouts(pw: f32, ph: f32, markers: &[(f32, f32)]) -> [MapLayout; 3] {
    [
        MapLayout::minimap(512, pw, ph, markers),
        MapLayout::minimap(1024, pw, ph, markers),
        MapLayout::tactical(pw, ph),
    ]
}

fn luma(img: &RgbaImage, x: f32, y: f32) -> f32 {
    let clamp = |v: f32, n: u32| (v.max(0.0) as usize).min(n as usize - 1);
    let i = (clamp(y, img.height) * img.width as usize + clamp(x, img.width)) * 4;
    img.rgba[i..i + 3].iter().map(|&c| c as f32).sum::<f32>() / 3.0
}

fn picture(vfs: &poz2_vfs::Vfs, map: &ScenarioMap, suffix: &str) -> Option<RgbaImage> {
    decode_minimap_tga(&vfs.read(&format!("{}{suffix}", map.vfs_base)).ok()?)
}

#[test]
fn a_picture_of_the_rects_own_shape_is_used_whole() {
    let red_ball = PlateRect::of(&mp("8p_redball_express"), 768, 542, 544.0, 384.0);
    assert_eq!(red_ball, PlateRect::whole(768, 542));
    let langres = PlateRect::of(&mp("langres"), 768, 768, 352.0, 352.0);
    assert_eq!(langres, PlateRect::whole(768, 768));
    // A community map's 1024 sheet is a plain render, with no margin.
    let community = PlateRect::of("data/scenarios/mp/community/6p_oxbow/6p_oxbow", 1024, 1024, 512.0, 512.0);
    assert_eq!(community, PlateRect::whole(1024, 1024));
}

#[test]
fn a_square_sheet_holds_a_long_map_letterboxed() {
    // Minsk Pocket, 320 × 416 m on 768 × 768: the width is 590 texels, as its `_mm.tga` has it.
    let minsk = PlateRect::of(&mp("4p_minsk_pocket_frontline"), 768, 768, 320.0, 416.0);
    assert!((minsk.w - 590.8).abs() < 0.1 && minsk.h == 768.0, "{minsk:?}");
    assert!((minsk.x0 - 88.6).abs() < 0.1 && minsk.y0 == 0.0, "{minsk:?}");
    // Oka River Winter, 512 × 576 m on 1024 × 1024: 4/3 of a texel to the metre both ways.
    let oka = PlateRect::of(&mp(OKA_WINTER), 1024, 1024, 512.0, 576.0);
    assert!((oka.w - 512.0 * 4.0 / 3.0).abs() < 0.01 && oka.h == 768.0, "{oka:?}");
    assert!((oka.x0 - 512.0 / 3.0).abs() < 0.01 && oka.y0 == 128.0, "{oka:?}");
}

/// The sheets that are measured: Lienne Forest's shows more than the playable rect, Ligneuville's
/// less, and Rails and Metal's keeps the rule. Another map of the same name keeps it too.
#[test]
fn measured_sheets_have_their_own_span() {
    let lienne = PlateRect::of(&mp("8p_lienne_forest"), 768, 768, 480.0, 480.0);
    assert_eq!((lienne.x0, lienne.y0, lienne.w, lienne.h), (24.0, 24.0, 720.0, 720.0));
    let ligneuville = PlateRect::of(&mp("2p_road_to_ligneuville"), 768, 768, 448.0, 384.0);
    assert_eq!((ligneuville.x0, ligneuville.y0, ligneuville.w, ligneuville.h), (-64.0, 0.0, 896.0, 768.0));
    // Its plain render is the rect.
    let render = PlateRect::of(&mp("2p_road_to_ligneuville"), 768, 658, 448.0, 384.0);
    assert_eq!(render, PlateRect::whole(768, 658));
    let rails = PlateRect::of(&mp("4p_rails_and_metal"), 768, 768, 576.0, 384.0);
    assert_eq!((rails.x0, rails.y0, rails.w, rails.h), (0.0, 128.0, 768.0, 512.0));
    let community = PlateRect::of("data/scenarios/mp/community/8p_lienne_forest/8p_lienne_forest", 768, 768, 480.0, 480.0);
    assert_eq!(community, PlateRect::whole(768, 768));
}

/// The sheets Relic exported upside down are turned over, and no other map's.
#[test]
fn an_upside_down_sheet_is_turned_over() {
    let img = RgbaImage { width: 2, height: 4, rgba: (0..32).collect() };
    let rows = |base: &str| retail_plate(base, Some(&img), 256.0, 512.0).expect("a plate").rgba;
    assert_eq!(rows(&mp("langres")), img.rgba);
    let turned = rows(&mp("2p_crossing_in_the_woods"));
    assert_eq!((&turned[..8], &turned[24..]), (&img.rgba[24..], &img.rgba[..8]));
    let community = rows("data/scenarios/mp/community/2p_crossing_in_the_woods/2p_crossing_in_the_woods");
    assert_eq!(community, img.rgba, "a mod's own picture");
}

/// Where the ground goes on past the sheet, the sheet is mirrored, not smeared.
#[test]
fn past_the_edge_the_picture_is_mirrored() {
    use super::mirrored;
    assert_eq!([mirrored(-3.0, 10), mirrored(4.0, 10), mirrored(12.0, 10)], [3.0, 4.0, 8.0]);
}

/// A sheet with one white block on a known spot of the ground, laid on every map: the block
/// comes out where [`MapLayout::world_to_px`] puts that spot, and a click there reads it back.
#[test]
fn what_is_painted_on_a_spot_is_drawn_on_that_spot_on_every_map() {
    for (stem, side, pw, ph) in [
        (OKA_WINTER, 1024usize, 512.0f32, 576.0f32),
        ("4p_rzhev_frontline", 1024, 480.0, 320.0),
        ("4p_minsk_pocket_frontline", 768, 320.0, 416.0),
        ("6p_lazenrath_ambush", 768, 544.0, 448.0),
        ("2p_kholodnaya_ferma_battlefield", 1024, 384.0, 384.0),
    ] {
        let metres = pw.max(ph) / if side == 1024 { 768.0 } else { side as f32 };
        let spot = (-0.31 * pw, 0.27 * ph);
        let at = (side as f32 * 0.5 + spot.0 / metres, side as f32 * 0.5 + spot.1 / metres);
        let mut rgba = [60, 60, 60, 255].repeat(side * side);
        for y in 0..side {
            for x in 0..side {
                if (x as f32 + 0.5 - at.0).abs() < 5.0 && (y as f32 + 0.5 - at.1).abs() < 5.0 {
                    rgba[(y * side + x) * 4..][..3].fill(255);
                }
            }
        }
        let img = RgbaImage { width: side as u32, height: side as u32, rgba };
        let src = retail_plate(&mp(stem), Some(&img), pw, ph).expect("a plate");
        for layout in layouts(pw, ph, &[]) {
            let base = build_base(&layout, &src);
            let (mut n, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32);
            for (i, texel) in base.as_chunks::<4>().0.iter().enumerate() {
                if texel[0] > 200 {
                    n += 1.0;
                    sx += (i % layout.size) as f32 + 0.5;
                    sy += (i / layout.size) as f32 + 0.5;
                }
            }
            let (px, py) = layout.world_to_px(spot.0, spot.1);
            assert!(n > 4.0, "{stem} {}: the block is on the map", layout.size);
            assert!(
                (sx / n - px).abs() < 1.0 && (sy / n - py).abs() < 1.0,
                "{stem} {}: drawn at {:?}, the ground is at {:?}",
                layout.size,
                (sx / n, sy / n),
                (px, py)
            );
            let back = layout.uv_to_world(sx / n / layout.size as f32, sy / n / layout.size as f32);
            assert!((back.0 - spot.0).abs() < 1.5 && (back.1 - spot.1).abs() < 1.5, "{stem}: a click reads {back:?}");
        }
    }
}

/// The edge of the picture is the edge of the playable rect, to the texel, on long maps too.
#[test]
fn the_terrain_ends_exactly_at_the_playable_border() {
    for (stem, w, h, pw, ph) in [
        (OKA_WINTER, 1024usize, 1024usize, 512.0f32, 576.0f32),
        ("6p_angermuende", 768, 460, 640.0, 384.0),
        ("4p_road_to_kharkov", 768, 768, 352.0, 480.0),
    ] {
        let playable = PlateRect::of(&mp(stem), w, h, pw, ph);
        let src = PlateSource { width: w, height: h, rgba: vec![200; w * h * 4], playable };
        for layout in layouts(pw, ph, &[]) {
            let base = build_base(&layout, &src);
            let lit = |x: usize, y: usize| base[(y * layout.size + x) * 4..][..3] != LETTERBOX_RGB[..];
            let mid = layout.size / 2;
            let across = (0..layout.size).filter(|&x| lit(x, mid)).count() as f32;
            let down = (0..layout.size).filter(|&y| lit(mid, y)).count() as f32;
            assert!((across - pw * layout.scale).abs() <= 1.0, "{stem}: {across} texels across");
            assert!((down - ph * layout.scale).abs() <= 1.0, "{stem}: {down} texels down");
        }
    }
}

const GRID: usize = 160;

/// The playable rect of a picture as a grid of brightness steps, which the two styles of
/// picture share: the same roads, houses and banks have edges in both.
fn edges(img: &RgbaImage, rect: PlateRect) -> Vec<f32> {
    let n = GRID as f32;
    let mut cells = vec![0.0f32; GRID * GRID];
    for (i, cell) in cells.iter_mut().enumerate() {
        let (cx, cy) = ((i % GRID) as f32, (i / GRID) as f32);
        for k in 0..16 {
            let (u, v) = ((cx + ((k % 4) as f32 + 0.5) / 4.0) / n, (cy + ((k / 4) as f32 + 0.5) / 4.0) / n);
            *cell += luma(img, rect.x0 + u * rect.w, rect.y0 + v * rect.h) / 16.0;
        }
    }
    let mut steps = vec![0.0f32; GRID * GRID];
    for y in 1..GRID - 1 {
        for x in 1..GRID - 1 {
            let i = y * GRID + x;
            steps[i] = (cells[i + 1] - cells[i - 1]).hypot(cells[i + GRID] - cells[i - GRID]);
        }
    }
    let mut soft = vec![0.0f32; GRID * GRID];
    for y in 2..GRID - 2 {
        for x in 2..GRID - 2 {
            soft[y * GRID + x] =
                (0..25).map(|k| steps[(y + k / 5 - 2) * GRID + x + k % 5 - 2]).sum::<f32>() / 25.0;
        }
    }
    soft
}

/// Correlation of two grids over their middle, inside the frame painted round the sheets.
fn likeness(a: &[f32], b: &[f32]) -> f32 {
    let e = GRID / 7;
    let mid = |g: &[f32]| -> Vec<f32> {
        let cells: Vec<f32> = (e..GRID - e).flat_map(|y| g[y * GRID + e..y * GRID + GRID - e].to_vec()).collect();
        let mean = cells.iter().sum::<f32>() / cells.len() as f32;
        cells.iter().map(|v| v - mean).collect()
    };
    let (a, b) = (mid(a), mid(b));
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    dot(&a, &b) / (dot(&a, &a) * dot(&b, &b)).sqrt().max(1e-6)
}

/// Every map of the lineup, on an installed game: the painted sheet is laid where it matches
/// the map's plain render better than stretched over the rect (a few are too stylised to tell apart), and every base and
/// flag stands inside the picture.
#[test]
fn every_lineup_map_lies_on_its_ground() {
    let Some(vfs) = modded_vfs() else { return };
    let mut moved = Vec::new();
    let mut better = 0;
    for &(stem, _) in poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP {
        let map = ScenarioMap::load_from_vfs(&vfs, stem).unwrap_or_else(|e| panic!("{stem}: {e}"));
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let img = map.load_minimap_rgba(&vfs).unwrap_or_else(|| panic!("{stem}: no picture"));
        let (w, h) = (img.width as usize, img.height as usize);
        let rect = PlateRect::of(&map.vfs_base, w, h, pw, ph);
        assert!(
            rect.x0 >= 0.0 && rect.y0 >= 0.0 && rect.x0 + rect.w <= w as f32 && rect.y0 + rect.h <= h as f32,
            "{stem}: {rect:?} on {w}x{h}"
        );
        for (x, z) in map_markers(&map) {
            assert!(x.abs() <= pw * 0.5 && z.abs() <= ph * 0.5, "{stem}: a marker at {x}, {z} is off the map");
        }
        let plain = picture(&vfs, &map, "_mm.tga").unwrap_or_else(|| panic!("{stem}: no render"));
        let whole = PlateRect::whole(plain.width as usize, plain.height as usize);
        // Three maps have one picture under both names; it is square on a long map.
        if rect == PlateRect::whole(w, h) || PlateRect::of(&map.vfs_base, plain.width as usize, plain.height as usize, pw, ph) != whole {
            continue;
        }
        let truth = edges(&plain, whole);
        let laid = likeness(&truth, &edges(&img, rect));
        let stretched = likeness(&truth, &edges(&img, PlateRect::whole(w, h)));
        println!("{stem}: {laid:.2} where it lies now, {stretched:.2} stretched");
        assert!(laid > stretched - 0.05, "{stem}: {laid} laid, {stretched} stretched");
        better += usize::from(laid > stretched);
        moved.push(stem);
    }
    assert!(moved.contains(&OKA_WINTER) && better + 4 >= moved.len(), "{better} better of {moved:?}");
}

/// Oka River Winter on an installed game. Its sheet has a map frame painted about 62 m inside the
/// playable rect, all bases and flags within it; stretched, the frame ran inside the flags.
#[test]
fn the_painted_frame_of_oka_river_winter_goes_round_every_base_and_flag() {
    let Some(vfs) = modded_vfs() else { return };
    let map = ScenarioMap::load_from_vfs(&vfs, OKA_WINTER).expect("the map");
    let (pw, ph) = (map.info.playable_width, map.info.playable_height);
    assert_eq!((pw, ph), (512.0, 576.0));
    let img = map.load_minimap_rgba(&vfs).expect("the sheet");
    let src = retail_plate(&map.vfs_base, Some(&img), pw, ph).expect("a plate");
    let markers = map_markers(&map);
    for layout in layouts(pw, ph, &markers) {
        let base = build_base(&layout, &src);
        let n = layout.size;
        let level = |x: usize, y: usize| base[(y * n + x) * 4..][..3].iter().map(|&c| c as f32).sum::<f32>();
        // The strongest straight line in the outer part of each side, in metres.
        let line = |from: f32, to: f32, upright: bool| -> f32 {
            let px = |m: f32| if upright { layout.world_to_px(m, 0.0).0 } else { layout.world_to_px(0.0, m).1 };
            let half = 0.25 * if upright { ph } else { pw };
            let (a, b) = if upright {
                (layout.world_to_px(0.0, -half).1, layout.world_to_px(0.0, half).1)
            } else {
                (layout.world_to_px(-half, 0.0).0, layout.world_to_px(half, 0.0).0)
            };
            let step = |p: usize| {
                (a as usize..b as usize)
                    .map(|q| if upright { level(p + 1, q) - level(p - 1, q) } else { level(q, p + 1) - level(q, p - 1) })
                    .sum::<f32>()
                    .abs()
            };
            let best = (px(from) as usize..px(to) as usize).max_by(|&p, &q| step(p).total_cmp(&step(q))).unwrap();
            let (x, z) = layout.px_to_world(best as f32 + 0.5, best as f32 + 0.5);
            if upright { x } else { z }
        };
        let west = line(-250.0, -100.0, true);
        let east = line(100.0, 250.0, true);
        let north = line(-280.0, -120.0, false);
        let south = line(120.0, 280.0, false);
        for (side, at, want) in [("west", west, -194.0), ("east", east, 192.0), ("north", north, -220.0), ("south", south, 232.0)] {
            assert!((at - want).abs() < 10.0, "{n}: the {side} line is at {at} m");
        }
        for &(x, z) in &markers {
            assert!(x > west && x < east && z > north && z < south, "{n}: {x}, {z} is outside the frame");
        }
    }
}
