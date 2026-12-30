use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use poz2_art::bcn::to_byte;
use poz2_art::{BlueprintArtIndex, RgmModel, RgtPixelFormat, RgtTexture};
use poz2_map::PlacedEntity;
use poz2_vfs::Vfs;

use crate::engine_helpers::pixels;
use crate::graphics_presets::GraphicsProfile;
use crate::house_walls::{self, HouseWallMaterial};
use crate::map_skins;
use crate::texture_pack::{Finish, Sheet};
use crate::texture_upload::{TextureStore, make_each};

/// M86: the props that never change are drawn together.
mod cutout;
pub(crate) mod static_batches;
use static_batches::PlacedPart;

#[cfg(test)]
mod cutout_tests;
#[cfg(test)]
mod flush_deck_tests;

/// Unique environment blueprints kept on a large 4v4 / 8-player map.
pub(crate) const MAX_UNIQUE_BLUEPRINTS: usize = 384;
/// Diffuse plus sibling `_nrm` textures. A normal does not replace its diffuse:
/// both have to fit or the bark stays unlit.
const MAX_UNIQUE_TEXTURES: usize = 2048;
/// Instance cap. Buildings, then trees / bushes / hedges, then walls and cover
/// fill this before rubble and clutter. Identical blueprints share one mesh.
pub(crate) const MAX_PLACED_INSTANCES: usize = 12_000;

/// Tag placed map props with their SGB `entity_id` so tanks/grenades/shells can destroy & despawn them live!
#[derive(Component)]
pub struct MapPropVisual {
    pub entity_id: u32,
}

/// Pre-decoded GPU-ready blueprint art cache loaded from the user's CoH2 VFS before Bevy starts.
#[derive(Resource)]
pub struct PreloadedMapProps {
    pub models: HashMap<String, RgmModel>,
    pub textures: HashMap<String, RgtTexture>,
    pub placements: Vec<PlacedEntity>,
    /// The art skins the scene names (`winter`, `germany`), which every model wears.
    pub skins: Vec<String>,
}

impl PreloadedMapProps {
    /// Everything `map` places, in the art skin its scene names.
    pub fn load_for_scene(vfs: &Vfs, map: &poz2_map::ScenarioMap) -> Self {
        Self::load(vfs, &map.placed_entities, map_skins::of_map(vfs, map))
    }

    /// `placements` in the plain textures.
    #[cfg(test)]
    pub fn load_for_map(vfs: &Vfs, placements: &[PlacedEntity]) -> Self {
        Self::load(vfs, placements, Vec::new())
    }

    fn load(vfs: &Vfs, placements: &[PlacedEntity], skins: Vec<String>) -> Self {
        let index = BlueprintArtIndex::build(vfs);
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for placed in placements {
            if !is_gameplay_marker(&placed.ebp_name) {
                *counts.entry(placed.ebp_name.as_str()).or_default() += 1;
            }
        }

        let mut ranked: Vec<(&str, usize)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| {
            prop_rank(a.0)
                .cmp(&prop_rank(b.0))
                .then(b.1.cmp(&a.1))
                .then(a.0.cmp(b.0))
        });

        let mut models = HashMap::new();
        let mut textures: HashMap<String, RgtTexture> = HashMap::new();

        for (ebp, _) in ranked {
            if models.len() >= MAX_UNIQUE_BLUEPRINTS {
                break;
            }
            let PropArt::Drawn(mut model) = load_prop_art(vfs, &index, ebp) else {
                continue;
            };
            map_skins::wear(vfs, &mut model, &skins);
            for tex_ref in prop_texture_refs(&model) {
                cache_prop_texture(vfs, &mut textures, &tex_ref);
            }
            for mat in model.materials.values() {
                // BC3 `_nrm` maps pack spec (R) and gloss (B). BC1 RGB normals (destructible
                // building panels) do not; retail ships separate `_spc` / `_gls` for them.
                let rgb_normal = material_normal_ref(mat)
                    .and_then(|r| resolve_prop_rgt(vfs, &r))
                    .and_then(|p| textures.get(&p))
                    .is_some_and(|t| t.format == RgtPixelFormat::Bc1);
                if rgb_normal {
                    for scalar in [&mat.specular_tex, &mat.gloss_tex].into_iter().flatten() {
                        cache_prop_texture(vfs, &mut textures, scalar);
                    }
                }
            }

            models.insert(ebp.to_string(), model);
        }

        Self {
            models,
            textures,
            placements: placements.to_vec(),
            skins,
        }
    }
}

/// What the archive holds for one placed blueprint.
pub(crate) enum PropArt {
    Drawn(RgmModel),
    /// An editor helper (a sight blocker, an impassable cube): retail never draws it.
    Helper,
    /// No `.rgm` answers to the blueprint.
    Missing,
    /// Its `.rgm` could not be read, or holds no geometry.
    Broken,
}

/// The drawn model of blueprint `ebp`.
pub(crate) fn load_prop_art(vfs: &Vfs, index: &BlueprintArtIndex, ebp: &str) -> PropArt {
    let Some(rgm_path) = index.resolve_rgm_path(vfs, ebp) else {
        return PropArt::Missing;
    };
    let rgm_lc = rgm_path.to_ascii_lowercase();
    if contains_any(&rgm_lc, &["art_tools", "block_cube", "defblock", "move_block", "sightblock", "_proxy"]) {
        return PropArt::Helper;
    }
    let parsed = vfs.read(&rgm_path).ok().and_then(|bytes| {
        let model = parse_intact(vfs, &rgm_path, &bytes)?;
        Some((bytes, model))
    });
    let Some((rgm_bytes, mut model)) = parsed else {
        return PropArt::Broken;
    };
    // Destructible houses keep their walls, floors and roofs as `PANM` panels
    // that `RgmModel::parse` does not read. Without them only the window
    // frames, doors and trim draw and every house looks see-through.
    //
    // Read them from every model that has them, not only names that look like
    // a house: City 17's apartments and factories are `brick01_3x3x3_residential`,
    // `brick01_6x3_01`, `bricktile01_3x3_01`, `plaster03_4x3_indu_01`,
    // `wood_3x1_barracks_01`, `stalingrad_railway_04`... 29 blueprints whose
    // 24-440 panels each were dropped, leaving roofless, wall-less shells.
    //
    // Each panel wears its own substance (thatch, log wall, plank floor), one slice of the
    // building set's six-slice substance texture (M80, M85).
    add_building_panels(&rgm_bytes, &mut model);
    // ...and line each window and door opening with its `RMG` ribbon reveals (M75 BUG-417).
    model.submeshes.extend(parse_building_ribbons(&rgm_bytes, &model));
    // Hedge and bush leaves are camera-facing scatter cards whose four corners
    // share one position; give them real width (see `expand_scatter_leaf_cards`).
    expand_scatter_leaf_cards(&rgm_bytes, &mut model);
    if model.submeshes.is_empty() {
        return PropArt::Broken;
    }
    record_rgm_material_shaders(ebp, &rgm_bytes);
    PropArt::Drawn(model)
}

/// The model at `rgm_path` as it stands undamaged. The `.rgo` beside it has the last word on
/// which parts those are ([`RgmModel::parse_placed`]): by their names alone a Horsa glider lost
/// its skin, a pine drew its felled trunk over the standing one, and every shuttered window
/// showed its closed, open and smashed panes at once (BUG-397).
pub(crate) fn parse_intact(vfs: &Vfs, rgm_path: &str, bytes: &[u8]) -> Option<RgmModel> {
    vfs.read(&rgm_path.replace(".rgm", ".rgo"))
        .ok()
        .and_then(|b| poz2_art::parse_rgo_default_strips(&b))
        .and_then(|strips| RgmModel::parse_placed(bytes, &strips).ok())
        .filter(|m| !m.submeshes.is_empty())
        .or_else(|| RgmModel::parse(bytes).ok())
}

/// The normal map of `mat`: its own, else the `_nrm` sibling of its diffuse.
pub(crate) fn material_normal_ref(mat: &poz2_art::RgmMaterial) -> Option<String> {
    mat.normal_tex
        .as_deref()
        .filter(|r| is_normal_map_path(&normalize_tex_key(r)))
        .map(str::to_string)
        .or_else(|| mat.diffuse_tex.as_deref().map(diffuse_to_normal_ref))
}

/// Every diffuse and normal map reference of `model`, and the decal sheets of its walls.
pub(crate) fn prop_texture_refs(model: &RgmModel) -> Vec<String> {
    let own = model.materials.values().flat_map(|m| [m.diffuse_tex.clone(), material_normal_ref(m)]);
    let sheets = model
        .materials
        .values()
        .filter_map(|m| m.decals.as_deref())
        .filter(|d| d.diffuse_tex.is_some())
        .flat_map(|d| [d.diffuse_tex.clone(), d.alpha_tex.clone(), d.normal_tex.clone()]);
    own.chain(sheets).flatten().collect()
}

/// Thread-safe registry of retail `.rgm` `MTRL/INFO` shader names (`coh2_foliage` vs `coh2_object`)
/// indexed by `(ebp_lc, mat_key_lc)`. Populated when `PreloadedMapProps::load_for_map` parses each `.rgm`.
fn material_shader_registry() -> &'static std::sync::Mutex<HashMap<(String, String), String>> {
    static REG: std::sync::OnceLock<std::sync::Mutex<HashMap<(String, String), String>>> =
        std::sync::OnceLock::new();
    REG.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn record_rgm_material_shaders(ebp: &str, rgm_bytes: &[u8]) {
    let Some(tree) = parse_chunky_tree(rgm_bytes) else {
        return;
    };
    let ebp_lc = ebp.to_ascii_lowercase();
    let Ok(mut reg) = material_shader_registry().lock() else {
        return;
    };
    for root in &tree {
        if &root.id != b"MODL" {
            continue;
        }
        for ch in &root.children {
            if !ch.fold || &ch.id != b"MTRL" {
                continue;
            }
            for mc in &ch.children {
                if !mc.fold && &mc.id == b"INFO" && mc.data.len() >= 4
                    && let Some(slen) = chunky_u32(mc.data, 0) {
                        let slen = slen as usize;
                        if 4 + slen <= mc.data.len() {
                            let shader = String::from_utf8_lossy(&mc.data[4..4 + slen])
                                .trim_end_matches('\0')
                                .to_ascii_lowercase();
                            if !shader.is_empty() {
                                reg.insert((ebp_lc.clone(), ch.name.to_ascii_lowercase()), shader);
                            }
                        }
                    }
            }
        }
    }
}

fn material_is_foliage_shader(ebp_lc: &str, mat_key: &str) -> bool {
    let Ok(reg) = material_shader_registry().lock() else {
        return false;
    };
    reg.get(&(ebp_lc.to_string(), mat_key.to_ascii_lowercase()))
        .map(|s| s.contains("foliage"))
        .unwrap_or(false)
}

/// #49: what frost does to a prop retail has no snow version of: a little lighter and colder.
/// Presentation only, with no retail counterpart: retail leaves such a prop plain.
const FROST: [f32; 3] = [1.10, 1.14, 1.20];

/// Whether a winter map frosts material `mat_key` of prop `ebp_lc`, drawn with the texture `tex`.
/// Most props wear a `skins/winter/` texture with its own snow ([`crate::map_skins`]) and are
/// left as they are; so are leaves, rooms, glass, water and whatever is snow or fire already.
fn takes_frost(tex: &str, mat_key: &str, ebp_lc: &str, foliage: bool) -> bool {
    let named = format!("{ebp_lc} {mat_key} {tex}").to_ascii_lowercase();
    !tex.is_empty()
        && !tex.contains("/skins/")
        && !foliage
        && !mat_key.starts_with(INTERIOR_MATERIAL)
        && !contains_any(&named, &["snow", "winter", "frost", "glass", "window", "water", "puddle", "fire", "lamp"])
        && !contains_token(&named, &["ice"])
}

/// Spawns the placed props of a map; on a winter map, `frost`, those without a snow version of
/// their own take a breath of frost.
pub fn spawn_map_props(
    commands: &mut Commands,
    vfs_textures: &mut HashMap<String, RgtTexture>,
    models: &mut HashMap<String, RgmModel>,
    placements: &[PlacedEntity],
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    walls: &mut Assets<HouseWallMaterial>,
    images: &mut dyn TextureStore,
    PropLook { frost, clutter, shadow_height_m }: PropLook,
) -> (usize, usize) {
    let mut gpu_images: HashMap<String, Handle<Image>> = HashMap::new();
    let mut orm_images: HashMap<String, Handle<Image>> = HashMap::new();
    let mut cutout_tex: HashMap<String, bool> = HashMap::new();
    let usage = PropTextureUsage::scan(models);
    let sheets = house_walls::upload_sheets(
        models,
        vfs_textures,
        |path| usage.sampled.contains(&tex_file_key(path)),
        images,
    );
    let finish = images.finish();
    prepare_prop_textures(vfs_textures, &usage, finish, |out| {
        if out.punched {
            remember_flag(&mut cutout_tex, &out.path);
        }
        if let Some(orm) = out.orm {
            insert_image_aliases(&mut orm_images, out.path.clone(), images.put(orm));
        }
        insert_image_aliases(&mut gpu_images, out.path, images.put(out.image));
    });

    #[derive(PartialEq, Eq, Hash)]
    struct MatKey {
        tex: String,
        nrm: String,
        orm: String,
        r: u8,
        g: u8,
        b: u8,
        cutout: bool,
        thin: bool,
        /// Back faces shade with the mirrored normal (false on leaf cards).
        flip_back: bool,
        rough_milli: u16,
        metal_milli: u16,
        frosted: bool,
    }

    let mut shared_mats: HashMap<(MatKey, Option<(poz2_art::RgmDecalSheet, bool)>), PartMaterial> = HashMap::new();
    let mut fallback_mats: HashMap<FallbackKey, Handle<StandardMaterial>> = HashMap::new();
    let mut bp_gpu: HashMap<String, BpGpu> = HashMap::new();

    for (ebp_name, model) in models.drain() {
        let ebp_lc = ebp_name.to_ascii_lowercase();
        let foliage = model_is_foliage(&ebp_lc, &model);
        let leaf_atlases = leaf_atlas_files(&ebp_lc, &model);

        let (aabb_min, aabb_max) = model_aabb(&model);
        // BUG-240: the bounds garrison windows use are the house's walls, not its eaves.
        let (wall_min, wall_max) = house_wall_bounds(&model, aabb_min, aabb_max);
        let shell_tris = (!foliage && could_hold_soldiers(&model, aabb_min, aabb_max)).then(|| Arc::new(model_triangles(&model)));

        let mut mat_handles: HashMap<String, PartMaterial> = HashMap::new();
        let mut mats_with_normal: HashSet<String> = HashSet::new();
        let mut foliage_cutout_mats: HashSet<String> = HashSet::new();
        let mut double_sided_cutout_mats: HashSet<String> = HashSet::new();
        for (mat_key, m) in &model.materials {
            let looked_up = m
                .diffuse_tex
                .as_deref()
                .and_then(|tex_ref| lookup_image(&gpu_images, tex_ref));
            let sibling_nrm = m.diffuse_tex.as_deref().map(diffuse_to_normal_ref);
            let valid_nrm_ref = m
                .normal_tex
                .as_deref()
                .filter(|r| is_normal_map_path(&normalize_tex_key(r)));
            let looked_up_nrm = valid_nrm_ref
                .and_then(|tex_ref| lookup_image(&gpu_images, tex_ref))
                .or_else(|| {
                    sibling_nrm
                        .as_deref()
                        .and_then(|tex_ref| lookup_image(&gpu_images, tex_ref))
                });
            let tex_name = m.diffuse_tex.as_deref().unwrap_or("");
            let diffuse_punched = cutout::alpha_is_coverage(m)
                && (looked_up
                    .as_ref()
                    .and_then(|(path, _)| cutout_tex.get(path).copied())
                    .unwrap_or(false)
                    || tex_name_is_cutout_alias(&cutout_tex, tex_name));
            let is_foliage_shader = material_is_foliage_shader(&ebp_lc, mat_key);
            let shares_atlas =
                shares_leaf_atlas(mat_key, tex_name, is_foliage_shader, &leaf_atlases);
            let alpha = foliage_material_alpha(
                foliage,
                is_foliage_shader,
                mat_key,
                tex_name,
                diffuse_punched,
                shares_atlas,
            );
            let cutout = alpha != PropAlpha::Opaque;
            let (rough, metal) = surface_finish(&ebp_lc, mat_key);
            let tint = prop_base_tint(looked_up.is_some(), foliage, &ebp_lc);
            let frosted = frost
                && looked_up
                    .as_ref()
                    .is_some_and(|(path, _)| takes_frost(path, mat_key, &ebp_lc, foliage || is_foliage_shader));
            let foliage_cutout = foliage && cutout;
            let double_sided = foliage_cutout
                || is_thin_prop(&ebp_lc)
                || (cutout && contains_any(&ebp_lc, &["clothesline", "haystack", "hay_tied"]));
            let flip_back = back_faces_mirror_normal(double_sided, foliage_cutout, alpha);
            // Crossed foliage leaf cards are double-sided with upward-blended hemispherical
            // vertex normals; binding a flat card normal map darkens sun-averted cards.
            // Non-foliage cutouts (barbed wire, fences, wagons, cottage trim) keep their normals.
            let looked_up_nrm = if foliage_cutout { None } else { looked_up_nrm };
            let has_normal = looked_up_nrm.is_some();
            let nrm_key = looked_up_nrm
                .as_ref()
                .map(|(path, _)| path.clone())
                .unwrap_or_default();
            // Per-texel roughness / metal / cavity AO from the retail spec+gloss replaces the
            // name-based finish wherever the material is normal-mapped (never on leaf cards).
            let orm = looked_up_nrm
                .as_ref()
                .and_then(|(path, _)| orm_images.get(path).cloned());
            let (rough, metal) = if orm.is_some() {
                (1.0, 1.0)
            } else {
                (rough, metal)
            };
            let key = MatKey {
                tex: looked_up
                    .as_ref()
                    .map(|(path, _)| path.clone())
                    .unwrap_or_default(),
                orm: if orm.is_some() {
                    nrm_key.clone()
                } else {
                    String::new()
                },
                nrm: nrm_key,
                r: tint[0],
                g: tint[1],
                b: tint[2],
                cutout,
                thin: double_sided,
                flip_back,
                rough_milli: (rough * 1000.0).round() as u16,
                metal_milli: (metal * 1000.0).round() as u16,
                frosted,
            };
            let inside = mat_key.starts_with(INTERIOR_MATERIAL);
            let sheet = m.decals.as_deref().and_then(|d| Some((d, sheets.get(d)?)));
            let key = (key, sheet.map(|(d, _)| (d.clone(), inside)));
            let handle = if let Some(existing) = shared_mats.get(&key) {
                existing.clone()
            } else {
                let mut base = Color::srgb_u8(tint[0], tint[1], tint[2]).to_linear();
                if frosted {
                    (base.red, base.green, base.blue) = (base.red * FROST[0], base.green * FROST[1], base.blue * FROST[2]);
                }
                let std_mat = StandardMaterial {
                    base_color: base.into(),
                    base_color_texture: looked_up.map(|(_, handle)| handle),
                    normal_map_texture: looked_up_nrm.map(|(_, handle)| handle),
                    // Retail CoH2 prop `_nrm.rgt` maps (both BC3 DXT5nm and BC1 RGB) are
                    // DirectX `-Y` (green = +V/down), empirically verified across fences,
                    // stone walls, buildings, barrels, and tractors.
                    flip_normal_map_y: true,
                    metallic_roughness_texture: orm.clone(),
                    occlusion_texture: orm,
                    perceptual_roughness: rough,
                    metallic: metal,
                    alpha_mode: if cutout {
                        AlphaMode::Mask(CUTOUT_ALPHA_CUTOFF)
                    } else {
                        AlphaMode::Opaque
                    },
                    double_sided: flip_back,
                    cull_mode: if double_sided {
                        None
                    } else {
                        Some(bevy::render::render_resource::Face::Back)
                    },
                    ..default()
                };
                let handle = match sheet {
                    Some((_, sheet)) => PartMaterial::Wall(walls.add(HouseWallMaterial {
                        base: std_mat,
                        extension: sheet.over(inside),
                    })),
                    None => PartMaterial::Plain(materials.add(std_mat)),
                };
                shared_mats.insert(key, handle.clone());
                handle
            };
            if has_normal {
                mats_with_normal.insert(mat_key.clone());
            }
            // Hemispherical card normals are for leaves only. Alpha-tested bark, trunks
            // and hedge bases keep their geometric normals so trunks still read as round.
            if foliage_cutout && alpha == PropAlpha::LeafCard {
                foliage_cutout_mats.insert(mat_key.clone());
            }
            if foliage_cutout {
                double_sided_cutout_mats.insert(mat_key.clone());
            }
            mat_handles.insert(mat_key.clone(), handle);
        }

        let mut parts = Vec::new();
        for sub in house_walls::join_panels(model.submeshes) {
            let mat_name_lc = sub.material_name.to_ascii_lowercase();
            let is_foliage_cutout_sub = foliage_cutout_mats.contains(&mat_name_lc);
            let (normals, tones) = if is_foliage_cutout_sub {
                // Blend crossed-card foliage normals upward (CoH2 hemispherical foliage shading)
                // so small bushes and shrubs catch warm sky/sun light evenly from every angle
                // instead of rendering dark/black on sun-averted card planes. Clumps of cards
                // tilt a little each way and the crown reads warmer than the shaded base,
                // so a hedge has depth instead of one flat green.
                let normals = sub
                    .normals
                    .iter()
                    .enumerate()
                    .map(|(i, n)| {
                        let p = sub.positions.get(i).copied().unwrap_or([0.0; 3]);
                        leaf_card_normal(*n, p)
                    })
                    .collect();
                let tones = sub
                    .positions
                    .iter()
                    .map(|p| leaf_card_tone(*p, aabb_min, aabb_max))
                    .collect::<Vec<[f32; 4]>>();
                (normals, Some(tones))
            } else {
                (sub.normals, None)
            };
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, sub.positions);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
            if let Some(tones) = tones {
                // StandardMaterial multiplies base colour by vertex colour.
                mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, tones);
            }
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, sub.uvs);
            let mat_handle = mat_handles
                .get(&mat_name_lc)
                .or_else(|| mat_handles.values().next())
                .cloned()
                .unwrap_or_else(|| PartMaterial::Plain(fallback_material(&ebp_lc, &mut fallback_mats, materials)));
            if matches!(mat_handle, PartMaterial::Wall(_)) {
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, sub.uvs1);
            }
            mesh.insert_indices(Indices::U32(sub.indices));
            // Bevy samples normal maps in tangent space. Without generated
            // tangents the bound `_nrm` shades as a flat vertex normal.
            // Never generate tangents on double-sided cutout leaf cards, since
            // Bevy skips back-face geometric normal flipping when tangents exist.
            if !double_sided_cutout_mats.contains(&mat_name_lc)
                && mats_with_normal.contains(&mat_name_lc)
            {
                let _ = mesh.generate_tangents();
            }

            parts.push((meshes.add(mesh), mat_handle));
        }

        if !parts.is_empty() {
            bp_gpu.insert(
                ebp_name,
                BpGpu {
                    parts,
                    aabb_min,
                    aabb_max,
                    wall_min,
                    shell_tris,
                    wall_max,
                },
            );
        }
    }

    let mut tiers: [Vec<&PlacedEntity>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for inst in placements {
        if !bp_gpu.contains_key(&inst.ebp_name) {
            continue;
        }
        let tier = placement_tier(&inst.ebp_name).min(3);
        tiers[tier].push(inst);
    }
    let mut chosen: Vec<&PlacedEntity> = Vec::new();
    for tier in tiers {
        if chosen.len() >= MAX_PLACED_INSTANCES {
            break;
        }
        let room = MAX_PLACED_INSTANCES - chosen.len();
        if tier.len() <= room {
            chosen.extend(tier);
        } else {
            push_even(&mut chosen, &tier, room);
            break;
        }
    }

    let mut spawned = 0usize;
    let mut shadowless = 0usize;
    let (mut left_out, mut share) = (0usize, 0.0f32);
    let mut bounds = PropMeshBounds::default();
    let mut placed_parts: Vec<PlacedPart> = Vec::new();
    for inst in chosen {
        let Some(bp) = bp_gpu.get(&inst.ebp_name) else {
            continue;
        };
        let Some(placed) = placed_prop_bounds(inst, bp.aabb_min, bp.aabb_max) else {
            continue;
        };
        let tf = placed.transform;
        if clutter < 1.0 && is_loose_clutter(&inst.ebp_name, bp.aabb_min, bp.aabb_max, tf.scale) {
            // Evenly over the map, as its own list goes.
            share += clutter;
            if share < 1.0 {
                left_out += 1;
                continue;
            }
            share -= 1.0;
        }
        let casts_shadow = prop_casts_shadow(&inst.ebp_name, bp.aabb_min, bp.aabb_max, tf.scale, shadow_height_m);
        let walled = (bp.wall_min, bp.wall_max) != (bp.aabb_min, bp.aabb_max);
        bounds.by_entity.insert(inst.id, PropBounds {
            min: bp.wall_min,
            max: bp.wall_max,
            walled,
            shell: bp.shell_tris.clone().map(HouseShell::new),
            ..placed
        });

        for (mesh_h, mat_h) in &bp.parts {
            let mut ec = commands.spawn((Mesh3d(mesh_h.clone()), tf, MapPropVisual { entity_id: inst.id }));
            match mat_h {
                PartMaterial::Plain(m) => ec.insert(MeshMaterial3d(m.clone())),
                PartMaterial::Wall(m) => ec.insert(MeshMaterial3d(m.clone())),
            };
            if !casts_shadow {
                ec.insert(bevy::light::NotShadowCaster);
            }
            placed_parts.push(PlacedPart { entity: ec.id(), prop: inst.id });
        }
        if !casts_shadow {
            shadowless += 1;
        }
        spawned += 1;
    }
    println!("Map props: {spawned} placed, {left_out} bits of clutter left out, {shadowless} low props skip the shadow pass.");
    commands.insert_resource(bounds);
    // M86: once the match itself is there (a relaunch sets it after this) it says which of
    // them may still change; the rest are joined before anything is drawn.
    commands.queue(move |world: &mut World| static_batches::join_placed(world, &placed_parts));

    (bp_gpu.len(), spawned)
}

/// Placed props shorter than this (world metres, after scale) skip the shadow pass.
pub(crate) const PROP_SHADOW_MIN_HEIGHT_M: f32 = 1.8;

/// M82: ground cover that never casts a shadow, however tall: reed beds, long grass,
/// weeds, ferns and standing wheat. Each is a stack of alpha-cut cards, placed by the
/// hundred along rivers and across fields, and every one that cleared
/// [`PROP_SHADOW_MIN_HEIGHT_M`] was drawn again into each shadow cascade it touched for a
/// shadow that reads as noise from the game camera.
const SHADOWLESS_GROUND_COVER: &[&str] = &["reed", "grass", "weed", "fern", "wheat", "cattail"];

/// Whether a placed prop rasterizes into the directional shadow maps.
///
/// Buildings, walls and anything at least [`PROP_SHADOW_MIN_HEIGHT_M`] tall keep their
/// shadow. Low clutter (weeds, grass tufts, small rubble, craters, low fences and hedges,
/// crates) still receives shadows but does not cast one: its shadow is a few pixels at RTS
/// zoom and it is most of a map's draw calls. Nor does ground cover of any height
/// ([`SHADOWLESS_GROUND_COVER`], M82).
fn prop_casts_shadow(ebp_name: &str, aabb_min: Vec3, aabb_max: Vec3, scale: Vec3, min_height_m: f32) -> bool {
    let e = ebp_name.to_ascii_lowercase();
    if is_building_prop(&e) || (e.contains("wall") && min_height_m <= PROP_SHADOW_MIN_HEIGHT_M) {
        return true;
    }
    if contains_any(&e, SHADOWLESS_GROUND_COVER) {
        return false;
    }
    // A NaN bound counts as inverted.
    if aabb_max.y.is_nan() || aabb_min.y.is_nan() || aabb_max.y < aabb_min.y {
        return true;
    }
    let height = (aabb_max.y - aabb_min.y) * scale.y.abs();
    height >= min_height_m
}

/// What a map's props are drawn with, besides their own looks.
#[derive(Debug, Clone, Copy)]
pub struct PropLook {
    /// The map lies under snow.
    pub frost: bool,
    /// How much of the clutter that is only there to look at is put down (0..1).
    pub clutter: f32,
    /// Props lower than this cast no shadow (m), but for houses.
    pub shadow_height_m: f32,
}

impl PropLook {
    /// Everything there is.
    #[cfg(test)]
    pub fn full(frost: bool) -> Self {
        Self { frost, clutter: 1.0, shadow_height_m: PROP_SHADOW_MIN_HEIGHT_M }
    }

    pub(crate) fn of(profile: &GraphicsProfile, frost: bool) -> Self {
        let shadow_height_m = profile.shadows.map_or(PROP_SHADOW_MIN_HEIGHT_M, |s| s.prop_height_m);
        Self { frost, clutter: profile.clutter, shadow_height_m }
    }
}

/// Clutter larger than this may be what a soldier crouches behind or drives round, and stays.
const LOOSE_CLUTTER_M: Vec3 = Vec3::new(3.0, 0.7, 3.0);

