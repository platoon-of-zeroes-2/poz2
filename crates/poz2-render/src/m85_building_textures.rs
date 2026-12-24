//! Milestone 85 Lane 2: which texture every building of the ranked maps and of Rails and
//! Metal draws, against what its retail model names.
//!
//! JD: "I did notice a couple of buildings with the wrong textures (on rails and metal)".

use std::collections::{BTreeMap, BTreeSet, HashMap};

use bevy::prelude::*;
use poz2_art::{BlueprintArtIndex, RgmModel, RgtTexture};
use poz2_map::ScenarioMap;
use poz2_vfs::{ModRegistry, Vfs};

use crate::props::{self, PropArt};

/// The game as the client mounts it: the archives, then every enabled Workshop pack.
pub(crate) fn modded_vfs() -> Option<Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    let mut vfs = Vfs::mount(&dir, "english").ok()?;
    vfs.mount_mod_overlay(&ModRegistry::discover(Some(&dir)));
    Some(vfs)
}

fn tris(m: &RgmModel, mat: &str) -> usize {
    m.submeshes.iter().filter(|s| s.material_name.eq_ignore_ascii_case(mat)).map(|s| s.indices.len() / 3).sum()
}

/// Rails and Metal as JD plays it (a Workshop map), retail's own, and the 44 ranked maps:
/// each one's name and what it places. Maps that are not installed are left out.
pub(crate) fn building_maps(vfs: &Vfs) -> Vec<(String, BTreeSet<String>)> {
    let names: Vec<&str> = ["aod_railsandmetal", "4p_rails_and_metal"]
        .into_iter()
        .chain(poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP.iter().map(|(n, _)| *n))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(name) = names.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let Ok(map) = ScenarioMap::load_from_vfs(vfs, name) else { continue };
                    let placed = map.placed_entities.iter().map(|p| p.ebp_name.to_ascii_lowercase()).collect();
                    out.lock().unwrap().push((name.to_string(), placed));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort();
    out
}

/// The slices of the texture `reference` names, by its own file.
fn whole(vfs: &Vfs, reference: &str) -> Vec<RgtTexture> {
    let path = props::resolve_prop_rgt(vfs, &props::split_layer_tex_ref(reference).0).unwrap_or_default();
    vfs.read(&path).ok().and_then(|b| RgtTexture::parse_layers(&b).ok()).unwrap_or_default()
}

