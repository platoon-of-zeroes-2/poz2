//! Automated render-invariant audits.
//!
//! * FX sprite sheets: every retail explosion, rocket, tracer and muzzle texture is cut
//!   into its real cells (`units::detect_fx_sheet_layout`), so no blast, smoke cloud,
//!   dirt burst, spark spray or flash ever draws a 2x2 or 4x8 grid of sprites.
//! * Terrain overlays: road, mud and rubble ribbons and splat decals on every ranked
//!   map drape on the ground (BUG-136 class: nothing floats over the soldiers).
//!
//! Live tests read the installed game and skip (pass) without it.

use bevy::prelude::*;
use poz2_vfs::Vfs;

use crate::battle_fx::{fx_cell_quad, fx_layer_is_streak, fx_puff_quad_size, ExplosionFxAssets};
use crate::units::{
    crop_fx_sheet_cell, decode_fx_single_sprite, detect_fx_sheet_grid, detect_fx_sheet_layout, fx_frame_mean_coverage,
    fx_sprite_coverage, ExplosionFxLayer, FxSheetLayout, FxSpriteFrame, RetailExplosionFxTextures,
};

fn live_vfs() -> Option<Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    Vfs::mount(&dir, "english").ok()
}

// =======================================================================================
// FX sprite sheets
// =======================================================================================

/// A `w` x `h` RGBA sheet of `cols` x `rows` soft round blobs, one per cell (clear
/// gutters), the blob in cell `k` scaled by `bright(k)`.
fn blob_sheet(w: u32, h: u32, cols: u32, rows: u32, bright: impl Fn(u32) -> f32) -> Vec<u8> {
    let (cw, ch) = (w / cols, h / rows);
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let (c, r) = (x / cw, y / ch);
            let u = ((x % cw) as f32 + 0.5) / cw as f32 * 2.0 - 1.0;
            let v = ((y % ch) as f32 + 0.5) / ch as f32 * 2.0 - 1.0;
            let a = (1.0 - (u * u + v * v).sqrt() / 0.8).clamp(0.0, 1.0) * bright(r * cols + c);
            let i = ((y * w + x) * 4) as usize;
            px[i..i + 3].copy_from_slice(&[200, 180, 160]);
            px[i + 3] = (a * 255.0).round() as u8;
        }
    }
    px
}

#[test]
fn m58_fx_detector_finds_variant_sheets_flipbooks_and_lone_sprites() {
    // A lone blob is one sprite.
    let one = blob_sheet(128, 128, 1, 1, |_| 1.0);
    assert_eq!(detect_fx_sheet_layout(&one, 128, 128), FxSheetLayout::SINGLE);
    // The 2x2 oily-smoke shape and the 1x2 muzzle-flash shape.
    let quad = blob_sheet(256, 256, 2, 2, |_| 1.0);
    assert_eq!(detect_fx_sheet_layout(&quad, 256, 256), FxSheetLayout::grid(2, 2));
    let pair = blob_sheet(128, 128, 1, 2, |_| 1.0);
    assert_eq!(detect_fx_sheet_layout(&pair, 128, 128), FxSheetLayout::grid(1, 2));
    // An 8-row strip of tracer lines.
    let lines = blob_sheet(256, 128, 1, 8, |_| 1.0);
    assert_eq!(detect_fx_sheet_layout(&lines, 256, 128), FxSheetLayout::grid(1, 8));
    // A 4x8 flipbook that swells then fades from the bottom row up, like the retail
    // fireball: bottom-up order, ending on its faded frame.
    let n = 32.0;
    let fade = |k: u32| {
        // Reading order k (top-left first) -> bottom-up play order f.
        let (c, r) = (k % 4, k / 4);
        let f = (7 - r) * 4 + c;
        let t = f as f32 / (n - 1.0);
        (if t < 0.2 { 0.5 + 2.5 * t } else { 1.0 - (t - 0.2) / 0.85 }).clamp(0.05, 1.0)
    };
    let book = blob_sheet(256, 512, 4, 8, fade);
    let layout = detect_fx_sheet_layout(&book, 256, 512);
    assert_eq!((layout.cols, layout.rows), (4, 8));
    assert!(layout.is_flipbook());
    assert!(layout.bottom_up, "{layout:?}");
    assert!(!layout.reversed, "{layout:?}");
    let first = fx_frame_mean_coverage(&book, 256, 512, layout, 0);
    let last = fx_frame_mean_coverage(&book, 256, 512, layout, 31);
    assert!(first > last * 2.0, "starts bright ({first}), ends faded ({last})");
    // Too sparse to judge (0.2% lit, like `sparks_hires_00`): one image.
    let mut sparse = vec![0u8; 256 * 256 * 4];
    for k in 0..130 {
        sparse[(k * 2003 % (256 * 256)) * 4 + 3] = 255;
    }
    assert_eq!(detect_fx_sheet_grid(&fx_sprite_coverage(&sparse, 256, 256), 256, 256), (1, 1));
}