/// Whether a prop is there to look at alone: plants of the field, and litter too small to hide
/// behind. Leaving it out tells a player nothing false about the ground.
fn is_loose_clutter(ebp_name: &str, aabb_min: Vec3, aabb_max: Vec3, scale: Vec3) -> bool {
    let e = ebp_name.to_ascii_lowercase();
    if is_building_prop(&e) || is_canopy_prop(&e) || is_cover_prop(&e) {
        return false;
    }
    let size = (aabb_max - aabb_min) * scale.abs();
    size.cmple(LOOSE_CLUTTER_M).all() && (is_decorative_clutter(&e) || contains_any(&e, SHADOWLESS_GROUND_COVER))
}

/// Max side of a prop ORM map (spec/gloss vary slowly; 1024² is a quarter of a 2048² normal).
const PROP_ORM_MAX_DIM: u32 = 1024;
/// Darkest cavity occlusion baked from a prop normal map (indirect light only).
const PROP_MIN_CAVITY_AO: f32 = 0.35;

fn tex_file_key(tex_ref: &str) -> String {
    let norm = normalize_tex_key(tex_ref);
    norm.rsplit('/').next().unwrap_or(norm.as_str()).to_string()
}

/// Normal map a prop material samples: its valid `normaltex`, else the `_dif` → `_nrm` sibling.
fn prop_normal_ref(m: &poz2_art::RgmMaterial) -> Option<String> {
    m.normal_tex
        .as_deref()
        .filter(|r| is_normal_map_path(&normalize_tex_key(r)))
        .map(str::to_string)
        .or_else(|| m.diffuse_tex.as_deref().map(diffuse_to_normal_ref))
}

/// How the map's materials use each cached texture file (keyed by lowercase file name).
#[derive(Default)]
struct PropTextureUsage {
    /// Files sampled as diffuse or normal maps (uploaded as images).
    sampled: HashSet<String>,
    /// Files referenced only as `speculartex` / `glosstex` (folded into ORMs, never uploaded).
    scalar: HashSet<String>,
    /// Diffuse files whose alpha some material cuts holes with ([`cutout::alpha_is_coverage`]).
    holed: HashSet<String>,
    /// Per normal-map file: explicit spec/gloss files and whether a non-foliage model uses it.
    normals: HashMap<String, (Option<String>, Option<String>, bool)>,
}

impl PropTextureUsage {
    fn scan(models: &HashMap<String, RgmModel>) -> Self {
        let mut u = Self::default();
        for (ebp, model) in models {
            let foliage = model_is_foliage(&ebp.to_ascii_lowercase(), model);
            for m in model.materials.values() {
                if let Some(d) = m.diffuse_tex.as_deref() {
                    u.sampled.insert(tex_file_key(d));
                    if cutout::alpha_is_coverage(m) {
                        u.holed.insert(tex_file_key(d));
                    }
                }
                for s in [&m.specular_tex, &m.gloss_tex].into_iter().flatten() {
                    u.scalar.insert(tex_file_key(s));
                }
                if let Some(n) = prop_normal_ref(m) {
                    let file = tex_file_key(&n);
                    u.sampled.insert(file.clone());
                    let e = u.normals.entry(file).or_insert_with(|| {
                        (
                            m.specular_tex.as_deref().map(tex_file_key),
                            m.gloss_tex.as_deref().map(tex_file_key),
                            false,
                        )
                    });
                    // Foliage models keep the a43a226 look: no normal map on leaf cards and
                    // the name-based finish on bark, so they need no ORM.
                    e.2 |= !foliage;
                }
            }
        }
        u
    }
}

struct PropTexOut {
    path: String,
    image: Image,
    punched: bool,
    orm: Option<Image>,
}

pub(crate) fn prop_linear_image(w: u32, h: u32, data: Vec<u8>, mode: MipMode) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    attach_mip_chain(&mut img, mode);
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    img
}

/// Tangent-space normal map as a mip-mapped `Rg8Unorm` image. Bevy's StandardMaterial flags
/// two-component normal formats and rebuilds `Z` in the shader, so dropping B/A halves the
/// memory of every 2048² normal map with no visible change. `rgba` holds unit normals in RGB.
pub(crate) fn normal_image_rg8(w: u32, h: u32, rgba: Vec<u8>) -> Image {
    let mut img = prop_linear_image(w, h, rgba, MipMode::Normal);
    img.data = Some(pixels(&img).as_chunks::<4>().0.iter().flat_map(|px| [px[0], px[1]]).collect());
    img.texture_descriptor.format = TextureFormat::Rg8Unorm;
    img
}

/// Decode every cached prop texture on a worker pool: sRGB diffuse (BC1 punch-through as a
/// bled cutout), unpacked linear normals, and an ORM per normal map that solid props use.
fn prepare_prop_textures(
    vfs_textures: &mut HashMap<String, RgtTexture>,
    usage: &PropTextureUsage,
    finish: Finish,
    take: impl FnMut(PropTexOut),
) {
    let mut scalars: HashMap<String, (Vec<u8>, u32, u32)> = HashMap::new();
    let mut jobs: Vec<(String, RgtTexture)> = Vec::new();
    for (path, rgt) in vfs_textures.drain() {
        if !texture_is_gpu_safe(&rgt) {
            continue;
        }
        let file = tex_file_key(&path);
        if usage.scalar.contains(&file) && !usage.sampled.contains(&file) {
            scalars.insert(
                file,
                (poz2_art::pbr::scalar_channel(&rgt), rgt.width, rgt.height),
            );
        } else {
            jobs.push((path, rgt));
        }
    }
    jobs.sort_by_key(|(_, t)| std::cmp::Reverse(u64::from(t.width) * u64::from(t.height)));
    make_each(jobs, |(path, rgt)| Some(prepare_prop_texture(path, rgt, usage, &scalars, finish)), take);
}

fn prepare_prop_texture(
    path: String,
    rgt: RgtTexture,
    usage: &PropTextureUsage,
    scalars: &HashMap<String, (Vec<u8>, u32, u32)>,
    finish: Finish,
) -> PropTexOut {
    if is_normal_map_path(&path) {
        // CoH2 BC3 `_nrm` maps are DXT5nm (`R=spc, G=nrmY, B=gls, A=nrmX`); BC1 `_nrm`
        // files (`substance_eastern_rural_nrm`) store tangent-space RGB directly.
        let un = poz2_art::pbr::unpack_normal_map(&rgt);
        let orm = usage
            .normals
            .get(&tex_file_key(&path))
            .filter(|(_, _, solid)| *solid)
            .map(|(spec, gloss, _)| {
                let explicit = |f: &Option<String>| {
                    f.as_ref().and_then(|f| scalars.get(f)).map(|(d, w, h)| {
                        poz2_art::pbr::resample_nearest(d, *w, *h, un.width, un.height)
                    })
                };
                let (s, g) = (explicit(spec), explicit(gloss));
                let orm = poz2_art::pbr::orm_from_normal_map(
                    &un,
                    s.as_deref(),
                    g.as_deref(),
                    PROP_ORM_MAX_DIM,
                    PROP_MIN_CAVITY_AO,
                );
                finish.of_shine().finish(prop_linear_image(orm.width, orm.height, orm.rgba, MipMode::Linear), Sheet::Data)
            });
        let image = finish.finish(normal_image_rg8(un.width, un.height, un.normal_rgba), Sheet::Pair);
        return PropTexOut {
            path,
            image,
            punched: false,
            orm,
        };
    }
    // Retail leaf atlases are BC1 with 1-bit punch-through alpha (no `_alp.rgt`
    // exists for trees, hedges or bushes; their `alphatex` refs point at missing
    // files). Punched texels decode to black, so the atlas is expanded to RGBA8,
    // the black is bled away, and the material masks on the real alpha.
    let punched = usage.holed.contains(&tex_file_key(&path)) && texture_has_cutout_alpha(&rgt);
    let cutout = if punched { image_from_cutout_rgba(&rgt) } else { None };
    let image = match cutout {
        Some(image) => finish.finish(image, Sheet::Alpha(None)),
        // The name of a leaf or its shader makes a cutout too, whatever the sheet looks like.
        None if !has_alpha(&rgt) => finish.finish(image_from_rgt(&path, &rgt), Sheet::Opaque(Some(&rgt))),
        None => finish.finish(image_from_rgt(&path, &rgt), Sheet::Alpha(Some(&rgt))),
    };
    PropTexOut {
        path,
        image,
        punched,
        orm: None,
    }
}

/// BUG-171: the drawn transform and `.rgm` model-space bounds of one placed map prop, so
/// garrison window soldiers stand inside the house's real walls rather than on the sim's
/// collision simbox.
#[derive(Debug, Clone)]
pub struct PropBounds {
    pub transform: Transform,
    pub min: Vec3,
    pub max: Vec3,
    /// BUG-240: the X/Z extents are the house's measured walls ([`house_wall_bounds`]);
    /// `false` for a whole-model box (an open frame such as a watchtower).
    pub walled: bool,
    /// BUG-300: the drawn mesh itself, for a building soldiers can stand in.
    pub shell: Option<Arc<HouseShell>>,
}

/// BUG-300: the drawn triangles of one placed house, to tell a spot inside it from one on
/// its roof or in the yard, and the garrison spots already worked out from them.
#[derive(Debug, Default)]
pub struct HouseShell {
    tris: Arc<Vec<[Vec3; 3]>>,
    /// `(slot, x bits, z bits)` of a sim window -> where its soldier stands.
    spots: Mutex<HashMap<(u8, u32, u32), poz2_sim::GarrisonWindow>>,
    open_deck: OnceLock<bool>,
}

impl HouseShell {
    pub(crate) fn new(tris: Arc<Vec<[Vec3; 3]>>) -> Arc<Self> {
        Arc::new(Self { tris, ..Self::default() })
    }

    /// M73: whether this is as low as an open boat ([`crate::stands_on_deck`]): seen from above, little of it stands
    /// higher over its origin than a man, and none as high as a roof (a fishing boat's canopy
    /// tops out at 3.7 m), so there is no inside to stand in.
    pub(crate) fn open_deck(&self) -> bool {
        const N: i32 = 8;
        const MAN_M: f32 = 2.2;
        const ROOF_M: f32 = 5.0;
        const MOST_HIGH: usize = 12;
        *self.open_deck.get_or_init(|| {
            let (lo, hi) = self
                .tris
                .iter()
                .flatten()
                .filter(|p| p.is_finite())
                .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
            let top = hi.y + 1.0;
            let at = |i: i32, a: f32, b: f32| a + (b - a) * (i as f32 + 0.5) / N as f32;
            let high: Vec<f32> = (0..N * N)
                .filter_map(|i| {
                    let from = Vec3::new(at(i % N, lo.x, hi.x), top, at(i / N, lo.z, hi.z));
                    ray_hit(&self.tris, from, Vec3::NEG_Y, f32::MAX)
                })
                .map(|d| top - d)
                .filter(|h| *h > MAN_M)
                .collect();
            !self.tris.is_empty() && high.len() <= MOST_HIGH && high.iter().all(|h| *h < ROOF_M)
        })
    }

    /// The spot of `w`, worked out by `find` the first time it is asked for.
    pub(crate) fn spot(
        &self,
        w: &poz2_sim::GarrisonWindow,
        find: impl FnOnce() -> poz2_sim::GarrisonWindow,
    ) -> poz2_sim::GarrisonWindow {
        let mut spots = self.spots.lock().unwrap_or_else(PoisonError::into_inner);
        *spots.entry((w.slot, w.x.to_bits(), w.z.to_bits())).or_insert_with(find)
    }
}

/// Whether `model` may be a garrisonable building: it has retail garrison slots, or is at
/// least the size of a shed (a few houses have no slot markers).
pub(crate) fn could_hold_soldiers(model: &RgmModel, aabb_min: Vec3, aabb_max: Vec3) -> bool {
    let size = aabb_max - aabb_min;
    model.markers.iter().any(|m| m.kind == "combat slot") || (size.x.min(size.z) >= 2.5 && size.y >= 2.5)
}

/// Model-space triangles of `model`.
pub(crate) fn model_triangles(model: &RgmModel) -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for sub in &model.submeshes {
        for t in sub.indices.as_chunks::<3>().0 {
            let v = |i: u32| sub.positions.get(i as usize).map(|p| Vec3::from_array(*p));
            if let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) {
                out.push([a, b, c]);
            }
        }
    }
    out
}

/// Distance along `dir` from `o` to the first triangle, in lengths of `dir`
/// (Möller–Trumbore, both faces).
pub(crate) fn ray_hit(tris: &[[Vec3; 3]], o: Vec3, dir: Vec3, max: f32) -> Option<f32> {
    let mut best: Option<f32> = None;
    for [a, b, c] in tris {
        let (e1, e2) = (*b - *a, *c - *a);
        let p = dir.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1.0e-9 {
            continue;
        }
        let inv = 1.0 / det;
        let s = o - *a;
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = s.cross(e1);
        let v = dir.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        let t = e2.dot(q) * inv;
        if t > 1.0e-4 && t <= max && best.is_none_or(|b| t < b) {
            best = Some(t);
        }
    }
    best
}

/// Least height (m) from a garrisoned soldier's chest to what is over him.
const HEADROOM_M: f32 = 0.35;
/// How far (m) a soldier's boots may be off the planks of a boat's deck.
const DECK_STEP_M: f32 = 0.12;

impl PropBounds {
    /// Metres from world point `o` along world unit `dir` to the drawn mesh, if it is hit.
    pub(crate) fn hit(&self, o: Vec3, dir: Vec3) -> Option<f32> {
        let shell = self.shell.as_deref()?;
        let t = &self.transform;
        let back = t.rotation.inverse();
        let origin = back * (o - t.translation) / t.scale;
        // Not normalised, so the distance stays in world metres.
        ray_hit(&shell.tris, origin, back * dir / t.scale, 200.0)
    }

    /// Whether a soldier with his chest at `chest`, looking along `n`, is inside the drawn
    /// house: something over his head, walls behind him and to both sides, and the wall he
    /// looks out of (or its opening) right in front.
    pub(crate) fn shelters(&self, chest: Vec3, n: Vec3) -> bool {
        self.hit(chest, Vec3::Y).is_some()
            && self.walls_around(chest, n) == 3
            && self.hit(chest, n).is_none_or(|d| !(1.2..4.0).contains(&d))
    }

    /// Whether nothing is in the way of the head of a soldier with his chest at `chest`.
    pub(crate) fn headroom(&self, chest: Vec3) -> bool {
        self.hit(chest, Vec3::Y).is_none_or(|d| d >= HEADROOM_M)
    }

    /// M73: whether a soldier with his chest at `chest` stands on the open deck of a boat:
    /// nothing over him, the deck under his boots and the hull all round it.
    pub(crate) fn on_deck(&self, chest: Vec3) -> bool {
        let (x0, x1, z0, z1, _) = self.metric_box();
        let (x, z) = self.world_to_metric(chest.x, chest.z);
        self.hit(chest, Vec3::Y).is_none()
            && x > x0 && x < x1 && z > z0 && z < z1
            && self
                .hit(chest, Vec3::NEG_Y)
                .is_some_and(|d| (d - crate::units::GARRISON_SOLDIER_CHEST_M).abs() < DECK_STEP_M)
    }

    /// [`Self::shelters`] for a retail slot, which may stand in a bunker's or a hangar's
    /// open entrance: under the roof, within the walls' box, and against one wall at least.
    pub(crate) fn shelters_retail_slot(&self, chest: Vec3, n: Vec3) -> bool {
        let (x0, x1, z0, z1, _) = self.metric_box();
        let (x, z) = self.world_to_metric(chest.x, chest.z);
        self.hit(chest, Vec3::Y).is_some()
            && x > x0 && x < x1 && z > z0 && z < z1
            && self.walls_around(chest, n) >= 1
    }

    /// How many of the three sides a soldier looking along `n` has at his back and shoulders
    /// have a wall.
    fn walls_around(&self, chest: Vec3, n: Vec3) -> usize {
        let side = Vec3::new(-n.z, 0.0, n.x);
        [-n, side, -side].into_iter().filter(|d| self.hit(chest, *d).is_some()).count()
    }

    /// The footprint in metres: the model's XZ box scaled by the placement (mirrors
    /// included), as `(x0, x1, z0, z1)` with `x0 <= x1`, `z0 <= z1`, plus the scaled
    /// height above the model origin.
    pub fn metric_box(&self) -> (f32, f32, f32, f32, f32) {
        let s = self.transform.scale;
        let (ax, bx) = (self.min.x * s.x, self.max.x * s.x);
        let (az, bz) = (self.min.z * s.z, self.max.z * s.z);
        (ax.min(bx), ax.max(bx), az.min(bz), az.max(bz), (self.max.y * s.y).abs())
    }

    /// World `(x, z)` into the box frame of [`Self::metric_box`] (metres along the rotated axes).
    pub fn world_to_metric(&self, x: f32, z: f32) -> (f32, f32) {
        let d = Vec3::new(x - self.transform.translation.x, 0.0, z - self.transform.translation.z);
        let l = self.transform.rotation.inverse() * d;
        (l.x, l.z)
    }

    /// Box-frame `(x, z)` back into world `(x, z)`.
    pub fn metric_to_world(&self, lx: f32, lz: f32) -> (f32, f32) {
        let w = self.transform.rotation * Vec3::new(lx, 0.0, lz);
        (self.transform.translation.x + w.x, self.transform.translation.z + w.z)
    }

    /// A box-frame direction as a world XZ direction.
    pub fn metric_dir_to_world(&self, dx: f32, dz: f32) -> (f32, f32) {
        let w = self.transform.rotation * Vec3::new(dx, 0.0, dz);
        let len = (w.x * w.x + w.z * w.z).sqrt().max(1e-6);
        (w.x / len, w.z / len)
    }
}

/// Model-space bounds of every finite vertex of `model` (`f32::MAX..f32::MIN` when empty).
pub(crate) fn model_aabb(model: &RgmModel) -> (Vec3, Vec3) {
    let mut aabb_min = Vec3::splat(f32::MAX);
    let mut aabb_max = Vec3::splat(f32::MIN);
    for sub in &model.submeshes {
        for p in &sub.positions {
            let v = Vec3::from_array(*p);
            if v.x.is_finite() && v.y.is_finite() && v.z.is_finite() {
                aabb_min = aabb_min.min(v);
                aabb_max = aabb_max.max(v);
            }
        }
    }
    (aabb_min, aabb_max)
}

/// BUG-240: band (m above the model's lowest point) where a house's walls are measured:
/// above steps, sills and plinths, below the eaves of even a low shed roof.
pub(crate) const HOUSE_WALL_BAND_M: (f32, f32) = (0.9, 2.0);
/// BUG-240: a wall face sits where this share of the outward-facing wall area of one side
/// lies beyond it, so a porch post, a chimney or a shutter never moves the wall out.
const HOUSE_WALL_AREA_QUANTILE: f32 = 0.04;

/// Clip polygon `poly` to `lo <= y <= hi` (Sutherland–Hodgman on both planes).
fn clip_to_y_band(poly: &[Vec3], lo: f32, hi: f32) -> Vec<Vec3> {
    let clip = |pts: &[Vec3], keep: &dyn Fn(f32) -> bool, plane: f32| -> Vec<Vec3> {
        let mut out = Vec::new();
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (ina, inb) = (keep(a.y), keep(b.y));
            if ina {
                out.push(a);
            }
            if ina != inb && (b.y - a.y).abs() > 1.0e-9 {
                out.push(a + (b - a) * ((plane - a.y) / (b.y - a.y)));
            }
        }
        out
    };
    let above = clip(poly, &|y| y >= lo, lo);
    if above.len() < 3 {
        return Vec::new();
    }
    clip(&above, &|y| y <= hi, hi)
}

/// Area and centroid of a planar polygon.
fn polygon_area_centroid(poly: &[Vec3]) -> (f32, Vec3) {
    let mut area = 0.0;
    let mut c = Vec3::ZERO;
    for i in 1..poly.len().saturating_sub(1) {
        let a = (poly[i] - poly[0]).cross(poly[i + 1] - poly[0]).length() * 0.5;
        area += a;
        c += (poly[0] + poly[i] + poly[i + 1]) / 3.0 * a;
    }
    (area, if area > 0.0 { c / area } else { poly.first().copied().unwrap_or(Vec3::ZERO) })
}

/// BUG-240: model-space bounds of a house's *walls*: the [`model_aabb`] with its X and Z
/// extents pulled in to the outer wall faces. The whole-model box reaches out to the roof
/// eaves (0.6-0.9 m past the walls on every retail cottage), so window soldiers placed
/// on it stood outside the house. Walls are the near-vertical triangles inside
/// [`HOUSE_WALL_BAND_M`]; each side's face is the area-weighted
/// [`HOUSE_WALL_AREA_QUANTILE`] of the surfaces facing along that axis. Falls back to the
/// full box for a model without such walls or when the walls look implausibly small.
pub(crate) fn house_wall_bounds(model: &RgmModel, aabb_min: Vec3, aabb_max: Vec3) -> (Vec3, Vec3) {
    if !(aabb_max.x > aabb_min.x && aabb_max.z > aabb_min.z && aabb_max.y > aabb_min.y) {
        return (aabb_min, aabb_max);
    }
    let lo = aabb_min.y + HOUSE_WALL_BAND_M.0;
    let hi = (aabb_min.y + HOUSE_WALL_BAND_M.1).min(aabb_min.y + 0.6 * (aabb_max.y - aabb_min.y));
    if hi <= lo {
        return (aabb_min, aabb_max);
    }
    // (coordinate, area) of wall surfaces facing along x and along z.
    let mut faces: [Vec<(f32, f32)>; 2] = [Vec::new(), Vec::new()];
    for sub in &model.submeshes {
        for t in sub.indices.as_chunks::<3>().0 {
            let Some(tri) = t
                .iter()
                .map(|&i| sub.positions.get(i as usize).map(|p| Vec3::from_array(*p)))
                .collect::<Option<Vec<Vec3>>>()
            else {
                continue;
            };
            let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
            let len = n.length();
            if len.is_nan() || len <= 1.0e-9 || (n.y / len).abs() > 0.3 {
                continue;
            }
            let band = clip_to_y_band(&tri, lo, hi);
            if band.len() < 3 {
                continue;
            }
            let (area, c) = polygon_area_centroid(&band);
            if area <= 0.0 || !c.is_finite() {
                continue;
            }
            let (nx, nz) = ((n.x / len).abs(), (n.z / len).abs());
            if nx >= 0.7 {
                faces[0].push((c.x, area));
            } else if nz >= 0.7 {
                faces[1].push((c.z, area));
            }
        }
    }
    let side = |v: &mut Vec<(f32, f32)>| -> Option<(f32, f32)> {
        let total: f32 = v.iter().map(|p| p.1).sum();
        if v.len() < 2 || total <= 0.0 {
            return None;
        }
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let cut = total * HOUSE_WALL_AREA_QUANTILE;
        let mut acc = 0.0;
        let low = v.iter().find(|p| {
            acc += p.1;
            acc >= cut
        })?.0;
        acc = 0.0;
        let high = v.iter().rev().find(|p| {
            acc += p.1;
            acc >= cut
        })?.0;
        Some((low, high))
    };
    let (Some((x0, x1)), Some((z0, z1))) = (side(&mut faces[0]), side(&mut faces[1])) else {
        return (aabb_min, aabb_max);
    };
    // Plausible walls: inside the model box and most of its size.
    let ok = |a: f32, b: f32, lo: f32, hi: f32| a >= lo - 1.0e-3 && b <= hi + 1.0e-3 && b - a >= 0.5 * (hi - lo);
    if !ok(x0, x1, aabb_min.x, aabb_max.x) || !ok(z0, z1, aabb_min.z, aabb_max.z) {
        return (aabb_min, aabb_max);
    }
    (Vec3::new(x0, aabb_min.y, z0), Vec3::new(x1, aabb_max.y, z1))
}

/// The drawn placement of map prop `inst` (rotation, scale, mirroring and the ground
/// drop) with its model bounds: exactly the transform [`spawn_map_props`] draws it with.
/// `None` for a non-finite position.
pub(crate) fn placed_prop_bounds(inst: &PlacedEntity, aabb_min: Vec3, aabb_max: Vec3) -> Option<PropBounds> {
    let (rotation, scale) = rotation_and_scale(inst);
    let mut translation = Vec3::from_array(inst.pos);
    if !vec_finite(translation) {
        return None;
    }
    translation.y -= ground_drop(inst, rotation, scale, aabb_min, aabb_max);
    Some(PropBounds {
        transform: Transform {
            translation,
            rotation,
            scale,
        },
        min: aabb_min,
        max: aabb_max,
        walled: false,
        shell: None,
    })
}

/// A prop whose lowest point is farther (m) over the terrain than this hovers.
const PROP_MAX_GAP_M: f32 = 0.25;

/// The lowest vertex of `model` in each square of an 8 x 8 grid over its footprint.
pub(crate) fn model_feet(model: &RgmModel, min: Vec3, max: Vec3) -> Vec<Vec3> {
    const N: f32 = 8.0;
    let size = (max - min).max(Vec3::splat(1.0e-3));
    let mut feet: HashMap<(u8, u8), Vec3> = HashMap::new();
    for p in model.submeshes.iter().flat_map(|s| &s.positions) {
        let p = Vec3::from_array(*p);
        if !p.is_finite() {
            continue;
        }
        let square = |v: f32, lo: f32, size: f32| ((v - lo) / size * N).min(N - 1.0) as u8;
        let low = feet.entry((square(p.x, min.x, size.x), square(p.z, min.z, size.z))).or_insert(p);
        if p.y < low.y {
            *low = p;
        }
    }
    feet.into_values().collect()
}

/// A drawn prop and the points it stands on ([`model_feet`]).
pub(crate) struct Standing<'a> {
    pub inst: &'a PlacedEntity,
    pub bounds: PropBounds,
    pub feet: &'a [Vec3],
}

impl Standing<'_> {
    /// World box of the drawn prop.
    pub(crate) fn world_box(&self) -> (Vec3, Vec3) {
        let (min, max) = (self.bounds.min, self.bounds.max);
        (0..8)
            .map(|i| {
                let pick = |bit: u8, a: f32, b: f32| if i & bit == 0 { a } else { b };
                let corner = Vec3::new(pick(1, min.x, max.x), pick(2, min.y, max.y), pick(4, min.z, max.z));
                self.bounds.transform.transform_point(corner)
            })
            .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)))
    }
}

/// M73: the props of `props` that hover, as `(index, metres over the ground)`: higher than
/// [`PROP_MAX_GAP_M`] with no other prop under them and no water up to their keel. Spans of
/// a bridge hang between its banks, and a lamp hangs from its wall.
pub(crate) fn hovering_props(map: &poz2_map::ScenarioMap, props: &[Standing]) -> Vec<(usize, f32)> {
    const SQUARE_M: f32 = 8.0;
    const TOUCH_M: f32 = 0.3;
    let marks = map.water_marks();
    let water = crate::terrain::flood_water_cells(map);
    let boxes: Vec<_> = props.iter().map(Standing::world_box).collect();
    let square = |v: f32| (v / SQUARE_M).floor() as i32;
    let mut near: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, (lo, hi)) in boxes.iter().enumerate() {
        for x in square(lo.x)..=square(hi.x) {
            for z in square(lo.z)..=square(hi.z) {
                near.entry((x, z)).or_default().push(i);
            }
        }
    }
    let gap = |p: &Standing| {
        p.feet
            .iter()
            .map(|f| {
                let f = p.bounds.transform.transform_point(*f);
                f.y - map.heightfield.sample_world(f.x, f.z)
            })
            .fold(f32::MAX, f32::min)
    };
    let hovers = |i: usize, p: &Standing| {
        let (lo, hi) = boxes[i];
        let middle = (square((lo.x + hi.x) * 0.5), square((lo.z + hi.z) * 0.5));
        let held = near[&middle].iter().any(|&j| {
            let (a, c) = boxes[j];
            j != i
                && a.x < hi.x && c.x > lo.x && a.z < hi.z && c.z > lo.z
                && c.y > lo.y - TOUCH_M && a.y < lo.y
        });
        // Over the water the client draws; past the playable edge no sheet is drawn and the
        // nearest mark answers.
        let (x, z) = ((lo.x + hi.x) * 0.5, (lo.z + hi.z) * 0.5);
        let shown = x.abs() < map.info.playable_width * 0.5 && z.abs() < map.info.playable_height * 0.5;
        let plane = if shown { water.plane_at(x, z) } else { crate::terrain::nearest_water_plane(&marks, x, z) };
        let afloat = plane.is_some_and(|y| lo.y - y <= TOUCH_M);
        !held && !afloat && !contains_any(&p.inst.ebp_name, &["bridge", "lamp"])
    };
    let gaps = props.iter().map(gap).enumerate();
    gaps.filter(|(i, g)| *g > PROP_MAX_GAP_M && *g < f32::MAX && hovers(*i, &props[*i])).collect()
}

