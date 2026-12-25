//! Milestone 85: the art skin a scene names.
//!
//! A retail scene may name an art skin (`winter`, `germany`), and every environment texture
//! that has a version of itself in a `skins/<skin>/` folder beside it is drawn in that
//! version: snow on the roofs, the window sills, the sandbags and the bridges of a winter
//! map, other brick and plaster in a German town. Nothing read the name, so every such map
//! stood in the plain summer textures of the Eastern Front.

use poz2_art::{RgmMaterial, RgmModel};
use poz2_map::ScenarioMap;
use poz2_vfs::Vfs;

use crate::props;

/// The skins `map` names, in the scene's order; none on most summer maps.
pub(crate) fn of_map(vfs: &Vfs, map: &ScenarioMap) -> Vec<String> {
    if map.vfs_base.is_empty() {
        return Vec::new();
    }
    vfs.read(&format!("{}.sgb", map.vfs_base)).map(|b| of_scene(&b)).unwrap_or_default()
}

/// The skins a `.sgb` names: the list that ends its first chunk (`DATA SDSC`), `u32 count`
/// and then each name as `u32 length` + text. A scene without one lists nothing or one
/// empty name.
pub(crate) fn of_scene(sgb: &[u8]) -> Vec<String> {
    let u32_at = |b: &[u8], at: usize| b.get(at..at + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as usize);
    let chunk = || -> Option<&[u8]> {
        let (start, header) = (u32_at(sgb, 24)?, u32_at(sgb, 28)?);
        if sgb.get(start..start + 8)? != b"DATASDSC" {
            return None;
        }
        let data = start + header + u32_at(sgb, start + 16)?;
        sgb.get(data..data.checked_add(u32_at(sgb, start + 12)?)?)
    };
    let Some(chunk) = chunk() else { return Vec::new() };
    // What comes before the list varies with the scene's age, so it is read from its end: the
    // last place from which a count and that many names run exactly to the end of the chunk.
    let names_from = |mut at: usize| -> Option<Vec<String>> {
        let count = u32_at(chunk, at)?;
        at += 4;
        let mut out = Vec::new();
        for _ in 0..(count <= 16).then_some(count)? {
            let len = u32_at(chunk, at)?;
            let name = chunk.get(at + 4..(at + 4).checked_add(len)?)?;
            if !name.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                return None;
            }
            out.push(String::from_utf8_lossy(name).to_ascii_lowercase());
            at += 4 + len;
        }
        (at == chunk.len()).then_some(out)
    };
    let list = (0..chunk.len().saturating_sub(3)).rev().take(512).find_map(names_from);
    list.unwrap_or_default().into_iter().filter(|n| !n.is_empty()).collect()
}

/// The version of the texture at archive path `path` that one of `skins` holds, if any does.
pub(crate) fn skinned_path(vfs: &Vfs, path: &str, skins: &[String]) -> Option<String> {
    let (dir, file) = path.rsplit_once('/')?;
    // The first named wins: snowy Schilberg Outskirts names `winter`, then `germany`.
    skins.iter().map(|skin| format!("{dir}/skins/{skin}/{file}")).find(|p| vfs.get(p).is_some())
}

