//! Issue #122: which props have holes, over every installed prop model.
use bevy::ecs::world::CommandQueue;

use super::*;

/// Share of the surface drawn with `mat_key` that lies on clear texels of an RGBA8 picture.
fn clear_share(model: &RgmModel, mat_key: &str, (rgba, w, h): &(Vec<u8>, usize, usize)) -> f32 {
    const N: usize = 6;
    let (mut clear, mut all) = (0.0f32, 0.0f32);
    for sub in model.submeshes.iter().filter(|s| s.material_name.eq_ignore_ascii_case(mat_key)) {
        for t in sub.indices.as_chunks::<3>().0 {
            let at = |k: usize| (Vec3::from(sub.positions[t[k] as usize]), Vec2::from(sub.uvs[t[k] as usize]));
            let [(a, ua), (b, ub), (c, uc)] = [at(0), at(1), at(2)];
            let area = (b - a).cross(c - a).length();
            for (i, j) in (0..N).flat_map(|i| (0..N - i).map(move |j| (i, j))) {
                let uv = ua + (ub - ua) * ((i as f32 + 0.33) / N as f32) + (uc - ua) * ((j as f32 + 0.33) / N as f32);
                let texel = |t: f32, n: usize| ((t.rem_euclid(1.0) * n as f32) as usize).min(n - 1);
                all += area;
                if rgba[(texel(uv.y, *h) * w + texel(uv.x, *w)) * 4 + 3] < 128 {
                    clear += area;
                }
            }
        }
    }
    clear / all.max(1e-6)
}

/// The material of every part of `ebp` as [`spawn_map_props`] makes it.
fn spawned(vfs: &Vfs, ebp: &str) -> Vec<StandardMaterial> {
    let placed = [PlacedEntity {
        id: 1,
        ebp_name: ebp.to_string(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [0.0; 3],
    }];
    let mut pre = PreloadedMapProps::load_for_map(vfs, &placed);
    let mut world = World::new();
    let mut queue = CommandQueue::default();
    let mut materials = Assets::<StandardMaterial>::default();
    let mut images = Assets::<Image>::default();
    spawn_map_props(
        &mut Commands::new(&mut queue, &world),
        &mut pre.textures,
        &mut pre.models,
        &placed,
        &mut Assets::default(),
        &mut materials,
        &mut Assets::default(),
        &mut images,
        PropLook::full(false),
    );
    queue.apply(&mut world);
    let mut parts = world.query::<&MeshMaterial3d<StandardMaterial>>();
    let out: Vec<_> = parts.iter(&world).map(|m| materials.get(&m.0).unwrap().clone()).collect();
    assert!(!out.is_empty(), "{ebp} is drawn");
    out
}

fn is_mask(m: &StandardMaterial) -> bool {
    matches!(m.alpha_mode, AlphaMode::Mask(_))
}

#[test]
fn an_engine_constant_for_an_alpha_map_leaves_the_prop_solid() {
    let with = |alpha: Option<&str>| poz2_art::RgmMaterial { alpha_tex: alpha.map(str::to_string), ..default() };
    assert!(!cutout::alpha_is_coverage(&with(Some("shaders\\texture_white"))));
    assert!(cutout::alpha_is_coverage(&with(Some("art\\environment\\objects\\walls\\some_alp"))));
    assert!(cutout::alpha_is_coverage(&with(None)));
}

/// Issue #122: the iron railing between Hamburg's brick posts was a black slab. The mask is
/// what gives a hole to the depth prepass and the shadow map as well.
#[test]
fn live_wrought_iron_is_see_through_from_both_sides() {
    let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
        eprintln!("skip wrought iron: CoH2 install missing");
        return;
    };
    let vfs = Vfs::mount(&dir, "english").expect("mount CoH2 VFS");
    let index = BlueprintArtIndex::build(&vfs);
    for ebp in ["wroughtiron_brick_m_01", "large_iron_gate_01", "wrought_iron_gate", "iron_gate_l_01"] {
        assert!(spawned(&vfs, ebp).iter().any(is_mask), "{ebp} is a black slab");
        // Culling can stay on: what is modelled faces both ways in equal parts.
        let PropArt::Drawn(model) = load_prop_art(&vfs, &index, ebp) else { panic!("{ebp} has no model") };
        let (facing, area) = model_triangles(&model).iter().fold((Vec3::ZERO, 0.0), |(facing, area), t| {
            let n = (t[1] - t[0]).cross(t[2] - t[0]);
            (facing + n * Vec3::new(1.0, 0.0, 1.0), area + n.length())
        });
        assert!(facing.length() < 0.1 * area, "{ebp} is missing its back: {facing} of {area}");
    }
}

/// Every prop that is not foliage: whatever samples clear texels of an alpha of its own is cut
/// out, and a material that names no alpha of its own is solid.
#[test]
fn live_no_prop_is_drawn_solid_over_its_holes() {
    let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
        eprintln!("skip prop alpha audit: CoH2 install missing");
        return;
    };
    let vfs = Vfs::mount(&dir, "english").expect("mount CoH2 VFS");
    let mut paths: Vec<String> = vfs
        .iter()
        .map(|e| e.vfs_path.to_string())
        .filter(|p| p.starts_with("data/art/environment/") && p.ends_with(".rgm"))
        .collect();
    paths.sort();
    let mut pictures: HashMap<String, Option<(Vec<u8>, usize, usize)>> = HashMap::new();
    let (mut holed, mut named_solid, mut kept_solid, mut wrong) = (0, 0, 0, Vec::new());
    for path in paths {
        let Ok(bytes) = vfs.read(&path) else { continue };
        let Some(model) = parse_intact(&vfs, &path, &bytes) else { continue };
        let ebp = path.rsplit('/').next().unwrap_or(&path).trim_end_matches(".rgm");
        record_rgm_material_shaders(ebp, &bytes);
        if model_is_foliage(ebp, &model) {
            continue;
        }
        for (key, m) in &model.materials {
            let used = model.submeshes.iter().any(|s| s.material_name.eq_ignore_ascii_case(key));
            let diffuse = m.diffuse_tex.clone().unwrap_or_default();
            let Some(file) = resolve_prop_rgt(&vfs, &diffuse).filter(|_| used) else { continue };
            let picture = pictures.entry(file.clone()).or_insert_with(|| {
                let t = read_prop_rgt(&vfs, &file)?;
                texture_has_cutout_alpha(&t).then(|| (t.decode_rgba8(), t.width as usize, t.height as usize))
            });
            let Some(picture) = picture else { continue };
            let punched = cutout::alpha_is_coverage(m);
            let shader = material_is_foliage_shader(ebp, key);
            let alpha = foliage_material_alpha(false, shader, key, &diffuse, punched, false);
            let share = clear_share(&model, key, picture);
            if punched && share > 0.005 {
                holed += 1;
                named_solid += usize::from(material_is_solid_surface(key, &diffuse));
                if alpha == PropAlpha::Opaque {
                    wrong.push(format!("{ebp} {key}: {:.0} % of it is holes", share * 100.0));
                }
            } else if !punched {
                kept_solid += 1;
                if alpha != PropAlpha::Opaque {
                    wrong.push(format!("{ebp} {key}: solid, but cut"));
                }
            }
        }
    }
    eprintln!("{holed} materials with holes, {named_solid} of them named like something solid, {kept_solid} solid ones with an alpha of another meaning");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(holed > 500 && named_solid > 25 && kept_solid >= 3, "{holed} {named_solid} {kept_solid}");
}