/// M73: sets down the few props retail's own placement leaves hovering over the terrain (a
/// felled tree 3.5 m up on Oka River, the pine groves at the edge of Hill 400). Returns how
/// many.
pub fn settle_hovering_props(
    map: &poz2_map::ScenarioMap,
    models: &HashMap<String, RgmModel>,
    placements: &mut [PlacedEntity],
) -> usize {
    let mut prints: HashMap<&str, (Vec3, Vec3, Vec<Vec3>)> = HashMap::new();
    for inst in placements.iter() {
        if let Some((ebp, model)) = models.get_key_value(&inst.ebp_name) {
            prints.entry(ebp).or_insert_with(|| {
                let (min, max) = model_aabb(model);
                (min, max, model_feet(model, min, max))
            });
        }
    }
    let (at, props): (Vec<usize>, Vec<Standing>) = placements
        .iter()
        .enumerate()
        .filter_map(|(i, inst)| {
            let (min, max, feet) = prints.get(inst.ebp_name.as_str())?;
            Some((i, Standing { inst, bounds: placed_prop_bounds(inst, *min, *max)?, feet }))
        })
        .unzip();
    let hovering = hovering_props(map, &props);
    for (i, gap) in &hovering {
        placements[at[*i]].pos[1] -= gap;
    }
    hovering.len()
}

/// BUG-171: [`PropBounds`] of every placed map prop by its SGB `entity_id`.
#[derive(Resource, Debug, Clone, Default)]
pub struct PropMeshBounds {
    pub by_entity: HashMap<u32, PropBounds>,
}

struct BpGpu {
    parts: Vec<(Handle<Mesh>, PartMaterial)>,
    aabb_min: Vec3,
    aabb_max: Vec3,
    /// BUG-240: [`house_wall_bounds`] of the model.
    wall_min: Vec3,
    shell_tris: Option<Arc<Vec<[Vec3; 3]>>>,
    wall_max: Vec3,
}

/// What one part of a prop is drawn with.
#[derive(Clone)]
enum PartMaterial {
    Plain(Handle<StandardMaterial>),
    /// A wall, floor or roof of a destructible building.
    Wall(Handle<HouseWallMaterial>),
}

/// The file of `textures` (keyed by archive path) that `tex_ref` names.
pub(crate) fn texture_key(textures: &HashMap<String, RgtTexture>, tex_ref: &str) -> Option<String> {
    let norm = normalize_tex_key(tex_ref);
    let with_data = format!("data/{norm}");
    if textures.contains_key(&norm) {
        return Some(norm);
    }
    if textures.contains_key(&with_data) {
        return Some(with_data);
    }
    let file = &norm[norm.rfind('/').unwrap_or(0)..];
    textures.keys().filter(|k| k.ends_with(file)).min().cloned()
}

/// Repeats both ways, filtered every way: how every prop texture is sampled.
pub(crate) fn repeating_sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    })
}

fn insert_image_aliases(
    map: &mut HashMap<String, Handle<Image>>,
    path: String,
    handle: Handle<Image>,
) {
    if let Some(rest) = path.strip_prefix("data/") {
        map.entry(rest.to_string())
            .or_insert_with(|| handle.clone());
    }
    if let Some(file) = path.rsplit('/').next() {
        map.entry(file.to_string())
            .or_insert_with(|| handle.clone());
    }
    map.insert(path, handle);
}

fn lookup_image(
    images: &HashMap<String, Handle<Image>>,
    tex_ref: &str,
) -> Option<(String, Handle<Image>)> {
    let norm = normalize_tex_key(tex_ref);
    let file = norm.rsplit('/').next().unwrap_or(norm.as_str()).to_string();
    let with_data = format!("data/{norm}");
    let key = if images.contains_key(&norm) {
        norm
    } else if images.contains_key(&with_data) {
        with_data
    } else if images.contains_key(&file) {
        file
    } else {
        return None;
    };
    let handle = images.get(&key)?.clone();
    Some((key, handle))
}

fn normalize_tex_key(tex_ref: &str) -> String {
    let norm = tex_ref
        .trim()
        .trim_start_matches("GENERIC:")
        .trim_start_matches("generic:")
        .trim_start_matches("Data:")
        .trim_start_matches("data:")
        .replace('\\', "/")
        .to_ascii_lowercase();
    let norm = norm.strip_suffix(".tga").unwrap_or(&norm);
    if norm.ends_with(".rgt") {
        norm.to_string()
    } else {
        format!("{norm}.rgt")
    }
}

/// Exact path first, then `<dir>/shared_textures/` and each parent, then the
/// nature-wide `shared_textures/` folder. Pine materials name a per-tree
/// directory that does not contain the `.rgt`; the 1024² file lives next to
/// the species under `trees_s/shared_textures/`.
pub(crate) fn resolve_prop_rgt(vfs: &Vfs, tex_ref: &str) -> Option<String> {
    let (plain, layer) = split_layer_tex_ref(tex_ref);
    if layer > 0 {
        // One slice of a substance set: the file's path, marked the same way.
        return resolve_prop_rgt(vfs, &plain).map(|path| layer_tex_ref(&path, layer));
    }
    if let Some(path) = BlueprintArtIndex::resolve_rgt_path(vfs, tex_ref) {
        return Some(path);
    }
    for candidate in shared_texture_candidates(tex_ref) {
        if let Some(entry) = vfs.get(&candidate) {
            return Some(entry.vfs_path.clone());
        }
    }
    // M73: a path on a Relic artist's own disk (`d:\\projects\\...\\telephone_poles_01_wood.tga`,
    // the telephone pole `wood_03`): the same file ships under some other folder.
    let norm = normalize_tex_key(tex_ref);
    if norm.as_bytes().get(1) == Some(&b':') {
        let file = &norm[norm.rfind('/')?..];
        return vfs.iter().map(|e| &e.vfs_path).find(|p| p.ends_with(file)).cloned();
    }
    None
}

fn shared_texture_candidates(tex_ref: &str) -> Vec<String> {
    let norm = normalize_tex_key(tex_ref);
    let file = norm.rsplit('/').next().unwrap_or(norm.as_str()).to_string();
    let mut files = vec![file.clone()];
    let stem = file.trim_end_matches(".rgt");
    if !has_known_tex_suffix(stem) {
        files.push(format!("{stem}_dif.rgt"));
    }
    let mut out = Vec::new();
    if let Some((dir, _)) = norm.rsplit_once('/') {
        let mut cursor = dir.to_string();
        for _ in 0..6 {
            for name in &files {
                out.push(format!("{cursor}/shared_textures/{name}"));
            }
            let Some((parent, _)) = cursor.rsplit_once('/') else {
                break;
            };
            if parent.is_empty() {
                break;
            }
            cursor = parent.to_string();
        }
    }
    for name in &files {
        out.push(format!(
            "data/art/environment/nature/shared_textures/{name}"
        ));
        out.push(format!("art/environment/nature/shared_textures/{name}"));
    }
    out
}

fn has_known_tex_suffix(stem: &str) -> bool {
    [
        "_dif", "_nrm", "_normal", "_spc", "_alp", "_tem", "_gls", "_spec",
    ]
    .iter()
    .any(|suffix| stem.ends_with(suffix))
}

fn diffuse_to_normal_ref(diffuse: &str) -> String {
    let norm = diffuse.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if let Some(i) = lower.rfind("_dif") {
        let mut out = norm;
        out.replace_range(i..i + 4, "_nrm");
        out
    } else {
        format!("{norm}_nrm")
    }
}

fn cache_prop_texture(vfs: &Vfs, textures: &mut HashMap<String, RgtTexture>, tex_ref: &str) {
    if textures.len() >= MAX_UNIQUE_TEXTURES {
        return;
    }
    let Some(path) = resolve_prop_rgt(vfs, tex_ref) else {
        return;
    };
    if textures.contains_key(&path) {
        return;
    }
    if textures.len() >= MAX_UNIQUE_TEXTURES {
        return;
    }
    let Some(tex) = read_prop_rgt(vfs, &path) else {
        return;
    };
    if texture_is_gpu_safe(&tex) {
        textures.insert(path, tex);
    }
}

/// Marks one slice of a multi-slice texture in a texture reference or path:
/// `.../substance_eastern_rural@3_dif` is slice 3 of `.../substance_eastern_rural_dif`.
/// The mark sits before the `_dif` / `_nrm` / `_spc` suffix, so everything that tells
/// texture kinds apart by their names keeps working on a marked reference.
const TEX_LAYER_MARK: char = '@';

/// `tex_ref` naming slice `layer` of the same file (slice 0 is the plain reference).
pub(crate) fn layer_tex_ref(tex_ref: &str, layer: usize) -> String {
    if layer == 0 {
        return tex_ref.to_string();
    }
    let lower = tex_ref.to_ascii_lowercase();
    let stem_end = lower.strip_suffix(".rgt").map_or(tex_ref.len(), str::len);
    let at = lower[..stem_end]
        .rfind('_')
        .filter(|i| !lower[*i..stem_end].contains(['/', '\\']))
        .unwrap_or(stem_end);
    format!("{}{TEX_LAYER_MARK}{layer}{}", &tex_ref[..at], &tex_ref[at..])
}

/// The plain reference and slice a (possibly marked) texture reference names.
pub(crate) fn split_layer_tex_ref(tex_ref: &str) -> (String, usize) {
    let Some(at) = tex_ref.rfind(TEX_LAYER_MARK) else {
        return (tex_ref.to_string(), 0);
    };
    let rest = &tex_ref[at + 1..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    match rest[..digits].parse::<usize>() {
        Ok(layer) if !rest[digits..].contains(['/', '\\']) => {
            (format!("{}{}", &tex_ref[..at], &rest[digits..]), layer)
        }
        _ => (tex_ref.to_string(), 0),
    }
}

/// Decode the texture at `path` as [`resolve_prop_rgt`] returned it: the whole file, or
/// the one slice a marked path names.
pub(crate) fn read_prop_rgt(vfs: &Vfs, path: &str) -> Option<RgtTexture> {
    let (real, layer) = split_layer_tex_ref(path);
    let bytes = vfs.read(&real).ok()?;
    if layer == 0 {
        return RgtTexture::parse(&bytes).ok();
    }
    RgtTexture::parse_layers(&bytes).ok()?.into_iter().nth(layer)
}

fn is_normal_map_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with("_nrm.rgt") || p.ends_with("_normal.rgt") || p.ends_with("_nm.rgt")
}

fn image_from_cutout_rgba(rgt: &RgtTexture) -> Option<Image> {
    if !texture_is_gpu_safe(rgt) {
        return None;
    }
    let width = rgt.width;
    let height = rgt.height;
    let mut rgba = rgt.decode_rgba8();
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))?;
    if rgba.len() < expected {
        return None;
    }
    rgba.truncate(expected);
    // Bleed leaf RGB into adjacent alpha=0 texels so linear filtering does not
    // pull BC1's black punch-through color into dark halos around foliage cards.
    bleed_cutout_rgb(&mut rgba, width as usize, height as usize);
    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    // Leaf atlases are 256-1024 px but a bush covers a few dozen pixels from the RTS
    // camera. Without a mip chain every frame samples a random handful of punch texels,
    // so bushes and small trees shimmer as noisy speckled cards. Coverage-preserving mips
    // keep the leaf silhouette as full at a distance as it is up close.
    attach_mip_chain(&mut img, MipMode::Cutout(CUTOUT_ALPHA_CUTOFF));
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    Some(img)
}

/// Alpha-mask cutoff for leaf cards. Retail leaf alpha is BC1 1-bit punch-through, so
/// with bilinear filtering 0.5 cuts exactly halfway across each edge texel: the true
/// leaf silhouette, neither fattened into blocks nor eroded into wisps. Mips are
/// rescaled against the same value so distant bushes keep their coverage.
const CUTOUT_ALPHA_CUTOFF: f32 = 0.5;

/// Largest sideways lean a clump of leaf cards gets on its hemispherical normal.
const LEAF_CLUMP_TILT: f32 = 0.22;
/// Size of a leaf clump (value-noise cell) in model metres.
const LEAF_CLUMP_M: f32 = 0.85;

/// Hash of an integer lattice point to `0..1`.
fn lattice_hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 0x00ff_ffff as f32
}

/// Smooth 3D value noise in `0..1` with one lattice cell per unit; `seed` picks a field.
fn value_noise3(p: Vec3, seed: i32) -> f32 {
    let f = p.floor();
    let t = p - f;
    let s = t * t * (Vec3::splat(3.0) - 2.0 * t);
    let (x, y, z) = (f.x as i32, f.y as i32, f.z as i32 + seed * 7919);
    let c = |dx: i32, dy: i32, dz: i32| lattice_hash(x + dx, y + dy, z + dz);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(c(0, 0, 0), c(1, 0, 0), s.x);
    let x10 = lerp(c(0, 1, 0), c(1, 1, 0), s.x);
    let x01 = lerp(c(0, 0, 1), c(1, 0, 1), s.x);
    let x11 = lerp(c(0, 1, 1), c(1, 1, 1), s.x);
    lerp(lerp(x00, x10, s.y), lerp(x01, x11, s.y), s.z)
}

/// Leaf-card normal: the card normal blended toward +Y (hemispherical foliage shading),
/// leaned by up to [`LEAF_CLUMP_TILT`] along a smooth per-clump direction so
/// neighbouring clumps catch the sun differently.
fn leaf_card_normal(n: [f32; 3], pos: [f32; 3]) -> [f32; 3] {
    let p = Vec3::from_array(pos) / LEAF_CLUMP_M;
    let (tx, tz) = if p.is_finite() {
        (
            value_noise3(p, 1) * 2.0 - 1.0,
            value_noise3(p, 2) * 2.0 - 1.0,
        )
    } else {
        (0.0, 0.0)
    };
    let v = Vec3::new(
        n[0] * 0.45 + tx * LEAF_CLUMP_TILT,
        n[1] * 0.45 + 0.55,
        n[2] * 0.45 + tz * LEAF_CLUMP_TILT,
    )
    .normalize_or(Vec3::Y);
    [v.x, v.y, v.z]
}

/// Vertex tone of a leaf card (multiplies the atlas colour): the base of a bush or
/// hedge sits in its own shade, darker and a touch cooler; the crown is full
/// brightness and a touch warmer; clumps drift warm or cool around that.
fn leaf_card_tone(pos: [f32; 3], aabb_min: Vec3, aabb_max: Vec3) -> [f32; 4] {
    let p = Vec3::from_array(pos);
    if !p.is_finite() || !aabb_min.is_finite() || !aabb_max.is_finite() {
        return [1.0; 4];
    }
    let span = (aabb_max.y - aabb_min.y).max(0.05);
    let h = ((p.y - aabb_min.y) / span).clamp(0.0, 1.0);
    let clump = value_noise3(p / LEAF_CLUMP_M, 3) * 2.0 - 1.0;
    let shade = 0.80 + 0.21 * h.sqrt() + clump * 0.03;
    let warmth = (h - 0.5) * 0.06 + clump * 0.05;
    [
        (shade * (1.0 + warmth)).clamp(0.6, 1.05),
        (shade * (1.0 + warmth * 0.3)).clamp(0.6, 1.05),
        (shade * (1.0 - warmth * 0.8)).clamp(0.6, 1.05),
        1.0,
    ]
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum MipMode {
    /// sRGB colour, plain box filter in linear light.
    Color,
    /// sRGB colour weighted by alpha, plus alpha-coverage preservation against the mask cutoff.
    Cutout(f32),
    /// Linear tangent-space normal maps, renormalized after each 2×2 box filter.
    Normal,
    /// Linear scalar data.
    Linear,
}

/// Replace a single-level RGBA8 image with a full mip chain (Bevy does not build mips).
pub(crate) fn attach_mip_chain(img: &mut Image, mode: MipMode) {
    let w = img.texture_descriptor.size.width;
    let h = img.texture_descriptor.size.height;
    if w < 2 && h < 2 {
        return;
    }
    let (data, levels) = build_mip_chain(pixels(img), w, h, mode);
    if levels <= 1 {
        return;
    }
    img.data = Some(data);
    img.texture_descriptor.mip_level_count = levels;
}

/// Drop the largest mip levels of a mip-mapped image until its top level fits `max_dim`.
///
/// The kept levels are the box-filtered levels [`attach_mip_chain`] already built (linear
/// colour, alpha coverage, renormalized normals), so the new top level is exactly what the
/// GPU would have sampled at that distance. Returns the bytes freed.
pub(crate) fn drop_top_mips(img: &mut Image, max_dim: u32) -> usize {
    let max_dim = max_dim.max(1);
    let mut w = img.texture_descriptor.size.width;
    let mut h = img.texture_descriptor.size.height;
    let levels = img.texture_descriptor.mip_level_count.max(1);
    if w == 0 || h == 0 {
        return 0;
    }
    // A texel for most formats, 4 × 4 of them for those in blocks.
    let format = img.texture_descriptor.format;
    let (block, _) = format.block_dimensions();
    let bytes = format.block_copy_size(None).unwrap_or(4) as usize;
    let mut skip = 0u32;
    let mut offset = 0usize;
    while (w > max_dim || h > max_dim) && skip + 1 < levels {
        let next = ((w / 2).max(1), (h / 2).max(1));
        // The top level of a picture in blocks is whole ones.
        if !next.0.is_multiple_of(block) || !next.1.is_multiple_of(block) {
            break;
        }
        offset += w.div_ceil(block) as usize * h.div_ceil(block) as usize * bytes;
        (w, h) = next;
        skip += 1;
    }
    let layers = img.texture_descriptor.size.depth_or_array_layers.max(1) as usize;
    let Some(data) = img.data.as_mut().filter(|data| skip > 0 && offset * layers < data.len()) else {
        return 0;
    };
    if layers == 1 {
        data.drain(..offset);
    } else {
        // Each layer has its own levels, one layer after another.
        let layer = data.len() / layers;
        *data = data.chunks_exact(layer).flat_map(|levels| &levels[offset..]).copied().collect();
    }
    img.texture_descriptor.size.width = w;
    img.texture_descriptor.size.height = h;
    img.texture_descriptor.mip_level_count = levels - skip;
    offset * layers
}

fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut lut = [0.0f32; 256];
        for (i, v) in lut.iter_mut().enumerate() {
            let c = i as f32 / 255.0;
            *v = if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            };
        }
        lut
    })
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    to_byte(s * 255.0)
}

/// [`linear_to_srgb_u8`] by looking it up, for the millions of texels of a map.
struct SrgbBytes {
    /// The least brightness that gets each byte.
    from: [f32; 256],
    /// The byte at the start of each of so many even stretches of brightness.
    start: [u8; Self::STRETCHES + 1],
}

impl SrgbBytes {
    const STRETCHES: usize = 4096;

    fn get() -> &'static Self {
        static TABLE: std::sync::OnceLock<Box<SrgbBytes>> = std::sync::OnceLock::new();
        TABLE.get_or_init(|| {
            // The numbers from 0 to 1 are in the order of their bits.
            let from = std::array::from_fn(|byte| {
                let (mut below, mut at) = (0, 1.0f32.to_bits());
                while below < at {
                    let middle = (below + at) / 2;
                    if usize::from(linear_to_srgb_u8(f32::from_bits(middle))) >= byte {
                        at = middle;
                    } else {
                        below = middle + 1;
                    }
                }
                f32::from_bits(at)
            });
            let start = std::array::from_fn(|i| linear_to_srgb_u8(i as f32 / Self::STRETCHES as f32));
            Box::new(Self { from, start })
        })
    }

    #[inline]
    fn of(&self, v: f32) -> u8 {
        let v = v.clamp(0.0, 1.0);
        let mut byte = self.start[(v * Self::STRETCHES as f32) as usize];
        while byte < 255 && v >= self.from[usize::from(byte) + 1] {
            byte += 1;
        }
        byte
    }
}

fn alpha_coverage(rgba: &[u8], cutoff: f32, scale: f32) -> f32 {
    let n = rgba.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let thr = cutoff * 255.0;
    let hits = rgba
        .as_chunks::<4>().0.iter()
        .filter(|px| (px[3] as f32 * scale).min(255.0) >= thr)
        .count();
    hits as f32 / n as f32
}

/// The mean of one channel of four texels.
#[inline]
fn mean_byte(four: [[u8; 4]; 4], channel: usize) -> u8 {
    to_byte(four.iter().fold(0.0, |sum, t| sum + f32::from(t[channel]) / 255.0) / 4.0 * 255.0)
}

/// `texels`, `w` x `h` of them, in half the size: `texel` makes one out of the four in its place.
#[inline]
fn halved(texels: &[u8], (w, h): (usize, usize), texel: impl Fn([[u8; 4]; 4]) -> [u8; 4]) -> Vec<u8> {
    let texels = texels.as_chunks::<4>().0;
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        // A side of a single texel has it twice.
        let row = |y: usize| &texels[y.min(h - 1) * w..][..w];
        let (above, below) = (row(y * 2), row(y * 2 + 1));
        for x in 0..nw {
            let (left, right) = ((x * 2).min(w - 1), (x * 2 + 1).min(w - 1));
            out.extend_from_slice(&texel([above[left], above[right], below[left], below[right]]));
        }
    }
    out
}