/// Dresses `model` in `skins`: every texture its materials name that has a version there is
/// named by that version's own path.
pub(crate) fn wear(vfs: &Vfs, model: &mut RgmModel, skins: &[String]) {
    if skins.is_empty() {
        return;
    }
    let dress = |r: &mut Option<String>| {
        let Some(plain) = r.as_deref() else { return };
        let (file, slice) = props::split_layer_tex_ref(plain);
        if let Some(path) = props::resolve_prop_rgt(vfs, &file).and_then(|p| skinned_path(vfs, &p, skins)) {
            *r = Some(props::layer_tex_ref(&path, slice));
        }
    };
    for mat in model.materials.values_mut() {
        // A skin without a relief of its own keeps the plain one, which a material may name
        // only through its diffuse.
        mat.normal_tex = props::material_normal_ref(mat);
        let RgmMaterial { diffuse_tex, alpha_tex, normal_tex, specular_tex, gloss_tex, occlusion_tex, dirt_tex, interior_tex, decals, .. } = mat;
        for r in [diffuse_tex, alpha_tex, normal_tex, specular_tex, gloss_tex, occlusion_tex, dirt_tex, interior_tex] {
            dress(r);
        }
        if let Some(d) = decals {
            for r in [&mut d.diffuse_tex, &mut d.alpha_tex, &mut d.normal_tex, &mut d.specular_tex, &mut d.gloss_tex] {
                dress(r);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use poz2_art::BlueprintArtIndex;
    use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;

    use super::*;
    use crate::building_texture_audit::modded_vfs;
    use crate::props::PropArt;

    /// A scene whose first chunk ends with `tail`.
    fn scene(tail: &[u8]) -> Vec<u8> {
        let mut data = b"\x07\xce\x55\x5a\x04\0\0\0TOOL\0\0\0\0".to_vec();
        data.extend_from_slice(tail);
        let mut out = b"Relic Chunky\r\n\x1a\0".to_vec();
        for v in [3u32, 1, 36, 28, 1] {
            out.extend(v.to_le_bytes());
        }
        out.extend_from_slice(b"DATASDSC");
        for v in [2020u32, data.len() as u32, 0, 2000, 0] {
            out.extend(v.to_le_bytes());
        }
        out.extend(data);
        out.extend_from_slice(b"FOLDPRCH");
        out
    }

    #[test]
    fn m85_a_scene_lists_its_art_skins() {
        let list = |names: &[&str]| {
            let mut tail = (names.len() as u32).to_le_bytes().to_vec();
            for n in names {
                tail.extend((n.len() as u32).to_le_bytes());
                tail.extend(n.as_bytes());
            }
            of_scene(&scene(&tail))
        };
        assert_eq!(list(&["winter"]), ["winter"]);
        assert_eq!(list(&["winter", "germany"]), ["winter", "germany"]);
        assert!(list(&[""]).is_empty(), "one empty name is the plain art");
        assert!(list(&[]).is_empty());
        assert!(of_scene(b"").is_empty() && of_scene(&scene(b"\xff\xff")[..60]).is_empty());
    }

    /// Every ranked map is drawn in the skin its scene names: snow maps in the winter one,
    /// German towns in theirs, and Rails and Metal in the plain art. Wherever the archives
    /// hold a version of a texture for that skin, the model names that version.
    #[test]
    fn m85_ranked_maps_wear_the_skin_their_scene_names() {
        let Some(vfs) = modded_vfs() else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return;
        };
        let index = BlueprintArtIndex::build(&vfs);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let rows = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    while let Some((name, _)) = RETAIL_AUTOMATCH_LINEUP.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e:?}"));
                        let skins = of_map(&vfs, &map);
                        let snow = map.atmosphere().map_or(0.0, |a| a.snow_depth);
                        let (mut dressed, mut plain) = (0, 0);
                        let placed: std::collections::BTreeSet<&str> = map.placed_entities.iter().map(|p| p.ebp_name.as_str()).collect();
                        for ebp in placed {
                            if skins.is_empty() {
                                break;
                            }
                            let PropArt::Drawn(mut model) = props::load_prop_art(&vfs, &index, ebp) else { continue };
                            wear(&vfs, &mut model, &skins);
                            let paths: Vec<String> =
                                props::prop_texture_refs(&model).iter().filter_map(|r| props::resolve_prop_rgt(&vfs, r)).collect();
                            for p in &paths {
                                let (file, _) = props::split_layer_tex_ref(p);
                                assert!(
                                    file.contains("/skins/") || skinned_path(&vfs, &file, &skins).is_none(),
                                    "{name}: {ebp} draws {file}, which has a version for {skins:?}"
                                );
                            }
                            if paths.iter().any(|p| p.contains("/skins/")) { dressed += 1 } else { plain += 1 }
                        }
                        rows.lock().unwrap().push((name.to_string(), skins, snow, dressed, plain));
                    }
                });
            }
        });
        let mut rows = rows.into_inner().unwrap();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, skins, snow, dressed, plain) in &rows {
            println!("{name:44} skins {skins:?} snow {snow:.2}: {dressed} kinds of prop wear it, {plain} have no version");
        }
        let of = |stem: &str| rows.iter().find(|r| r.0.contains(stem)).map(|r| r.1.clone());
        for (stem, skin) in [("4p_semois_winter", "winter"), ("4p_rzhev_frontline", "winter"), ("6p_port_of_hamburg", "germany"), ("(2-4)_compound", "germany")] {
            assert_eq!(of(stem).unwrap_or_else(|| panic!("{stem} is a ranked map")), [skin], "{stem}");
        }
        if let Some(skins) = of("4p_rails_and_metal") {
            assert!(skins.is_empty(), "Rails and Metal: {skins:?}");
        }
        assert!(rows.iter().filter(|r| !r.1.is_empty()).count() >= 10, "many ranked maps name a skin");
        assert!(rows.iter().filter(|r| !r.1.is_empty()).all(|r| r.3 > 0), "and on each of them something wears it");
    }
}