/// JD: "a couple of buildings with the wrong textures (on rails and metal)". Every wall,
/// floor and roof panel of every building on that map and on the 44 ranked maps wears the
/// slice of its building set that retail stored with the panel, in colour and in relief.
///
/// The industrial set's six slices were taken to be in the order of their names. They are
/// not: the barracks on Rails and Metal had concrete floor for walls and plaster for a roof.
#[test]
fn m85_every_building_panel_wears_the_slice_retail_stored() {
    let Some(vfs) = modded_vfs() else {
        eprintln!("skipping: Company of Heroes 2 is not installed");
        return;
    };
    let index = BlueprintArtIndex::build(&vfs);
    let maps = building_maps(&vfs);
    assert!(maps.len() >= 44, "only {} maps load", maps.len());
    let mut used_by: BTreeMap<&str, &str> = BTreeMap::new();
    for (map, placed) in &maps {
        for ebp in placed {
            used_by.entry(ebp).or_insert(map);
        }
    }
    let mut wrong: Vec<String> = Vec::new();
    let mut sets: BTreeMap<String, usize> = BTreeMap::new();
    let mut worn: BTreeMap<(String, String), BTreeMap<usize, usize>> = BTreeMap::new();
    let (mut buildings, mut panels_seen) = (BTreeSet::new(), 0usize);
    for (ebp, map) in &used_by {
        let Some(path) = index.resolve_rgm_path(&vfs, ebp) else { continue };
        let Ok(bytes) = vfs.read(&path) else { continue };
        let Some(raw) = props::parse_intact(&vfs, &path, &bytes) else { continue };
        let stored = props::read_building_panels(&bytes, &raw);
        if stored.is_empty() {
            continue;
        }
        let PropArt::Drawn(model) = props::load_prop_art(&vfs, &index, ebp) else {
            wrong.push(format!("{map}: {ebp} is not drawn"));
            continue;
        };
        buildings.insert(*ebp);
        let drawn: Vec<_> = model.submeshes.iter().filter(|s| s.group_name == "panels").collect();
        assert_eq!(drawn.len(), stored.len(), "{map}: {ebp} draws every panel");
        for (sub, panel) in drawn.iter().zip(&stored) {
            panels_seen += 1;
            let shared = &raw.materials[&panel.sub.material_name.to_ascii_lowercase()];
            let Some(slice) = panel.slice else {
                wrong.push(format!("{map}: {ebp} {} has no slice", panel.sub.name));
                continue;
            };
            let Some(mat) = model.materials.get(&sub.material_name.to_ascii_lowercase()) else {
                wrong.push(format!("{map}: {ebp} {} lost its material {}", sub.name, sub.material_name));
                continue;
            };
            let inside = panel.is_interior() && shared.interior_tex.is_some();
            let base = if inside { &shared.interior_tex } else { &shared.diffuse_tex };
            for (what, want, got) in [("colour", base, &mat.diffuse_tex), ("relief", &shared.normal_tex, &mat.normal_tex)] {
                let (Some(want), Some(got)) = (want, got) else {
                    wrong.push(format!("{map}: {ebp} {} has no {what}", sub.name));
                    continue;
                };
                if props::split_layer_tex_ref(got) != (want.clone(), slice) {
                    wrong.push(format!("{map}: {ebp} {} wears {got} for {what}, retail slice {slice} of {want}", sub.name));
                }
                match props::resolve_prop_rgt(&vfs, got) {
                    Some(p) => *sets.entry(p).or_default() += 1,
                    None => wrong.push(format!("{map}: {ebp} {got} is not in the archives")),
                }
            }
            if let (Some(substance), Some(dif)) = (&panel.substance, &shared.diffuse_tex) {
                *worn.entry((dif.to_ascii_lowercase(), substance.to_ascii_lowercase())).or_default().entry(slice).or_default() += 1;
            }
        }
    }
    println!("{} maps, {} buildings, {panels_seen} panels, {} slices", maps.len(), buildings.len(), sets.len());
    for ((set, substance), slices) in &worn {
        println!("    {substance:42} {slices:?}  {set}");
    }
    assert!(wrong.is_empty(), "{} panels wear the wrong texture:\n{}", wrong.len(), wrong[..wrong.len().min(30)].join("\n"));
    assert!(buildings.len() >= 100 && panels_seen >= 10_000, "{} buildings, {panels_seen} panels", buildings.len());
    for path in sets.keys() {
        let tex = props::read_prop_rgt(&vfs, path).unwrap_or_else(|| panic!("{path} decodes"));
        assert!(props::texture_is_gpu_safe(&tex), "{path} uploads");
    }
    // The industrial set, slice by slice, as its own buildings store it.
    let industrial = |substance: &str| {
        let slices = worn.iter().filter(|((set, s), _)| set.contains("substance_eastern_industrial") && s == substance);
        slices.flat_map(|(_, n)| n.keys().copied()).collect::<BTreeSet<usize>>()
    };
    for (substance, slice) in [
        ("substance_roof_flat_01", 0),
        ("substance_wall_brick_01", 1),
        ("substance_wall_plasterstone_01", 2),
        ("substance_wall_bricktile_01", 3),
        ("substance_roof_metals_01", 4),
        ("substance_floor_concrete_01", 5),
    ] {
        let seen = industrial(substance);
        assert!(seen.is_empty() || seen == BTreeSet::from([slice]), "{substance} is slice {slice}: {seen:?}");
    }
    assert!(!industrial("substance_wall_brick_01").is_empty(), "the ranked maps have brick factories");
}