/// Box-filtered mip chain. Returns the concatenated levels and the level count.
fn build_mip_chain(level0: &[u8], w: u32, h: u32, mode: MipMode) -> (Vec<u8>, u32) {
    let (w0, h0) = (w as usize, h as usize);
    if w0 == 0 || h0 == 0 || level0.len() < w0 * h0 * 4 {
        return (level0.to_vec(), 1);
    }
    let (lut, srgb) = (srgb_to_linear_lut(), SrgbBytes::get());
    let target_coverage = match mode {
        MipMode::Cutout(cutoff) => {
            Some((cutoff, alpha_coverage(&level0[..w0 * h0 * 4], cutoff, 1.0)))
        }
        _ => None,
    };
    let mut out = level0[..w0 * h0 * 4].to_vec();
    let mut prev = out.clone();
    let (mut pw, mut ph) = (w0, h0);
    let mut levels = 1u32;
    while pw > 1 || ph > 1 {
        let nw = (pw / 2).max(1);
        let nh = (ph / 2).max(1);
        let mut next = match mode {
            MipMode::Color => halved(&prev, (pw, ph), |four| {
                let channel = |c: usize| srgb.of(four.iter().fold(0.0, |sum, t| sum + lut[usize::from(t[c])]) / 4.0);
                [channel(0), channel(1), channel(2), mean_byte(four, 3)]
            }),
            // Only leaf cutouts weight colour by alpha (keeps punch-black out of the fringe).
            // Opaque textures often keep a spec or dirt mask in alpha.
            MipMode::Cutout(_) => halved(&prev, (pw, ph), |four| {
                let weights = four.map(|t| (f32::from(t[3]) / 255.0).max(1.0e-3));
                let weight = weights.iter().sum::<f32>().max(1.0e-6);
                let channel = |c: usize| {
                    let sum = four.iter().zip(weights).fold(0.0, |sum, (t, w)| sum + lut[usize::from(t[c])] * w);
                    srgb.of(sum / weight)
                };
                [channel(0), channel(1), channel(2), mean_byte(four, 3)]
            }),
            MipMode::Linear => halved(&prev, (pw, ph), |four| [0, 1, 2, 3].map(|c| mean_byte(four, c))),
            MipMode::Normal => halved(&prev, (pw, ph), |four| {
                let [x, y, z] = [0, 1, 2]
                    .map(|c: usize| four.iter().fold(0.0, |sum, t| sum + (f32::from(t[c]) / 255.0 * 2.0 - 1.0)));
                let len = (x * x + y * y + z * z).sqrt();
                let unit = if len > 1e-4 { [x / len, y / len, z / len] } else { [0.0, 0.0, 1.0] };
                let [x, y, z] = unit.map(|v| to_byte((v * 0.5 + 0.5) * 255.0));
                [x, y, z, 255]
            }),
        };
        // Keep the next level's box filter on the unscaled alpha so scaling never compounds.
        let filtered = next.clone();
        if let Some((cutoff, target)) = target_coverage
            && target > 0.0 {
                let (mut lo, mut hi) = (0.25f32, 8.0f32);
                for _ in 0..14 {
                    let mid = 0.5 * (lo + hi);
                    if alpha_coverage(&next, cutoff, mid) < target {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let scale = 0.5 * (lo + hi);
                for px in next.as_chunks_mut::<4>().0 {
                    px[3] = to_byte(px[3] as f32 * scale);
                }
            }
        out.extend_from_slice(&next);
        prev = filtered;
        pw = nw;
        ph = nh;
        levels += 1;
    }
    (out, levels)
}

pub(crate) fn bleed_cutout_rgb(rgba: &mut [u8], w: usize, h: usize) {
    if w == 0 || h == 0 {
        return;
    }
    let mut filled: Vec<bool> = rgba.as_chunks::<4>().0.iter().map(|px| px[3] >= 32).collect();
    let mut prev = rgba.to_vec();
    for _pass in 0..6 {
        let mut next_filled = filled.clone();
        let mut changed = false;
        for y in 0..h {
            for x in 0..w {
                let p = y * w + x;
                if filled[p] {
                    continue;
                }
                let mut r_sum = 0u32;
                let mut g_sum = 0u32;
                let mut b_sum = 0u32;
                let mut count = 0u32;
                for dy in -1isize..=1 {
                    let ny = y as isize + dy;
                    if ny < 0 || ny >= h as isize {
                        continue;
                    }
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as isize + dx;
                        if nx < 0 || nx >= w as isize {
                            continue;
                        }
                        let np = ny as usize * w + nx as usize;
                        if filled[np] {
                            let nidx = np * 4;
                            r_sum += u32::from(prev[nidx]);
                            g_sum += u32::from(prev[nidx + 1]);
                            b_sum += u32::from(prev[nidx + 2]);
                            count += 1;
                        }
                    }
                }
                if let Some(count) = std::num::NonZeroU32::new(count) {
                    let idx = p * 4;
                    rgba[idx] = (r_sum / count) as u8;
                    rgba[idx + 1] = (g_sum / count) as u8;
                    rgba[idx + 2] = (b_sum / count) as u8;
                    next_filled[p] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
        filled = next_filled;
        prev.copy_from_slice(rgba);
    }
}

/// True for foliage blueprints, whether named by a plant word (`pine_l_02_fall`,
/// `bush_row_07_summer`) OR referenced via a bare retail EBP basename (`generic_05`,
/// `generic_06`) whose textures live under `art/environment/nature/`.
fn model_is_foliage(ebp_lc: &str, model: &RgmModel) -> bool {
    if is_foliage_name(ebp_lc) {
        return true;
    }
    if contains_any(ebp_lc, NOT_FOLIAGE) {
        return false;
    }
    model.materials.values().any(|mat| {
        mat.diffuse_tex.as_deref().is_some_and(|tex| {
            let norm = normalize_tex_key(tex);
            norm.contains("environment/nature/")
        })
    })
}

fn leaf_atlas_files(ebp_lc: &str, model: &RgmModel) -> HashSet<String> {
    let mut out = HashSet::new();
    for (key, mat) in &model.materials {
        let tex_name = mat.diffuse_tex.as_deref().unwrap_or("");
        let is_fol_shader = material_is_foliage_shader(ebp_lc, key);
        if (is_fol_shader || material_wants_cutout(key)) && !tex_name.is_empty() {
            let norm = normalize_tex_key(tex_name);
            let file = norm.rsplit('/').next().unwrap_or(norm.as_str()).to_string();
            out.insert(file);
        }
    }
    out
}

fn shares_leaf_atlas(
    mat_key: &str,
    tex_name: &str,
    is_foliage_shader: bool,
    leaf_atlases: &HashSet<String>,
) -> bool {
    if leaf_atlases.is_empty()
        || tex_name.is_empty()
        || is_foliage_shader
        || material_wants_cutout(mat_key)
    {
        return false;
    }
    let norm = normalize_tex_key(tex_name);
    let file = norm.rsplit('/').next().unwrap_or(norm.as_str());
    leaf_atlases.contains(file)
}

fn prop_base_tint(has_tex: bool, foliage: bool, ebp_lc: &str) -> [u8; 3] {
    if has_tex {
        if foliage {
            [242, 240, 232]
        } else {
            [248, 246, 242]
        }
    } else {
        fallback_tint(ebp_lc)
    }
}

pub(crate) fn image_from_rgt(path: &str, rgt: &RgtTexture) -> Image {
    let width = rgt.width;
    let height = rgt.height;
    let format = rgt.format;
    let (data, fmt) = if is_normal_map_path(path) {
        let mut rgba = rgt.decode_rgba8();
        // CoH2 prop `_nrm.rgt` files are BC3 DXT5nm (`R=spc, G=nrmY, B=gls, A=nrmX`),
        // whereas BC1 `_nrm.rgt` files (such as `substance_eastern_rural_nrm`) store
        // tangent-space RGB directly (`B > 220, A = 255`).
        if format != RgtPixelFormat::Bc1 && normal_is_dxt5nm(&rgba) {
            swizzle_dxt5nm_inplace(&mut rgba);
        } else {
            for px in rgba.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        (rgba, TextureFormat::Rgba8Unorm)
    } else {
        // Unpacked for the mips; `texture_pack` puts the retail blocks back on top.
        (rgt.decode_rgba8(), TextureFormat::Rgba8UnormSrgb)
    };
    let mut img = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        fmt,
        RenderAssetUsages::RENDER_WORLD,
    );
    let mode = if fmt == TextureFormat::Rgba8Unorm {
        MipMode::Normal
    } else {
        MipMode::Color
    };
    attach_mip_chain(&mut img, mode);
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    img
}

/// Detect CoH2 BC3 DXT5nm (`R=spec, G=nrmY, B=gloss, A=nrmX`) vs standard RGB tangent-space
/// normal maps (`B_mean > 220, A_mean == 255`).
///
/// Empirically verified on all 56 Langres prop `_nrm.rgt` textures:
/// - All 55 BC3 `_nrm.rgt` files have `B_mean` in `[0.0 .. 115.6]` and `A_mean` in `[113 .. 137]`.
/// - Standard RGB normal maps (`substance_eastern_rural_nrm`) have `B_mean > 220` and `A_mean == 255`.
fn normal_is_dxt5nm(rgba: &[u8]) -> bool {
    let n = rgba.len() / 4;
    if n == 0 {
        return false;
    }
    let step = (n / 2048).max(1);
    let mut count = 0u64;
    let mut b_sum = 0u64;
    let mut a_sum = 0u64;
    let mut i = 0usize;
    while i < n {
        let p = i * 4;
        b_sum += u64::from(rgba[p + 2]);
        a_sum += u64::from(rgba[p + 3]);
        count += 1;
        i += step;
    }
    let c = count.max(1) as f32;
    let b_mean = b_sum as f32 / c;
    let a_mean = a_sum as f32 / c;
    b_mean < 190.0 && a_mean < 230.0
}

fn swizzle_dxt5nm_inplace(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let x = (f32::from(px[3]) / 255.0) * 2.0 - 1.0;
        let y = (f32::from(px[1]) / 255.0) * 2.0 - 1.0;
        let z = (1.0 - x * x - y * y).max(0.0).sqrt();
        let b = (z * 0.5 + 0.5).clamp(0.0, 1.0);
        px[0] = px[3];
        px[2] = (b * 255.0).round() as u8;
        px[3] = 255;
    }
}

fn remember_flag(map: &mut HashMap<String, bool>, path: &str) {
    map.insert(path.to_string(), true);
    if let Some(rest) = path.strip_prefix("data/") {
        map.insert(rest.to_string(), true);
    }
    if let Some(file) = path.rsplit('/').next() {
        map.insert(file.to_string(), true);
    }
}

fn tex_name_is_cutout_alias(flags: &HashMap<String, bool>, tex_name: &str) -> bool {
    if tex_name.is_empty() {
        return false;
    }
    let norm = normalize_tex_key(tex_name);
    let file = norm.rsplit('/').next().unwrap_or(norm.as_str());
    flags.get(&norm).copied().unwrap_or(false)
        || flags.get(&format!("data/{norm}")).copied().unwrap_or(false)
        || flags.get(file).copied().unwrap_or(false)
}

/// Leaf cards punch out. Solid bark, brick, and trunks do not, even when they
/// share an atlas that has transparent texels for the cards.
fn wants_alpha_cutout(
    mat_key: &str,
    tex_name: &str,
    diffuse_has_alpha: bool,
    model_has_leaf_material: bool,
) -> bool {
    if material_is_solid_surface(mat_key, tex_name) {
        return false;
    }
    if material_is_explicit_foliage(mat_key, tex_name) {
        return true;
    }
    diffuse_has_alpha && !model_has_leaf_material
}

fn material_is_explicit_foliage(mat_key: &str, tex_name: &str) -> bool {
    material_wants_cutout(mat_key) || tex_wants_cutout(tex_name)
}

fn tex_file_stem(tex_name: &str) -> &str {
    tex_name.rsplit(['/', '\\']).next().unwrap_or(tex_name)
}

fn material_is_solid_surface(mat_key: &str, tex_name: &str) -> bool {
    // Hedge rows name the woody card `base` and bush trunks name theirs `bark`
    // while sharing `tex_hedge_dif` / `tex_bush_summer_dif`. Check explicit woody
    // material keys BEFORE `tex_wants_cutout` so trunk/base meshes stay opaque.
    let key_lc = mat_key.to_ascii_lowercase();
    if material_key_is_woody_base(&key_lc) {
        return true;
    }
    if !material_wants_cutout(&key_lc) && contains_token(&key_lc, &["bark", "trunk"]) {
        return true;
    }
    if material_is_explicit_foliage(mat_key, tex_name) {
        return false;
    }
    // Check only the material key and texture filename (NEVER the directory path
    // `art/environment/...`, which contains the substring "iron" inside "environment"!).
    let file_lc = tex_file_stem(tex_name).to_ascii_lowercase();
    let joined = format!("{key_lc} {file_lc}");
    contains_token(
        &joined,
        &[
            "bark", "trunk", "brick", "concrete", "stucco", "plaster", "roof", "cobble", "mortar",
            "metal", "iron", "steel",
        ],
    )
}

/// Material key `base`, `*_base`, or a whitespace token `base`. Not a substring,
/// so a leaf path that merely contains "base" stays a card.
fn material_key_is_woody_base(mat_key: &str) -> bool {
    let key = mat_key.to_ascii_lowercase();
    if material_wants_cutout(&key) {
        return false;
    }
    key == "base" || key.ends_with("_base") || key.split_whitespace().any(|word| word == "base")
}

/// Relic leaf cards whose material name is not a foliage word. `tree_generic`
/// is the low-tree crown on Langres. `02 - default` is the scrub-bush card.
/// Only consulted for props [`model_is_foliage`] already accepted, so a house
/// material named `default` is not masked.
fn generic_leaf_card(mat_key: &str) -> bool {
    let key = mat_key.to_ascii_lowercase();
    key == "tree_generic" || key.contains("default")
}

/// Cutout decision for one prop material without shader metadata (used by unit tests).
#[cfg(test)]
fn prop_material_cutout(
    foliage: bool,
    mat_key: &str,
    tex_name: &str,
    diffuse_punched: bool,
    shares_atlas: bool,
) -> bool {
    prop_material_cutout_with_shader(
        foliage,
        false,
        mat_key,
        tex_name,
        diffuse_punched,
        shares_atlas,
    )
}

/// Leaf-card decision for one prop material using retail `.rgm` `MTRL/INFO` shader metadata.
/// [`foliage_material_alpha`] adds the alpha-tested wood on top of this.
///
/// Priority:
/// 1. Retail `coh2_foliage` shader -> always alpha-cutout leaf cards (`tex_pine_b`, `material #0`, `tree_generic`).
/// 2. Explicit solid wood/masonry (`bark`, `trunk`, `base`, `brick`, ...) -> not a leaf card.
/// 3. Explicit foliage material key (`foliage`, `leaves`, `bush`, `cards`, `twigs`, ...) -> cutout.
/// 4. Solid material sharing a leaf atlas with a `coh2_foliage`/leaf material on the same model -> not a leaf card.
/// 5. Generic foliage card or punched alpha texture (`barbed_wire`, `clotheslines`, `haystack`, `accessories_eastern_rural`) -> cutout.
fn prop_material_cutout_with_shader(
    foliage: bool,
    is_foliage_shader: bool,
    mat_key: &str,
    tex_name: &str,
    diffuse_punched: bool,
    shares_atlas: bool,
) -> bool {
    if is_foliage_shader {
        return true;
    }
    if material_is_solid_surface(mat_key, tex_name) {
        return false;
    }
    if material_wants_cutout(mat_key) {
        return true;
    }
    if shares_atlas {
        return false;
    }
    if tex_wants_cutout(tex_name) {
        return true;
    }
    if foliage && (diffuse_punched || generic_leaf_card(mat_key)) {
        return true;
    }
    wants_alpha_cutout(mat_key, tex_name, diffuse_punched, shares_atlas)
}

/// How a prop material treats its diffuse alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PropAlpha {
    Opaque,
    /// Leaf, needle and scrub cards: alpha mask plus hemispherical card normals.
    LeafCard,
    /// Bark, trunk, hedge `base` and other `coh2_object` parts of a foliage blueprint
    /// that sample a punched leaf atlas. Retail alpha-tests them too (each carries an
    /// `alphatex` var). The wood texels are opaque, so trunks stay solid while the
    /// branch and hedge cards built from them punch out. Drawn opaque, these parts
    /// were the black square cards on Langres hedges and broadleaf trees.
    AlphaTestedWood,
    /// Any other prop with a punched diffuse: wrought iron, railings, wire, torn roofs.
    Holed,
}

/// Whether the back of a two-sided prop material is lit with the mirrored normal.
///
/// Bevy turns the normal round on the back face of a `double_sided` material. That is
/// right for a real surface (a fence board, a branch card with its own normal) and wrong
/// for a leaf card: its normal is the sky-facing hemispherical one from
/// [`leaf_card_normal`], so the mirrored copy points into the ground and the card is lit
/// by nothing but ambient. Every crossed pair of upright cards shows one back to any
/// camera, so half of a pine crown's needle cards drew near-black beside sunlit ones.
/// Leaf cards are drawn from both sides (no culling) with the same normal on each.
fn back_faces_mirror_normal(two_sided: bool, foliage_cutout: bool, alpha: PropAlpha) -> bool {
    two_sided && !(foliage_cutout && alpha == PropAlpha::LeafCard)
}

/// Final alpha decision for one prop material.
fn foliage_material_alpha(
    foliage: bool,
    is_foliage_shader: bool,
    mat_key: &str,
    tex_name: &str,
    diffuse_punched: bool,
    shares_atlas: bool,
) -> PropAlpha {
    // Names only tell wood from leaves. On anything else the texture says it all.
    if !foliage && !is_foliage_shader && diffuse_punched {
        return PropAlpha::Holed;
    }
    if prop_material_cutout_with_shader(
        foliage,
        is_foliage_shader,
        mat_key,
        tex_name,
        diffuse_punched,
        shares_atlas,
    ) {
        PropAlpha::LeafCard
    } else if foliage && diffuse_punched {
        PropAlpha::AlphaTestedWood
    } else {
        PropAlpha::Opaque
    }
}

pub(crate) fn texture_has_cutout_alpha(rgt: &RgtTexture) -> bool {
    let total = (rgt.width as usize).saturating_mul(rgt.height as usize);
    if total == 0 {
        return false;
    }
    let transparent = match rgt.format {
        RgtPixelFormat::Rgba8 => rgt.data.as_chunks::<4>().0.iter().filter(|px| px[3] < 240).count(),
        RgtPixelFormat::Bc1 => bc1_transparent_pixels(&rgt.data),
        RgtPixelFormat::Bc2 => bc2_transparent_pixels(&rgt.data),
        RgtPixelFormat::Bc3 => bc3_transparent_pixels(&rgt.data),
    };
    // A handful of punch texels is encoder noise on an opaque sheet.
    transparent >= 32 && transparent * 200 >= total
}

/// Whether any texel of `rgt` is not wholly opaque.
fn has_alpha(rgt: &RgtTexture) -> bool {
    rgt.decode_rgba8().as_chunks::<4>().0.iter().any(|px| px[3] < 255)
}

pub(crate) fn texture_is_gpu_safe(rgt: &RgtTexture) -> bool {
    let w = rgt.width as usize;
    let h = rgt.height as usize;
    if w == 0 || h == 0 || rgt.data.is_empty() {
        return false;
    }
    let expected = match rgt.format {
        RgtPixelFormat::Rgba8 => w.checked_mul(h).and_then(|n| n.checked_mul(4)),
        RgtPixelFormat::Bc1 => {
            if !w.is_multiple_of(4) || !h.is_multiple_of(4) {
                return false;
            }
            (w / 4).checked_mul(h / 4).and_then(|n| n.checked_mul(8))
        }
        RgtPixelFormat::Bc2 | RgtPixelFormat::Bc3 => {
            if !w.is_multiple_of(4) || !h.is_multiple_of(4) {
                return false;
            }
            (w / 4).checked_mul(h / 4).and_then(|n| n.checked_mul(16))
        }
    };
    match expected {
        Some(n) => rgt.data.len() >= n,
        None => false,
    }
}

fn surface_finish(ebp: &str, mat_key: &str) -> (f32, f32) {
    let joined = format!("{ebp} {mat_key}").to_ascii_lowercase();
    // Use token matching for metal words so `"iron"` never matches `"environment"`
    // and `"tin"` never matches `"painting"` or `"sitting"`.
    if contains_token(
        &joined,
        &[
            "metal", "iron", "steel", "tin", "brass", "copper", "barbed", "wire",
        ],
    ) {
        (0.52, 0.45)
    } else if contains_token(&joined, &["tractor", "truck", "tank", "vehicle", "car"]) {
        (0.60, 0.25)
    } else if contains_token(&joined, &["water", "puddle"]) {
        (0.18, 0.0)
    } else if contains_token(&joined, &["snow", "ice", "frost"]) {
        (0.62, 0.02)
    } else if contains_any(
        &joined,
        &[
            "stone", "cobble", "brick", "concrete", "wall", "rubble", "rock", "rough_m",
        ],
    ) {
        (0.93, 0.0)
    } else if contains_any(&joined, &["sandbag", "cloth", "canvas", "hay", "thatch"]) {
        (0.96, 0.0)
    } else if is_foliage_name(ebp) || material_wants_cutout(mat_key) {
        (0.82, 0.0)
    } else {
        // Wood (barns, fences, crates, sheds, wagons) and everything else.
        (0.88, 0.0)
    }
}

fn fallback_tint(name: &str) -> [u8; 3] {
    if contains_any(name, &["snow", "ice", "frost"]) {
        [214, 220, 226]
    } else if contains_any(name, &["pine", "fir", "spruce", "cedar"]) {
        [46, 72, 44]
    } else if is_foliage_name(name) {
        [62, 92, 48]
    } else if name.contains("hay") {
        [176, 150, 72]
    } else if name.contains("sandbag") {
        [148, 132, 96]
    } else if name.contains("brick") {
        [132, 78, 62]
    } else if contains_any(name, &["stone", "wall", "concrete", "rubble", "cobble"]) {
        [128, 124, 116]
    } else if contains_any(name, &["roof", "tile"]) {
        [96, 72, 62]
    } else if contains_any(
        name,
        &[
            "barn", "wood", "fence", "plank", "cottage", "timber", "shed",
        ],
    ) {
        [122, 90, 58]
    } else {
        [122, 114, 102]
    }
}

fn fallback_material(
    ebp_lc: &str,
    shared: &mut HashMap<FallbackKey, Handle<StandardMaterial>>,
    materials: &mut Assets<StandardMaterial>,
) -> Handle<StandardMaterial> {
    let tint = fallback_tint(ebp_lc);
    let key = FallbackKey {
        r: tint[0],
        g: tint[1],
        b: tint[2],
    };
    if let Some(existing) = shared.get(&key) {
        return existing.clone();
    }
    let handle = materials.add(StandardMaterial {
        base_color: Color::srgb(
            tint[0] as f32 / 255.0,
            tint[1] as f32 / 255.0,
            tint[2] as f32 / 255.0,
        ),
        perceptual_roughness: 0.9,
        metallic: 0.02,
        ..default()
    });
    shared.insert(key, handle.clone());
    handle
}

#[derive(PartialEq, Eq, Hash)]
struct FallbackKey {
    r: u8,
    g: u8,
    b: u8,
}

/// Substrings that make a name non-foliage even when a foliage word appears inside it:
/// `fir` in fire/firewood/Firefly, `tree` in street, `plant` in power or chemical plants,
/// `branch` in railway track branches and branch-faced trench walls, `grass` in grassy steps.
const NOT_FOLIAGE: &[&str] = &[
    "fire",
    "street",
    "helmet",
    "_wall",
    "track_branch",
    "power_plant",
    "steps",
    "support_stone",
];

fn is_foliage_name(name: &str) -> bool {
    !contains_any(name, NOT_FOLIAGE)
        && contains_any(
            name,
            &[
                "tree",
                "oak",
                "pine",
                "birch",
                "maple",
                "grove",
                "bush",
                "hedge",
                "reed",
                "willow",
                "poplar",
                "elm",
                "spruce",
                "fir",
                "cedar",
                "shrub",
                "scrub",
                "fern",
                "plant",
                "grass",
                "weed",
                "crop",
                "bramble",
                "sapling",
                "twig",
                "branch",
                "wheat",
                "vine",
                "ivy",
                "canopy",
                "thicket",
                "foliage",
                "leaf",
                "leaves",
                "undergrowth",
            ],
        )
}

fn is_thin_prop(name: &str) -> bool {
    contains_any(
        name,
        &[
            "fence", "hedge", "sandbag", "wire", "barbed", "cloth", "net", "flag",
        ],
    )
}

fn material_wants_cutout(mat_key: &str) -> bool {
    let key = mat_key.to_ascii_lowercase();
    contains_any(
        &key,
        &[
            "foliage",
            "foilage",
            "leaf",
            "leaves",
            "branch",
            "hedge",
            "bush",
            "frond",
            "needle",
            "grass",
            "alpha",
            "cards",
            "card",
            "bill_board",
            "billboard",
            "twig",
            "reed",
        ],
    )
}

fn tex_wants_cutout(tex: &str) -> bool {
    let t = tex_file_stem(tex).to_ascii_lowercase();
    contains_any(
        &t,
        &[
            "leaf", "leaves", "foliage", "foilage", "branch", "frond", "needle", "hedge", "bush",
            "scrub", "grass", "alpha", "card", "twig", "reed",
        ],
    )
}

fn bc1_transparent_pixels(data: &[u8]) -> usize {
    let mut count = 0usize;
    for block in data.as_chunks::<8>().0 {
        let c0 = u16::from_le_bytes([block[0], block[1]]);
        let c1 = u16::from_le_bytes([block[2], block[3]]);
        if c0 > c1 {
            continue;
        }
        let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
        for i in 0..16 {
            if ((bits >> (i * 2)) & 3) == 3 {
                count += 1;
            }
        }
    }
    count
}

fn bc2_transparent_pixels(data: &[u8]) -> usize {
    let mut count = 0usize;
    for block in data.as_chunks::<16>().0 {
        for row in 0..4 {
            let word = u16::from_le_bytes([block[row * 2], block[row * 2 + 1]]);
            for col in 0..4 {
                let a4 = ((word >> (col * 4)) & 0x0f) as u8;
                let a = (a4 << 4) | a4;
                if a < 240 {
                    count += 1;
                }
            }
        }
    }
    count
}

fn bc3_transparent_pixels(data: &[u8]) -> usize {
    let mut count = 0usize;
    for block in data.as_chunks::<16>().0 {
        let alphas = decode_block_alpha(&block[0..8]);
        count += alphas.into_iter().filter(|a| *a < 240).count();
    }
    count
}

fn decode_block_alpha(b: &[u8]) -> [u8; 16] {
    let a0 = b[0];
    let a1 = b[1];
    let mut lut = [0u8; 8];
    lut[0] = a0;
    lut[1] = a1;
    if a0 > a1 {
        for i in 1..7 {
            lut[i + 1] = (((7 - i) as u16 * u16::from(a0) + i as u16 * u16::from(a1)) / 7) as u8;
        }
    } else {
        for i in 1..5 {
            lut[i + 1] = (((5 - i) as u16 * u16::from(a0) + i as u16 * u16::from(a1)) / 5) as u8;
        }
        lut[6] = 0;
        lut[7] = 255;
    }
    let bits: u64 = u64::from(b[2])
        | (u64::from(b[3]) << 8)
        | (u64::from(b[4]) << 16)
        | (u64::from(b[5]) << 24)
        | (u64::from(b[6]) << 32)
        | (u64::from(b[7]) << 40);
    let mut out = [255u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        let idx = ((bits >> (i * 3)) & 7) as usize;
        *o = lut[idx];
    }
    out
}

fn rotation_and_scale(inst: &PlacedEntity) -> (Quat, Vec3) {
    let x = Vec3::from_array(inst.basis_x);
    let y = Vec3::from_array(inst.basis_y);
    let z = Vec3::from_array(inst.basis_z);
    let mut sx = x.length();
    let sy = y.length();
    let sz = z.length();
    if sx < 1e-4 || sy < 1e-4 || sz < 1e-4 || !vec_finite(x) || !vec_finite(y) || !vec_finite(z) {
        return (Quat::IDENTITY, Vec3::ONE);
    }
    let mut rx = x / sx;
    let mut ry = y / sy;
    let rz_raw = z / sz;
    let ry_proj = ry - rx * rx.dot(ry);
    if ry_proj.length_squared() > 1e-6 {
        ry = ry_proj.normalize();
    } else {
        let mut fallback = rx.cross(rz_raw);
        if fallback.length_squared() < 1e-6 {
            fallback = if rx.dot(Vec3::Y).abs() > 0.9 {
                Vec3::Z
            } else {
                Vec3::Y
            };
            fallback -= rx * rx.dot(fallback);
        }
        ry = fallback.normalize();
    }
    let mut rz = rx.cross(ry);
    if rz.length_squared() < 1e-6 {
        return (
            Quat::IDENTITY,
            Vec3::new(sx.abs().max(0.01), sy.abs().max(0.01), sz.abs().max(0.01)),
        );
    }
    rz = rz.normalize();
    // Negative determinant is a mirror. Flip one axis into the scale so the
    // quaternion stays a proper rotation and the slope tilt is preserved.
    if rz.dot(rz_raw) < 0.0 {
        rx = -rx;
        sx = -sx;
        rz = -rz;
    }
    let rotation = Quat::from_mat3(&Mat3::from_cols(rx, ry, rz));
    if !quat_finite(rotation) {
        return (
            Quat::IDENTITY,
            Vec3::new(sx.abs().max(0.01), sy.abs().max(0.01), sz.abs().max(0.01)),
        );
    }
    (rotation, Vec3::new(sx, sy, sz))
}

/// The most (m) a prop is pulled down onto its pivot.
const MAX_PULL_M: f32 = 1.0;

/// Drop a prop onto its pivot.
///
/// Map bases already encode slope tilt. Geometry that sits entirely above the
/// pivot (a common float) is pulled down onto that pivot. Meshes that already
/// cross the pivot, including bridge feet and tree roots, are left in place
/// and only bitten a few centimetres into the slope so the uphill edge does
/// not hover. Geometry metres above its pivot hangs there on purpose: the overhead crane of
/// a tank hall, a ceiling lamp (M73).
fn ground_drop(
    inst: &PlacedEntity,
    rotation: Quat,
    scale: Vec3,
    aabb_min: Vec3,
    aabb_max: Vec3,
) -> f32 {
    let sink = sink_meters(&inst.ebp_name);
    if aabb_max.y < aabb_min.y || !vec_finite(aabb_min) || !vec_finite(aabb_max) {
        return sink;
    }
    let min_y = support_min_y(rotation, scale, aabb_min, aabb_max);
    if !min_y.is_finite() {
        return sink;
    }
    let mut drop = sink;
    if min_y > 0.02 && min_y < MAX_PULL_M {
        drop += min_y;
    }
    drop
}

fn support_min_y(rotation: Quat, scale: Vec3, aabb_min: Vec3, aabb_max: Vec3) -> f32 {
    let axis = Mat3::from_quat(rotation).transpose() * Vec3::Y;
    let a = Vec3::new(axis.x * scale.x, axis.y * scale.y, axis.z * scale.z);
    let corner = Vec3::new(
        if a.x >= 0.0 { aabb_min.x } else { aabb_max.x },
        if a.y >= 0.0 { aabb_min.y } else { aabb_max.y },
        if a.z >= 0.0 { aabb_min.z } else { aabb_max.z },
    );
    a.dot(corner)
}

fn sink_meters(name: &str) -> f32 {
    let e = name.to_ascii_lowercase();
    if e.contains("bridge") {
        0.0
    } else if contains_any(&e, &["crater", "scorch", "shellhole", "shell_hole"]) {
        0.12
    } else if contains_any(&e, &["fence", "wall", "hedge", "sandbag"]) {
        0.07
    } else if contains_any(&e, &["tree", "oak", "pine", "birch", "spruce", "fir"]) {
        0.05
    } else {
        0.04
    }
}

fn push_even<'a>(out: &mut Vec<&'a PlacedEntity>, src: &[&'a PlacedEntity], keep: usize) {
    if keep == 0 || src.is_empty() {
        return;
    }
    if keep >= src.len() {
        out.extend_from_slice(src);
        return;
    }
    let len = src.len() as u64;
    let keep_u = keep as u64;
    for i in 0..keep {
        let idx = ((i as u64) * len / keep_u) as usize;
        out.push(src[idx]);
    }
}

fn prop_rank(name: &str) -> u8 {
    placement_tier(name) as u8
}

/// 0 buildings, 1 forests, 2 walls and cover, 3 rubble and leftover clutter.
/// Forests fill before decorative rubble so a full MP map keeps its tree lines.
fn placement_tier(name: &str) -> usize {
    let e = name.to_ascii_lowercase();
    if is_decorative_clutter(&e) {
        return 3;
    }
    if is_building_prop(&e) {
        return 0;
    }
    if is_canopy_prop(&e) {
        return 1;
    }
    if is_cover_prop(&e) {
        return 2;
    }
    3
}

fn is_building_prop(name: &str) -> bool {
    contains_any(
        name,
        &[
            "house",
            "barn",
            "cottage",
            "building",
            "church",
            "warehouse",
            "bridge",
            "ruin",
            "bunker",
            "pillbox",
            "windmill",
            "shed",
            "station",
            "silo",
            "garage",
            "tower",
            // Retail urban / industrial building kits (City 17, Stalingrad, Essen).
            "residential",
            "apartment",
            "barracks",
            "factory",
            "brick01_",
            "bricktile",
            "plaster0",
            "railway_",
            "_indu",
            "shelter",
        ],
    )
}

fn is_canopy_prop(name: &str) -> bool {
    contains_token(
        name,
        &[
            "tree", "oak", "pine", "birch", "maple", "grove", "bush", "hedge", "hedgerow",
            "willow", "poplar", "elm", "spruce", "fir", "cedar", "shrub", "thicket", "canopy",
        ],
    )
}

fn is_cover_prop(name: &str) -> bool {
    contains_any(
        name,
        &[
            "wall",
            "fence",
            "sandbag",
            "trench",
            "crate",
            "barrel",
            "wreck",
            "log",
            "cart",
            "wagon",
            "hedgehog",
            "tank_trap",
            "barbed",
            "dragon",
        ],
    )
}

fn is_decorative_clutter(name: &str) -> bool {
    contains_any(
        name,
        &[
            "rubble", "debris", "clutter", "pebble", "flower", "litter", "trash", "rubbish",
            "bottle",
        ],
    )
}

fn contains_token(hay: &str, tokens: &[&str]) -> bool {
    hay.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| {
        tokens.iter().any(|token| {
            part == *token
                || (part.starts_with(token)
                    && part.len() > token.len()
                    && !part.as_bytes()[token.len()].is_ascii_alphabetic())
        })
    })
}

pub(crate) fn is_gameplay_marker(ebp: &str) -> bool {
    let e = ebp.to_ascii_lowercase();
    e.contains("victory_point")
        || e.contains("territory_")
        || e.contains("starting_")
        || e.contains("map_entry")
        || e.contains("rally_point")
        || e.contains("bunker_marker")
        || e.contains("sound_")
        || e.contains("_sound")
        || e.contains("ambient")
        || e.contains("camera")
        || e.contains("trigger")
        || e.contains("objective")
        || e.contains("no_build")
        || e.contains("ability_")
        || e.contains("spawner")
        || e.contains("logic_")
        || e.contains("art_tools")
        || e.contains("blocker")
        || e.contains("block_cube")
        || e.contains("defblock")
        || e.contains("move_block")
        || e.contains("sightblock")
        || e.contains("_proxy")
        || e.contains("impass")
}

fn contains_any(hay: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| hay.contains(needle))
}

fn vec_finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn quat_finite(q: Quat) -> bool {
    q.x.is_finite() && q.y.is_finite() && q.z.is_finite() && q.w.is_finite()
}

/// Panels that are not part of the intact building: rubble and damage states, and the
/// `-clone` set (an exact copy of each panel with topology 0, kept for the collapse).
fn is_skipped_panel_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with("-clone")
        || [
            "damage",
            "dmg0",
            "dmg1",
            "rubble",
            "debris",
            "wreck",
            "destroyed",
            "crush",
        ]
        .iter()
        .any(|w| l.contains(w))
}

/// One chunk of a Relic Chunky file (only what the panel reader needs).
struct PanelChunk<'a> {
    fold: bool,
    id: [u8; 4],
    version: u32,
    name: String,
    data: &'a [u8],
    children: Vec<PanelChunk<'a>>,
}

fn chunky_u32(buf: &[u8], pos: usize) -> Option<u32> {
    buf.get(pos..pos + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn parse_chunk_list(
    buf: &[u8],
    mut pos: usize,
    end: usize,
    header: usize,
    depth: usize,
) -> Option<Vec<PanelChunk<'_>>> {
    let mut out = Vec::new();
    if depth > 24 {
        return Some(out);
    }
    while pos + header <= end {
        let kind = buf.get(pos..pos + 4)?;
        let fold = match kind {
            b"FOLD" => true,
            b"DATA" => false,
            _ => return None,
        };
        let mut id = [0u8; 4];
        id.copy_from_slice(buf.get(pos + 4..pos + 8)?);
        let version = chunky_u32(buf, pos + 8)?;
        let data_size = chunky_u32(buf, pos + 12)? as usize;
        let name_len = chunky_u32(buf, pos + 16)? as usize;
        let name_start = pos + header;
        let data_start = name_start.checked_add(name_len)?;
        let data_end = data_start.checked_add(data_size)?;
        if data_end > end {
            return None;
        }
        let raw = &buf[name_start..data_start];
        let raw = raw.iter().position(|&b| b == 0).map_or(raw, |i| &raw[..i]);
        let name = String::from_utf8_lossy(raw).into_owned();
        let data = &buf[data_start..data_end];
        let children = if fold {
            parse_chunk_list(buf, data_start, data_end, header, depth + 1)?
        } else {
            Vec::new()
        };
        out.push(PanelChunk {
            fold,
            id,
            version,
            name,
            data,
            children,
        });
        pos = data_end;
    }
    Some(out)
}

fn parse_chunky_tree(buf: &[u8]) -> Option<Vec<PanelChunk<'_>>> {
    const MAGIC: &[u8; 16] = b"Relic Chunky\r\n\x1a\0";
    if buf.len() < 36 || &buf[0..16] != MAGIC || chunky_u32(buf, 16)? != 3 {
        return None;
    }
    let header_size = chunky_u32(buf, 24)? as usize;
    let chunk_header = chunky_u32(buf, 28)? as usize;
    if header_size > buf.len() || chunk_header < 28 {
        return None;
    }
    parse_chunk_list(buf, header_size, buf.len(), chunk_header, 0)
}

fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let frac = (bits & 0x03ff) as f32;
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 => f32::NAN,
        e => sign * (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    }
}

/// The material name of a wall's inner face ([`add_building_panels`]).
pub(crate) const INTERIOR_MATERIAL: &str = "interior";

/// One intact `PANM` wall, floor or roof panel of a destructible building.
pub(crate) struct BuildingPanel {
    pub sub: poz2_art::RgmSubmesh,
    /// Which slice of its building set's textures it wears ([`PanelData::slice`]).
    pub slice: Option<usize>,
    /// Its `substance` property. Interior faces carry none.
    pub substance: Option<String>,
}

impl BuildingPanel {
    /// The inner face of a wall, floor or roof (`Panel_012_interior`).
    pub fn is_interior(&self) -> bool {
        self.sub.name.to_ascii_lowercase().ends_with("_interior")
    }
}

/// Read every intact `PANM` wall/floor/roof panel of a destructible building model (see
/// [`PanelData`] for the layout). Panels without a known material are skipped.
pub(crate) fn read_building_panels(rgm_bytes: &[u8], model: &RgmModel) -> Vec<BuildingPanel> {
    let Some(tree) = parse_chunky_tree(rgm_bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    fn walk(chunks: &[PanelChunk<'_>], model: &RgmModel, out: &mut Vec<BuildingPanel>) {
        for c in chunks {
            if !c.fold {
                continue;
            }
            if &c.id == b"PANM" {
                if is_skipped_panel_name(&c.name) {
                    continue;
                }
                for d in c.children.iter().filter(|d| !d.fold && &d.id == b"DATA") {
                    if let Some(data) = PanelData::read(d.data)
                        && let Some(sub) = data.submesh(&c.name)
                        && model
                            .materials
                            .contains_key(&sub.material_name.to_ascii_lowercase())
                    {
                        out.push(BuildingPanel {
                            sub,
                            slice: data.slice(),
                            substance: panel_substance(d.data),
                        });
                    }
                }
                continue;
            }
            walk(&c.children, model, out);
        }
    }
    walk(&tree, model, &mut out);
    out
}

/// The geometry of [`read_building_panels`].
#[cfg(test)]
fn parse_building_panels(rgm_bytes: &[u8], model: &RgmModel) -> Vec<poz2_art::RgmSubmesh> {
    read_building_panels(rgm_bytes, model).into_iter().map(|p| p.sub).collect()
}

/// The `substance` property of one panel `DATA` (`str "substance"`, `u32 11`, `str name`),
/// which follows its geometry. Interior faces carry none.
fn panel_substance(buf: &[u8]) -> Option<String> {
    const KEY: &[u8] = b"\x09\x00\x00\x00substance\x0b\x00\x00\x00";
    let at = buf.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let len = chunky_u32(buf, at)? as usize;
    let name = buf.get(at + 4..at + 4 + len.min(256))?;
    (len > 0 && len <= 256 && name.iter().all(|b| b.is_ascii_graphic()))
        .then(|| String::from_utf8_lossy(name).into_owned())
}

/// Adds every intact panel of a destructible building to `model`, each in the texture it
/// wears.
///
/// A building's panels all share one `coh2_building_panel` material (named after the first
/// of its substances), whose textures are sets of six slices: thatch, logs, brick, slate.
/// Which slice a panel wears is stored with the panel ([`PanelData::slice`]).
///
/// M80 found the sets and drew each panel in the slice its `substance` property named, from
/// a table that assumed every set lists its substances in the order of their names. The
/// industrial set does not: all six were wrong, so every factory and barracks had its walls
/// in the concrete floor, its metal roof in plaster and its flat roof in brick. JD, on Rails
/// and Metal: "a couple of buildings with the wrong textures". M85 reads the slice instead.
///
/// Each panel is moved to a material of its own substance: a copy of the shared one whose
/// texture references name that slice ([`layer_tex_ref`]). The inner face of a wall wears
/// the same slice of the material's interior texture, which is black in every set: that is
/// why the windows of a house nobody has shot at are dark.
fn add_building_panels(rgm_bytes: &[u8], model: &mut RgmModel) {
    let mut worn: HashMap<String, poz2_art::RgmMaterial> = HashMap::new();
    let mut panels = Vec::new();
    for mut panel in read_building_panels(rgm_bytes, model) {
        let base = &model.materials[&panel.sub.material_name.to_ascii_lowercase()];
        if let Some(slice) = panel.slice {
            let inside = panel.is_interior() && base.interior_tex.is_some();
            let name = match &panel.substance {
                _ if inside => INTERIOR_MATERIAL,
                Some(substance) => substance.as_str(),
                None => base.name.as_str(),
            };
            let of = |r: &Option<String>| r.as_deref().map(|r| layer_tex_ref(r, slice));
            let material = poz2_art::RgmMaterial {
                diffuse_tex: of(if inside { &base.interior_tex } else { &base.diffuse_tex }),
                normal_tex: of(&base.normal_tex),
                specular_tex: of(&base.specular_tex),
                gloss_tex: of(&base.gloss_tex),
                ..base.clone()
            };
            // The name is only a label: one that another texture already goes by takes its
            // slice as well (three urban blocks wear slate under the name of zinc).
            let taken = |key: &String| {
                let held = worn.get(key).or_else(|| model.materials.get(key).filter(|m| !std::ptr::eq(*m, base)));
                held.is_some_and(|m| m.diffuse_tex != material.diffuse_tex)
            };
            let mut name = name.to_string();
            if taken(&name.to_ascii_lowercase()) {
                name = format!("{name}{TEX_LAYER_MARK}{slice}");
            }
            panel.sub.material_name.clone_from(&name);
            worn.entry(name.to_ascii_lowercase()).or_insert(poz2_art::RgmMaterial { name, ..material });
        }
        panels.push(panel.sub);
    }
    // Only now: until every panel is placed the shared material's own references stay plain.
    model.materials.extend(worn);
    model.submeshes.extend(panels);
}

/// M75 (BUG-417): the intact wall, floor and roof panels a building packs (its `PANM`s
/// that are neither damage states nor `-clone` copies), and how many of them
/// [`parse_building_panels`] draws. `None` when the file is not a chunky model.
#[cfg(test)]
pub(crate) fn panel_counts(rgm_bytes: &[u8]) -> Option<(usize, usize)> {
    let tree = parse_chunky_tree(rgm_bytes)?;
    let model = RgmModel::parse(rgm_bytes).ok()?;
    fn walk(chunks: &[PanelChunk<'_>], total: &mut usize) {
        for c in chunks.iter().filter(|c| c.fold) {
            if &c.id == b"PANM" {
                if !is_skipped_panel_name(&c.name) && c.children.iter().any(|d| !d.fold && &d.id == b"DATA") {
                    *total += 1;
                }
                continue;
            }
            walk(&c.children, total);
        }
    }
    let mut total = 0;
    walk(&tree, &mut total);
    let drawn: std::collections::HashSet<String> =
        parse_building_panels(rgm_bytes, &model).into_iter().map(|s| s.name).collect();
    Some((total, drawn.len()))
}

/// M75 (BUG-417): read every intact ribbon of a building's `RMG RibbonMeshGroup`s.
///
/// Ribbons are the reveals, sills and lintels that line each window and door
/// opening through the wall's thickness (and the trim along wall edges). Without
/// them a brick house's openings were paper-thin holes into the interior, which is
/// why `brick01_3x1` read as "missing its windows". One submesh per group, drawn in
/// the group's own material (`ribbons_eastern_industrial` and kin).
///
/// Layout (group `DATA`): `str group_material`, `u32 0`, `u32 ribbons`, then per ribbon
/// `str name`, `str panel_material`, `u32 n` + `n × u16` triangle indices, seven
/// streams each `u32 count` + data (position, normal, tangent, binormal as `f32x3`;
/// uv0, uv1 as `f32x2`; uv2 as `f32x3`), `u32`, `u32 cuts` + `cuts × 4 f32` planes, and a
/// 3×4 `f32` transform. Collapse-animation tracks (`identity` ...) follow the records.
/// Positions are already in model space, like `PANM` panels.
fn parse_building_ribbons(rgm_bytes: &[u8], model: &RgmModel) -> Vec<poz2_art::RgmSubmesh> {
    let Some(tree) = parse_chunky_tree(rgm_bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    fn walk(chunks: &[PanelChunk<'_>], model: &RgmModel, out: &mut Vec<poz2_art::RgmSubmesh>) {
        for c in chunks.iter().filter(|c| c.fold) {
            if c.id.ends_with(b"RMG") {
                for d in c.children.iter().filter(|d| !d.fold && &d.id == b"DATA") {
                    if let Some(sub) = parse_ribbon_group(d.data, &c.name)
                        && !sub.indices.is_empty()
                        && model.materials.contains_key(&sub.material_name.to_ascii_lowercase())
                    {
                        out.push(sub);
                    }
                }
                continue;
            }
            walk(&c.children, model, out);
        }
    }
    walk(&tree, model, &mut out);
    out
}

fn parse_ribbon_group(buf: &[u8], group: &str) -> Option<poz2_art::RgmSubmesh> {
    struct Cursor<'a> {
        buf: &'a [u8],
        pos: usize,
    }
    impl Cursor<'_> {
        fn u32(&mut self) -> Option<u32> {
            let v = chunky_u32(self.buf, self.pos)?;
            self.pos += 4;
            Some(v)
        }
        fn str(&mut self) -> Option<String> {
            let n = self.u32()? as usize;
            if n > 256 {
                return None;
            }
            let s = self.buf.get(self.pos..self.pos + n)?;
            self.pos += n;
            Some(String::from_utf8_lossy(s).into_owned())
        }
        fn floats<const N: usize>(&mut self) -> Option<Vec<[f32; N]>> {
            let count = self.u32()? as usize;
            if count > 100_000 {
                return None;
            }
            let bytes = self.buf.get(self.pos..self.pos + count * N * 4)?;
            self.pos += bytes.len();
            Some(
                bytes
                    .chunks_exact(N * 4)
                    .map(|v| {
                        std::array::from_fn(|k| {
                            f32::from_le_bytes([v[k * 4], v[k * 4 + 1], v[k * 4 + 2], v[k * 4 + 3]])
                        })
                    })
                    .collect(),
            )
        }
    }
    let mut c = Cursor { buf, pos: 0 };
    let material_name = c.str()?;
    if material_name.is_empty() || !material_name.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let _flags = c.u32()?;
    let ribbons = c.u32()? as usize;
    if ribbons > 10_000 {
        return None;
    }
    let mut sub = poz2_art::RgmSubmesh {
        name: group.to_string(),
        group_name: "ribbons".to_string(),
        material_name,
        part_kind: poz2_art::MeshPartKind::Body,
        pivot: [0.0, 0.0, 0.0],
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        uvs1: Vec::new(),
        own_share: Vec::new(),
        indices: Vec::new(),
        joint_indices: Vec::new(),
        joint_weights: Vec::new(),
        bone_palette: Vec::new(),
    };
    for _ in 0..ribbons {
        let name = c.str()?;
        let _panel_material = c.str()?;
        let n = c.u32()? as usize;
        let ib = buf.get(c.pos..c.pos + n * 2)?;
        c.pos += n * 2;
        let positions = c.floats::<3>()?;
        let normals = c.floats::<3>()?;
        let _tangents = c.floats::<3>()?;
        let _binormals = c.floats::<3>()?;
        let uvs = c.floats::<2>()?;
        let uvs1 = c.floats::<2>()?;
        let _uv2 = c.floats::<3>()?;
        let _ = c.u32()?;
        // Cut planes (4 × f32 each) for ribbons that end at a
        // neighbouring panel's edge.
        let cuts = c.u32()? as usize;
        if cuts > 1_000 {
            return None;
        }
        c.pos += cuts * 16 + 48; // ...then the ribbon's 3×4 transform (its panel's pivot)
        let verts = positions.len();
        if normals.len() != verts || uvs.len() != verts || uvs1.len() != verts || !n.is_multiple_of(3) {
            return None;
        }
        // A ribbon of a damage state or a `-clone` duplicate is not part of the intact house.
        if verts == 0 || is_skipped_panel_name(&name) {
            continue;
        }
        let indices: Vec<u32> = ib
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as u32)
            .collect();
        if indices.iter().any(|&i| i as usize >= verts)
            || positions.iter().flatten().any(|v| !v.is_finite())
        {
            return None;
        }
        let base = sub.positions.len() as u32;
        sub.indices.extend(indices.iter().map(|i| i + base));
        sub.positions.extend(positions);
        sub.normals.extend(normals.iter().map(|n| {
            let n = Vec3::from_array(*n).normalize_or(Vec3::Y);
            [n.x, n.y, n.z]
        }));
        sub.uvs.extend(uvs);
        sub.uvs1.extend(uvs1);
    }
    // A group whose ribbons are all empty (a roofed shelter with no openings) is valid
    // and draws nothing.
    if c.pos > buf.len() {
        return None;
    }
    // Raw relic buffer: mirror it into engine model space like the panels.
    poz2_art::reflect_submesh_to_engine(&mut sub);
    Some(sub)
}

/// M75 (BUG-417): `(ribbon groups with geometry or unreadable, groups drawn, triangles
/// drawn)` of a building model.
#[cfg(test)]
pub(crate) fn ribbon_counts(rgm_bytes: &[u8]) -> (usize, usize, usize) {
    fn packed(chunks: &[PanelChunk<'_>]) -> usize {
        chunks
            .iter()
            .filter(|c| c.fold)
            .map(|c| {
                if !c.id.ends_with(b"RMG") {
                    return packed(&c.children);
                }
                c.children
                    .iter()
                    .filter(|d| !d.fold && &d.id == b"DATA")
                    .filter(|d| parse_ribbon_group(d.data, &c.name).is_none_or(|s| !s.indices.is_empty()))
                    .count()
            })
            .sum()
    }
    let (Some(tree), Ok(model)) = (parse_chunky_tree(rgm_bytes), RgmModel::parse(rgm_bytes)) else {
        return (0, 0, 0);
    };
    let subs = parse_building_ribbons(rgm_bytes, &model);
    (packed(&tree), subs.len(), subs.iter().map(|s| s.indices.len() / 3).sum())
}

fn panel_attr_size(fmt: u32) -> Option<usize> {
    match fmt {
        0 | 2 | 13 => Some(4),
        3 | 14 => Some(8),
        4 => Some(12),
        5 => Some(16),
        _ => None,
    }
}

/// One panel's `DATA`, split into its parts.
///
/// Layout: `u32 attr_count`, `attr_count × (usage, slot, fmt)`, `u32 vertex_count`,
/// `u32 stride`, vertices, `u32 0, u32 n, u32 3, u32 n`, `n × u16` indices, then `u32 len` +
/// material name. After it the panel lists its corners once more, for the engine that breaks
/// it apart, and last its properties (`substance`, `panelid`).
struct PanelData<'a> {
    /// `(usage, byte offset in a vertex, format)`.
    attrs: Vec<(u32, usize, u32)>,
    stride: usize,
    vertices: &'a [u8],
    indices: Vec<u32>,
    material: String,
    rest: &'a [u8],
}

impl<'a> PanelData<'a> {
    fn read(buf: &'a [u8]) -> Option<Self> {
        let mut pos = 0usize;
        let next = |pos: &mut usize| -> Option<u32> {
            let v = chunky_u32(buf, *pos)?;
            *pos += 4;
            Some(v)
        };
        let count = next(&mut pos)? as usize;
        if count == 0 || count > 32 {
            return None;
        }
        let mut attrs = Vec::with_capacity(count);
        let mut stride = 0usize;
        for _ in 0..count {
            let usage = next(&mut pos)?;
            let _slot = next(&mut pos)?;
            let fmt = next(&mut pos)?;
            attrs.push((usage, stride, fmt));
            stride += panel_attr_size(fmt)?;
        }
        let verts = next(&mut pos)? as usize;
        if next(&mut pos)? as usize != stride || verts == 0 || verts > 200_000 {
            return None;
        }
        let vertices = buf.get(pos..pos.checked_add(verts.checked_mul(stride)?)?)?;
        pos += vertices.len();
        let (tag, count, topo, dup) = (
            next(&mut pos)?,
            next(&mut pos)? as usize,
            next(&mut pos)?,
            next(&mut pos)? as usize,
        );
        if tag != 0 || topo != 3 || count != dup || count == 0 || count % 3 != 0 || count > 600_000 {
            return None;
        }
        let ib = buf.get(pos..pos + count * 2)?;
        pos += count * 2;
        let indices: Vec<u32> = ib
            .as_chunks::<2>().0.iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as u32)
            .collect();
        if indices.iter().any(|&i| i as usize >= verts) {
            return None;
        }
        let name_len = next(&mut pos)? as usize;
        let material = buf.get(pos..pos + name_len.min(256))?;
        if name_len == 0
            || name_len > 256
            || !material.iter().all(|b| b.is_ascii_graphic() || *b == b' ')
        {
            return None;
        }
        Some(Self {
            attrs,
            stride,
            vertices,
            indices,
            material: String::from_utf8_lossy(material).into_owned(),
            rest: &buf[pos + name_len..],
        })
    }

    /// Offset and format of the first attribute of `usage`.
    fn attr(&self, usage: u32) -> Option<(usize, u32)> {
        self.attrs.iter().find(|a| a.0 == usage).map(|a| (a.1, a.2))
    }

    /// Which slice of the building set's textures the panel wears: the third number of every
    /// corner in the last of the lists that follow the material's name. Those are `u32 n` +
    /// `n × u16` triangles, then `u32 n` + data for three lists of `f32x3` (position, normal
    /// and one more), one of `f32x2`, and the corners `(u, v, slice)`.
    fn slice(&self) -> Option<usize> {
        let mut at = 4 + 2 * chunky_u32(self.rest, 0)? as usize;
        for floats in [3, 3, 3, 2] {
            let n = chunky_u32(self.rest, at)? as usize;
            at = at.checked_add(4 + n.checked_mul(4 * floats)?)?;
        }
        if chunky_u32(self.rest, at)? == 0 {
            return None;
        }
        let slice = f32::from_bits(chunky_u32(self.rest, at + 12)?);
        (slice.fract() == 0.0 && (0.0..64.0).contains(&slice)).then_some(slice as usize)
    }

    /// The panel's geometry in engine model space.
    fn submesh(&self, name: &str) -> Option<poz2_art::RgmSubmesh> {
        let (p_off, p_fmt) = self.attr(0)?;
        let normal = self.attr(3);
        let f32_at = |v: &[u8], o: usize| f32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]]);
        let f16_at = |v: &[u8], o: usize| f16_bits_to_f32(u16::from_le_bytes([v[o], v[o + 1]]));
        let uv_at = |v: &[u8], at: Option<(usize, u32)>| match at {
            Some((o, 3)) => [f32_at(v, o), f32_at(v, o + 4)],
            Some((o, 13 | 14)) => [f16_at(v, o), f16_at(v, o + 2)],
            _ => [0.0, 0.0],
        };
        let verts = self.vertices.len() / self.stride;
        let mut positions = Vec::with_capacity(verts);
        let mut normals = Vec::with_capacity(verts);
        let mut uvs = Vec::with_capacity(verts);
        let mut uvs1 = Vec::with_capacity(verts);
        for v in self.vertices.chunks_exact(self.stride) {
            let p = match p_fmt {
                4 | 5 => [f32_at(v, p_off), f32_at(v, p_off + 4), f32_at(v, p_off + 8)],
                14 => [f16_at(v, p_off), f16_at(v, p_off + 2), f16_at(v, p_off + 4)],
                _ => return None,
            };
            if !p.iter().all(|c| c.is_finite()) {
                return None;
            }
            positions.push(p);
            let n = match normal {
                Some((o, 4)) => Vec3::new(f32_at(v, o), f32_at(v, o + 4), f32_at(v, o + 8)),
                Some((o, 2)) => Vec3::new(
                    v[o + 2] as f32 / 127.5 - 1.0,
                    v[o + 1] as f32 / 127.5 - 1.0,
                    v[o] as f32 / 127.5 - 1.0,
                ),
                _ => Vec3::Y,
            };
            let n = n.normalize_or(Vec3::Y);
            normals.push([n.x, n.y, n.z]);
            uvs.push(uv_at(v, self.attr(8)));
            uvs1.push(uv_at(v, self.attr(9)));
        }
        let mut sub = poz2_art::RgmSubmesh {
            name: name.to_string(),
            group_name: "panels".to_string(),
            material_name: self.material.clone(),
            part_kind: poz2_art::MeshPartKind::Body,
            pivot: [0.0, 0.0, 0.0],
            positions,
            normals,
            uvs,
            uvs1,
            own_share: Vec::new(),
            indices: self.indices.clone(),
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        };
        // Raw relic buffer: mirror it into engine model space like `RgmModel::parse`.
        poz2_art::reflect_submesh_to_engine(&mut sub);
        Some(sub)
    }
}

/// Vertex usage that holds a retail leaf card's corner offset (`f32x2`, metres).
const SCATTER_OFFSET_USAGE: u32 = 10;
/// Offsets shorter than this are ordinary geometry, not a card corner.
const SCATTER_MIN_OFFSET_M: f32 = 1e-3;

/// One `MRGM` `DATA v8` buffer whose vertices carry leaf-card corner offsets.
struct ScatterData {
    /// Strip name and its triangle-list indices.
    strips: Vec<(String, Vec<u32>)>,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    /// Usage-10 corner offset per vertex (`[0, 0]` on ordinary geometry).
    offsets: Vec<[f32; 2]>,
    material_name: String,
}

/// Strips that only draw once a hedge or bush is flattened. `dam_0N` / `dmgNN`
/// leaf layers are the standing foliage: `wild_hedge_02` has no `healthy` strip at all.
fn is_flattened_scatter_strip(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with("-clone")
        || ["wreck", "destroyed", "crush", "rubble", "debris"]
            .iter()
            .any(|w| l.contains(w))
}

/// Parse a `DATA v8` mesh buffer that has a usage-10 corner offset. `None` for every
/// other mesh, so ordinary props keep the parse `RgmModel` gave them.
fn parse_scatter_data(buf: &[u8]) -> Option<ScatterData> {
    let mut pos = 1usize; // leading flag byte
    let next = |pos: &mut usize| -> Option<u32> {
        let v = chunky_u32(buf, *pos)?;
        *pos += 4;
        Some(v)
    };
    let strip_count = next(&mut pos)? as usize;
    if strip_count == 0 || strip_count > 1024 {
        return None;
    }
    let mut strips = Vec::with_capacity(strip_count);
    for _ in 0..strip_count {
        let count = next(&mut pos)? as usize;
        let ib = buf.get(pos..pos.checked_add(count.checked_mul(2)?)?)?;
        pos += ib.len();
        let indices: Vec<u32> = ib
            .as_chunks::<2>().0.iter()
            .map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])))
            .collect();
        pos += 12; // strip bounding centre
        let has_name = *buf.get(pos)?;
        pos += 1;
        let mut name = String::new();
        if has_name != 0 {
            let len = next(&mut pos)? as usize;
            name = String::from_utf8_lossy(buf.get(pos..pos.checked_add(len)?)?)
                .trim_end_matches('\0')
                .to_string();
            pos += len;
        }
        strips.push((name, indices));
    }
    let attrs = next(&mut pos)? as usize;
    if attrs == 0 || attrs > 32 {
        return None;
    }
    let (mut p_at, mut n_at, mut uv_at, mut off_at) = (None, None, None, None);
    let mut stride = 0usize;
    for _ in 0..attrs {
        let usage = next(&mut pos)?;
        let _slot = next(&mut pos)?;
        let fmt = next(&mut pos)?;
        let size = panel_attr_size(fmt)?;
        match usage {
            0 if p_at.is_none() => p_at = Some((stride, fmt)),
            3 if n_at.is_none() => n_at = Some((stride, fmt)),
            8 if uv_at.is_none() => uv_at = Some((stride, fmt)),
            SCATTER_OFFSET_USAGE if off_at.is_none() => off_at = Some((stride, fmt)),
            _ => {}
        }
        stride += size;
    }
    let (off_off, off_fmt) = off_at?;
    let (p_off, p_fmt) = p_at?;
    let verts = next(&mut pos)? as usize;
    if next(&mut pos)? as usize != stride || verts == 0 || verts > 200_000 {
        return None;
    }
    let vb = buf.get(pos..pos.checked_add(verts.checked_mul(stride)?)?)?;
    pos += vb.len();
    if strips
        .iter()
        .any(|(_, idx)| idx.len() % 3 != 0 || idx.iter().any(|&i| i as usize >= verts))
    {
        return None;
    }
    let _tag = next(&mut pos)?;
    let name_len = next(&mut pos)? as usize;
    let material = buf.get(pos..pos.checked_add(name_len)?)?;
    if name_len == 0
        || name_len > 256
        || !material.iter().all(|b| b.is_ascii_graphic() || *b == b' ')
    {
        return None;
    }

    let f32_at = |v: &[u8], o: usize| f32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]]);
    let f16_at = |v: &[u8], o: usize| f16_bits_to_f32(u16::from_le_bytes([v[o], v[o + 1]]));
    let mut data = ScatterData {
        strips,
        positions: Vec::with_capacity(verts),
        normals: Vec::with_capacity(verts),
        uvs: Vec::with_capacity(verts),
        offsets: Vec::with_capacity(verts),
        material_name: String::from_utf8_lossy(material).into_owned(),
    };
    for v in vb.chunks_exact(stride) {
        let p = match p_fmt {
            4 | 5 => [f32_at(v, p_off), f32_at(v, p_off + 4), f32_at(v, p_off + 8)],
            14 => [f16_at(v, p_off), f16_at(v, p_off + 2), f16_at(v, p_off + 4)],
            _ => return None,
        };
        let o = match off_fmt {
            3 => [f32_at(v, off_off), f32_at(v, off_off + 4)],
            13 | 14 => [f16_at(v, off_off), f16_at(v, off_off + 2)],
            _ => return None,
        };
        if !p.iter().chain(o.iter()).all(|c| c.is_finite()) {
            return None;
        }
        let n = match n_at {
            Some((o, 4)) => Vec3::new(f32_at(v, o), f32_at(v, o + 4), f32_at(v, o + 8)),
            // D3DCOLOR BGRA, as `RgmModel::parse` reads it.
            Some((o, 2)) => Vec3::new(
                v[o + 2] as f32 / 127.5 - 1.0,
                v[o + 1] as f32 / 127.5 - 1.0,
                v[o] as f32 / 127.5 - 1.0,
            ),
            _ => Vec3::Y,
        }
        .normalize_or(Vec3::Y);
        let uv = match uv_at {
            // D3DCOLOR BGRA packed UV (R = U, G = V), as `RgmModel::parse` reads it.
            Some((o, 2)) => [v[o + 2] as f32 / 255.0, v[o + 1] as f32 / 255.0],
            Some((o, 3)) => [f32_at(v, o), f32_at(v, o + 4)],
            Some((o, 13 | 14)) => [f16_at(v, o), f16_at(v, o + 2)],
            _ => [0.0, 0.0],
        };
        data.positions.push(p);
        data.normals.push([n.x, n.y, n.z]);
        data.uvs.push(uv);
        data.offsets.push(o);
    }
    if !data
        .offsets
        .iter()
        .any(|o| o[0].abs().max(o[1].abs()) > SCATTER_MIN_OFFSET_M)
    {
        return None;
    }
    // Raw relic buffer: mirror positions and normals into engine model space and rewind
    // the strips, exactly as `RgmModel::parse` does, so the parsed submeshes it replaces
    // still match vertex for vertex. Card corners mirror in `build_scatter_submesh`.
    for p in &mut data.positions {
        *p = poz2_art::relic_vec3_to_engine(*p);
    }
    for n in &mut data.normals {
        *n = poz2_art::relic_vec3_to_engine(*n);
    }
    for (_, strip) in &mut data.strips {
        poz2_art::relic_indices_to_engine(strip);
    }
    Some(data)
}

/// Deterministic yaw for one card, from its centre, so neighbouring cards do not
/// all cross on the same two axes.
fn scatter_card_yaw(center: Vec3) -> f32 {
    let h = center.x.to_bits().wrapping_mul(0x9E37_79B1)
        ^ center.y.to_bits().rotate_left(11).wrapping_mul(0x85EB_CA6B)
        ^ center.z.to_bits().rotate_left(22).wrapping_mul(0xC2B2_AE35);
    let h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    (h ^ (h >> 12)) as f32 / u32::MAX as f32 * std::f32::consts::PI
}