#[test]
fn m58_fx_layout_math_cuts_clean_cells_in_play_order() {
    let l = FxSheetLayout { cols: 4, rows: 8, bottom_up: true, reversed: false };
    assert_eq!(l.frames(), 32);
    assert_eq!(l.cell(0), (0, 7), "Relic flipbooks start bottom-left");
    assert_eq!(l.cell(3), (3, 7));
    assert_eq!(l.cell(4), (0, 6));
    assert_eq!(l.cell(31), (3, 0));
    let (lo, hi) = l.cell_uv(0);
    assert_eq!(lo, Vec2::new(0.0, 0.875));
    assert_eq!(hi, Vec2::new(0.25, 1.0));
    assert_eq!(l.flipbook_frame(0.0), 0);
    assert_eq!(l.flipbook_frame(0.999), 31);
    assert_eq!(l.flipbook_frame(2.0), 31);
    assert_eq!(l.variant_frame(0.9), 0, "a flipbook starts on frame 0");
    let r = FxSheetLayout { reversed: true, ..l };
    assert_eq!(r.cell(0), (3, 0));
    let v = FxSheetLayout::grid(2, 2);
    assert!(!v.is_flipbook());
    assert_eq!(v.flipbook_frame(0.7), 0, "variant sheets hold one cell");
    let picks: std::collections::HashSet<u32> = (0..40).map(|i| v.variant_frame(i as f32 / 40.0)).collect();
    assert_eq!(picks.len(), 4, "every variant gets drawn");
    assert_eq!(FxSheetLayout::grid(1, 2).cell_aspect(128, 128), 2.0);
    // Crop: the cell's own pixels.
    let sheet = blob_sheet(64, 64, 2, 2, |k| [1.0, 0.0, 0.0, 0.0][k as usize]);
    let (cell, w, h) = crop_fx_sheet_cell(&sheet, 64, 64, v, 0);
    assert_eq!((w, h), (32, 32));
    assert!(cell.as_chunks::<4>().0.iter().any(|p| p[3] > 200));
    let (empty, _, _) = crop_fx_sheet_cell(&sheet, 64, 64, v, 3);
    assert!(empty.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
}

#[test]
fn m58_fx_quads_show_one_cell_and_streaks_run_along_u() {
    // A puff quad maps the cell's U across X and V down Y, inside the cell only.
    let quad = fx_cell_quad(Vec2::new(0.5, 0.25), Vec2::new(0.75, 0.5), Vec2::ONE, false);
    let uvs = match quad.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(bevy::mesh::VertexAttributeValues::Float32x2(v)) => v.clone(),
        _ => panic!("uvs"),
    };
    for uv in &uvs {
        assert!((0.5..=0.75).contains(&uv[0]) && (0.25..=0.5).contains(&uv[1]), "{uv:?}");
    }
    // Streak: bottom (-Y) at U min, top (+Y) at U max.
    let streak = fx_cell_quad(Vec2::ZERO, Vec2::new(1.0, 0.125), Vec2::ONE, true);
    let (pos, uvs) = match (streak.attribute(Mesh::ATTRIBUTE_POSITION), streak.attribute(Mesh::ATTRIBUTE_UV_0)) {
        (
            Some(bevy::mesh::VertexAttributeValues::Float32x3(p)),
            Some(bevy::mesh::VertexAttributeValues::Float32x2(u)),
        ) => (p.clone(), u.clone()),
        _ => panic!("attrs"),
    };
    for (p, uv) in pos.iter().zip(&uvs) {
        assert_eq!(uv[0], if p[1] > 0.0 { 1.0 } else { 0.0 }, "U runs up the streak");
        assert!(uv[1] <= 0.125, "one tracer line, not the 8-line sheet");
    }
    assert!(fx_layer_is_streak(ExplosionFxLayer::Tracer) && fx_layer_is_streak(ExplosionFxLayer::ShellTrail));
    assert!(!fx_layer_is_streak(ExplosionFxLayer::Fireball));
    // Wide cells keep their shape at a unit area, within 2:1.
    let s = fx_puff_quad_size(2.0);
    assert!((s.x * s.y - 1.0).abs() < 1e-5 && (s.x / s.y - 2.0).abs() < 1e-4);
    let strip = fx_puff_quad_size(8.0);
    assert!((strip.x / strip.y - 2.0).abs() < 1e-4, "a strip never turns into a needle");
    assert_eq!(fx_puff_quad_size(f32::NAN), Vec2::ONE);
}

/// The retail layout each M55 explosion layer's first candidate has (patch 4.0.24336.0),
/// read off the live pixels in this audit.
const M58_RETAIL_FX_SHEETS: [(&str, u32, u32); 13] = [
    // 32-frame flipbook, played from the bottom row up.
    ("data/art/fx/textures/fire/fireball_hires.rgt", 4, 8),
    ("data/art/fx/textures/flashes/sharp_flash.rgt", 1, 1),
    // Replaced as the dirt layer in M58 (1.9% of texels lit): still audited.
    ("data/art/fx/textures/soil_n_mud/soil_blast_hr.rgt", 1, 1),
    // Four stacked powder bands.
    ("data/art/fx/textures/snow/snow_blast_thick.rgt", 1, 4),
    ("data/art/fx/textures/explosions/smoke_cloud_explosion_group_00.rgt", 1, 1),
    // Replaced as the spark layer in M58 (0.2% of texels lit): still audited.
    ("data/art/fx/textures/sparks/sparks_hires_00.rgt", 1, 1),
    ("data/art/fx/textures/flashes/shockring_00.rgt", 1, 1),
    ("data/art/fx/textures/rocket_fire.rgt", 1, 1),
    ("data/art/fx/textures/fire_trails/rocket_trail_00.rgt", 1, 1),
    // Eight tracer lines, one per row.
    ("data/art/fx/textures/tracers/rifle_tracer_00.rgt", 1, 8),
    ("data/art/fx/textures/shell_trails_00.rgt", 1, 1),
    // Two muzzle flashes stacked.
    ("data/art/fx/textures/muzzle_flashes/75mm_muzzle.rgt", 1, 2),
    // BUG-139's oily smoke: four puffs in a 2x2 sheet.
    ("data/art/fx/textures/smoke_clouds/smoke_thick_00.rgt", 2, 2),
];

/// Every cell of `path` is one clean sprite: nothing on its border (it is not cut out of
/// a bigger image) and no clean sub-grid inside it (it is not itself a sheet).
fn assert_cells_are_single_sprites(vfs: &Vfs, path: &str) -> FxSheetLayout {
    let Some((_, _, _, layout)) = decode_fx_single_sprite(vfs, path, FxSpriteFrame::Frame(0)) else {
        panic!("{path} missing from the archive");
    };
    for f in 0..layout.frames() {
        let (cell, w, h, _) = decode_fx_single_sprite(vfs, path, FxSpriteFrame::Frame(f)).expect("cell");
        let cov = fx_sprite_coverage(&cell, w, h);
        if cov.is_empty() {
            continue;
        }
        let mean = cov.iter().sum::<f32>() / cov.len() as f32;
        let (wu, hu) = (w as usize, h as usize);
        let border: f32 = (0..wu).map(|x| cov[x] + cov[(hu - 1) * wu + x]).sum::<f32>()
            + (0..hu).map(|y| cov[y * wu] + cov[y * wu + wu - 1]).sum::<f32>();
        let border = border / (2 * (wu + hu)) as f32;
        assert!(
            border <= (0.35 * mean).max(0.02),
            "{path} frame {f}/{}: the cell edge is lit ({border:.3} vs mean {mean:.3}): cut through a sprite",
            layout.frames()
        );
        // A streak cell (a tracer line, 16 texels tall) may be a dashed line: only a
        // split across it (more lines stacked) would be a second sprite.
        let (sub_cols, sub_rows) = detect_fx_sheet_grid(&cov, w, h);
        let sub = if w >= 4 * h { (1, sub_rows) } else { (sub_cols, sub_rows) };
        assert_eq!(sub, (1, 1), "{path} frame {f}: the cell is itself a grid of sprites");
    }
    layout
}