/// How alike two pictures of one surface are (1: the same), by their green channel: about
/// the brightness of a colour, and the slope along V of a normal map, whose two ways of
/// packing are read alike. The larger one is averaged down to the smaller.
fn likeness(a: &RgtTexture, b: &RgtTexture, relief: bool) -> f32 {
    let (small, large) = if a.width <= b.width { (a, b) } else { (b, a) };
    let step = (large.width / small.width).max(1) as usize;
    let pixels = |t: &RgtTexture| if relief { poz2_art::pbr::unpack_normal_map(t).normal_rgba } else { t.decode_rgba8() };
    let (pa, pb) = (pixels(small), pixels(large));
    let lum = |p: &[u8], i: usize| f64::from(p[i * 4 + 1]);
    let mut sums = [0.0f64; 5];
    let mut n = 0.0f64;
    for y in (0..small.height as usize).step_by(3) {
        for x in (0..small.width as usize).step_by(3) {
            let u = lum(&pa, y * small.width as usize + x);
            let block = (0..step * step).map(|k| lum(&pb, (y * step + k / step) * large.width as usize + x * step + k % step));
            let v = block.sum::<f64>() / (step * step) as f64;
            for (s, t) in sums.iter_mut().zip([u, v, u * u, v * v, u * v]) {
                *s += t;
            }
            n += 1.0;
        }
    }
    let [u, v, uu, vv, uv] = sums.map(|s| s / n);
    ((uv - u * v) / ((uu - u * u) * (vv - v * v)).sqrt().max(1e-9)) as f32
}

/// The slice a panel stores is the substance it is named for: retail also ships some of
/// them as single pictures under that name, and each is most like the slice its panels wear.
#[test]
fn m85_the_stored_slice_is_the_substance_the_panel_names() {
    let Some(vfs) = modded_vfs() else { return };
    let set = |folder: &str, set: &str, kind: &str| {
        whole(&vfs, &format!("art/environment/buildings/{folder}/shared_textures/substances/substance_{set}_{kind}"))
    };
    let objects = "data/art/environment/objects";
    let single = |path: &str| vfs.read(path).ok().and_then(|b| RgtTexture::parse(&b).ok());
    let mut checked = 0;
    for (slices, picture, slice) in [
        (set("eastern_industrial", "eastern_industrial", "nrm"), format!("{objects}/oob_objects/shared_textures/substance_floor_concrete_01_nrm.rgt"), 5),
        (set("eastern_urban", "eastern_urban", "dif"), format!("{objects}/xp1_test_buildings/shared_textures/substance_floor_wooden_01_dif.rgt"), 0),
        (set("eastern_urban", "eastern_urban", "dif"), format!("{objects}/xp1_test_buildings/shared_textures/substance_roof_slatediam_01_dif.rgt"), 1),
        (set("eastern_urban", "eastern_urban", "dif"), format!("{objects}/xp1_test_buildings/shared_textures/substance_roof_zincslum_01_dif.rgt"), 2),
        (set("eastern_urban", "eastern_urban", "dif"), format!("{objects}/xp1_test_buildings/shared_textures/substance_wall_plaster_01_dif.rgt"), 3),
    ] {
        let Some(one) = single(&picture) else { continue };
        let like: Vec<f32> = slices.iter().map(|s| likeness(s, &one, picture.contains("_nrm"))).collect();
        println!("{picture}: {like:.2?}");
        assert!(like[slice] > 0.7, "{picture} is slice {slice}: {like:.2?}");
        assert!(like.iter().enumerate().all(|(i, l)| i == slice || *l < 0.45), "{picture}: {like:.2?}");
        checked += 1;
    }
    assert!(checked >= 4, "{checked} single pictures");
}