/// Turn the standing strips of one scatter buffer into real geometry.
///
/// Retail draws each card as a camera-facing billboard: the vertex shader moves every
/// corner from the shared centre by its usage-10 offset (x right, y down the texture).
/// A static mesh cannot follow the camera, so each card becomes three crossed quads of
/// the authored size: two upright planes at right angles (yawed per card) and one level
/// plane that fills the hedge top under the RTS camera. Strips without offsets (roots,
/// branch cores sharing the buffer) are copied unchanged.
fn build_scatter_submesh(data: &ScatterData, name: &str) -> Option<poz2_art::RgmSubmesh> {
    let kept: Vec<&(String, Vec<u32>)> = data
        .strips
        .iter()
        .filter(|(n, _)| !is_flattened_scatter_strip(n))
        .collect();
    let min_lod = kept
        .iter()
        .map(|(n, _)| poz2_art::strip_lod_level(n))
        .min()?;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for (strip_name, strip) in kept {
        if poz2_art::strip_lod_level(strip_name) != min_lod || strip.is_empty() {
            continue;
        }
        let mut unique: Vec<u32> = strip.clone();
        unique.sort_unstable();
        unique.dedup();
        let is_card = unique.iter().all(|&i| {
            let o = data.offsets[i as usize];
            o[0].abs().max(o[1].abs()) > SCATTER_MIN_OFFSET_M
        });
        if !is_card {
            let base = positions.len() as u32;
            for &i in &unique {
                positions.push(data.positions[i as usize]);
                normals.push(data.normals[i as usize]);
                uvs.push(data.uvs[i as usize]);
            }
            indices.extend(
                strip
                    .iter()
                    .map(|i| base + unique.binary_search(i).unwrap_or_default() as u32),
            );
            continue;
        }
        let center = unique
            .iter()
            .map(|&i| Vec3::from_array(data.positions[i as usize]))
            .sum::<Vec3>()
            / unique.len() as f32;
        let (sin, cos) = scatter_card_yaw(center).sin_cos();
        let right = Vec3::new(cos, 0.0, sin);
        let across = Vec3::new(-sin, 0.0, cos);
        // (horizontal axis, axis for +offset.y, plane normal). Texture V grows with
        // offset.y, so on the upright planes +y points down to keep the leaves upright.
        let planes = [
            (right, Vec3::NEG_Y, across),
            (across, Vec3::NEG_Y, right),
            (right, across, Vec3::Y),
        ];
        for (ax, ay, normal) in planes {
            let base = positions.len() as u32;
            for &i in &unique {
                let o = data.offsets[i as usize];
                // The strips were rewound for the mirrored model; mirroring the corner's
                // horizontal offset too keeps each card facing its plane normal.
                let p = center - ax * o[0] + ay * o[1];
                positions.push(p.to_array());
                normals.push(normal.to_array());
                uvs.push(data.uvs[i as usize]);
            }
            indices.extend(
                strip
                    .iter()
                    .map(|i| base + unique.binary_search(i).unwrap_or_default() as u32),
            );
        }
    }
    if indices.is_empty() {
        return None;
    }
    Some(poz2_art::RgmSubmesh {
        name: name.to_string(),
        group_name: "scatter_cards".to_string(),
        material_name: data.material_name.clone(),
        part_kind: poz2_art::MeshPartKind::Body,
        pivot: [0.0, 0.0, 0.0],
        positions,
        normals,
        uvs,
        uvs1: Vec::new(),
        own_share: Vec::new(),
        indices,
        joint_indices: Vec::new(),
        joint_weights: Vec::new(),
        bone_palette: Vec::new(),
    })
}

/// Give hedge and bush leaf cards their authored size.
///
/// Every retail hedgerow and bush leaf material (`wild_hedge_01..04` `foliage`/`Leaves`,
/// `bush_row_*`, `bush_l_*`, `scrub_*`) is a set of scatter cards: the four corners of a
/// card share one position and carry their 0.5-1.4 m corner offset in vertex usage 10,
/// which `RgmModel::parse` does not read. Parsed literally every card is a point, so only
/// the bare branch core drew and Normandy hedgerows looked thin and see-through.
///
/// Each `MRGM` whose buffer carries offsets has its parsed submeshes replaced by the
/// expanded cards. A buffer the parse dropped (wreck material, higher LOD) stays dropped.
/// Returns the number of cards expanded.
fn expand_scatter_leaf_cards(rgm_bytes: &[u8], model: &mut RgmModel) -> usize {
    let Some(tree) = parse_chunky_tree(rgm_bytes) else {
        return 0;
    };
    /// MRGM name, parsed vertex positions, expanded submesh, card count.
    type Found = (String, Vec<[f32; 3]>, poz2_art::RgmSubmesh, usize);
    let mut found: Vec<Found> = Vec::new();
    fn walk(chunks: &[PanelChunk<'_>], found: &mut Vec<Found>) {
        for c in chunks.iter().filter(|c| c.fold) {
            if &c.id == b"MRGM" {
                for d in c
                    .children
                    .iter()
                    .filter(|d| !d.fold && &d.id == b"DATA" && d.version == 8)
                {
                    let Some(data) = parse_scatter_data(d.data) else {
                        continue;
                    };
                    let cards = data
                        .strips
                        .iter()
                        .filter(|(n, idx)| {
                            !is_flattened_scatter_strip(n)
                                && idx.iter().all(|&i| {
                                    let o = data.offsets[i as usize];
                                    o[0].abs().max(o[1].abs()) > SCATTER_MIN_OFFSET_M
                                })
                        })
                        .count();
                    if let Some(sub) = build_scatter_submesh(&data, &c.name) {
                        found.push((c.name.clone(), data.positions, sub, cards));
                    }
                }
                continue;
            }
            walk(&c.children, found);
        }
    }
    walk(&tree, &mut found);
    let mut expanded = 0;
    for (name, src_positions, sub, cards) in found {
        // `RgmModel::parse` keeps the whole vertex buffer on each submesh it cuts from
        // one `DATA`, so the buffer identifies exactly the submeshes this one replaces.
        let same = |s: &poz2_art::RgmSubmesh| {
            s.name == name
                && s.material_name.eq_ignore_ascii_case(&sub.material_name)
                && s.positions == src_positions
        };
        if !model.submeshes.iter().any(same) {
            continue;
        }
        model.submeshes.retain(|s| !same(s));
        model.submeshes.push(sub);
        expanded += cards;
    }
    expanded
}

#[cfg(test)]
pub(crate) mod prop_shots;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_clutter_skips_the_shadow_pass_and_tall_props_keep_it() {
        let one = Vec3::ONE;
        let low = (Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 0.6, 0.5));
        let tall = (Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 9.0, 2.0));
        for name in [
            "weeds_01",
            "rubble_small_02",
            "grass_tuft",
            "crater_03",
            "hedge_low_01",
        ] {
            assert!(!prop_casts_shadow(name, low.0, low.1, one, PROP_SHADOW_MIN_HEIGHT_M), "{name}");
        }
        assert!(prop_casts_shadow("pine_tree_large", tall.0, tall.1, one, PROP_SHADOW_MIN_HEIGHT_M));
        // Buildings and walls keep their shadow at any height.
        assert!(prop_casts_shadow("stone_wall_low", low.0, low.1, one, PROP_SHADOW_MIN_HEIGHT_M));
        assert!(prop_casts_shadow("farm_house_01", low.0, low.1, one, PROP_SHADOW_MIN_HEIGHT_M));
        // Scale counts: a bush scaled to 3x is a tall shrub.
        assert!(prop_casts_shadow("bush_01", low.0, low.1, Vec3::splat(3.0), PROP_SHADOW_MIN_HEIGHT_M));
        // M82: reed beds, long grass, ferns and wheat cast none however tall they
        // stand; trees, hedges and bushes of the same height still do.
        let head_high = (Vec3::new(-1.5, 0.0, -1.5), Vec3::new(1.5, 2.4, 1.5));
        for name in ["long_reeds_02", "tall_grass_clump", "fern_s_01_summer", "wheat_field_01", "weeds_tall", "cattails_01"] {
            assert!(!prop_casts_shadow(name, head_high.0, head_high.1, one, PROP_SHADOW_MIN_HEIGHT_M), "{name}");
            assert!(!prop_casts_shadow(name, low.0, low.1, Vec3::splat(4.0), PROP_SHADOW_MIN_HEIGHT_M), "{name} scaled up");
        }
        for name in ["bush_row_01", "hedge_tall_02", "birch_tree_03", "telegraph_pole", "haystack_01"] {
            assert!(prop_casts_shadow(name, head_high.0, head_high.1, one, PROP_SHADOW_MIN_HEIGHT_M), "{name}");
        }
    }

    #[test]
    fn drop_top_mips_keeps_the_filtered_chain_under_the_cap() {
        let (w, h) = (64u32, 32u32);
        let data: Vec<u8> = (0..w * h * 4).map(|i| (i % 251) as u8).collect();
        let mut img = prop_linear_image(w, h, data, MipMode::Linear);
        let full = img.clone();
        let freed = drop_top_mips(&mut img, 16);
        assert_eq!((img.width(), img.height()), (16, 8));
        assert_eq!(
            img.texture_descriptor.mip_level_count,
            full.texture_descriptor.mip_level_count - 2
        );
        assert_eq!(freed, (64 * 32 + 32 * 16) * 4);
        assert_eq!(pixels(&img), &pixels(&full)[freed..]);
        // Already under the cap: untouched.
        let mut small = full.clone();
        assert_eq!(drop_top_mips(&mut small, 64), 0);
        assert_eq!(pixels(&small).len(), pixels(&full).len());
        // Two-channel normals use 2 bytes per texel.
        let mut nrm = normal_image_rg8(w, h, vec![128; (w * h * 4) as usize]);
        let total = pixels(&nrm).len();
        let freed = drop_top_mips(&mut nrm, 32);
        assert_eq!(freed, 64 * 32 * 2);
        assert_eq!(pixels(&nrm).len(), total - freed);
    }

    #[test]
    fn foliage_names_skip_buildings_and_props_that_contain_plant_words() {
        for name in [
            "environment/art_nature/scrub/scrub_bush_m_01",
            "environment/art_nature/plants/fern_s_01_summer",
            "environment/art_nature/swampgrass_m_01",
            "environment/art_nature/trees_s/pine_s_russia_01_summer",
            "environment/art_nature/hedge_branches_01",
        ] {
            assert!(is_foliage_name(name), "{name} should be foliage");
        }
        for name in [
            "environment/art_ambient/buildings/normandy_urban/buildings/plaster04_2x3_fire_01",
            "environment/art_ambient/objects/yards_parks/firewood_01",
            "environment/art_ambient/objects/railroads/track_branch_01",
            "environment/art_ambient/objects/defenses/trenches/branch_trench_wall",
            "environment/art_ambient/objects/industrial/metal/power_plant_transistors",
            "environment/art_ambient/objects/steps/8x2_3_steps_grassy_walkable",
            "environment/art_ambient/objects/xp1_test_objects/street_sign_01",
            "environment/art_ambient/objects/vehicles/wrecked_vehicles/wrecked_british_sherman_firefly",
        ] {
            assert!(!is_foliage_name(name), "{name} should not be foliage");
        }
    }

    #[test]
    fn pine_shared_texture_candidates_walk_to_the_species_folder() {
        let candidates = shared_texture_candidates(
            r"art\environment\nature\trees_s\pine_russia_spring_01\pine_russia_spring_01_dif",
        );
        assert!(candidates.iter().any(|p| {
            p == "art/environment/nature/trees_s/shared_textures/pine_russia_spring_01_dif.rgt"
        }));
        assert!(candidates.iter().any(|p| {
            p == "data/art/environment/nature/shared_textures/pine_russia_spring_01_dif.rgt"
        }));
        assert!(candidates.iter().any(|p| {
            p == "art/environment/nature/trees_s/pine_russia_spring_01/shared_textures/pine_russia_spring_01_dif.rgt"
        }));
    }

    #[test]
    fn dxt5nm_flat_normal_encodes_bevy_blue() {
        let mut px = [0u8, 128, 0, 128];
        swizzle_dxt5nm_inplace(&mut px);
        assert_eq!(px, [128, 128, 255, 255]);
    }

    #[test]
    fn dxt5nm_detector_rejects_a_standard_rgb_normal() {
        let mut dxt = Vec::new();
        let mut rgb = Vec::new();
        for i in 0..64u8 {
            dxt.extend_from_slice(&[0, 80 + (i % 40), 0, 160 + (i % 40)]);
            rgb.extend_from_slice(&[128, 100 + (i % 20), 240, 255]);
        }
        assert!(normal_is_dxt5nm(&dxt));
        assert!(!normal_is_dxt5nm(&rgb));
    }

    #[test]
    fn shared_atlas_does_not_mask_bark_or_brick() {
        assert!(wants_alpha_cutout(
            "cards",
            "pine_russia_spring_01_dif",
            true,
            true
        ));
        assert!(!wants_alpha_cutout(
            "axis_structures24",
            "pine_russia_spring_01_dif",
            true,
            true
        ));
        assert!(!wants_alpha_cutout("bark", "oak_01_dif", true, true));
        assert!(!wants_alpha_cutout("brick_wall", "brick_dif", false, false));
        assert!(wants_alpha_cutout(
            "material #242",
            "tex_long_reeds_dif",
            false,
            false
        ));
        assert!(wants_alpha_cutout("window", "glass_dif", true, false));
    }

    #[test]
    fn bc1_punch_counts_as_cutout_and_opaque_blocks_do_not() {
        let punch = [0u8, 0, 1, 0, 0xff, 0xff, 0xff, 0xff].repeat(4);
        let punched = RgtTexture {
            width: 8,
            height: 8,
            format: RgtPixelFormat::Bc1,
            data: punch,
        };
        assert!(texture_has_cutout_alpha(&punched));
        let solid = RgtTexture {
            width: 4,
            height: 4,
            format: RgtPixelFormat::Bc1,
            data: vec![0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        };
        assert!(!texture_has_cutout_alpha(&solid));
    }

    #[test]
    fn forests_outrank_rubble_and_ambush_is_not_a_bush() {
        assert_eq!(placement_tier("buildings/brick01_2x2"), 0);
        assert_eq!(
            placement_tier("environment/art_nature/trees_s/pine_russia_spring_01"),
            1
        );
        assert_eq!(
            placement_tier("environment/art_nature/hedgerow/wild_hedge_01"),
            1
        );
        assert_eq!(placement_tier("environment/farmfence_01"), 2);
        assert_eq!(placement_tier("environment/brick_rubble_pile"), 3);
        assert_ne!(placement_tier("abilities/ambush_marker"), 1);
    }

    #[test]
    fn langres_pine_and_normal_textures_resolve() {
        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            eprintln!("skip langres texture test: CoH2 install missing");
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let pre = PreloadedMapProps::load_for_map(&vfs, &map.placed_entities);
        let pine_dif = pre
            .textures
            .keys()
            .filter(|k| k.contains("pine") && k.contains("_dif"))
            .count();
        let pine_nrm = pre
            .textures
            .keys()
            .filter(|k| k.contains("pine") && k.contains("_nrm"))
            .count();
        let pine_shared = pre
            .textures
            .keys()
            .filter(|k| k.contains("shared_textures") && k.contains("pine"))
            .count();
        let all_nrm = pre.textures.keys().filter(|k| k.contains("_nrm")).count();
        let pine_models = pre
            .models
            .keys()
            .filter(|k| k.to_ascii_lowercase().contains("pine"))
            .count();
        let canopy_placed = map
            .placed_entities
            .iter()
            .filter(|p| placement_tier(&p.ebp_name) == 1)
            .count();
        let canopy_loaded = map
            .placed_entities
            .iter()
            .filter(|p| placement_tier(&p.ebp_name) == 1 && pre.models.contains_key(&p.ebp_name))
            .count();
        let mut shared_fallback_refs = 0usize;
        let mut seen_refs = HashSet::new();
        for model in pre.models.values() {
            for mat in model.materials.values() {
                for tex_ref in mat.diffuse_tex.iter().chain(mat.normal_tex.iter()) {
                    if !seen_refs.insert(tex_ref.to_ascii_lowercase()) {
                        continue;
                    }
                    if BlueprintArtIndex::resolve_rgt_path(&vfs, tex_ref).is_none()
                        && resolve_prop_rgt(&vfs, tex_ref).is_some()
                    {
                        shared_fallback_refs += 1;
                    }
                }
            }
        }
        eprintln!(
            "langres models={} textures={} pine_dif={pine_dif} pine_nrm={pine_nrm} pine_shared={pine_shared} all_nrm={all_nrm} pine_models={pine_models} canopy_placed={canopy_placed} canopy_loaded={canopy_loaded} shared_fallback_refs={shared_fallback_refs}",
            pre.models.len(),
            pre.textures.len()
        );
        let stem_dif =
            r"art\environment\nature\trees_s\pine_russia_spring_01\pine_russia_spring_01_dif";
        let stem_nrm =
            r"art\environment\nature\trees_s\pine_russia_spring_01\pine_russia_spring_01_nrm";
        assert!(
            BlueprintArtIndex::resolve_rgt_path(&vfs, stem_dif).is_none(),
            "the stem pine diffuse path is not a real file"
        );
        let stem_hit = resolve_prop_rgt(&vfs, stem_dif).expect("shared_textures pine diffuse");
        assert!(stem_hit.contains("shared_textures/pine_russia_spring_01_dif"));
        let stem_nrm_hit = resolve_prop_rgt(&vfs, stem_nrm).expect("shared_textures pine normal");
        assert!(stem_nrm_hit.contains("shared_textures/pine_russia_spring_01_nrm"));
        assert!(pine_dif > 0, "pine diffuse textures should resolve");
        assert!(pine_nrm > 0, "pine normal textures should resolve");
        assert!(pine_shared > 0, "pine files live under shared_textures");
        assert!(all_nrm > 0, "prop normals should load beside diffuse");
        // Every Langres foliage model with a punched BC1 atlas (including oak `bark`,
        // hedge `base`/`default`, birch misspelled `foilage`, and scrub bushes) must
        // resolve as cutout so zero opaque black leaf cards remain.
        let mut foliage_punched = 0usize;
        for (ebp, model) in &pre.models {
            let ebp_lc = ebp.to_ascii_lowercase();
            if !is_foliage_name(&ebp_lc) {
                continue;
            }
            for mat in model.materials.values() {
                if let Some(dpath) = mat
                    .diffuse_tex
                    .as_deref()
                    .and_then(|r| resolve_prop_rgt(&vfs, r))
                    && let Some(tex) = pre.textures.get(&dpath)
                    && texture_has_cutout_alpha(tex)
                {
                    foliage_punched += 1;
                    assert!(
                        image_from_cutout_rgba(tex).is_some(),
                        "cutout foliage texture {dpath} must decode to RGBA8"
                    );
                }
            }
        }
        assert!(
            foliage_punched >= 20,
            "expected punched foliage textures on langres, got {foliage_punched}"
        );
        let mut leaf_cards = 0usize;
        let mut solid_wood = 0usize;
        let mut saw_low_tree = false;
        let mut saw_scrub = false;
        let mut saw_hedge = false;
        let mut saw_bush = false;
        for (ebp, model) in &pre.models {
            let ebp_lc = ebp.to_ascii_lowercase();
            if !is_foliage_name(&ebp_lc) {
                continue;
            }
            // Langres loads `oak_young`, `birch_s`, and `grove_simple` as the
            // short trees. `generic_05` is the retail low-tree mesh, included
            // when a map places it.
            if ebp_lc.contains("generic_0")
                || ebp_lc.contains("oak_young")
                || ebp_lc.contains("birch")
                || ebp_lc.contains("grove_simple")
                || ebp_lc.contains("poplar")
            {
                saw_low_tree = true;
            }
            if ebp_lc.contains("scrub") {
                saw_scrub = true;
            }
            if ebp_lc.contains("hedge") {
                saw_hedge = true;
            }
            if ebp_lc.contains("bush") {
                saw_bush = true;
            }
            let leaf_atlases = leaf_atlas_files(&ebp_lc, model);
            for (key, mat) in &model.materials {
                let tex = mat.diffuse_tex.as_deref().unwrap_or("");
                let is_fol_shader = material_is_foliage_shader(&ebp_lc, key);
                let shares = shares_leaf_atlas(key, tex, is_fol_shader, &leaf_atlases);
                let punched = mat
                    .diffuse_tex
                    .as_deref()
                    .and_then(|refer| resolve_prop_rgt(&vfs, refer))
                    .and_then(|path| pre.textures.get(&path))
                    .map(texture_has_cutout_alpha)
                    .unwrap_or(false);
                let cutout = prop_material_cutout_with_shader(
                    true,
                    is_fol_shader,
                    key,
                    tex,
                    punched,
                    shares,
                );
                if material_is_solid_surface(key, tex) || shares {
                    assert!(
                        !cutout,
                        "wood is not a leaf card on {ebp} material {key} ({tex})"
                    );
                    let alpha =
                        foliage_material_alpha(true, is_fol_shader, key, tex, punched, shares);
                    assert_eq!(
                        alpha == PropAlpha::AlphaTestedWood,
                        punched,
                        "wood on a punched atlas is alpha-tested on {ebp} material {key} ({tex})"
                    );
                    solid_wood += 1;
                } else if is_fol_shader
                    || punched
                    || material_is_explicit_foliage(key, tex)
                    || generic_leaf_card(key)
                {
                    assert!(cutout, "leaves cut out on {ebp} material {key} ({tex})");
                    leaf_cards += 1;
                }
            }
        }
        assert!(
            saw_low_tree && saw_scrub && saw_hedge && saw_bush,
            "langres low trees, scrub, hedges and bushes should load (low_tree={saw_low_tree} scrub={saw_scrub} hedge={saw_hedge} bush={saw_bush})"
        );
        assert!(
            leaf_cards >= 4,
            "expected Langres leaf cards, got {leaf_cards}"
        );
        assert!(
            solid_wood >= 1,
            "expected a low-tree trunk or hedge base to stay opaque, got {solid_wood}"
        );
        if let Some((_, tex)) = pre
            .textures
            .iter()
            .find(|(k, _)| k.contains("pine_russia_spring_01_dif"))
        {
            assert_eq!(tex.width, 1024, "pine diffuse mip 0 is 1024");
            assert_eq!(tex.format, RgtPixelFormat::Bc1);
        }
        if let Some((_, tex)) = pre
            .textures
            .iter()
            .find(|(k, _)| k.contains("pine_russia_spring_01_nrm"))
        {
            assert_eq!(tex.width, 1024, "pine normal mip 0 is 1024");
            assert_eq!(tex.format, RgtPixelFormat::Bc3);
            let rgba = tex.decode_rgba8();
            assert!(normal_is_dxt5nm(&rgba), "pine _nrm is DXT5nm");
        }
    }

    /// Leaf atlases upload at their native size (1024² mip 0 here, never halved), with
    /// a complete coverage-preserving chain, 16x anisotropy and a crisp 0.5 mask cut.
    #[test]
    fn leaf_atlases_keep_native_mip0_full_chain_and_aniso_16() {
        assert_eq!(CUTOUT_ALPHA_CUTOFF, 0.5);
        let n = 1024u32;
        let mut data = vec![0u8; (n * n * 4) as usize];
        for y in 0..n {
            for x in 0..n {
                let i = ((y * n + x) * 4) as usize;
                if (x / 8 + y / 8) % 3 != 0 {
                    data[i..i + 4].copy_from_slice(&[50, 130, 35, 255]);
                }
            }
        }
        let rgt = RgtTexture {
            width: n,
            height: n,
            format: RgtPixelFormat::Rgba8,
            data,
        };
        let img = image_from_cutout_rgba(&rgt).expect("leaf atlas");
        assert_eq!(img.texture_descriptor.size.width, 1024, "native mip 0");
        assert_eq!(img.texture_descriptor.size.height, 1024, "native mip 0");
        assert_eq!(img.texture_descriptor.mip_level_count, 11, "1024 -> 1");
        let ImageSampler::Descriptor(desc) = &img.sampler else {
            panic!("explicit sampler");
        };
        assert_eq!(desc.anisotropy_clamp, 16);
        assert!(matches!(desc.mag_filter, ImageFilterMode::Linear));
        assert!(matches!(desc.mipmap_filter, ImageFilterMode::Linear));
        // Mip 0 is the source texels (plus RGB bleed into cut-out texels only).
        assert_eq!(&pixels(&img)[8 * 4..8 * 4 + 4], &[50, 130, 35, 255]);
    }

    /// Leaf cards get warm-to-cool tonal depth: the base of a bush is darker and
    /// cooler than its crown, every tone stays a gentle multiplier, and it is
    /// deterministic (the same bush looks the same every load).
    #[test]
    fn leaf_card_tone_is_darker_and_cooler_at_the_base() {
        let (lo, hi) = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 1.6, 1.0));
        let mut base_sum = [0.0f32; 3];
        let mut crown_sum = [0.0f32; 3];
        let samples = 64;
        for k in 0..samples {
            let a = k as f32 * 0.37;
            let (x, z) = (a.cos() * 0.8, a.sin() * 0.8);
            let b = leaf_card_tone([x, 0.05, z], lo, hi);
            let c = leaf_card_tone([x, 1.55, z], lo, hi);
            for ch in 0..3 {
                base_sum[ch] += b[ch];
                crown_sum[ch] += c[ch];
                assert!((0.6..=1.05).contains(&b[ch]) && (0.6..=1.05).contains(&c[ch]));
            }
            assert_eq!(b[3], 1.0);
            assert_eq!(b, leaf_card_tone([x, 0.05, z], lo, hi), "deterministic");
        }
        let lum = |c: [f32; 3]| (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / samples as f32;
        assert!(
            lum(crown_sum) > lum(base_sum) * 1.15,
            "crown {:.3} vs base {:.3}",
            lum(crown_sum),
            lum(base_sum)
        );
        // Warmth: red over blue rises from base to crown.
        let warm = |c: [f32; 3]| c[0] / c[2];
        assert!(warm(crown_sum) > warm(base_sum) + 0.03);
        // Degenerate input falls back to no tint.
        assert_eq!(leaf_card_tone([f32::NAN, 0.0, 0.0], lo, hi), [1.0; 4]);
    }

    /// Leaf normals keep the hemispherical lift, lean differently from clump to clump,
    /// and vary smoothly inside a clump (no per-vertex sparkle).
    #[test]
    fn leaf_card_normals_lean_per_clump_and_stay_smooth() {
        let up = [0.0, 0.0, 1.0];
        let mut xs = Vec::new();
        for k in 0..40 {
            let p = [k as f32 * 0.9, 0.7, (k as f32 * 0.53).sin() * 2.0];
            let n = leaf_card_normal(up, p);
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-4, "unit normal");
            assert!(n[1] > 0.6, "still faces the sky: {n:?}");
            assert_eq!(n, leaf_card_normal(up, p), "deterministic");
            // A neighbour 2 cm away leans almost the same way.
            let q = leaf_card_normal(up, [p[0] + 0.02, p[1], p[2]]);
            assert!((n[0] - q[0]).abs() < 0.02 && (n[2] - q[2]).abs() < 0.02);
            xs.push(n[0]);
        }
        let mean = xs.iter().sum::<f32>() / xs.len() as f32;
        let spread = (xs.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / xs.len() as f32).sqrt();
        assert!(
            spread > 0.04,
            "clumps lean differently (spread {spread:.3})"
        );
        // The lean is bounded: never more than about 25 degrees off the untilted blend.
        let flat = Vec3::new(0.0, 0.55, 0.45).normalize();
        for k in 0..40 {
            let n = Vec3::from_array(leaf_card_normal(up, [k as f32 * 0.31, 0.2, 0.0]));
            assert!(n.dot(flat) > 0.88, "tilt bounded");
        }
    }
}

#[cfg(test)]
mod building_panel_tests {
    use super::*;

    #[test]
    fn langres_cottage_walls_load_from_destructible_panels() {
        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            eprintln!("skip cottage panel test: CoH2 install missing");
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let index = BlueprintArtIndex::build(&vfs);
        let path = index
            .resolve_rgm_path(&vfs, "plank_wooden_2x3x1_cottage_01")
            .expect("cottage rgm");
        let bytes = vfs.read(&path).expect("read cottage");
        let model = RgmModel::parse(&bytes).expect("parse cottage");
        let panels = parse_building_panels(&bytes, &model);
        assert!(
            panels.len() >= 100,
            "outer and interior panels: {}",
            panels.len()
        );
        assert!(panels.iter().all(|p| !p.name.ends_with("-clone")));
        let mats: HashSet<String> = panels
            .iter()
            .map(|p| p.material_name.to_ascii_lowercase())
            .collect();
        assert!(
            mats.iter()
                .any(|m| m.starts_with("substance_eastern_rural")),
            "plank and plaster wall material present: {mats:?}"
        );
        // Panels share the merged mesh's model space: their bounds sit on the house footprint.
        let mut mn = Vec3::splat(f32::MAX);
        let mut mx = Vec3::splat(f32::MIN);
        for s in &model.submeshes {
            for &i in &s.indices {
                let v = Vec3::from_array(s.positions[i as usize]);
                mn = mn.min(v);
                mx = mx.max(v);
            }
        }
        let slack = Vec3::splat(1.5);
        for p in &panels {
            assert!(p.indices.iter().all(|&i| (i as usize) < p.positions.len()));
            for &i in &p.indices {
                let v = Vec3::from_array(p.positions[i as usize]);
                assert!(
                    v.cmpge(mn - slack).all() && v.cmple(mx + slack).all(),
                    "{} outside the house: {v}",
                    p.name
                );
            }
        }
    }