/// M58 live: the 12 M55 explosion textures (and the oily smoke) are the sheets this
/// audit found, and every frame the client cuts from them is one clean sprite.
#[test]
fn m58_live_every_m55_fx_texture_cuts_into_single_sprites() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    for (path, cols, rows) in M58_RETAIL_FX_SHEETS {
        let layout = assert_cells_are_single_sprites(&vfs, path);
        assert_eq!((layout.cols, layout.rows), (cols, rows), "{path}: {layout:?}");
    }
    // The fireball flipbook opens on a full fireball and closes on a faded wisp.
    let raw = vfs.read("data/art/fx/textures/fire/fireball_hires.rgt").expect("fireball");
    let rgt = poz2_art::RgtTexture::parse(&raw).expect("rgt");
    let rgba = rgt.decode_rgba8();
    let layout = detect_fx_sheet_layout(&rgba, rgt.width, rgt.height);
    assert!(layout.is_flipbook() && layout.bottom_up, "{layout:?}");
    let cov: Vec<f32> =
        (0..layout.frames()).map(|f| fx_frame_mean_coverage(&rgba, rgt.width, rgt.height, layout, f)).collect();
    let peak = cov.iter().copied().fold(0.0, f32::max);
    assert!(cov[0] > 0.4 * peak, "frame 0 is a fireball ({:.3} of peak {peak:.3})", cov[0]);
    assert!(*cov.last().unwrap() < 0.1 * peak, "the last frame has faded ({:.3})", cov.last().unwrap());
    let jumps = cov.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0.0, f32::max);
    assert!(jumps < 0.25 * peak, "no frame pops ({jumps:.3})");
}

/// M58 live: every layer's loaded texture (the candidate the client really uses) is
/// retail, lit enough to be seen, and every quad the client draws it with shows exactly
/// one cell of it.
#[test]
fn m58_live_explosion_layers_draw_one_cell_per_sprite() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let mut images = Assets::<Image>::default();
    let mut meshes = Assets::<Mesh>::default();
    let mut mats = Assets::<StandardMaterial>::default();
    let tex = RetailExplosionFxTextures::load(Some(&vfs), &mut images);
    let fx = ExplosionFxAssets::build(&tex, &mut meshes, &mut mats);
    assert_eq!(fx.retail_layers, ExplosionFxLayer::ALL.len(), "every layer from the archive");
    for layer in ExplosionFxLayer::ALL {
        let src = tex.sources[&layer];
        let layout = assert_cells_are_single_sprites(&vfs, src);
        assert_eq!(tex.layout(layer), layout, "{layer:?} {src}");
        // Lit enough to read at RTS range (the old dirt and spark sprites lit 1.9% and 0.2%).
        let (cell, w, h, _) = decode_fx_single_sprite(&vfs, src, FxSpriteFrame::Fullest).expect("cell");
        let cov = fx_sprite_coverage(&cell, w, h);
        let lit = cov.iter().sum::<f32>() / cov.len().max(1) as f32;
        assert!(lit > 0.02, "{layer:?} {src}: only {:.1}% lit", lit * 100.0);
        let quads = &fx.frames[&layer];
        assert_eq!(quads.len() as u32, layout.frames(), "{layer:?}");
        for (f, h) in quads.iter().enumerate() {
            let mesh = meshes.get(h).expect("quad");
            let Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
            else {
                panic!("uvs");
            };
            let (lo, hi) = layout.cell_uv(f as u32);
            for uv in uvs {
                assert!(
                    uv[0] >= lo.x - 1e-6 && uv[0] <= hi.x + 1e-6 && uv[1] >= lo.y - 1e-6 && uv[1] <= hi.y + 1e-6,
                    "{layer:?} frame {f}: uv {uv:?} leaves cell {lo}..{hi}"
                );
            }
        }
        eprintln!("{layer:?}: {src} {}x{} flipbook={}", layout.cols, layout.rows, layout.is_flipbook());
    }
}

// =======================================================================================
// Terrain overlays on every ranked map
// =======================================================================================

/// Most a road ribbon or decal may sit over the rendered terrain at any point of any of
/// its triangles, measured along the ground's normal (m).
pub(crate) const OVERLAY_MAX_FLOAT_M: f32 = 0.15;

/// `(worst float, worst sink, where)` of `geom` over `map`'s terrain, sampled across
/// each triangle (corners, edge midpoints, interior points).
pub(crate) fn overlay_float(map: &poz2_map::ScenarioMap, geom: &crate::terrain::SurfaceGeom) -> (f32, f32, [f32; 3]) {
    const BARY: [(f32, f32); 10] = [
        (1.0, 0.0),
        (0.0, 1.0),
        (0.0, 0.0),
        (0.5, 0.5),
        (0.5, 0.0),
        (0.0, 0.5),
        (1.0 / 3.0, 1.0 / 3.0),
        (0.25, 0.25),
        (0.6, 0.2),
        (0.2, 0.6),
    ];
    let (mut up, mut down, mut at) = (f32::MIN, f32::MAX, [0.0; 3]);
    for t in geom.indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(geom.positions[i as usize]));
        for (u, v) in BARY {
            let p = a * u + b * v + c * (1.0 - u - v);
            let vertical = p.y - map.heightfield.sample_world(p.x, p.z);
            // The gap along the normal is at most the vertical one.
            let d = if vertical.abs() <= OVERLAY_MAX_FLOAT_M * 0.5 {
                vertical
            } else {
                crate::terrain::overlay_gap_along_normal(map, p.x, p.z, p.y)
            };
            if d > up {
                up = d;
                at = p.to_array();
            }
            down = down.min(d);
        }
    }
    (up, down, at)
}

// BUG-136 (no overlay floats over the terrain) is checked on every map by `map_audit`.

// =======================================================================================
// All 5 armies: buildings, defenses, dropped weapons, vehicle toggles
// =======================================================================================

use crate::units::{pickup_art_for_upgrade, upload_ground_shift, PreloadedUnitArt, UnitArtKind};
use poz2_sim::{BuildingKind, Faction, FieldDefenseKind, SquadUpgrade};

const ARMIES: [Faction; 5] = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];

const BUILDINGS: [BuildingKind; 6] = [
    BuildingKind::Hq,
    BuildingKind::BaseBunker,
    BuildingKind::Barracks,
    BuildingKind::SupportDepot,
    BuildingKind::MotorPool,
    BuildingKind::TankDepot,
];