/// Every part of every prop on those maps finds the material its model names, and that
/// material's own colour picture: a part whose material is lost is drawn in whichever one
/// of the model's others comes first, and a picture that is lost in a flat colour.
#[test]
fn m85_no_prop_part_wears_a_stand_in_texture() {
    let Some(vfs) = modded_vfs() else {
        eprintln!("skipping: Company of Heroes 2 is not installed");
        return;
    };
    let index = BlueprintArtIndex::build(&vfs);
    let maps = building_maps(&vfs);
    let mut used_by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (map, placed) in &maps {
        for ebp in placed {
            used_by.entry(ebp).or_default().push(map);
        }
    }
    let (mut drawn, mut parts) = (0, 0);
    let mut wrong = Vec::new();
    for (ebp, maps) in &used_by {
        let PropArt::Drawn(model) = props::load_prop_art(&vfs, &index, ebp) else { continue };
        drawn += 1;
        for sub in &model.submeshes {
            parts += 1;
            let name = sub.material_name.to_ascii_lowercase();
            let Some(mat) = model.materials.get(&name) else {
                wrong.push(format!("{ebp} ({} maps, {}): {} has no material {name:?}", maps.len(), maps[0], sub.name));
                continue;
            };
            let Some(tex) = mat.diffuse_tex.as_deref() else {
                wrong.push(format!("{ebp} ({} maps, {}): {name} [{}] names no picture, {} triangles", maps.len(), maps[0], mat.shader, sub.indices.len() / 3));
                continue;
            };
            if props::resolve_prop_rgt(&vfs, tex).is_none() {
                wrong.push(format!("{ebp} ({} maps, {}): {name} names {tex}, which is not in the archives", maps.len(), maps[0]));
            }
        }
    }
    wrong.sort();
    wrong.dedup();
    println!("{drawn} kinds of prop, {parts} parts, {} wrong", wrong.len());
    assert!(wrong.is_empty(), "{} parts wear a stand-in:\n{}", wrong.len(), wrong[..wrong.len().min(60)].join("\n"));
    assert!(drawn >= 800 && parts >= 20_000, "{drawn} kinds, {parts} parts");
}

/// Prints every blueprint of `POZ2_M85_MAP` with its materials; not a check.
#[test]
#[ignore = "prints the building textures of a map"]
fn m85_print_the_building_textures() {
    let Some(vfs) = modded_vfs() else { return };
    let query = std::env::var("POZ2_M85_MAP").unwrap_or_else(|_| "aod_railsandmetal".into());
    let map = ScenarioMap::load_from_vfs(&vfs, &query).unwrap_or_else(|e| panic!("{query}: {e:?}"));
    let index = BlueprintArtIndex::build(&vfs);
    let mut stems: HashMap<String, Vec<String>> = HashMap::new();
    for e in vfs.iter().filter(|e| e.vfs_path.ends_with(".rgm")) {
        let stem = e.vfs_path.rsplit('/').next().unwrap_or("").trim_end_matches(".rgm").to_string();
        stems.entry(stem).or_default().push(e.vfs_path.clone());
    }
    let mut placed: BTreeMap<String, usize> = BTreeMap::new();
    for p in &map.placed_entities {
        *placed.entry(p.ebp_name.to_ascii_lowercase()).or_default() += 1;
    }
    println!("MAP {query}: {} placed, {} blueprints", map.placed_entities.len(), placed.len());
    for (ebp, n) in &placed {
        let model = match props::load_prop_art(&vfs, &index, ebp) {
            PropArt::Drawn(m) => m,
            PropArt::Helper => continue,
            PropArt::Missing => {
                println!("EBP {ebp} x{n} MISSING");
                continue;
            }
            PropArt::Broken => {
                println!("EBP {ebp} x{n} BROKEN");
                continue;
            }
        };
        let path = index.resolve_rgm_path(&vfs, ebp).unwrap_or_default();
        let stem = path.rsplit('/').next().unwrap_or("").trim_end_matches(".rgm").to_string();
        let others: Vec<&String> = stems.get(&stem).into_iter().flatten().filter(|p| **p != path).collect();
        println!("EBP {ebp} x{n} {path}{}", if others.is_empty() { String::new() } else { format!(" ALSO {others:?}") });
        let mut keys: Vec<&String> = model.materials.keys().collect();
        keys.sort();
        for k in keys {
            let m = &model.materials[k];
            let used = tris(&model, k);
            let resolved = m.diffuse_tex.as_deref().and_then(|d| props::resolve_prop_rgt(&vfs, d));
            println!(
                "    MAT {k} [{}] tris={used} dif={:?} -> {} nrm={:?} dirt={:?} occ={:?} alpha={:?} team={:?}",
                m.shader,
                m.diffuse_tex.as_deref().unwrap_or("-"),
                resolved.as_deref().unwrap_or("NONE"),
                m.normal_tex.as_deref().unwrap_or("-"),
                m.dirt_tex.as_deref().unwrap_or("-"),
                m.occlusion_tex.as_deref().unwrap_or("-"),
                m.alpha_tex.as_deref().unwrap_or("-"),
                m.team_tex.as_deref().unwrap_or("-"),
            );
        }
        let lost: BTreeSet<&str> = model
            .submeshes
            .iter()
            .filter(|s| !model.materials.contains_key(&s.material_name.to_ascii_lowercase()))
            .map(|s| s.material_name.as_str())
            .collect();
        for l in lost {
            println!("    LOST material {l:?} on {} triangles", tris(&model, l));
        }
    }
}