    #[test]
    fn city_17_apartments_and_factories_keep_their_walls_and_roofs() {
        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            eprintln!("skip City 17 panel test: CoH2 install missing");
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "8p_coh2_city_17_spring_frontline")
            .expect("load City 17");
        let unique: HashSet<&str> = map
            .placed_entities
            .iter()
            .filter(|p| !is_gameplay_marker(&p.ebp_name))
            .map(|p| p.ebp_name.as_str())
            .collect();
        assert!(
            unique.len() <= MAX_UNIQUE_BLUEPRINTS,
            "City 17 has {} blueprints, the cap would drop some",
            unique.len()
        );
        let pre = PreloadedMapProps::load_for_map(&vfs, &map.placed_entities);
        let index = BlueprintArtIndex::build(&vfs);
        // These names never matched the old house keyword list, so their PANM
        // walls and roofs were skipped and they drew as open shells.
        let mut checked = 0;
        for ebp in [
            "brick01_3x3x3_residential",
            "brick01_6x3_01",
            "bricktile01_3x3_01",
            "plaster03_4x3_indu_01",
            "wood_3x1_barracks_01",
        ] {
            if !unique.contains(ebp) {
                continue;
            }
            let path = index.resolve_rgm_path(&vfs, ebp).expect("rgm path");
            let bytes = vfs.read(&path).expect("read rgm");
            let base = RgmModel::parse(&bytes).expect("parse rgm").submeshes.len();
            let loaded = pre.models.get(ebp).expect("model loaded for City 17");
            assert!(
                loaded.submeshes.len() >= base + 20,
                "{ebp}: {} submeshes loaded, {base} without panels",
                loaded.submeshes.len()
            );
            assert!(is_building_prop(ebp), "{ebp} ranks as a building");
            checked += 1;
        }
        assert!(checked >= 3, "City 17 building kit present ({checked})");
    }

    #[test]
    fn damaged_and_clone_panels_are_not_drawn() {
        assert!(is_skipped_panel_name("Panel_004_dmg01"));
        assert!(is_skipped_panel_name("rubble_pile"));
        assert!(is_skipped_panel_name("Panel_004_geo-clone"));
        assert!(!is_skipped_panel_name("Panel_004_geo"));
        assert!(!is_skipped_panel_name("Panel_004_interior"));
    }
}

#[cfg(test)]
mod mip_tests {
    use super::*;

    #[test]
    fn the_colour_curve_looked_up_is_the_one_worked_out() {
        let table = SrgbBytes::get();
        // Some of every size of number, and the two on either side of each change.
        let some = (0..=1.0f32.to_bits()).step_by(9973);
        let steps = table.from.iter().flat_map(|v| [v.to_bits().saturating_sub(1), v.to_bits()]);
        for bits in some.chain(steps) {
            let v = f32::from_bits(bits);
            assert_eq!(table.of(v), linear_to_srgb_u8(v), "{v}");
        }
        assert_eq!((table.of(-1.0), table.of(2.0)), (0, 255));
    }

    #[test]
    fn mip_chain_runs_to_one_texel_and_keeps_leaf_coverage() {
        // 64x32 card: left half opaque leaves, right half punched out, plus a sparse
        // speckle of leaf texels that a naive box filter would wash below the cutoff.
        let (w, h) = (64u32, 32u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let leaf = x < 32 || (x + y) % 3 == 0;
                if leaf {
                    rgba[i..i + 4].copy_from_slice(&[40, 120, 30, 255]);
                }
            }
        }
        let (data, levels) = build_mip_chain(&rgba, w, h, MipMode::Cutout(CUTOUT_ALPHA_CUTOFF));
        assert_eq!(levels, 7, "64 -> 1 is seven levels");
        let mut expected = 0usize;
        let (mut lw, mut lh) = (w as usize, h as usize);
        for _ in 0..levels {
            expected += lw * lh * 4;
            lw = (lw / 2).max(1);
            lh = (lh / 2).max(1);
        }
        assert_eq!(data.len(), expected);
        let base = alpha_coverage(&rgba, CUTOUT_ALPHA_CUTOFF, 1.0);
        // Level 2 (16x8) starts after levels 0 and 1.
        let off = (64 * 32 + 32 * 16) * 4;
        let level2 = &data[off..off + 16 * 8 * 4];
        let cov = alpha_coverage(level2, CUTOUT_ALPHA_CUTOFF, 1.0);
        assert!(
            (cov - base).abs() < 0.12,
            "coverage {cov} drifted from {base}"
        );
        // Leaf colour is not darkened by the black punch texels.
        let px = &level2[0..4];
        assert!(px[1] > 100, "leaf green survives: {px:?}");
    }

    #[test]
    fn langres_bushes_and_low_trees_cut_out_leaves_and_keep_wood() {
        for name in [
            "environment/art_nature/trees_s/generic_05",
            "environment/art_nature/bushes/bush_row_07_summer",
            "environment/art_nature/hedgerow/wild_hedge_04",
            "environment/art_nature/scrub/scrub_bush_m_01",
        ] {
            assert!(is_foliage_name(name), "{name} is a foliage blueprint");
        }
        assert!(prop_material_cutout(
            true,
            "02 - default",
            "tex_scrubs_01_dif",
            true,
            false
        ));
        assert!(prop_material_cutout(
            true,
            "tree_generic",
            "tree_generic_dif",
            true,
            false
        ));
        assert!(prop_material_cutout(
            true,
            "mat_foliage",
            "tex_bush_summer_dif",
            true,
            false
        ));
        assert!(prop_material_cutout(
            true,
            "mat_bush",
            "tex_bush_summer_dif",
            true,
            false
        ));
        assert!(prop_material_cutout(
            true,
            "leaves",
            "tex_hedge_dif",
            true,
            true
        ));
        assert!(prop_material_cutout(
            true,
            "twigs",
            "scrub_s_03_src_dif",
            true,
            false
        ));
        assert!(!prop_material_cutout(
            true,
            "tree_generic_trunk",
            "tree_generic_dif",
            true,
            true
        ));
        assert!(!prop_material_cutout(
            true,
            "base",
            "tex_hedge_dif",
            true,
            true
        ));
        assert!(!prop_material_cutout(
            false,
            "brick_wall",
            "brick_dif",
            false,
            false
        ));
        assert!(!prop_material_cutout(
            false,
            "02 - default",
            "house_wall_dif",
            false,
            false
        ));
        assert!(wants_alpha_cutout("window", "glass_dif", true, false));

        // Trunk and hedge `base` are not leaf cards, but on a punched leaf atlas they
        // are alpha-tested like retail. Drawn opaque they were black square cards.
        assert_eq!(
            foliage_material_alpha(
                true,
                false,
                "tree_generic_trunk",
                "tree_generic_dif",
                true,
                true
            ),
            PropAlpha::AlphaTestedWood
        );
        assert_eq!(
            foliage_material_alpha(true, false, "base", "tex_hedge_dif", true, true),
            PropAlpha::AlphaTestedWood
        );
        assert_eq!(
            foliage_material_alpha(true, false, "bark", "tex_bush_summer_dif", true, true),
            PropAlpha::AlphaTestedWood
        );
        assert_eq!(
            foliage_material_alpha(true, true, "foliage", "tex_hedge_dif", true, false),
            PropAlpha::LeafCard
        );
        // Bark on an unpunched atlas stays opaque. Away from foliage the texture decides, not
        // the name (issue #122: an iron fence between brick posts).
        assert_eq!(
            foliage_material_alpha(true, false, "bark", "oak_bark_dif", false, false),
            PropAlpha::Opaque
        );
        assert_eq!(
            foliage_material_alpha(false, false, "brick_wall", "brick_dif", true, false),
            PropAlpha::Holed
        );
        assert_eq!(
            foliage_material_alpha(false, false, "brick_wall", "brick_dif", false, false),
            PropAlpha::Opaque
        );
    }

    #[test]
    fn colour_mips_ignore_alpha_masks() {
        // Opaque texture whose alpha is a spec mask: colour must average plainly.
        let rgba = [200u8, 0, 0, 0, 0, 0, 200, 255, 200, 0, 0, 0, 0, 0, 200, 255];
        let (data, levels) = build_mip_chain(&rgba, 2, 2, MipMode::Color);
        assert_eq!(levels, 2);
        let top = &data[16..20];
        assert!(
            top[0] > 100 && top[2] > 100,
            "both colours contribute: {top:?}"
        );
    }

    #[test]
    fn audit_langres_prop_assets() {
        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount");
        let map =
            poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres").expect("langres");
        let index = BlueprintArtIndex::build(&vfs);

        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for p in &map.placed_entities {
            if !is_gameplay_marker(&p.ebp_name) {
                *counts.entry(p.ebp_name.clone()).or_default() += 1;
            }
        }
        eprintln!(
            "=== LANGRES PROPS ({} unique non-marker blueprints) ===",
            counts.len()
        );

        let mut missing_models = Vec::new();
        let mut missing_tex_refs = Vec::new();
        let mut unmatched_submesh_mats = Vec::new();
        let mut all_mtrl_var_keys: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut all_nrm_stats: Vec<String> = Vec::new();
        let mut seen_nrm: HashSet<String> = HashSet::new();
        let mut foliage_report: Vec<String> = Vec::new();
        let mut building_report: Vec<String> = Vec::new();

        for (ebp, cnt) in &counts {
            let Some(rgm_path) = index.resolve_rgm_path(&vfs, ebp) else {
                missing_models.push((ebp.clone(), *cnt));
                continue;
            };
            let rgm_lc = rgm_path.to_ascii_lowercase();
            if rgm_lc.contains("art_tools")
                || rgm_lc.contains("block_cube")
                || rgm_lc.contains("defblock")
                || rgm_lc.contains("move_block")
                || rgm_lc.contains("sightblock")
                || rgm_lc.contains("_proxy")
            {
                continue;
            }
            let Ok(rgm_bytes) = vfs.read(&rgm_path) else {
                continue;
            };
            let Ok(mut model) = RgmModel::parse(&rgm_bytes) else {
                continue;
            };
            let is_bldg = is_building_prop(&ebp.to_ascii_lowercase());
            // Same rule as the loader: every model's PANM panels are read.
            let panel_cnt = {
                let p = parse_building_panels(&rgm_bytes, &model);
                let n = p.len();
                model.submeshes.extend(p);
                n
            };

            // Inspect raw MTRL chunks for shader names and ALL VAR keys!
            let mut mtrl_shaders: HashMap<String, (String, Vec<(String, String)>)> = HashMap::new();
            if let Some(tree) = parse_chunky_tree(&rgm_bytes) {
                for root in &tree {
                    if &root.id == b"MODL" {
                        for ch in &root.children {
                            if ch.fold && &ch.id == b"MTRL" {
                                let mut shader = String::new();
                                let mut vars = Vec::new();
                                for mc in &ch.children {
                                    if !mc.fold && &mc.id == b"INFO" && mc.data.len() >= 4
                                        && let Some(slen) = chunky_u32(mc.data, 0) {
                                            let slen = slen as usize;
                                            if 4 + slen <= mc.data.len() {
                                                shader =
                                                    String::from_utf8_lossy(&mc.data[4..4 + slen])
                                                        .trim_end_matches('\0')
                                                        .to_string();
                                            }
                                        }
                                    if !mc.fold
                                        && (&mc.id == b"\0VAR" || &mc.id == b" VAR")
                                        && mc.data.len() >= 12
                                    {
                                        let klen = chunky_u32(mc.data, 0).unwrap_or(0) as usize;
                                        if 4 + klen + 8 <= mc.data.len() {
                                            let key =
                                                String::from_utf8_lossy(&mc.data[4..4 + klen])
                                                    .to_ascii_lowercase();
                                            *all_mtrl_var_keys.entry(key.clone()).or_default() += 1;
                                            let vtype = chunky_u32(mc.data, 4 + klen).unwrap_or(0);
                                            if vtype == 9 {
                                                let vlen = chunky_u32(mc.data, 4 + klen + 4)
                                                    .unwrap_or(0)
                                                    as usize;
                                                if 4 + klen + 8 + vlen <= mc.data.len() {
                                                    let val = String::from_utf8_lossy(
                                                        &mc.data[4 + klen + 8..4 + klen + 8 + vlen],
                                                    )
                                                    .trim_end_matches('\0')
                                                    .to_string();
                                                    vars.push((key, val));
                                                }
                                            }
                                        }
                                    }
                                }
                                mtrl_shaders.insert(ch.name.to_ascii_lowercase(), (shader, vars));
                            }
                        }
                    }
                }
            }

            let ebp_lc = ebp.to_ascii_lowercase();
            let foliage = is_foliage_name(&ebp_lc);
            let leaf_atlases = leaf_atlas_files(&ebp_lc, &model);

            // Check submesh materials & UV bounds
            let mut min_u = f32::MAX;
            let mut max_u = f32::MIN;
            let mut min_v = f32::MAX;
            let mut max_v = f32::MIN;
            for sub in &model.submeshes {
                let mk = sub.material_name.to_ascii_lowercase();
                if !model.materials.contains_key(&mk) {
                    unmatched_submesh_mats.push(format!(
                        "{ebp} sub={} mat='{}' avail={:?}",
                        sub.name,
                        sub.material_name,
                        model.materials.keys().collect::<Vec<_>>()
                    ));
                }
                for uv in &sub.uvs {
                    if uv[0].is_finite() && uv[1].is_finite() {
                        min_u = min_u.min(uv[0]);
                        max_u = max_u.max(uv[0]);
                        min_v = min_v.min(uv[1]);
                        max_v = max_v.max(uv[1]);
                    }
                }
            }

            if is_bldg {
                building_report.push(format!("BLDG {ebp} (x{cnt}) subs={} panels={} uv_u=[{min_u:.2},{max_u:.2}] uv_v=[{min_v:.2},{max_v:.2}] mats={}",
                    model.submeshes.len(), panel_cnt, model.materials.len()));
            }

            for (mk, mat) in &model.materials {
                let (shader, extra_vars) = mtrl_shaders.get(mk).cloned().unwrap_or_default();
                let dif_path = mat
                    .diffuse_tex
                    .as_deref()
                    .and_then(|r| resolve_prop_rgt(&vfs, r));
                let nrm_ref = mat
                    .normal_tex
                    .clone()
                    .or_else(|| mat.diffuse_tex.as_deref().map(diffuse_to_normal_ref));
                let nrm_path = nrm_ref.as_deref().and_then(|r| resolve_prop_rgt(&vfs, r));
                let alp_path = mat
                    .alpha_tex
                    .as_deref()
                    .and_then(|r| resolve_prop_rgt(&vfs, r));

                if let Some(ref dref) = mat.diffuse_tex {
                    if dif_path.is_none() {
                        let file = normalize_tex_key(dref);
                        let fname = file.rsplit('/').next().unwrap_or(&file);
                        let hits: Vec<_> = vfs
                            .iter()
                            .filter(|e| e.vfs_path.ends_with(fname))
                            .take(3)
                            .map(|e| e.vfs_path.clone())
                            .collect();
                        missing_tex_refs.push(format!("MISSING DIF: {ebp} mat='{mk}' shader='{shader}' ref='{dref}' vfs_hits={hits:?}"));
                    }
                } else {
                    missing_tex_refs.push(format!(
                        "NO DIF REF: {ebp} mat='{mk}' shader='{shader}' vars={extra_vars:?}"
                    ));
                }
                if let Some(ref aref) = mat.alpha_tex {
                    missing_tex_refs.push(format!("HAS ALPHA_TEX: {ebp} mat='{mk}' shader='{shader}' alpha_ref='{aref}' resolved={alp_path:?}"));
                }

                // Audit normal map pixel stats
                if let Some(ref np) = nrm_path
                    && seen_nrm.insert(np.clone())
                        && let Ok(bytes) = vfs.read(np)
                            && let Ok(rgt) = RgtTexture::parse(&bytes) {
                                let rgba = rgt.decode_rgba8();
                                let n = (rgba.len() / 4).max(1) as f32;
                                let (mut sr, mut sg, mut sb, mut sa) = (0u64, 0u64, 0u64, 0u64);
                                let (mut dr, mut dg, mut db, mut da) = (0u64, 0u64, 0u64, 0u64);
                                for p in rgba.as_chunks::<4>().0 {
                                    sr += p[0] as u64;
                                    sg += p[1] as u64;
                                    sb += p[2] as u64;
                                    sa += p[3] as u64;
                                    dr += p[0].abs_diff(128) as u64;
                                    dg += p[1].abs_diff(128) as u64;
                                    db += p[2].abs_diff(128) as u64;
                                    da += p[3].abs_diff(128) as u64;
                                }
                                let is_dxt5 = normal_is_dxt5nm(&rgba);
                                all_nrm_stats.push(format!("  NRM {:?} {}x{} dxt5nm={is_dxt5} mean=({:.1},{:.1},{:.1},{:.1}) dev128=({:.1},{:.1},{:.1},{:.1}) {np}",
                                    rgt.format, rgt.width, rgt.height,
                                    sr as f32/n, sg as f32/n, sb as f32/n, sa as f32/n,
                                    dr as f32/n, dg as f32/n, db as f32/n, da as f32/n));
                            }

                // Audit foliage materials & alpha distribution
                if foliage
                    || mat
                        .diffuse_tex
                        .as_deref()
                        .map(tex_wants_cutout)
                        .unwrap_or(false)
                    || material_wants_cutout(mk)
                {
                    let (fmt_str, transp_pct, punched) = if let Some(ref dp) = dif_path {
                        if let Ok(bytes) = vfs.read(dp) {
                            if let Ok(rgt) = RgtTexture::parse(&bytes) {
                                let rgba = rgt.decode_rgba8();
                                let total = (rgba.len() / 4).max(1);
                                let tr = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] < 128).count();
                                (
                                    format!("{:?} {}x{}", rgt.format, rgt.width, rgt.height),
                                    tr as f32 * 100.0 / total as f32,
                                    texture_has_cutout_alpha(&rgt),
                                )
                            } else {
                                ("parse_err".into(), 0.0, false)
                            }
                        } else {
                            ("read_err".into(), 0.0, false)
                        }
                    } else {
                        ("missing".into(), 0.0, false)
                    };
                    let tex_name = mat.diffuse_tex.as_deref().unwrap_or("");
                    let is_fol_shader = material_is_foliage_shader(&ebp_lc, mk);
                    let shares = shares_leaf_atlas(mk, tex_name, is_fol_shader, &leaf_atlases);
                    let cutout = prop_material_cutout(foliage, mk, tex_name, punched, shares);
                    let solid = material_is_solid_surface(mk, tex_name);
                    foliage_report.push(format!("  FOL {ebp} (x{cnt}) mat='{mk}' shader='{shader}' cutout={cutout} solid={solid} punched={punched} transp={transp_pct:.1}% fmt={fmt_str} dif={:?}",
                        mat.diffuse_tex));
                }
            }
        }

        eprintln!(
            "Missing models ({}): {:?}",
            missing_models.len(),
            missing_models
        );
        eprintln!("All MTRL VAR keys: {:?}", all_mtrl_var_keys);
        eprintln!("Missing / Special tex refs ({}):", missing_tex_refs.len());
        for s in &missing_tex_refs {
            eprintln!("  {s}");
        }
        eprintln!("Unmatched submesh mats ({}):", unmatched_submesh_mats.len());
        for s in unmatched_submesh_mats.iter().take(30) {
            eprintln!("  {s}");
        }
        eprintln!("Buildings ({}):", building_report.len());
        for s in &building_report {
            eprintln!("  {s}");
        }
        eprintln!("Foliage materials ({}):", foliage_report.len());
        for s in &foliage_report {
            eprintln!("{s}");
        }
        eprintln!("Normal maps ({}):", all_nrm_stats.len());
        for s in &all_nrm_stats {
            eprintln!("{s}");
        }

        // EMPIRICAL CHECK A: Check ALL non-foliage materials for transparency / cutout / special shaders / weird normal refs
        eprintln!("\n=== NON-FOLIAGE MATERIALS & WEIRD REFS ===");
        for (ebp, cnt) in &counts {
            let Some(rgm_path) = index.resolve_rgm_path(&vfs, ebp) else {
                continue;
            };
            let Ok(rgm_bytes) = vfs.read(&rgm_path) else {
                continue;
            };
            let Ok(model) = RgmModel::parse(&rgm_bytes) else {
                continue;
            };
            let ebp_lc = ebp.to_ascii_lowercase();
            let foliage = is_foliage_name(&ebp_lc);
            for (mk, mat) in &model.materials {
                if let Some(ref nr) = mat.normal_tex
                    && !nr.to_ascii_lowercase().contains("_nrm")
                        && !nr.to_ascii_lowercase().contains("nrm")
                    {
                        eprintln!(
                            "  WEIRD NRM REF: {ebp} mat='{mk}' normal_tex='{nr}' diffuse_tex={:?}",
                            mat.diffuse_tex
                        );
                    }
                if !foliage {
                    let dif_path = mat
                        .diffuse_tex
                        .as_deref()
                        .and_then(|r| resolve_prop_rgt(&vfs, r));
                    let (fmt_str, transp_pct, punched) = if let Some(ref dp) = dif_path {
                        if let Ok(b) = vfs.read(dp) {
                            if let Ok(rgt) = RgtTexture::parse(&b) {
                                let rgba = rgt.decode_rgba8();
                                let total = (rgba.len() / 4).max(1);
                                let tr = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] < 240).count();
                                (
                                    format!("{:?} {}x{}", rgt.format, rgt.width, rgt.height),
                                    tr as f32 * 100.0 / total as f32,
                                    texture_has_cutout_alpha(&rgt),
                                )
                            } else {
                                ("err".into(), 0.0, false)
                            }
                        } else {
                            ("err".into(), 0.0, false)
                        }
                    } else {
                        ("missing".into(), 0.0, false)
                    };
                    let tex_name = mat.diffuse_tex.as_deref().unwrap_or("");
                    let cutout = foliage_material_alpha(false, false, mk, tex_name, punched, false) != PropAlpha::Opaque;
                    if punched
                        || transp_pct > 0.1
                        || mat
                            .alpha_tex
                            .as_deref()
                            .and_then(|r| resolve_prop_rgt(&vfs, r))
                            .is_some()
                        || ebp_lc.contains("plank_wooden")
                    {
                        eprintln!(
                            "  NON-FOL {ebp} (x{cnt}) mat='{mk}' cutout={cutout} punched={punched} transp={transp_pct:.1}% fmt={fmt_str} dif={:?} alp={:?}",
                            mat.diffuse_tex, mat.alpha_tex
                        );
                    }
                }
            }
        }

        // EMPIRICAL CHECK B: Inspect accessories_eastern_rural_alp.rgt vs _dif.rgt
        for p in [
            "data/art/environment/buildings/eastern_rural/shared_textures/accessories/accessories_eastern_rural_dif.rgt",
            "data/art/environment/buildings/eastern_rural/shared_textures/accessories/accessories_eastern_rural_alp.rgt",
            "data/art/environment/buildings/eastern_rural/shared_textures/ribbons/ribbons_eastern_rural_dif.rgt",
            "data/art/environment/buildings/eastern_rural/shared_textures/substances/substance_eastern_rural_dif.rgt",
        ] {
            if let Ok(b) = vfs.read(p)
                && let Ok(rgt) = RgtTexture::parse(&b) {
                    let rgba = rgt.decode_rgba8();
                    let n = (rgba.len() / 4).max(1);
                    let tr_a = rgba.as_chunks::<4>().0.iter().filter(|px| px[3] < 128).count();
                    let tr_r = rgba.as_chunks::<4>().0.iter().filter(|px| px[0] < 128).count();
                    let ma =
                        rgba.as_chunks::<4>().0.iter().map(|px| px[3] as u64).sum::<u64>() as f32 / n as f32;
                    let mr =
                        rgba.as_chunks::<4>().0.iter().map(|px| px[0] as u64).sum::<u64>() as f32 / n as f32;
                    eprintln!(
                        "  COTTAGE TEX {p}: {:?} {}x{} meanR={mr:.1} meanA={ma:.1} darkR={:.1}% transpA={:.1}%",
                        rgt.format,
                        rgt.width,
                        rgt.height,
                        tr_r as f32 * 100.0 / n as f32,
                        tr_a as f32 * 100.0 / n as f32
                    );
                }
        }

        // EMPIRICAL CHECK C: Check normal map Y sign on props by checking correlation between
        // vertical derivative of diffuse luma (usually top-lit in CoH2 diffuse bakes, or AO crevices)
        // AND checking actual directional bevels (e.g. barrel hoops, horizontal planks, brick mortar)!
        // Specifically: for any concave groove (darker mortar/gap between planks/bricks):
        //   Just ABOVE a dark horizontal groove (y just smaller than groove y): surface slopes DOWN into groove -> normal points +V (down)!
        //   Just BELOW a dark horizontal groove (y just larger than groove y): surface slopes UP into groove -> normal points -V (up)!
        //   Just LEFT of a dark vertical groove (x just smaller): surface slopes RIGHT (+U)!
        //   Just RIGHT of a dark vertical groove (x just larger): surface slopes LEFT (-U)!
        // Wait: in a heightfield H(x,y), dark = low H, bright = high H!
        //   dH/dx = H(x+1,y) - H(x-1,y) -> surface normal X is -dH/dx (points away from high toward low!).
        //   dH/dy = H(x,y+1) - H(x,y-1) -> surface normal along +V (down) is -dH/dy!
        //     If normal map is DirectX (-Y, i.e. G>128 points +V/down): corr(G-128, -dL/dy) > 0, i.e. corr(G-128, dL/dy) < 0!
        //     If normal map is OpenGL (+Y, i.e. G>128 points -V/up): corr(G-128, +dL/dy) > 0!
        //   Similarly for X:
        //     If X>128 points +U (right): corr(X-128, -dL/dx) > 0, i.e. corr(X-128, dL/dx) < 0!
        eprintln!(
            "\n=== NORMAL MAP X/Y SIGN CORRELATION WITH HEIGHT/AO GRADIENTS (dL/dx, dL/dy) ==="
        );
        let pairs = [
            (
                "substance_eastern_rural (BC1 RGB)",
                "data/art/environment/buildings/eastern_rural/shared_textures/substances/substance_eastern_rural_dif.rgt",
                "data/art/environment/buildings/eastern_rural/shared_textures/substances/substance_eastern_rural_nrm.rgt",
                false,
            ),
            (
                "roughm stone wall (BC3 DXT5nm)",
                "data/art/environment/objects/walls/stone/rough_m_01/roughm_dif.rgt",
                "data/art/environment/objects/walls/stone/rough_m_01/roughm_nrm.rgt",
                true,
            ),
            (
                "farmfence wood (BC3 DXT5nm)",
                "data/art/environment/objects/walls/wood/farmfence_01/farmfence_dif.rgt",
                "data/art/environment/objects/walls/wood/farmfence_01/farmfence_nrm.rgt",
                true,
            ),
            (
                "barrel wood (BC3 DXT5nm)",
                "data/art/environment/objects/barrels/wood_dark_m_03/barrel_dif.rgt",
                "data/art/environment/objects/barrels/wood_dark_m_03/barrel_nrm.rgt",
                true,
            ),
            (
                "soviet_tractor (BC3 DXT5nm)",
                "data/art/environment/objects/vehicles/civilian/soviet_tractor/soviet_tractor_dif.rgt",
                "data/art/environment/objects/vehicles/civilian/soviet_tractor/soviet_tractor_nrm.rgt",
                true,
            ),
            (
                "accessories_eastern_rural (BC3 DXT5nm)",
                "data/art/environment/buildings/eastern_rural/shared_textures/accessories/accessories_eastern_rural_dif.rgt",
                "data/art/environment/buildings/eastern_rural/shared_textures/accessories/accessories_eastern_rural_nrm.rgt",
                true,
            ),
            (
                "terrain dirt_rocky_01 (BC1 RGB)",
                "data/art/scenarios/textures/tiles/dirt/dirt_rocky_01_dif.rgt",
                "data/art/scenarios/textures/tiles/dirt/dirt_rocky_01_nrm.rgt",
                false,
            ),
            (
                "decal cobblestone_01 (BC1 RGB)",
                "data/art/scenarios/textures/splats/urban/cobblestone_01_dif.rgt",
                "data/art/scenarios/textures/splats/urban/cobblestone_01_nrm.rgt",
                false,
            ),
            (
                "decal wooden_walkway (BC1 RGB)",
                "data/art/scenarios/textures/splats/wood/wooden_walkway_dif.rgt",
                "data/art/scenarios/textures/splats/wood/wooden_walkway_nrm.rgt",
                false,
            ),
        ];
        for (label, dp, np, is_dxt5nm) in pairs {
            let (Ok(db), Ok(nb)) = (vfs.read(dp), vfs.read(np)) else {
                continue;
            };
            let (Ok(dr), Ok(nr)) = (RgtTexture::parse(&db), RgtTexture::parse(&nb)) else {
                continue;
            };
            if dr.width != nr.width || dr.height != nr.height {
                continue;
            }
            let (w, h) = (dr.width as usize, dr.height as usize);
            let drgba = dr.decode_rgba8();
            let nrgba = nr.decode_rgba8();
            let luma_at = |x: usize, y: usize| -> f64 {
                let i = (y * w + x) * 4;
                0.299 * drgba[i] as f64 + 0.587 * drgba[i + 1] as f64 + 0.114 * drgba[i + 2] as f64
            };
            let (mut dot_x, mut dot_y, mut norm_nx, mut norm_ny, mut norm_gx, mut norm_gy) =
                (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let dl_dx = luma_at(x + 1, y) - luma_at(x - 1, y);
                    let dl_dy = luma_at(x, y + 1) - luma_at(x, y - 1);
                    let i = (y * w + x) * 4;
                    let nx = (if is_dxt5nm { nrgba[i + 3] } else { nrgba[i] }) as f64 - 128.0;
                    let ny = nrgba[i + 1] as f64 - 128.0;
                    dot_x += nx * dl_dx;
                    dot_y += ny * dl_dy;
                    norm_nx += nx * nx;
                    norm_ny += ny * ny;
                    norm_gx += dl_dx * dl_dx;
                    norm_gy += dl_dy * dl_dy;
                }
            }
            let cx = dot_x / (norm_nx.sqrt() * norm_gx.sqrt()).max(1e-9);
            let cy = dot_y / (norm_ny.sqrt() * norm_gy.sqrt()).max(1e-9);
            // Note: negative corr(nx, dL/dx) means nx > 0 points +U (right, down-slope from bright to dark).
            // negative corr(ny, dL/dy) means ny > 0 points +V (down, DirectX -Y).
            // positive corr(ny, dL/dy) means ny > 0 points -V (up, OpenGL +Y).
            eprintln!(
                "  {label:40} corr(X, dL/dx)={cx:+.4}  corr(Y, dL/dy)={cy:+.4}  => {}",
                if cy < -0.02 {
                    "DirectX (-Y / green=down)"
                } else if cy > 0.02 {
                    "OpenGL (+Y / green=up)"
                } else {
                    "weak/ambiguous"
                }
            );
        }

        // EMPIRICAL CHECK D: Inspect bush_row_01/03, generic_05, long_reeds_02, cottage_01 submeshes & panels
        eprintln!("\n=== DETAILED SUBMESH & PANEL CHECK ===");
        for ebp in [
            "generic_05",
            "generic_06",
            "bush_row_01_summer",
            "bush_row_03_summer",
            "wild_hedge_01",
            "wild_hedge_02",
            "long_reeds_02",
            "pine_l_02_fall",
            "grove_pine_l_01",
            "grove_l_02",
            "plank_wooden_2x3x1_cottage_01",
            "blasted_tree_01",
            "blasted_tree_02",
            "barbed_wire_01",
            "haystack_m_01",
        ] {
            let Some(rp) = index.resolve_rgm_path(&vfs, ebp) else {
                continue;
            };
            let Ok(rb) = vfs.read(&rp) else { continue };
            let Ok(mut m) = RgmModel::parse(&rb) else {
                continue;
            };
            m.submeshes.extend(parse_building_panels(&rb, &m));
            let mut by_mat: std::collections::BTreeMap<String, (usize, usize)> =
                std::collections::BTreeMap::new();
            for s in &m.submeshes {
                let e = by_mat
                    .entry(s.material_name.to_ascii_lowercase())
                    .or_default();
                e.0 += 1;
                e.1 += s.indices.len() / 3;
            }
            eprintln!(
                "  EBP {ebp} (rgm={rp}) total_subs={} by_mat={by_mat:?}",
                m.submeshes.len()
            );
        }
        // Check tex_long_reeds_dif.rgt RGB/alpha & check if there's an _alp file anywhere
        let reed_hits: Vec<_> = vfs
            .iter()
            .filter(|e| e.vfs_path.contains("long_reeds"))
            .map(|e| e.vfs_path.clone())
            .collect();
        eprintln!("  long_reeds VFS files: {reed_hits:?}");
        if let Ok(b) =
            vfs.read("data/art/environment/nature/plants/shared_textures/tex_long_reeds_dif.rgt")
            && let Ok(rgt) = RgtTexture::parse(&b) {
                let rgba = rgt.decode_rgba8();
                let n = rgba.len() / 4;
                let black = rgba
                    .as_chunks::<4>().0.iter()
                    .filter(|p| p[0] < 10 && p[1] < 10 && p[2] < 10)
                    .count();
                let transp = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] < 240).count();
                eprintln!(
                    "  tex_long_reeds_dif: {:?} {}x{} black={:.1}% transp={:.1}%",
                    rgt.format,
                    rgt.width,
                    rgt.height,
                    black as f32 * 100.0 / n as f32,
                    transp as f32 * 100.0 / n as f32
                );
            }
    }
}