const DEFENSES: [FieldDefenseKind; 14] = [
    FieldDefenseKind::Sandbags,
    FieldDefenseKind::BarbedWire,
    FieldDefenseKind::LandMine,
    FieldDefenseKind::TankTrap,
    FieldDefenseKind::Bunker,
    FieldDefenseKind::MortarPit,
    FieldDefenseKind::Pak43,
    FieldDefenseKind::SlitTrench,
    FieldDefenseKind::Bofors,
    FieldDefenseKind::SeventeenPounder,
    FieldDefenseKind::FuelCache,
    FieldDefenseKind::MunitionsCache,
    FieldDefenseKind::TellerMine,
    FieldDefenseKind::SMineField,
];

const ALL_SQUAD_UPGRADES: [SquadUpgrade; 14] = [
    SquadUpgrade::SevenMan,
    SquadUpgrade::QuadFifty,
    SquadUpgrade::MineSweeper,
    SquadUpgrade::Flamethrower,
    SquadUpgrade::Ptrs,
    SquadUpgrade::Dp28,
    SquadUpgrade::Mg42Lmg,
    SquadUpgrade::Panzerschreck,
    SquadUpgrade::Bar,
    SquadUpgrade::Bazooka,
    SquadUpgrade::Stg44,
    SquadUpgrade::Bren,
    SquadUpgrade::Piat,
    SquadUpgrade::AmbushCamo,
];

/// Structures drawn flat or nearly so: mines, mine fields and their signs.
fn is_flat_structure(k: UnitArtKind) -> bool {
    matches!(
        k,
        UnitArtKind::LandMine | UnitArtKind::TellerMine | UnitArtKind::SMineField | UnitArtKind::M6MineBatch | UnitArtKind::M7LightMine
            | UnitArtKind::SovietPmdMine | UnitArtKind::SchuMine | UnitArtKind::LoneTellerMine | UnitArtKind::RiegelMine
    )
}

/// Every base building, base defense, field defense and emplacement of the 5 armies,
/// labelled by who builds it.
fn army_structures() -> Vec<(String, UnitArtKind)> {
    let mut out: Vec<(String, UnitArtKind)> = Vec::new();
    for f in ARMIES {
        for b in BUILDINGS {
            out.push((format!("{f:?} {b:?}"), UnitArtKind::for_faction_building(f.code(), b)));
        }
        for d in DEFENSES {
            out.push((format!("{f:?} {d:?}"), UnitArtKind::for_field_defense(f.code(), d)));
        }
    }
    // Retail pieces the sync picks by construction or base-defense kind, and every other
    // grounded kind the client loads.
    for (k, _) in PreloadedUnitArt::retail_targets() {
        if k.anchors_to_ground() {
            out.push((format!("{k:?}"), k));
        }
    }
    for k in [
        UnitArtKind::SovietB4,
        UnitArtKind::SovietMl20,
        UnitArtKind::GermanLefh18,
        UnitArtKind::GermanPak43,
        UnitArtKind::British25Pounder,
    ] {
        out.push((format!("{k:?} (howitzer / emplacement gun)"), k));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|(_, k)| seen.insert(*k));
    out
}

/// Model-space vertex heights of a parsed model, turret pivots restored, sorted.
fn sorted_heights(model: &poz2_art::RgmModel) -> Vec<f32> {
    let mut ys: Vec<f32> =
        model.submeshes.iter().flat_map(|s| s.positions.iter().map(move |p| p[1] + s.pivot[1])).filter(|y| y.is_finite()).collect();
    ys.sort_by(f32::total_cmp);
    ys
}

/// M58 live: every building, HQ module, base defense, field defense and emplacement of
/// the 5 armies loads its own retail `.rgm` (a real mesh, never a pad or box) and stands
/// on the ground as drawn: not lifted off it (BUG-111 / BUG-135), not sunk into it, and
/// base buildings stand building-tall (BUG-124: USF bases drawn as pads).
#[test]
fn m58_live_every_armys_structures_load_real_meshes_and_sit_on_the_ground() {
    let structures = army_structures();
    let paths: std::collections::HashMap<UnitArtKind, &str> = PreloadedUnitArt::retail_targets().into_iter().collect();
    for (who, k) in &structures {
        assert!(paths.contains_key(k), "{who}: {k:?} has no retail .rgm target (it would draw a fallback box)");
    }
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let art = PreloadedUnitArt::load_targets(&vfs, structures.iter().map(|(_, k)| (*k, paths[k])));
    let mut bad = Vec::new();
    for (who, k) in &structures {
        let path = paths[k];
        if vfs.read(path).is_err() {
            bad.push(format!("{who}: {path} missing from the archive"));
            continue;
        }
        let Some(model) = art.models.get(k) else {
            bad.push(format!("{who}: {path} does not load"));
            continue;
        };
        let verts: usize = model.submeshes.iter().map(|s| s.positions.len()).sum();
        let ys = sorted_heights(model);
        if ys.is_empty() {
            bad.push(format!("{who}: {path} has no vertices"));
            continue;
        }
        let shift = if k.anchors_to_ground() { upload_ground_shift(*k, &model.submeshes) } else { 0.0 };
        let (low, top) = (ys[0] + shift, ys[ys.len() - 1] + shift);
        let median = ys[ys.len() / 2] + shift;
        eprintln!("{who:44} {k:?}: {verts} verts, drawn y {low:.2}..{top:.2} (median {median:.2}, lift {shift:.2})");
        let min_verts = if is_flat_structure(*k) || *k == UnitArtKind::MineFieldSign { 20 } else { 60 };
        if verts < min_verts {
            bad.push(format!("{who}: {path} has {verts} vertices: a placeholder, not the retail model"));
        }
        if low > 0.2 {
            bad.push(format!("{who}: floats {low:.2} m off the ground"));
        }
        let min_top = if is_flat_structure(*k) { 0.01 } else { 0.25 };
        if top < min_top {
            bad.push(format!("{who}: buried, its top {top:.2} m"));
        }
        if median < -0.5 {
            bad.push(format!("{who}: half its mesh is {median:.2} m under the ground"));
        }
        // Base buildings are real structures, not pads (BUG-124). Retail's Soviet and
        // Wehrmacht T1/T2 are low dug-in sandbag works (1.2 to 1.6 m over the ground);
        // a pad stands under half a metre.
        let base = ["Hq", "Barracks", "SupportDepot", "MotorPool", "TankDepot"].iter().any(|b| who.ends_with(b));
        if base && (top < 1.0 || verts < 2_000) {
            bad.push(format!("{who}: base building {top:.2} m tall, {verts} vertices (drawn as a pad)"));
        }
    }
    assert!(structures.len() >= 60, "{} structures audited", structures.len());
    assert!(bad.is_empty(), "{} structure problems:\n{}", bad.len(), bad.join("\n"));
}