/// Where a ray meets a triangle, in metres along it (either side).
fn hit(from: Vec3, dir: Vec3, t: [Vec3; 3]) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = from - t[0];
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = dir.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| e2.dot(q) / det)
}

/// Prints what lies behind the window and door openings of `POZ2_M85_EBP`; not a check.
#[test]
#[ignore = "prints what the walls of a building hide"]
fn m85_print_what_the_walls_hide() {
    let Some(vfs) = modded_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let list = std::env::var("POZ2_M85_EBP").unwrap_or_else(|_| {
        "wood_3x2_barracks_01,wood_3x2_barracks_03,brick01_1x1_01,log_wooden_2x3x1_cottage_01,brick01_3x2x3_01,multisub_3x3x2_01".into()
    });
    for ebp in list.split(',') {
        let PropArt::Drawn(model) = props::load_prop_art(&vfs, &index, ebp) else {
            println!("{ebp}: no model");
            continue;
        };
        let mut others: Vec<(String, [Vec3; 3])> = Vec::new();
        for s in model.submeshes.iter().filter(|s| s.group_name != "panels") {
            for t in s.indices.as_chunks::<3>().0 {
                others.push((format!("{}|{}", s.group_name, s.material_name), [0, 1, 2].map(|k| Vec3::from_array(s.positions[t[k] as usize]))));
            }
        }
        let mut sheets: HashMap<String, (usize, usize, Vec<u8>)> = HashMap::new();
        let mut shown: BTreeMap<String, [usize; 6]> = BTreeMap::new();
        for s in model.submeshes.iter().filter(|s| s.group_name == "panels" && !s.name.to_ascii_lowercase().ends_with("_interior")) {
            let mat = &model.materials[&s.material_name.to_ascii_lowercase()];
            let Some(alp) = mat.decals.as_ref().and_then(|d| d.alpha_tex.clone()) else { continue };
            let (w, h, rgba) = sheets.entry(alp.clone()).or_insert_with(|| {
                let path = props::resolve_prop_rgt(&vfs, &alp).expect("the decal sheet resolves");
                let t = props::read_prop_rgt(&vfs, &path).expect("the decal sheet decodes");
                (t.width as usize, t.height as usize, t.decode_rgba8())
            });
            let row = shown.entry(s.material_name.clone()).or_default();
            for t in s.indices.as_chunks::<3>().0 {
                let p = [0, 1, 2].map(|k| Vec3::from_array(s.positions[t[k] as usize]));
                let uv = [0, 1, 2].map(|k| Vec2::from_array(s.uvs1[t[k] as usize]));
                let cross = (p[1] - p[0]).cross(p[2] - p[0]);
                let n = Vec3::from_array(s.normals[t[0] as usize]);
                let area = 0.5 * cross.length();
                let k = (area * 40.0).ceil() as usize;
                for i in 0..k {
                    let (a, b) = ((i as f32 * 0.754_877_7).fract(), (i as f32 * 0.569_840_3).fract());
                    let (a, b) = if a + b > 1.0 { (1.0 - a, 1.0 - b) } else { (a, b) };
                    let at = p[0] + (p[1] - p[0]) * a + (p[2] - p[0]) * b;
                    let q = uv[0] + (uv[1] - uv[0]) * a + (uv[2] - uv[0]) * b;
                    let (x, y) = (
                        ((q.x.rem_euclid(1.0) * *w as f32) as usize).min(*w - 1),
                        ((q.y.rem_euclid(1.0) * *h as f32) as usize).min(*h - 1),
                    );
                    let alpha = rgba[(y * *w + x) * 4 + 3];
                    row[0] += 1;
                    if alpha >= 64 {
                        row[1] += usize::from(alpha > 140);
                        continue;
                    }
                    row[2] += 1;
                    let mut front = f32::MAX;
                    let mut back = f32::MAX;
                    for (_, tri) in &others {
                        if let Some(d) = hit(at, n, *tri) {
                            if (0.0..1.0).contains(&d) {
                                front = front.min(d);
                            } else if (-1.0..0.0).contains(&d) {
                                back = back.min(-d);
                            }
                        }
                    }
                    if front < f32::MAX {
                        row[3] += 1;
                    } else if back < f32::MAX {
                        row[4] += 1;
                    } else {
                        row[5] += 1;
                    }
                }
            }
        }
        println!("{ebp}: {} triangles besides the panels", others.len());
        for (m, r) in &shown {
            println!(
                "    {m:40} samples {:6} decal {:4.1}% cut {:4.1}% (of the cut: frame in front {:.0}%, frame hidden behind {:.0}%, nothing within 1 m {:.0}%)",
                r[0],
                r[1] as f32 * 100.0 / r[0].max(1) as f32,
                r[2] as f32 * 100.0 / r[0].max(1) as f32,
                r[3] as f32 * 100.0 / r[2].max(1) as f32,
                r[4] as f32 * 100.0 / r[2].max(1) as f32,
                r[5] as f32 * 100.0 / r[2].max(1) as f32
            );
        }
    }
}