#[cfg(test)]
mod langres_foliage_cutout_tests {
    use bevy::ecs::world::CommandQueue;
    use bevy::mesh::VertexAttributeValues;

    use super::*;

    const COH2_DIR: &str = "/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2";

    /// Alpha of the level-0 texel under `uv` (repeat addressing, nearest).
    fn alpha_at(rgba: &[u8], w: usize, h: usize, uv: [f32; 2]) -> u8 {
        let u = uv[0].rem_euclid(1.0);
        let v = uv[1].rem_euclid(1.0);
        let x = ((u * w as f32) as usize).min(w - 1);
        let y = ((v * h as f32) as usize).min(h - 1);
        rgba[(y * w + x) * 4 + 3]
    }

    /// Share of samples inside the triangles' UV footprint that land on punched texels.
    fn footprint_transparent_ratio(
        uvs: &[[f32; 2]],
        indices: &[u32],
        rgba: &[u8],
        w: usize,
        h: usize,
    ) -> f32 {
        const BARY: [[f32; 3]; 4] = [
            [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
            [0.6, 0.2, 0.2],
            [0.2, 0.6, 0.2],
            [0.2, 0.2, 0.6],
        ];
        let (mut hits, mut total) = (0usize, 0usize);
        for tri in indices.as_chunks::<3>().0 {
            let Some(a) = uvs.get(tri[0] as usize) else {
                continue;
            };
            let Some(b) = uvs.get(tri[1] as usize) else {
                continue;
            };
            let Some(c) = uvs.get(tri[2] as usize) else {
                continue;
            };
            for [wa, wb, wc] in BARY {
                let uv = [
                    a[0] * wa + b[0] * wb + c[0] * wc,
                    a[1] * wa + b[1] * wb + c[1] * wc,
                ];
                if !uv[0].is_finite() || !uv[1].is_finite() {
                    continue;
                }
                total += 1;
                if alpha_at(rgba, w, h, uv) < 128 {
                    hits += 1;
                }
            }
        }
        if total == 0 {
            0.0
        } else {
            hits as f32 / total as f32
        }
    }

    fn is_langres_canopy_hedge_or_bush(ebp_lc: &str) -> bool {
        contains_any(
            ebp_lc,
            &[
                "bush",
                "hedge",
                "scrub",
                "oak",
                "birch",
                "grove",
                "poplar",
                "pine",
                "generic_05",
                "generic_06",
                "maple",
            ],
        ) && !ebp_lc.contains("blasted")
    }

    #[test]
    fn langres_trees_hedges_and_bushes_upload_real_cutout_leaves() {
        let dir = std::path::Path::new(COH2_DIR);
        if !dir.join("RelicCoH2.module").is_file() {
            eprintln!("skip langres foliage cutout test: CoH2 install missing");
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let mut pre = PreloadedMapProps::load_for_map(&vfs, &map.placed_entities);

        // Raw decoded atlases, before spawn_map_props drains the cache.
        let raw: HashMap<String, (usize, usize, Vec<u8>)> = pre
            .textures
            .iter()
            .filter(|(k, _)| !is_normal_map_path(k))
            .map(|(k, t)| {
                (
                    k.clone(),
                    (t.width as usize, t.height as usize, t.decode_rgba8()),
                )
            })
            .collect();
        let models_snapshot = pre.models.clone();

        let mut world = World::new();
        let mut queue = CommandQueue::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            let placements = std::mem::take(&mut pre.placements);
            spawn_map_props(
                &mut commands,
                &mut pre.textures,
                &mut pre.models,
                &placements,
                &mut meshes,
                &mut materials,
                &mut Assets::default(),
                &mut images,
                PropLook::full(false),
            );
        }
        queue.apply(&mut world);

        let id_to_ebp: HashMap<u32, String> = map
            .placed_entities
            .iter()
            .map(|p| (p.id, p.ebp_name.clone()))
            .collect();

        // One row per (blueprint, part): spawned instances share mesh and material handles.
        let mut seen: HashSet<(String, AssetId<Mesh>)> = HashSet::new();
        let mut leaf_parts = 0usize;
        let mut failures = Vec::new();
        let mut q = world.query::<(&MapPropVisual, &Mesh3d, &MeshMaterial3d<StandardMaterial>)>();
        let mut rows: Vec<String> = Vec::new();
        for (vis, mesh3d, mat3d) in q.iter(&world) {
            let Some(ebp) = id_to_ebp.get(&vis.entity_id) else {
                continue;
            };
            let ebp_lc = ebp.to_ascii_lowercase();
            if !is_langres_canopy_hedge_or_bush(&ebp_lc) {
                continue;
            }
            if !seen.insert((ebp.clone(), mesh3d.0.id())) {
                continue;
            }
            let mesh = meshes.get(&mesh3d.0).expect("prop mesh");
            let mat = materials.get(&mat3d.0).expect("prop material");
            let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
            else {
                continue;
            };
            let indices: Vec<u32> = match mesh.indices() {
                Some(Indices::U32(i)) => i.clone(),
                Some(Indices::U16(i)) => i.iter().map(|&v| u32::from(v)).collect(),
                None => continue,
            };
            // Which retail material and atlas does this part use?
            let model = &models_snapshot[ebp];
            let sub = model
                .submeshes
                .iter()
                .find(|s| s.indices.len() == indices.len() && s.uvs.len() == uvs.len())
                .expect("matching submesh");
            let mk = sub.material_name.to_ascii_lowercase();
            let rmat = model.materials.get(&mk);
            let dif_path = rmat
                .and_then(|m| m.diffuse_tex.as_deref())
                .and_then(|r| resolve_prop_rgt(&vfs, r));
            let Some((rw, rh, rrgba)) = dif_path.as_ref().and_then(|p| raw.get(p)) else {
                continue;
            };
            let raw_ratio = footprint_transparent_ratio(uvs, &indices, rrgba, *rw, *rh);
            let alp = rmat
                .and_then(|m| m.alpha_tex.as_deref())
                .and_then(|r| resolve_prop_rgt(&vfs, r))
                .is_some();

            let img = mat
                .base_color_texture
                .as_ref()
                .and_then(|h| images.get(h))
                .expect("bound diffuse image");
            let (iw, ih) = (
                img.texture_descriptor.size.width as usize,
                img.texture_descriptor.size.height as usize,
            );
            let level0 = &pixels(img)[..iw * ih * 4];
            let img_ratio =
                level0.as_chunks::<4>().0.iter().filter(|p| p[3] < 128).count() as f32 / (iw * ih) as f32;
            let bound_ratio = footprint_transparent_ratio(uvs, &indices, level0, iw, ih);
            let masked = matches!(mat.alpha_mode, AlphaMode::Mask(_));
            let shader = material_is_foliage_shader(&ebp_lc, &mk);
            rows.push(format!(
                "{ebp:28} mat={mk:34} fol_shader={shader:5} alp_rgt={alp:5} tris={:5} dif={:?} raw_uv_transp={:5.1}% bound_img_transp={:5.1}% bound_uv_transp={:5.1}% alpha_mode={:?}",
                indices.len() / 3,
                dif_path.as_deref().and_then(|p| p.rsplit('/').next()),
                raw_ratio * 100.0,
                img_ratio * 100.0,
                bound_ratio * 100.0,
                mat.alpha_mode
            ));
            // A part whose UVs sample the atlas's punched texels is a leaf card.
            if raw_ratio > 0.10 {
                leaf_parts += 1;
                if !masked || img_ratio <= 0.10 || bound_ratio <= 0.10 {
                    failures.push(format!(
                        "{ebp} material '{mk}' draws {:.0}% punched UVs as {:?} (image transparent {:.1}%, under its UVs {:.1}%)",
                        raw_ratio * 100.0,
                        mat.alpha_mode,
                        img_ratio * 100.0,
                        bound_ratio * 100.0
                    ));
                }
            }
        }
        rows.sort();
        for r in &rows {
            eprintln!("{r}");
        }
        assert!(
            leaf_parts >= 20,
            "expected Langres leaf-card parts, got {leaf_parts}"
        );
        assert!(
            failures.is_empty(),
            "opaque leaf cards:\n{}",
            failures.join("\n")
        );
    }

    /// Normal-mapped solid props (houses, walls, wagons) bind a linear ORM built from retail
    /// spec/gloss plus cavity AO, and carry tangents. Leaf cards keep a43a226's look.
    #[test]
    fn langres_solid_props_bind_orm_and_leaf_cards_stay_unmapped() {
        let dir = std::path::Path::new(COH2_DIR);
        if !dir.join("RelicCoH2.module").is_file() {
            eprintln!("skip langres ORM test: CoH2 install missing");
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let mut pre = PreloadedMapProps::load_for_map(&vfs, &map.placed_entities);
        let foliage_models: HashSet<String> = pre
            .models
            .iter()
            .filter(|(e, m)| model_is_foliage(&e.to_ascii_lowercase(), m))
            .map(|(e, _)| e.to_ascii_lowercase())
            .collect();
        let mut world = World::new();
        let mut queue = CommandQueue::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut walls = Assets::<HouseWallMaterial>::default();
        let mut images = Assets::<Image>::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            let placements = std::mem::take(&mut pre.placements);
            spawn_map_props(
                &mut commands,
                &mut pre.textures,
                &mut pre.models,
                &placements,
                &mut meshes,
                &mut materials,
                &mut walls,
                &mut images,
                PropLook::full(false),
            );
        }
        queue.apply(&mut world);
        let id_to_ebp: HashMap<u32, String> = map
            .placed_entities
            .iter()
            .map(|p| (p.id, p.ebp_name.clone()))
            .collect();

        // Walls, floors and roofs of houses have a material of their own around the same base.
        let mut plain = world.query::<(&MapPropVisual, &Mesh3d, &MeshMaterial3d<StandardMaterial>)>();
        let mut wall = world.query::<(&MapPropVisual, &Mesh3d, &MeshMaterial3d<HouseWallMaterial>)>();
        let mut parts: Vec<(u32, AssetId<Mesh>, bevy::asset::UntypedAssetId, StandardMaterial)> = Vec::new();
        for (vis, mesh, mat) in plain.iter(&world) {
            parts.push((vis.entity_id, mesh.0.id(), mat.0.id().untyped(), materials.get(&mat.0).unwrap().clone()));
        }
        let plain_parts = parts.len();
        for (vis, mesh, mat) in wall.iter(&world) {
            parts.push((vis.entity_id, mesh.0.id(), mat.0.id().untyped(), walls.get(&mat.0).unwrap().base.clone()));
        }
        assert!(parts.len() - plain_parts >= 20, "{} parts of walls", parts.len() - plain_parts);

        let mut seen: HashSet<(AssetId<Mesh>, bevy::asset::UntypedAssetId)> = HashSet::new();
        let (mut building_parts, mut building_orm, mut leaf_cards) = (0usize, 0usize, 0usize);
        let mut failures = Vec::new();
        for (entity_id, mesh_id, mat_id, mat) in &parts {
            if !seen.insert((*mesh_id, *mat_id)) {
                continue;
            }
            let ebp = id_to_ebp[entity_id].to_ascii_lowercase();
            let mesh = meshes.get(*mesh_id).unwrap();
            if mat.cull_mode.is_none()
                && matches!(mat.alpha_mode, AlphaMode::Mask(_))
                && is_foliage_name(&ebp)
            {
                leaf_cards += 1;
                if mat.normal_map_texture.is_some() || mat.metallic_roughness_texture.is_some() {
                    failures.push(format!("{ebp}: leaf card bound a normal/ORM map"));
                }
                continue;
            }
            let Some(nrm) = mat.normal_map_texture.as_ref() else {
                continue;
            };
            if is_building_prop(&ebp) {
                building_parts += 1;
            }
            // Bark and stumps in foliage models keep the name-based finish (a43a226).
            if foliage_models.contains(&ebp) {
                continue;
            }
            let Some(orm) = mat.metallic_roughness_texture.as_ref() else {
                failures.push(format!("{ebp}: normal-mapped part without ORM"));
                continue;
            };
            if is_building_prop(&ebp) {
                building_orm += 1;
            }
            if mat.occlusion_texture.as_ref() != Some(orm)
                || (mat.perceptual_roughness, mat.metallic) != (1.0, 1.0)
            {
                failures.push(format!(
                    "{ebp}: ORM not shared as occlusion or scalars not 1"
                ));
            }
            if mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_none() {
                failures.push(format!("{ebp}: normal-mapped mesh without tangents"));
            }
            let (ni, oi) = (images.get(nrm).unwrap(), images.get(orm).unwrap());
            if ni.texture_descriptor.format != TextureFormat::Rg8Unorm
                || oi.texture_descriptor.format != TextureFormat::Rgba8Unorm
                || oi.texture_descriptor.size.width > PROP_ORM_MAX_DIM
                || oi.texture_descriptor.mip_level_count < 2
                || ![ni, oi].into_iter().all(crate::texture_upload::is_for_the_card_alone)
            {
                failures.push(format!("{ebp}: bad normal/ORM image layout"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        assert!(
            building_parts >= 20,
            "building parts with normal maps: {building_parts}"
        );
        assert_eq!(building_orm, building_parts);
        assert!(leaf_cards >= 10, "leaf cards checked: {leaf_cards}");
    }
}

#[cfg(test)]
mod scatter_card_tests {
    use super::*;

    const COH2_DIR: &str = "/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2";

    /// Encode one `MRGM` `DATA v8` buffer in the retail layout: strips, vertex
    /// declaration (position f32x3, BGRA normal, BGRA UV, usage-10 f32x2 offset),
    /// vertices, then the material name.
    fn encode_v8(
        strips: &[(&str, Vec<u16>)],
        verts: &[([f32; 3], [f32; 2], [u8; 2])],
        material: &str,
    ) -> Vec<u8> {
        let mut b = vec![0u8];
        let u32le = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
        u32le(&mut b, strips.len() as u32);
        for (name, idx) in strips {
            u32le(&mut b, idx.len() as u32);
            for i in idx {
                b.extend_from_slice(&i.to_le_bytes());
            }
            b.extend_from_slice(&[0u8; 12]);
            b.push(1);
            u32le(&mut b, name.len() as u32);
            b.extend_from_slice(name.as_bytes());
        }
        u32le(&mut b, 4);
        for (usage, fmt) in [(0u32, 4u32), (3, 2), (8, 2), (10, 3)] {
            u32le(&mut b, usage);
            u32le(&mut b, 0);
            u32le(&mut b, fmt);
        }
        u32le(&mut b, verts.len() as u32);
        u32le(&mut b, 12 + 4 + 4 + 8);
        for (p, off, uv) in verts {
            for c in p {
                b.extend_from_slice(&c.to_le_bytes());
            }
            b.extend_from_slice(&[127, 255, 127, 0]); // +Y normal
            b.extend_from_slice(&[0, uv[1], uv[0], 0]); // B, G = V, R = U, A
            for c in off {
                b.extend_from_slice(&c.to_le_bytes());
            }
        }
        u32le(&mut b, 3);
        u32le(&mut b, material.len() as u32);
        b.extend_from_slice(material.as_bytes());
        b
    }

    fn tri_area(p: &[[f32; 3]], t: &[u32]) -> f32 {
        let a = Vec3::from_array(p[t[0] as usize]);
        let b = Vec3::from_array(p[t[1] as usize]);
        let c = Vec3::from_array(p[t[2] as usize]);
        (b - a).cross(c - a).length() * 0.5
    }

    fn leaf_area_and_bounds(subs: &[poz2_art::RgmSubmesh], mat: &str) -> (f32, Vec3, Vec3) {
        let (mut area, mut lo, mut hi) = (0.0, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for s in subs
            .iter()
            .filter(|s| s.material_name.eq_ignore_ascii_case(mat))
        {
            for t in s.indices.as_chunks::<3>().0 {
                area += tri_area(&s.positions, t);
                for &i in t {
                    let v = Vec3::from_array(s.positions[i as usize]);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        (area, lo, hi)
    }

    #[test]
    fn one_collapsed_leaf_card_becomes_three_crossed_quads_of_its_authored_size() {
        let c = [1.0, 2.0, -0.5];
        let verts = [
            (c, [0.8, 0.6], [120, 120]),
            (c, [0.8, -0.6], [120, 10]),
            (c, [-0.8, -0.6], [60, 10]),
            (c, [-0.8, 0.6], [60, 120]),
            // A root triangle that shares the buffer and has no offset.
            ([0.0, 0.0, 0.0], [0.0, 0.0], [0, 0]),
            ([1.0, 0.0, 0.0], [0.0, 0.0], [255, 0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0], [0, 255]),
        ];
        let buf = encode_v8(
            &[
                ("dam_01_scatter_01", vec![0, 1, 2, 2, 3, 0]),
                ("healthy_root", vec![4, 5, 6]),
                // The flattened state draws only once the hedge is crushed.
                ("wrecked_scatter_01", vec![0, 1, 2]),
            ],
            &verts,
            "foliage",
        );
        let data = parse_scatter_data(&buf).expect("usage-10 buffer parses");
        assert_eq!(data.material_name, "foliage");
        assert_eq!(data.offsets[0], [0.8, 0.6]);
        assert!((data.uvs[0][0] - 120.0 / 255.0).abs() < 1e-6);

        // As `RgmModel::parse` reads it, the card has no area at all.
        let collapsed: f32 = [[0u32, 1, 2], [2, 3, 0]]
            .iter()
            .map(|t| tri_area(&data.positions, t))
            .sum();
        assert_eq!(collapsed, 0.0);

        let sub = build_scatter_submesh(&data, "merged material-[hedge,foliage]").unwrap();
        // 3 planes × 2 card triangles + the root triangle; the wreck strip is dropped.
        assert_eq!(sub.indices.len() / 3, 7);
        let area: f32 = sub
            .indices
            .as_chunks::<3>().0.iter()
            .map(|t| tri_area(&sub.positions, t))
            .sum();
        // Three 1.6 m × 1.2 m planes plus the 0.5 m² root triangle.
        assert!((area - (3.0 * 1.6 * 1.2 + 0.5)).abs() < 1e-3, "area {area}");
        // Card planes come first (upright, upright, level: 4 corners each), then the root.
        let card: Vec<Vec3> = sub.positions[..12]
            .iter()
            .map(|p| Vec3::from_array(*p))
            .collect();
        // The parse mirrors the buffer into engine model space (relic `x` negates).
        let center = Vec3::new(-c[0], c[1], c[2]);
        for p in &card {
            assert!((p.y - center.y).abs() <= 0.6 + 1e-5);
            let horiz = Vec2::new(p.x - center.x, p.z - center.z).length();
            assert!(horiz <= 1.0 + 1e-5, "corner {p:?} stays within the card");
        }
        // Upright planes keep the texture upright: the corner with the smaller V is on top.
        let up0 = &sub.positions[..4];
        let top = (0..4)
            .max_by(|&a, &b| up0[a][1].total_cmp(&up0[b][1]))
            .unwrap();
        assert!(
            sub.uvs[top][1] < 0.1,
            "top corner samples the top of the leaf atlas"
        );
        // The level plane sits at the card centre height.
        assert!(
            sub.positions[8..12]
                .iter()
                .all(|p| (p[1] - c[1]).abs() < 1e-6)
        );
        assert_eq!(sub.positions[12], [0.0, 0.0, 0.0], "root kept as authored");
    }

    #[test]
    fn buffers_without_corner_offsets_are_left_to_the_regular_parse() {
        let verts = [
            ([0.0, 0.0, 0.0], [0.0, 0.0], [0, 0]),
            ([1.0, 0.0, 0.0], [0.0, 0.0], [255, 0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0], [0, 255]),
        ];
        let buf = encode_v8(&[("healthy_branches", vec![0, 1, 2])], &verts, "default");
        assert!(parse_scatter_data(&buf).is_none());
        assert!(is_flattened_scatter_strip("wrecked_branches"));
        assert!(!is_flattened_scatter_strip("dmg03_foliage_19"));
        assert!(!is_flattened_scatter_strip("dam_02_scatter_18"));
    }

    /// JD: "the hedgerows are too thin". Red Ball Express's Normandy hedgerows are
    /// `wild_hedge_01..04` and the `bush_row_*` / `bush_l_*` lines between fields. None is
    /// dropped by the blueprint or instance caps, none is scaled or mirrored, and their
    /// leaves are scatter cards that must load with real width.
    #[test]
    fn redball_express_hedgerows_load_full_leaf_geometry_with_their_authored_width() {
        let dir = std::path::Path::new(COH2_DIR);
        if !dir.join("RelicCoH2.module").is_file() {
            eprintln!("skip red ball hedgerow test: CoH2 install missing");
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let map =
            poz2_map::ScenarioMap::load_from_vfs(&vfs, "8p_redball_express/8p_redball_express")
                .expect("load red ball express");
        let placed = &map.placed_entities;
        let unique: HashSet<&str> = placed.iter().map(|p| p.ebp_name.as_str()).collect();
        assert!(
            unique.len() <= MAX_UNIQUE_BLUEPRINTS && placed.len() <= MAX_PLACED_INSTANCES,
            "red ball fits both caps: {} blueprints, {} placements",
            unique.len(),
            placed.len()
        );
        let is_hedgerow = |e: &str| {
            let l = e.to_ascii_lowercase();
            l.starts_with("wild_hedge") || l.starts_with("bush_row") || l.starts_with("bush_l_")
        };
        for p in placed.iter().filter(|p| is_hedgerow(&p.ebp_name)) {
            let (rot, scale) = rotation_and_scale(p);
            assert!(
                (scale - Vec3::ONE).abs().max_element() < 0.01,
                "{} is placed at its authored scale, got {scale:?}",
                p.ebp_name
            );
            assert!(rot.is_normalized(), "{} rotation", p.ebp_name);
        }

        let pre = PreloadedMapProps::load_for_map(&vfs, placed);
        let hedges: Vec<&str> = unique.iter().copied().filter(|e| is_hedgerow(e)).collect();
        assert!(
            hedges.len() >= 14,
            "red ball hedgerow blueprints {hedges:?}"
        );
        let index = BlueprintArtIndex::build(&vfs);
        for ebp in &hedges {
            let model = pre
                .models
                .get(*ebp)
                .unwrap_or_else(|| panic!("{ebp} loads (not dropped by the blueprint cap)"));
            let leaves = model
                .submeshes
                .iter()
                .find(|s| s.group_name == "scatter_cards")
                .unwrap_or_else(|| panic!("{ebp} has expanded leaf cards"));
            let mat = leaves.material_name.clone();
            let (area, lo, hi) = leaf_area_and_bounds(&model.submeshes, &mat);

            let rgm = index.resolve_rgm_path(&vfs, ebp).unwrap();
            let raw = RgmModel::parse(&vfs.read(&rgm).unwrap()).unwrap();
            let (raw_area, _, _) = leaf_area_and_bounds(&raw.submeshes, &mat);
            eprintln!(
                "{ebp}: leaf material {mat} area {raw_area:.2} -> {area:.1} m², leaves {:.1} x {:.1} x {:.1} m",
                hi.x - lo.x,
                hi.y - lo.y,
                hi.z - lo.z
            );
            assert!(
                raw_area < 0.01,
                "{ebp}: retail cards are collapsed in the raw parse"
            );
            let width = (hi.x - lo.x).max(hi.z - lo.z);
            if ebp.starts_with("wild_hedge") {
                assert!(area > 25.0, "{ebp}: leaf area {area:.1} m²");
                assert!(width > 5.0, "{ebp}: hedge leaf width {width:.1} m");
                assert!(
                    hi.y - lo.y > 2.5,
                    "{ebp}: hedge leaf height {:.1} m",
                    hi.y - lo.y
                );
            } else {
                assert!(area > 3.0, "{ebp}: leaf area {area:.1} m²");
                assert!(width > 2.5, "{ebp}: bush row leaf width {width:.1} m");
            }
            assert!(
                leaves
                    .indices
                    .as_chunks::<3>().0.iter()
                    .all(|t| tri_area(&leaves.positions, t) > 0.0),
                "{ebp}: no degenerate leaf triangles remain"
            );
        }
    }
}

/// #49: a winter map frosts plain props, and nothing that has its snow already or could not.
#[cfg(test)]
#[test]
fn frost_spares_snow_glass_leaves_and_water() {
    let fence = "data/art/environment/objects/fences/wood_fence_dif.rgt";
    let service = "data/art/environment/objects/service_crate/service_crate_dif.rgt";
    assert!(takes_frost(fence, "wood", "wood_fence_01", false));
    assert!(takes_frost(service, "crate", "service_crate", false), "`ice` is a word, not letters");
    for (tex, mat, ebp, foliage) in [
        ("data/art/environment/objects/fences/skins/winter/wood_fence_dif.rgt", "wood", "wood_fence_01", false),
        (fence, "window", "farmhouse", false),
        (fence, "leaves", "oak_tree", true),
        (fence, "interior", "farmhouse", false),
        (fence, "water", "well", false),
        (fence, "wood", "ice_block", false),
        ("", "wood", "wood_fence_01", false),
    ] {
        assert!(!takes_frost(tex, mat, ebp, foliage), "{ebp} {mat} {tex}");
    }
    assert!(FROST.iter().all(|c| (1.0..=1.25).contains(c)), "a breath of frost, not a coat of paint");
}