/// M58: every handheld weapon the sim can drop maps to a retail pickup prop (never the
/// amber placeholder case, BUG-141), and nothing that is not a weapon does.
#[test]
fn m58_every_droppable_weapon_has_a_retail_pickup_and_live_mesh() {
    let mut pickups = Vec::new();
    for u in ALL_SQUAD_UPGRADES {
        let art = pickup_art_for_upgrade(u);
        assert_eq!(art.is_some(), u.is_droppable_weapon(), "{u:?}");
        if let Some(a) = art {
            pickups.push((u, a));
        }
    }
    assert_eq!(pickups.len(), 9);
    let paths: std::collections::HashMap<UnitArtKind, &str> = PreloadedUnitArt::retail_targets().into_iter().collect();
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let art = PreloadedUnitArt::load_targets(&vfs, pickups.iter().map(|(_, k)| (*k, paths[k])));
    for (u, k) in pickups {
        let model = art.models.get(&k).unwrap_or_else(|| panic!("{u:?}: {k:?} loads"));
        let verts: usize = model.submeshes.iter().map(|s| s.positions.len()).sum();
        assert!(verts >= 40, "{u:?}: {verts} vertices, a brick");
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for s in &model.submeshes {
            for p in &s.positions {
                let v = Vec3::from(*p) + Vec3::from(s.pivot);
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        let long = (hi - lo).max_element();
        assert!((0.4..2.6).contains(&long), "{u:?}: {long:.2} m long");
    }
}

/// Whether a mesh set shows only after an upgrade the squad does not spawn with: one of
/// its conditions asks for the upgrade `tag` names to be on (not `false`/`off`: the 251's
/// MG shield shows while `flammpanzerwagen_upgrade` is false) and the retail spawn states
/// do not already set it (the Pz IV J and M8 spawn with `upgrade_armor=on`).
fn needs_unspawned_upgrade(
    conds: &[poz2_art::RgoCondition],
    tag: crate::units::VisualToggleTag,
    spawn: &[poz2_sim::AnimatorState],
) -> bool {
    conds.iter().any(|c| {
        let state = c.state.as_deref().unwrap_or("");
        let positive = !c.negate && !matches!(state, "false" | "off" | "none" | "0");
        positive
            && crate::units::toggle_tag(std::slice::from_ref(c)) == tag
            && !spawn.iter().any(|a| a.machine.eq_ignore_ascii_case(&c.machine) && a.state.eq_ignore_ascii_case(state))
    })
}

#[test]
fn m58_upgrade_classifier_flags_unspawned_kits_only() {
    use crate::units::VisualToggleTag as T;
    let c = |m: &str, st: &str, negate| poz2_art::RgoCondition { machine: m.into(), state: Some(st.into()), negate };
    let armor = poz2_sim::AnimatorState { machine: "upgrade_armor".into(), state: "on".into() };
    let skirts = [c("upgrade_armor", "on", false), c("damage_state", "healthy", false)];
    assert!(needs_unspawned_upgrade(&skirts, T::Skirts, &[]), "skirts on a bare hull leak");
    assert!(!needs_unspawned_upgrade(&skirts, T::Skirts, &[armor]), "the Pz IV J spawns with them");
    let shield = [c("mg42_front_upgrade", "true", false), c("flammpanzerwagen_upgrade", "false", false)];
    assert!(!needs_unspawned_upgrade(&shield, T::FlamerKit, &[]), "shield shows while not a flamer");
    let kit = [c("flammpanzerwagen_upgrade", "true", false)];
    assert!(needs_unspawned_upgrade(&kit, T::FlamerKit, &[]));
    assert!(!needs_unspawned_upgrade(&[c("flammpanzerwagen_upgrade", "true", true)], T::FlamerKit, &[]));
}

/// M58 live: every vehicle squad of the 5 armies (the 163-squad retail table), drawn at
/// stock with its own retail visual profile exactly as the sync builds it (no vet, no
/// upgrade), shows no upgrade-only `.rgo` part: Panzer IV, StuG and Panther skirts,
/// Sherman dozer and pintle, the M5's Quad .50, the Carrier's Vickers K and Wasp tanks
/// (BUG-115), the 251's flamethrowers, Tulip rails, camo nets.
#[test]
fn m58_live_no_upgrade_geometry_leaks_onto_stock_vehicles() {
    use crate::gui::squad_asset_audit::{RetailMeshClass, RETAIL_SQUAD_ASSETS};
    use crate::units::{baked_pintle_kinds, vehicle_part_meta, ToggleCtx, VisualToggle, VisualToggleTag as T};
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let db = poz2_sim::ArmyStatsDb::load_from_vfs(&vfs);
    let paths: std::collections::HashMap<UnitArtKind, &str> = PreloadedUnitArt::retail_targets().into_iter().collect();
    let mut squads = Vec::new();
    for row in RETAIL_SQUAD_ASSETS.iter().filter(|r| r.mesh_class == RetailMeshClass::Vehicle) {
        let Some(bp) = db.retail_unit_blueprint(row.sbps) else { continue };
        let kind = UnitArtKind::for_retail_squad(row.faction.code(), bp.role, row.sbps, row.screen_name);
        if let Some(path) = paths.get(&kind) {
            squads.push((row.sbps, kind, *path, bp.retail_visuals.clone()));
        }
    }
    let art = PreloadedUnitArt::load_targets(&vfs, squads.iter().map(|(_, k, p, _)| (*k, *p)));
    let (mut leaks, mut toggled, mut audited) = (Vec::new(), 0, 0);
    for (sbps, k, path, profile) in &squads {
        let Some(model) = art.models.get(k) else { continue };
        audited += 1;
        let sets = art.mesh_sets.get(k).cloned().unwrap_or_default();
        let baked = baked_pintle_kinds(&model.submeshes);
        // The stock squad's visual state, as `Squad::visual_states` and
        // `units::render_visual_states` build it with no vet and no upgrade.
        let mut vs = poz2_sim::SquadVisualStates {
            animator_states: profile.spawn_states.clone(),
            pintle_weapon: profile.stock_pintle,
            ..Default::default()
        };
        vs.has_skirts = vs.animator_states.iter().any(poz2_sim::AnimatorState::is_skirts);
        vs.has_dozer_blade = vs.animator_states.iter().any(poz2_sim::AnimatorState::is_dozer);
        vs.has_camo_net = vs.animator_states.iter().any(poz2_sim::AnimatorState::is_camo_net);
        if *k == UnitArtKind::BritishCarrier {
            vs.animator_states.retain(|a| a.machine != "variety_name" && a.machine != "variant");
            vs.animator_states.push(poz2_sim::AnimatorState { machine: "variety_name".into(), state: "default".into() });
        }
        let ctx = ToggleCtx { vs: &vs, profile: Some(profile), has_quad_fifty: false };
        for s in &model.submeshes {
            let meta = vehicle_part_meta(s, &sets, &baked);
            let Some(toggle) = meta.toggle else { continue };
            toggled += 1;
            let upgrade_only = match toggle.as_ref() {
                // A factory pintle (Hetzer, scout cars) is stock.
                VisualToggle::PintleGun { .. } => profile.stock_pintle.is_none(),
                VisualToggle::Sets { tag, sets, .. } => {
                    matches!(tag, T::Skirts | T::DozerBlade | T::CamoNet | T::Quad50 | T::FlamerKit | T::RocketRack)
                        && sets.iter().all(|conds| needs_unspawned_upgrade(conds, *tag, &profile.spawn_states))
                }
            };
            if upgrade_only && toggle.visible(&ctx) {
                leaks.push(format!("{sbps} -> {k:?} ({path}): {} {toggle:?}", s.name));
            }
        }
    }
    eprintln!("{audited} stock vehicle squads, {toggled} toggled parts");
    assert!(audited >= 60, "{audited} vehicle squads");
    assert!(leaks.is_empty(), "{} upgrade parts on stock vehicles:\n{}", leaks.len(), leaks.join("\n"));
}

// --- Team-weapon firing arcs (objective 4) -----------------------------------------------

/// M58: every MG and AT gun of the 5 armies (the retail squad table's team weapons) draws
/// its firing-arc `V` from the gun carriage, out to its range, and its barrel can reach both
/// edges of that `V` and never swing past them: the barrel, the `V` and the sim's shots
/// agree. (Before M58 a 45mm or 57mm swung to ±40° inside a ±30° `V`.)
#[test]
fn m58_team_weapon_barrels_stay_inside_their_drawn_firing_arc() {
    use crate::gui::squad_asset_audit::{RetailMeshClass, RETAIL_SQUAD_ASSETS};
    use poz2_sim::SquadRole;
    let mut world = crate::m20_replay_tests::flat_world(58);
    let mut template = |role| {
        let id = world.spawn_squad(0, role).expect("team weapon");
        let mut sq = world.squads[&id].clone();
        sq.setup_progress = 1.0;
        sq.cur_speed = 0.0;
        sq.retreating = false;
        sq
    };
    let (mg, at) = (template(SquadRole::MachineGun), template(SquadRole::AtGun));
    let mut audited = Vec::new();
    for row in RETAIL_SQUAD_ASSETS.iter().filter(|r| r.mesh_class == RetailMeshClass::TeamWeapon) {
        let n = row.sbps;
        let mut sq = if n.contains("hmg") || n.contains("machine_gun") {
            mg.clone()
        } else if n.contains("at_gun") || n.contains("antitank") {
            at.clone()
        } else {
            continue; // mortars and howitzers draw range rings, not a `V`
        };
        sq.retail_squad = n.into();
        sq.display_name = row.screen_name.into();
        assert!(sq.is_deployed(), "{n}");
        let cone = crate::crew_cone(&sq);
        assert!(cone.half_arc > 10f32.to_radians() && cone.half_arc <= 90f32.to_radians(), "{n}: ±{:.1}°", cone.half_arc.to_degrees());
        assert!(cone.range >= 30.0, "{n}: {} m", cone.range);
        let sim_half = poz2_sim::weapon_arc_half_angle_deg(&sq).to_radians();
        assert!((cone.half_arc - sim_half).abs() < 1e-4, "{n}: the V is the sim's arc");
        for facing in [0.0f32, 1.1, -2.4, std::f32::consts::PI] {
            // The barrel reaches each edge of the V (so it points at what the sim hits) ...
            for edge in [-0.999f32, 0.999] {
                let want = cone.half_arc * edge;
                let got = crate::team_weapon_traverse(&sq, facing, facing + want);
                assert!((got - want).abs() < 1e-3, "{n}: barrel stops at {:.1}° short of the V edge {:.1}°", got.to_degrees(), want.to_degrees());
            }
            // ... and never past it, however far the turret yaw runs.
            for wild in [-3.0f32, -1.4, 1.4, 3.0] {
                let got = crate::team_weapon_traverse(&sq, facing, facing + wild);
                assert!(got.abs() <= cone.half_arc + 1e-4, "{n}: barrel at {:.1}° outside ±{:.1}°", got.to_degrees(), cone.half_arc.to_degrees());
            }
            // The V opens from the carriage ahead of the squad centre.
            let (px, pz) = (40.0, -12.0);
            let (ax, az) = crate::crew_cone_apex(&sq, px, pz, facing);
            let off = Vec2::new(ax - px, az - pz);
            let gun = crate::crew_gun_local_offset(&sq, facing, false);
            assert!(off.distance(gun) < 1e-4 && off.length() < 3.0, "{n}: apex {off:?}");
            let fwd = Vec2::new(facing.sin(), facing.cos());
            let slot = sq.slot_offsets.first().map_or(Vec2::ZERO, |&(x, z)| Vec2::new(x, z));
            assert!((off - slot).dot(fwd) > 0.1, "{n}: apex not ahead of the gunner (tripod MGs sit 0.16 m ahead)");
            // The wedge spans exactly ±half out to the range.
            let pts = crate::firing_wedge_xz(facing, cone.range, cone.half_arc, 24);
            assert_eq!(pts[0], (0.0, 0.0), "{n}");
            for &(x, z) in &pts[1..] {
                let p = Vec2::new(x, z);
                assert!((p.length() - cone.range).abs() < 1e-2, "{n}");
                let rel = crate::wrap_pi(x.atan2(z) - facing);
                assert!(rel.abs() <= cone.half_arc + 1e-3, "{n}: wedge point at {:.1}°", rel.to_degrees());
            }
        }
        audited.push(n);
    }
    eprintln!("{} team weapons: {audited:?}", audited.len());
    assert!(audited.len() >= 13, "{audited:?}");
    for army in ["dshk", "maxim", "45mm", "zis-3", "mg42", "pak40", "pak43", "m1_57mm", "m2hb", "mg34", "raketenwerfer", "6_pounder", "british_machine_gun"] {
        assert!(audited.iter().any(|n| n.contains(army)), "{army} missing");
    }
}

// --- HUD and UI overflow at 1080p, 1440p and 4K (objective 4) ---------------------------

/// A `Val` in UI px, when it is a fixed length.
fn px(v: Val) -> Option<f32> {
    match v {
        Val::Px(p) => Some(p),
        Val::Auto | Val::Percent(_) | Val::Vw(_) | Val::Vh(_) | Val::VMin(_) | Val::VMax(_) | Val::Em(_) | Val::Rem(_) => None,
    }
}

fn px0(v: Val) -> f32 {
    px(v).unwrap_or(0.0)
}

/// The least main-axis size (UI px) a flex subtree needs, `horizontal` or vertical: a fixed
/// `width`/`height` (or its `min_*`), else the sum of a row's (the max of a column's)
/// in-flow children plus gaps, padding and borders. Text and images count only through
/// their fixed sizes, so this is a lower bound on what Bevy's layout will need.
fn min_content(world: &World, e: Entity, horizontal: bool) -> f32 {
    let Some(n) = world.get::<Node>(e) else { return 0.0 };
    if n.display == Display::None {
        return 0.0;
    }
    let (size, min) = if horizontal { (n.width, n.min_width) } else { (n.height, n.min_height) };
    if let Some(p) = px(size) {
        return p.max(px0(min));
    }
    let along = matches!(n.flex_direction, FlexDirection::Row | FlexDirection::RowReverse) == horizontal;
    let wraps = n.flex_wrap != FlexWrap::NoWrap;
    let gap = px0(if horizontal { n.column_gap } else { n.row_gap });
    let mut total: f32 = 0.0;
    let mut count = 0;
    if let Some(children) = world.get::<Children>(e) {
        for c in children.iter() {
            let Some(cn) = world.get::<Node>(c) else { continue };
            if cn.position_type == PositionType::Absolute || cn.display == Display::None {
                continue;
            }
            let m = &cn.margin;
            let margins = if horizontal { px0(m.left) + px0(m.right) } else { px0(m.top) + px0(m.bottom) };
            let w = min_content(world, c, horizontal) + margins;
            count += 1;
            total = if along && !wraps { total + w } else { total.max(w) };
        }
    }
    if along && !wraps && count > 1 {
        total += gap * (count - 1) as f32;
    }
    let (p, b) = (&n.padding, &n.border);
    let frame = if horizontal {
        px0(p.left) + px0(p.right) + px0(b.left) + px0(b.right)
    } else {
        px0(p.top) + px0(p.bottom) + px0(b.top) + px0(b.bottom)
    };
    (total + frame).max(px0(min))
}

/// The in-game HUD of `faction` (the top bar, the VP ticker and the bottom taskbar,
/// minimap and command card), spawned headless.
fn spawn_game_hud(faction: poz2_sim::Faction) -> App {
    let mut app = App::new();
    let icons = crate::gui::UiIconBank::default();
    app.world_mut().commands().queue(move |world: &mut World| {
        let mut cmds = world.commands();
        crate::spawn_hud(&mut cmds, &icons);
        crate::gui::spawn_coh2_bottom_and_commander_hud(&mut cmds, &icons, faction);
    });
    app.update();
    app
}

/// The UI canvas (UI px) a 16:9 monitor of `height` px gives at the HUD Scale `hud`: Bevy lays
/// `Val::Px` out at `UiScale`.
fn hud_canvas(width: f32, height: f32, hud: crate::hud_scale::HudScale) -> Vec2 {
    Vec2::new(width, height) / crate::hud_scale::ui_scale_for(Vec2::new(width, height), hud, true)
}

/// M58: the in-game HUD of all 5 armies fits the screen at 1080p, 1440p and 4K, at every
/// HUD Scale (75% to 175%): every anchored panel lies inside the canvas, the bottom
/// band's minimap, taskbar and command card leave the taskbar room for its contents, and
/// the stacked bottom-left and right-hand panels clear the bottom band.
#[test]
fn m58_hud_fits_1080p_1440p_and_4k_at_every_hud_scale() {
    let screens = [(1920.0, 1080.0, "1080p"), (2560.0, 1440.0, "1440p"), (3840.0, 2160.0, "4K")];
    let huds = crate::hud_scale::HudScale::ALL;
    let mut problems = Vec::new();
    let mut checked = 0;
    let mut tightest = f32::MAX;
    for faction in [
        poz2_sim::Faction::Soviet,
        poz2_sim::Faction::Wehrmacht,
        poz2_sim::Faction::UsForces,
        poz2_sim::Faction::Okw,
        poz2_sim::Faction::British,
    ] {
        let app = spawn_game_hud(faction);
        let world = app.world();
        let roots: Vec<Entity> = world
            .iter_entities()
            .filter(|e| !e.contains::<ChildOf>() && e.contains::<Node>())
            .map(|e| e.id())
            .collect();
        assert!(roots.len() >= 8, "{faction:?}: {} HUD roots", roots.len());
        for &(sw, sh, label) in &screens {
            for &choice in &huds {
                let (canvas, hud) = (hud_canvas(sw, sh, choice), choice.factor());
                // 16:9 always lays out on the 1920x1080 canvas, shrunk by the HUD Scale.
                assert!((canvas.x - 1920.0 / hud).abs() < 0.5 && (canvas.y - 1080.0 / hud).abs() < 0.5, "{label}");
                // The minimap at its largest pushes the taskbar's left edge out.
                let map = crate::hud_scale::minimap_factor(crate::hud_scale::MinimapSize::ExtraLarge, canvas);
                let pushed = crate::gui::MINIMAP_BOX_PX.0 * (map - 1.0);
                for &r in &roots {
                    let n = world.get::<Node>(r).unwrap();
                    if n.position_type != PositionType::Absolute {
                        continue;
                    }
                    let w = px(n.width).unwrap_or_else(|| min_content(world, r, true));
                    let h = px(n.height).unwrap_or_else(|| min_content(world, r, false));
                    let x0 = match (n.left, n.right) {
                        (Val::Px(l), _) => Some(l),
                        (Val::Percent(p), _) => Some(canvas.x * p / 100.0 + px0(n.margin.left)),
                        (_, Val::Px(rt)) => Some(canvas.x - rt - w),
                        _ => None,
                    };
                    let y0 = match (n.top, n.bottom) {
                        (Val::Px(t), _) => Some(t),
                        (_, Val::Px(b)) => Some(canvas.y - b - h),
                        _ => None,
                    };
                    let width = match (n.left, n.right) {
                        // Stretched between both edges: its contents must fit the gap.
                        (Val::Px(l), Val::Px(rt)) => {
                            let room = canvas.x - l - rt - pushed;
                            let need = min_content(world, r, true);
                            checked += 1;
                            tightest = tightest.min(room - need);
                            assert!(need > 300.0, "{faction:?}: the taskbar measures {need:.0} px");
                            if need > room + 0.5 {
                                problems.push(format!("{faction:?} {label} HUD x{hud}: stretched panel needs {need:.0} px, has {room:.0}"));
                            }
                            room
                        }
                        _ => w,
                    };
                    if let (Some(x0), Some(y0)) = (x0, y0) {
                        checked += 1;
                        let (x1, y1) = (x0 + width, y0 + h);
                        if x0 < -0.5 || y0 < -0.5 || x1 > canvas.x + 0.5 || y1 > canvas.y + 0.5 {
                            problems.push(format!(
                                "{faction:?} {label} HUD x{hud}: root {r:?} [{x0:.0},{y0:.0}]-[{x1:.0},{y1:.0}] outside {:.0}x{:.0}",
                                canvas.x, canvas.y
                            ));
                        }
                    }
                }
            }
        }
    }
    eprintln!("{checked} HUD panel checks; the taskbar's tightest spare room is {tightest:.0} px");
    assert!(checked >= 5 * 9 * 8, "{checked}");
    assert!(problems.is_empty(), "{} HUD overflows:\n{}", problems.len(), problems.join("\n"));
}

// --- Soldier animation poses (objective 4) -----------------------------------------------

/// World bone positions of `bones` posed by `clip` at phase `u`, every channel applied as
/// `animate_soldier_skeletons` does (root translation included). `None` on a bad key.
fn m58_pose(bones: &[poz2_art::RgmBone], clip: &poz2_art::RgaClip, u: f32) -> Option<Vec<Vec3>> {
    let mut wr = vec![Quat::IDENTITY; bones.len()];
    let mut wp = vec![Vec3::ZERO; bones.len()];
    for (i, b) in bones.iter().enumerate() {
        let mut r = Quat::from_array(b.local_rot).normalize();
        let mut t = Vec3::from_array(b.local_pos);
        if let Some(ch) = clip.channels.get(&b.name.to_ascii_lowercase()) {
            let (q, tt) = ch.sample(u);
            let q = Quat::from_array(q);
            if !q.is_finite() || (q.length() - 1.0).abs() > 0.02 {
                return None;
            }
            r = q.normalize();
            if let Some(tt) = tt {
                t = Vec3::from_array(tt);
            }
        }
        if b.parent >= 0 {
            let p = b.parent as usize;
            wr[i] = wr[p] * r;
            wp[i] = wp[p] + wr[p] * t;
        } else {
            wr[i] = r;
            wp[i] = t;
        }
    }
    wp.iter().all(|p| p.is_finite()).then_some(wp)
}

/// M58 live: every soldier clip the renderer loads (locomotion, combat, crew, garrison,
/// vault, deaths) poses one rifleman of each of the 5 armies without a torn or buried
/// body: finite unit-length keys, at least 20 of the skeleton's bones driven (12 for the
/// upper-body fire overlays), no bone over 1.8 m from the pelvis, nothing more than 0.3 m
/// under the ground or over 2.6 m up (M85: 1.3 m more for a man on the lines of his canopy).
/// The two clips of a canopy over a crate or a gun move no soldier.
#[test]
fn m58_live_every_soldier_clip_poses_all_five_armies_cleanly() {
    use crate::anim::SoldierClipId;
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let bank = crate::anim::SoldierAnimBank::load_from_vfs(&vfs);
    let mut ids: Vec<_> = bank.clips.keys().copied().collect();
    ids.retain(|id| !matches!(id, SoldierClipId::CanopyHangs | SoldierClipId::CanopyFalls));
    ids.sort_by_key(|id| format!("{id:?}"));
    assert!(ids.len() >= 40, "{} soldier clips", ids.len());
    let mut problems = Vec::new();
    let mut poses = 0;
    for soldier in [
        "data/art/armies/soviet/soldiers/conscript/conscript.rgm",
        "data/art/armies/german/soldiers/grenadier/grenadier.rgm",
        "data/art/armies/aef/soldiers/rifleman/rifleman.rgm",
        "data/art/armies/west_german/soldiers/volksgrenadier/volksgrenadier.rgm",
        "data/art/armies/british/soldiers/tommy/tommy.rgm",
    ] {
        let model = poz2_art::RgmModel::parse(&vfs.read(soldier).expect("soldier rgm")).expect("parse rgm");
        let bones = &model.bones;
        let pelvis = bones.iter().position(|b| b.name.eq_ignore_ascii_case("metarig_pelvis")).expect("pelvis");
        // The Grenadier's rig has two loose helpers under his feet that carry nothing.
        let worn = |b: &poz2_art::RgmBone| {
            b.parent >= 0 || model.submeshes.iter().flat_map(|s| &s.bone_palette).any(|p| p.name == b.name)
        };
        for id in &ids {
            let clip = &bank.clips[id];
            let hangs = if id.is_jump() { 1.3 } else { 0.0 };
            let driven = bones.iter().filter(|b| clip.channels.contains_key(&b.name.to_ascii_lowercase())).count();
            // Fire overlays drive only the arms, spine and head over the base clip, and so does the
            // way a man holds a gun he carries.
            let need = if format!("{id:?}").ends_with("Overlay") || format!("{id:?}") == "CarryGun" { 12 } else { 20 };
            if driven < need {
                problems.push(format!("{soldier} {id:?}: {driven} bones driven"));
                continue;
            }
            for k in 0..=6 {
                let u = k as f32 / 6.0;
                poses += 1;
                let Some(w) = m58_pose(bones, clip, u) else {
                    problems.push(format!("{soldier} {id:?} u={u:.2}: bad key"));
                    break;
                };
                let hips = w[pelvis];
                let w: Vec<Vec3> = w.into_iter().zip(bones).filter(|(_, b)| worn(b)).map(|(p, _)| p).collect();
                let reach = w.iter().map(|p| p.distance(hips)).fold(0.0, f32::max);
                let low = w.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
                let high = w.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
                // A vaulting soldier's reaching hand is 1.61 m from his pelvis mid-leap.
                if reach > 1.8 || low < -0.3 || high > 2.6 + hangs {
                    problems.push(format!("{soldier} {id:?} u={u:.2}: reach {reach:.2} m, low {low:.2} m, high {high:.2} m"));
                    break;
                }
            }
        }
    }
    eprintln!("{} clips x 5 armies, {poses} poses", ids.len());
    assert!(problems.is_empty(), "{} bad poses:\n{}", problems.len(), problems.join("\n"));
}