/// Prints the materials whose own `alphatex` is in the archives, and how much of what they
/// draw it would cut away; not a check.
#[test]
#[ignore = "prints which materials name an alpha map"]
fn m85_print_the_alpha_maps() {
    let Some(vfs) = modded_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let maps = building_maps(&vfs);
    let mut seen: BTreeSet<&String> = BTreeSet::new();
    let mut sheets: HashMap<String, Option<(usize, usize, Vec<u8>)>> = HashMap::new();
    // (diffuse, alpha) -> [area, alpha below a quarter, below a half, below nine tenths, own punch]
    let mut rows: BTreeMap<(String, String, String), [f32; 5]> = BTreeMap::new();
    let mut users: BTreeMap<(String, String, String), BTreeSet<String>> = BTreeMap::new();
    for (_, placed) in &maps {
        for ebp in placed {
            if !seen.insert(ebp) {
                continue;
            }
            let PropArt::Drawn(model) = props::load_prop_art(&vfs, &index, ebp) else { continue };
            for sub in &model.submeshes {
                let Some(m) = model.materials.get(&sub.material_name.to_ascii_lowercase()) else { continue };
                let (Some(dif), Some(alp)) = (&m.diffuse_tex, &m.alpha_tex) else { continue };
                let mut load = |r: &str| {
                    sheets
                        .entry(r.to_ascii_lowercase())
                        .or_insert_with(|| {
                            let p = props::resolve_prop_rgt(&vfs, r)?;
                            let t = props::read_prop_rgt(&vfs, &p)?;
                            Some((t.width as usize, t.height as usize, t.decode_rgba8()))
                        })
                        .clone()
                };
                let (Some(a), Some(d)) = (load(alp), load(dif)) else { continue };
                let at = |s: &(usize, usize, Vec<u8>), uv: Vec2| {
                    let x = ((uv.x.rem_euclid(1.0) * s.0 as f32) as usize).min(s.0 - 1);
                    let y = ((uv.y.rem_euclid(1.0) * s.1 as f32) as usize).min(s.1 - 1);
                    f32::from(s.2[(y * s.0 + x) * 4 + 3]) / 255.0
                };
                let key = (m.shader.clone(), dif.rsplit('\\').next().unwrap_or("").to_string(), alp.rsplit('\\').next().unwrap_or("").to_string());
                let row = rows.entry(key.clone()).or_default();
                users.entry(key).or_default().insert(ebp.clone());
                for t in sub.indices.as_chunks::<3>().0 {
                    let p = [0, 1, 2].map(|k| Vec3::from_array(sub.positions[t[k] as usize]));
                    let uv = [0, 1, 2].map(|k| Vec2::from_array(sub.uvs[t[k] as usize]));
                    let m2 = 0.5 * (p[1] - p[0]).cross(p[2] - p[0]).length() / 24.0;
                    for i in 0..24 {
                        let (x, y) = ((i as f32 * 0.754_877_7).fract(), (i as f32 * 0.569_840_3).fract());
                        let (x, y) = if x + y > 1.0 { (1.0 - x, 1.0 - y) } else { (x, y) };
                        let q = uv[0] + (uv[1] - uv[0]) * x + (uv[2] - uv[0]) * y;
                        let v = at(&a, q);
                        row[0] += m2;
                        row[1] += if v < 0.25 { m2 } else { 0.0 };
                        row[2] += if v < 0.5 { m2 } else { 0.0 };
                        row[3] += if v < 0.9 { m2 } else { 0.0 };
                        row[4] += if at(&d, q) < 0.5 { m2 } else { 0.0 };
                    }
                }
            }
        }
    }
    for (k, r) in &rows {
        let u = &users[k];
        println!(
            "{:22} {:44} {:44} area {:7.0} alpha<.25 {:4.1}% <.5 {:4.1}% <.9 {:4.1}% own punch {:4.1}% ({} props: {})",
            k.0, k.1, k.2, r[0], r[1] * 100.0 / r[0], r[2] * 100.0 / r[0], r[3] * 100.0 / r[0], r[4] * 100.0 / r[0],
            u.len(), u.iter().take(3).cloned().collect::<Vec<_>>().join(",")
        );
    }
}

/// Prints how the ribbons of `POZ2_M85_EBP` (reveals, sills, lintels) lie on the decal sheet
/// their material names; not a check.
#[test]
#[ignore = "prints how the ribbons lie on the decal sheet"]
fn m85_print_the_ribbons_on_the_sheet() {
    let Some(vfs) = modded_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let list = std::env::var("POZ2_M85_EBP").unwrap_or_else(|_| {
        "wood_3x2_barracks_01,brick01_1x1_01,log_wooden_2x3x1_cottage_01,brick01_3x2x3_01,multisub_3x3x2_01,ardenes_brick_01_2x2x2_4sided_01".into()
    });
    for ebp in list.split(',') {
        let PropArt::Drawn(model) = props::load_prop_art(&vfs, &index, ebp) else { continue };
        for s in model.submeshes.iter().filter(|s| s.group_name == "ribbons") {
            let m = &model.materials[&s.material_name.to_ascii_lowercase()];
            let Some(alp) = m.decals.as_ref().and_then(|d| d.alpha_tex.clone()) else {
                println!("{ebp}: {} [{}] names no sheet", s.material_name, m.shader);
                continue;
            };
            let t = props::read_prop_rgt(&vfs, &props::resolve_prop_rgt(&vfs, &alp).unwrap()).unwrap();
            let (w, h, rgba) = (t.width as usize, t.height as usize, t.decode_rgba8());
            let mut hist = [0.0f32; 11];
            let mut area = 0.0;
            let (mut lo, mut hi) = (Vec2::MAX, Vec2::MIN);
            for t in s.indices.as_chunks::<3>().0 {
                let p = [0, 1, 2].map(|k| Vec3::from_array(s.positions[t[k] as usize]));
                let uv = [0, 1, 2].map(|k| Vec2::from_array(s.uvs1[t[k] as usize]));
                for q in uv {
                    lo = lo.min(q);
                    hi = hi.max(q);
                }
                let m2 = 0.5 * (p[1] - p[0]).cross(p[2] - p[0]).length() / 24.0;
                for i in 0..24 {
                    let (x, y) = ((i as f32 * 0.754_877_7).fract(), (i as f32 * 0.569_840_3).fract());
                    let (x, y) = if x + y > 1.0 { (1.0 - x, 1.0 - y) } else { (x, y) };
                    let q = uv[0] + (uv[1] - uv[0]) * x + (uv[2] - uv[0]) * y;
                    let x = ((q.x.rem_euclid(1.0) * w as f32) as usize).min(w - 1);
                    let y = ((q.y.rem_euclid(1.0) * h as f32) as usize).min(h - 1);
                    hist[usize::from(rgba[(y * w + x) * 4 + 3]) * 10 / 255] += m2;
                    area += m2;
                }
            }
            println!("{ebp}: {} {} tris, {area:.1} m2, uv {lo:.2} to {hi:.2}, alpha tenths {:?}", s.material_name, s.indices.len() / 3,
                hist.map(|v| (v * 100.0 / area).round() as i32));
        }
    }
}

/// Prints the maps on which two textures share a file name, and the references that do not
/// say which of the two they mean; not a check.
#[test]
#[ignore = "prints textures that share a file name"]
fn m85_print_the_textures_that_share_a_name() {
    let Some(vfs) = modded_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let maps = building_maps(&vfs);
    let mut refs: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for ebp in maps.iter().flat_map(|m| &m.1).collect::<BTreeSet<_>>() {
        if let PropArt::Drawn(model) = props::load_prop_art(&vfs, &index, ebp) {
            let of = props::prop_texture_refs(&model).into_iter().filter_map(|r| Some((r.clone(), props::resolve_prop_rgt(&vfs, &r)?)));
            refs.insert(ebp.clone(), of.collect());
        }
    }
    for (map, placed) in &maps {
        let mut files: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (_, path) in placed.iter().filter_map(|e| refs.get(e)).flatten() {
            files.entry(path.rsplit('/').next().unwrap()).or_default().insert(path);
        }
        for (file, paths) in files.iter().filter(|(_, p)| p.len() > 1) {
            let same = paths.iter().map(|p| vfs.read(p).ok()).collect::<BTreeSet<_>>().len() == 1;
            let vague: BTreeSet<String> = placed
                .iter()
                .filter_map(|e| Some((e, refs.get(e)?)))
                .flat_map(|(e, r)| r.iter().map(move |r| (e, r)))
                .filter(|(_, (_, path))| path.ends_with(&format!("/{file}")))
                .filter(|(_, (r, path))| props::texture_key(&HashMap::new(), r).is_none() && !path.trim_start_matches("data/").eq_ignore_ascii_case(&format!("{}.rgt", r.replace('\\', "/").trim_end_matches(".tga").trim_end_matches(".rgt"))))
                .map(|(e, (r, path))| format!("{e}: {r} -> {path}"))
                .collect();
            println!("{map}: {file} {}{}", if same { "same bytes in " } else { "" }, paths.len());
            for v in vague {
                println!("        {v}");
            }
        }
    }
}
