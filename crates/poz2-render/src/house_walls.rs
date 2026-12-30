//! Milestone 85: the walls of a destructible building, with their windows cut out and their
//! trims painted on.
//!
//! JD, on Rails and Metal: "I did notice a couple of buildings with the wrong textures". Part
//! of it was the wrong slice of the building set ([`crate::props`]). The rest was a whole
//! layer nobody read: a retail wall is a flat panel over its windows, and the building set's
//! decal sheet, laid over it with a second set of texture coordinates, cuts the openings and
//! paints the trims, signs and grime (7 to 18% of all outer wall is opening, 8 to 29% is
//! painted). Without it every wall was a blank slab of brick with its window frames buried
//! behind it.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use poz2_art::{RgmDecalSheet, RgmModel, RgtTexture};

use crate::engine_helpers::add_shader;
use crate::props::{self, MipMode};
use crate::texture_pack::Sheet;
use crate::texture_upload::{TextureStore, make_each};

const HOUSE_WALL_SHADER: Handle<Shader> = crate::handle_from_u128(0x850A_11D0_0525_4C3E_9B7F_61D2_A4E8_330C);
const HOUSE_WALL_WESL: &str = include_str!("house_wall.wesl");
/// The walls' depth and normals for ambient occlusion, with the same openings.
const HOUSE_WALL_PREPASS_SHADER: Handle<Shader> = crate::handle_from_u128(0x940A_11D0_0525_4C3E_9B7F_61D2_A4E8_330D);
const HOUSE_WALL_PREPASS_WESL: &str = include_str!("house_wall_prepass.wesl");

/// Sheet alpha below this is an opening: retail stores 0 there and about one half where the
/// wall shows its own texture.
pub(crate) const OPENING_BELOW: f32 = 0.25;
/// Roughness of the painted trims, signs and grime: all of them matt.
const PAINT_ROUGHNESS: f32 = 0.85;
/// The sheets' normal maps are kept to this size; at 32 texels a metre they still show every
/// board of a shutter.
const SHEET_NORMALS_MAX_DIM: u32 = 2048;

/// Registers the wall material and its shader. Add after `DefaultPlugins`.
pub struct HouseWallPlugin;

impl Plugin for HouseWallPlugin {
    fn build(&self, app: &mut App) {
        let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
        add_shader(&mut shaders, &HOUSE_WALL_SHADER, HOUSE_WALL_WESL, "house_wall.wesl");
        add_shader(&mut shaders, &HOUSE_WALL_PREPASS_SHADER, HOUSE_WALL_PREPASS_WESL, "house_wall_prepass.wesl");
        // A wall casts its shadow like any other prop.
        app.add_plugins(MaterialPlugin::<HouseWallMaterial>::default());
    }
}

/// A [`StandardMaterial`] of the panel's substance with its building set's decal sheet over it.
pub type HouseWallMaterial = ExtendedMaterial<StandardMaterial, HouseWallExt>;

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct HouseWallExt {
    /// `HouseWallParams` of the shader: how much of the sheet's colour shows (1 on the outer
    /// face of a wall, 0 on the inner), [`OPENING_BELOW`], [`PAINT_ROUGHNESS`], and how worn the
    /// house is, 0 to 1 ([`crate::building_wear`]).
    #[uniform(100)]
    pub params: Vec4,
    /// The sheet's colour, and in alpha what a wall shows there ([`RgmDecalSheet`]).
    #[texture(101)]
    #[sampler(102)]
    pub sheet: Handle<Image>,
    #[texture(103)]
    pub normals: Handle<Image>,
}

impl MaterialExtension for HouseWallExt {
    fn fragment_shader() -> ShaderRef {
        HOUSE_WALL_SHADER.into()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        HOUSE_WALL_PREPASS_SHADER.into()
    }
}

/// One uploaded decal sheet.
#[derive(Clone, Debug)]
pub(crate) struct SheetImages {
    pub sheet: Handle<Image>,
    pub normals: Handle<Image>,
}

impl SheetImages {
    /// What this sheet lays over a wall: its paint and openings on the outer face
    /// (`inside` false), only the openings on the inner one.
    pub fn over(&self, inside: bool) -> HouseWallExt {
        HouseWallExt {
            params: Vec4::new(if inside { 0.0 } else { 1.0 }, OPENING_BELOW, PAINT_ROUGHNESS, 0.0),
            sheet: self.sheet.clone(),
            normals: self.normals.clone(),
        }
    }
}

/// Uploads every decal sheet the panels of `models` name, by the sheet. A sheet whose colour
/// or alpha is not in `textures` is left out: its walls are drawn plain. The sheets' files
/// are taken out of `textures`, except one another material also draws (`keep`).
pub(crate) fn upload_sheets(
    models: &HashMap<String, RgmModel>,
    textures: &mut HashMap<String, RgtTexture>,
    keep: impl Fn(&str) -> bool,
    images: &mut dyn TextureStore,
) -> HashMap<RgmDecalSheet, SheetImages> {
    let mut wanted: Vec<(&RgmDecalSheet, [String; 2], Option<String>)> = Vec::new();
    for sheet in models.values().flat_map(|m| m.materials.values()).filter_map(|m| m.decals.as_deref()) {
        if wanted.iter().any(|w| w.0 == sheet) {
            continue;
        }
        let path = |r: &Option<String>| r.as_deref().and_then(|r| props::texture_key(textures, r));
        if let (Some(dif), Some(alp)) = (path(&sheet.diffuse_tex), path(&sheet.alpha_tex)) {
            wanted.push((sheet, [dif, alp], path(&sheet.normal_tex)));
        }
    }
    // Two sheets are up to 2048 × 4096 texels each: decode and filter them side by side.
    let shared: &HashMap<String, RgtTexture> = textures;
    let mut out = HashMap::new();
    let finish = images.finish();
    make_each(
        wanted.iter().collect(),
        |(sheet, [dif, alp], nrm)| {
            let normals = nrm.as_ref().map(|n| sheet_normals(&shared[n]));
            Some((
                sheet,
                finish.finish(sheet_image(&shared[dif], &shared[alp])?, Sheet::Alpha(None)),
                finish.finish(normals.unwrap_or_else(flat_normals), Sheet::Pair),
            ))
        },
        |(sheet, colour, normals)| {
            out.insert((*sheet).clone(), SheetImages { sheet: images.put(colour), normals: images.put(normals) });
        },
    );
    let used: Vec<String> = wanted.into_iter().flat_map(|(_, two, nrm)| two.into_iter().chain(nrm)).collect();
    for path in used.iter().filter(|p| !keep(p)) {
        textures.remove(path);
    }
    out
}

/// The sheet's colour with its `_alp` in the alpha channel.
pub(crate) fn sheet_image(dif: &RgtTexture, alp: &RgtTexture) -> Option<Image> {
    let (w, h) = (dif.width as usize, dif.height as usize);
    let mut rgba = dif.decode_rgba8();
    let cover = alp.decode_rgba8();
    if w == 0 || h == 0 || rgba.len() < w * h * 4 || cover.len() < (alp.width * alp.height * 4) as usize {
        return None;
    }
    rgba.truncate(w * h * 4);
    let alpha = |x: usize, y: usize| {
        let (sx, sy) = (x * alp.width as usize / w, y * alp.height as usize / h);
        cover[(sy * alp.width as usize + sx) * 4 + 3]
    };
    // Where nothing is painted the colour file holds black or scraps of other art: carry the
    // paint's own colour a few texels out, so that no dark line frames a sign or a shutter.
    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        px[3] = if alpha(i % w, i / w) > 140 { 255 } else { 0 };
    }
    props::bleed_cutout_rgb(&mut rgba, w, h);
    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        px[3] = alpha(i % w, i / w);
    }
    let mut img = Image::new(
        Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    props::attach_mip_chain(&mut img, MipMode::Color);
    img.sampler = props::repeating_sampler();
    Some(img)
}

fn sheet_normals(nrm: &RgtTexture) -> Image {
    let un = poz2_art::pbr::unpack_normal_map(nrm);
    let mut img = props::normal_image_rg8(un.width, un.height, un.normal_rgba);
    props::drop_top_mips(&mut img, SHEET_NORMALS_MAX_DIM);
    img
}

fn flat_normals() -> Image {
    props::normal_image_rg8(4, 4, [128, 128, 255, 255].repeat(16))
}

/// One mesh for all the panels of a building that wear the same material.
///
/// A house is 24 to 440 panels and each was an entity and a draw call of its own, in the
/// picture and again in every shadow map. Nothing tells them apart once they are placed.
pub(crate) fn join_panels(submeshes: Vec<poz2_art::RgmSubmesh>) -> Vec<poz2_art::RgmSubmesh> {
    let mut out: Vec<poz2_art::RgmSubmesh> = Vec::with_capacity(submeshes.len());
    let mut joined: HashMap<String, usize> = HashMap::new();
    for sub in submeshes {
        let fits = sub.group_name == "panels" && sub.joint_indices.is_empty() && sub.uvs1.len() == sub.positions.len();
        if !fits {
            out.push(sub);
            continue;
        }
        let Some(&at) = joined.get(&sub.material_name.to_ascii_lowercase()) else {
            joined.insert(sub.material_name.to_ascii_lowercase(), out.len());
            out.push(sub);
            continue;
        };
        let into = &mut out[at];
        let base = into.positions.len() as u32;
        into.indices.extend(sub.indices.iter().map(|i| i + base));
        into.positions.extend(sub.positions);
        into.normals.extend(sub.normals);
        into.uvs.extend(sub.uvs);
        into.uvs1.extend(sub.uvs1);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use bevy::ecs::world::CommandQueue;
    use bevy::render::render_resource::{ShaderModuleDescriptor, ShaderSource};
    use poz2_art::BlueprintArtIndex;
    use poz2_map::PlacedEntity;

    use super::*;
    use crate::building_texture_audit::{building_maps, modded_vfs};
    use crate::test_pictures::Stage;
    use crate::props::{MapPropVisual, PreloadedMapProps, PropArt};
    use crate::terrain::m43_tests::{compose, gpu};

    /// The bevy_pbr items `house_wall.wesl` imports, so naga can type-check our own code.
    const BEVY_STUBS: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv_b: vec2<f32>,
    @location(4) world_tangent: vec4<f32>,
}
struct FragmentOutput {
    @location(0) color: vec4<f32>,
}
struct StandardMaterial {
    base_color: vec4<f32>,
    perceptual_roughness: f32,
    metallic: f32,
    flags: u32,
}
struct PbrInput {
    material: StandardMaterial,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    N: vec3<f32>,
}
struct View {
    clip_from_world: mat4x4<f32>,
    mip_bias: f32,
}
@group(0) @binding(0) var<uniform> view: View;
fn pbr_input_from_standard_material(in: VertexOutput, is_front: bool) -> PbrInput {
    var p: PbrInput;
    p.world_position = in.world_position;
    p.world_normal = in.world_normal;
    p.N = in.world_normal;
    return p;
}
fn apply_pbr_lighting(in: PbrInput) -> vec4<f32> {
    return in.material.base_color;
}
fn main_pass_post_lighting_processing(pbr_input: PbrInput, input_color: vec4<f32>) -> vec4<f32> {
    return input_color;
}
"#;

    fn source() -> String {
        compose(&format!("{HOUSE_WALL_WESL}\n{BEVY_STUBS}"), &[])
    }

    /// The wall shader goes through naga's front end and validator, then the DirectX 12 and
    /// Vulkan back ends the Windows and Linux clients use, and compiles on this machine's GPU.
    #[test]
    fn m85_house_wall_shader_compiles_for_dx12_and_vulkan() {
        use naga::back::{hlsl, spv};
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let src = source();
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        let info = Validator::new(ValidationFlags::all(), Capabilities::default())
            .validate(&module)
            .unwrap_or_else(|e| panic!("naga validation failed: {e:?}"));
        for model in [hlsl::ShaderModel::V5_1, hlsl::ShaderModel::V6_0] {
            let options = hlsl::Options { shader_model: model, ..Default::default() };
            let mut out = String::new();
            let reflection = hlsl::Writer::new(&mut out, &options, &hlsl::PipelineOptions::default()).write(&module, &info, None).expect("HLSL");
            assert_eq!(reflection.entry_point_names.len(), 1);
            assert!(out.contains("discard"), "{model:?}: the openings are cut");
        }
        let words = spv::write_vec(&module, &info, &spv::Options::default(), None).expect("SPIR-V");
        assert_eq!(words[0], 0x0723_0203);
        // The bindings are the ones the Rust side declares.
        let bound: Vec<u32> = src
            .lines()
            .filter_map(|l| l.trim().strip_prefix("@group(3) @binding("))
            .map(|rest| rest[..rest.find(')').unwrap()].parse().unwrap())
            .collect();
        assert_eq!(bound, vec![100, 101, 102, 103]);
        let Some(device) = gpu() else {
            eprintln!("skipping the GPU compile: no wgpu adapter");
            return;
        };
        let compiled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            device.create_and_validate_shader_module(ShaderModuleDescriptor {
                label: Some("house_wall (m85 test)"),
                source: ShaderSource::Wgsl(src.into()),
            })
        }));
        assert!(compiled.is_ok(), "house_wall.wesl failed to compile (see the wgpu error above)");
    }

    fn rgba(w: u32, h: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> RgtTexture {
        let data = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| texel(x, y)).collect();
        RgtTexture { width: w, height: h, format: poz2_art::RgtPixelFormat::Rgba8, data }
    }

    /// The real thing: Bevy's own renderer draws five walls, each of four strips (an opening,
    /// the bare substance, half paint, full paint), and the picture is read back. The walls
    /// differ in the way their paint leans; the sun stands low on the right.
    #[test]
    fn m85_a_wall_is_drawn_with_its_opening_its_substance_and_its_paint() {
        use bevy::mesh::{Indices, PrimitiveTopology};
        const ROWS: u32 = 5;
        let Some(mut stage) = Stage::new(64, 16 * ROWS, |app| {
            app.add_plugins(HouseWallPlugin);
        }) else {
            return;
        };

        let world = stage.app.world_mut();
        world.insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 300.0, ..default() });
        let sheet = sheet_image(
            &rgba(64, 16, |_, _| [20, 20, 250, 255]),
            &rgba(64, 16, |x, _| [0, 0, 0, [0, 128, 191, 255][(x / 16) as usize]]),
        )
        .unwrap();
        let mut images = world.resource_mut::<Assets<Image>>();
        let sheet = images.add(sheet);
        let green = images.add(props::prop_linear_image(4, 4, [40, 230, 40, 255].repeat(16), MipMode::Linear));
        // Paint that lies flat, leans along +U, -U, +V and -V.
        let leans = [[128, 128], [216, 128], [40, 128], [128, 216], [128, 40]]
            .map(|[x, y]| images.add(props::normal_image_rg8(4, 4, [x, y, 200, 255].repeat(16))));
        for (row, normals) in leans.into_iter().enumerate() {
            let top = 0.5 * ROWS as f32 - row as f32;
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[-2.0, top, 0.0], [2.0, top, 0.0], [2.0, top - 1.0, 0.0], [-2.0, top - 1.0, 0.0]],
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [0.0, 1.0]]);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
            mesh.insert_indices(Indices::U32(vec![0, 2, 1, 0, 3, 2]));
            mesh.generate_tangents().unwrap();
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            let material = world.resource_mut::<Assets<HouseWallMaterial>>().add(HouseWallMaterial {
                base: StandardMaterial { base_color_texture: Some(green.clone()), perceptual_roughness: 0.9, ..default() },
                extension: SheetImages { sheet: sheet.clone(), normals }.over(false),
            });
            world.spawn((Mesh3d(mesh), MeshMaterial3d(material)));
        }
        world.spawn((
            DirectionalLight { illuminance: 3_000.0, ..default() },
            Transform::from_xyz(3.0, -2.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        let camera = stage.look(Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y), 4.0, ROWS as f32);
        let picture = stage.shoot();
        // Middle of strip `s` of wall `row`.
        let at = |row: u32, s: u32| picture.at(s * 16 + 8, row * 16 + 8);
        for row in 0..ROWS {
            println!("wall {row}: {:?} {:?} {:?} {:?}", at(row, 0), at(row, 1), at(row, 2), at(row, 3));
        }
        assert_eq!(at(0, 0), [0, 0, 0], "the sky shows through the window");
        let (bare, half, paint) = (at(0, 1), at(0, 2), at(0, 3));
        assert!(bare[1] > 60 && bare[1] > bare[2] * 2, "bare wall is its substance: {bare:?}");
        assert!(paint[2] > 60 && paint[2] > paint[1] * 2, "paint is the sheet's colour: {paint:?}");
        assert!(half[1] < bare[1] && half[1] > paint[1] && half[2] > bare[2] && half[2] < paint[2], "half and half: {half:?}");
        // The sun is on the right and low: paint that leans right (+U) or down (+V) is lit.
        assert!(at(1, 3)[2] > at(2, 3)[2] + 20, "+U {:?} against -U {:?}", at(1, 3), at(2, 3));
        assert!(at(3, 3)[2] > at(4, 3)[2] + 20, "+V {:?} against -V {:?}", at(3, 3), at(4, 3));
        assert_eq!(at(1, 1), at(2, 1), "the bare wall keeps its own relief");

        // v0.94: with ambient occlusion the depth of the scene is drawn first. The window is a
        // hole in that as well, or nothing behind it would show.
        let world = stage.app.world_mut();
        let card = world.resource_mut::<Assets<Mesh>>().add(Rectangle::new(8.0, 8.0));
        let red = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.0, 0.0),
            unlit: true,
            ..default()
        });
        world.spawn((Mesh3d(card), MeshMaterial3d(red), Transform::from_xyz(0.0, 0.0, -1.0)));
        crate::ambient_occlusion::set_ambient_occlusion(
            &mut world.commands().entity(camera),
            true,
            crate::graphics_presets::Smoothing::Samples,
        );
        world.flush();
        let picture = stage.shoot();
        let (window, paint) = (picture.at(8, 8), picture.at(3 * 16 + 8, 8));
        assert!(window[0] > 200 && window[1] < 20, "the room shows through the window: {window:?}");
        assert!(paint[2] > 60 && paint[2] > paint[1] * 2, "and the wall is still painted: {paint:?}");
    }

    /// What the shader shows at `uv` of a sheet: `None` in an opening, else how much of the
    /// sheet's colour covers the wall.
    fn shown(img: &Image, uv: Vec2) -> Option<f32> {
        let (w, h) = (img.texture_descriptor.size.width as usize, img.texture_descriptor.size.height as usize);
        let x = ((uv.x.rem_euclid(1.0) * w as f32) as usize).min(w - 1);
        let y = ((uv.y.rem_euclid(1.0) * h as f32) as usize).min(h - 1);
        let a = f32::from(crate::engine_helpers::pixels(img)[(y * w + x) * 4 + 3]) / 255.0;
        (a >= OPENING_BELOW).then(|| (a * 2.0 - 1.0).clamp(0.0, 1.0))
    }

    /// The windows of the barracks and the brick hut on Rails and Metal, and of a house of
    /// every other set, are open: retail's flat wall panel no longer covers the frame behind
    /// it, and the trims and signs of the sheet are painted on the walls and not on the roofs.
    #[test]
    fn m85_walls_open_at_their_windows_and_wear_their_trims() {
        let Some(vfs) = modded_vfs() else { return };
        let index = BlueprintArtIndex::build(&vfs);
        for (ebp, open, painted) in [
            ("wood_3x2_barracks_01", 0.08..0.20, 0.08..0.30),
            ("wood_3x2_barracks_03", 0.06..0.20, 0.05..0.30),
            ("brick01_1x1_01", 0.15..0.35, 0.05..0.40),
            ("log_wooden_2x3x1_cottage_01", 0.04..0.15, 0.03..0.30),
            ("brick01_3x2x3_01", 0.03..0.15, 0.08..0.35),
            ("multisub_3x3x2_01", 0.04..0.20, 0.10..0.45),
        ] {
            let PropArt::Drawn(model) = crate::props::load_prop_art(&vfs, &index, ebp) else {
                panic!("{ebp} draws");
            };
            let mut sheets: HashMap<RgmDecalSheet, Image> = HashMap::new();
            // Per material: wall sampled, open, painted.
            let mut area: BTreeMap<String, [f32; 3]> = BTreeMap::new();
            for sub in model.submeshes.iter().filter(|s| s.group_name == "panels") {
                let name = sub.material_name.to_ascii_lowercase();
                let sheet = model.materials[&name].decals.as_deref().unwrap_or_else(|| panic!("{ebp}: {name} has a sheet"));
                let img = sheets.entry(sheet.clone()).or_insert_with(|| {
                    let read = |r: &Option<String>| {
                        let path = crate::props::resolve_prop_rgt(&vfs, r.as_deref().unwrap()).unwrap();
                        crate::props::read_prop_rgt(&vfs, &path).unwrap()
                    };
                    sheet_image(&read(&sheet.diffuse_tex), &read(&sheet.alpha_tex)).expect("the sheet decodes")
                });
                assert_eq!(sub.uvs1.len(), sub.positions.len(), "{ebp}: {} is placed on the sheet", sub.name);
                let row = area.entry(name).or_default();
                for t in sub.indices.as_chunks::<3>().0 {
                    let p = [0, 1, 2].map(|k| Vec3::from_array(sub.positions[t[k] as usize]));
                    let uv = [0, 1, 2].map(|k| Vec2::from_array(sub.uvs1[t[k] as usize]));
                    let m2 = 0.5 * (p[1] - p[0]).cross(p[2] - p[0]).length();
                    for i in 0..60 {
                        let (a, b) = ((i as f32 * 0.754_877_7).fract(), (i as f32 * 0.569_840_3).fract());
                        let (a, b) = if a + b > 1.0 { (1.0 - a, 1.0 - b) } else { (a, b) };
                        row[0] += m2;
                        match shown(img, uv[0] + (uv[1] - uv[0]) * a + (uv[2] - uv[0]) * b) {
                            None => row[1] += m2,
                            Some(cover) if cover > 0.1 => row[2] += m2,
                            Some(_) => {}
                        }
                    }
                }
            }
            let share = |pick: &dyn Fn(&str) -> bool, k: usize| {
                let (part, all) = area.iter().filter(|(n, _)| pick(n)).fold((0.0, 0.0), |s, (_, r)| (s.0 + r[k], s.1 + r[0]));
                part / f32::max(all, 1e-6)
            };
            let wall = |n: &str| n.contains("wall");
            let flat = |n: &str| n.contains("roof") || n.contains("floor");
            println!("{ebp}: {:.1}% of the walls open, {:.1}% painted; roofs and floors {:.1}% / {:.1}%",
                share(&wall, 1) * 100.0, share(&wall, 2) * 100.0, share(&flat, 1) * 100.0, share(&flat, 2) * 100.0);
            assert!(open.contains(&share(&wall, 1)), "{ebp}: {:.3} of the walls are open", share(&wall, 1));
            assert!(painted.contains(&share(&wall, 2)), "{ebp}: {:.3} of the walls are painted", share(&wall, 2));
            assert!(share(&flat, 1) < 0.02 && share(&flat, 2) < 0.03, "{ebp}: roofs and floors stay whole");
        }
    }

    #[test]
    fn m85_the_inner_face_is_open_where_the_outer_is_and_unpainted() {
        let sheet = SheetImages { sheet: Handle::default(), normals: Handle::default() };
        let (out, inside) = (sheet.over(false), sheet.over(true));
        assert_eq!((out.params.x, inside.params.x), (1.0, 0.0), "paint only on the outside");
        assert_eq!(out.params.y, inside.params.y, "both faces open at the same alpha");
    }

    #[test]
    fn m85_joined_panels_keep_every_triangle_and_material() {
        let panel = |name: &str, material: &str, at: f32| poz2_art::RgmSubmesh {
            name: name.into(),
            group_name: if name.starts_with("Panel") { "panels".into() } else { "frames".into() },
            material_name: material.into(),
            part_kind: poz2_art::MeshPartKind::Body,
            pivot: [0.0; 3],
            positions: vec![[at, 0.0, 0.0], [at + 1.0, 0.0, 0.0], [at, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[at, 0.0]; 3],
            uvs1: vec![[0.0, at]; 3],
            own_share: Vec::new(),
            indices: vec![0, 1, 2],
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        };
        let out = join_panels(vec![
            panel("Panel_001_geo", "Brick", 0.0),
            panel("window", "brick", 5.0),
            panel("Panel_002_geo", "roof", 1.0),
            panel("Panel_003_geo", "brick", 2.0),
        ]);
        let of: Vec<(&str, usize)> = out.iter().map(|s| (s.material_name.as_str(), s.indices.len() / 3)).collect();
        assert_eq!(of, [("Brick", 2), ("brick", 1), ("roof", 1)], "the frame is no panel");
        assert_eq!(out[0].indices, [0, 1, 2, 3, 4, 5]);
        assert_eq!(out[0].positions[3], [2.0, 0.0, 0.0]);
        assert_eq!((out[0].uvs[3], out[0].uvs1[3]), ([2.0, 0.0], [0.0, 2.0]));
        assert_eq!(out[0].normals.len(), 6);
    }

    /// Spawned as the client spawns them, every wall of every building on Rails and Metal is
    /// drawn with its set's sheet, and a building is a handful of draws, not hundreds.
    #[test]
    fn m85_rails_and_metal_buildings_spawn_with_their_sheets() {
        let Some(vfs) = modded_vfs() else { return };
        let maps = building_maps(&vfs);
        let Some((name, placed)) = maps.iter().find(|m| m.0.contains("rails")) else {
            eprintln!("skipping: no Rails and Metal map is installed");
            return;
        };
        let index = BlueprintArtIndex::build(&vfs);
        let mut panels: HashMap<u32, usize> = HashMap::new();
        let mut placements: Vec<PlacedEntity> = Vec::new();
        for ebp in placed {
            let PropArt::Drawn(model) = crate::props::load_prop_art(&vfs, &index, ebp) else { continue };
            let n = model.submeshes.iter().filter(|s| s.group_name == "panels").count();
            if n > 0 {
                let id = placements.len() as u32 + 1;
                panels.insert(id, n);
                placements.push(PlacedEntity {
                    id,
                    ebp_name: ebp.clone(),
                    basis_x: [1.0, 0.0, 0.0],
                    basis_y: [0.0, 1.0, 0.0],
                    basis_z: [0.0, 0.0, 1.0],
                    pos: [id as f32 * 40.0, 0.0, 0.0],
                });
            }
        }
        assert!(placements.len() >= 5, "{name}: {} kinds of building", placements.len());
        let mut pre = PreloadedMapProps::load_for_map(&vfs, &placements);
        let mut world = World::new();
        let mut queue = CommandQueue::default();
        let mut walls: Assets<HouseWallMaterial> = Assets::default();
        let mut images: Assets<Image> = Assets::default();
        let mut meshes: Assets<Mesh> = Assets::default();
        crate::props::spawn_map_props(
            &mut Commands::new(&mut queue, &world),
            &mut pre.textures,
            &mut pre.models,
            &placements,
            &mut meshes,
            &mut Assets::default(),
            &mut walls,
            &mut images,
            crate::props::PropLook::full(false),
        );
        queue.apply(&mut world);
        let mut parts: HashMap<u32, usize> = HashMap::new();
        let mut seen: HashSet<AssetId<HouseWallMaterial>> = HashSet::new();
        for (vis, mesh, mat) in world.query::<(&MapPropVisual, &Mesh3d, &MeshMaterial3d<HouseWallMaterial>)>().iter(&world) {
            *parts.entry(vis.entity_id).or_default() += 1;
            let mesh = meshes.get(&mesh.0).unwrap();
            assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some(), "a wall is placed on its sheet");
            assert!(mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(), "a wall has its relief");
            if seen.insert(mat.0.id()) {
                let m = walls.get(&mat.0).unwrap();
                let base = m.base.base_color_texture.as_ref().and_then(|h| images.get(h)).expect("a wall has its substance");
                assert_eq!(base.texture_descriptor.size.width, 1024);
                let sheet = images.get(&m.extension.sheet).expect("a wall has its sheet");
                assert!(sheet.texture_descriptor.size.width >= 2048 && sheet.texture_descriptor.mip_level_count >= 11);
                let normals = images.get(&m.extension.normals).expect("and its relief");
                assert!([base, sheet, normals].into_iter().all(crate::texture_upload::is_for_the_card_alone));
            }
        }
        let (packed, drawn): (usize, usize) = panels.iter().fold((0, 0), |s, (id, n)| (s.0 + n, s.1 + parts.get(id).copied().unwrap_or(0)));
        println!("{name}: {} kinds of building, {packed} panels in {drawn} draws, {} wall materials", panels.len(), seen.len());
        for id in panels.keys() {
            assert!((2..=8).contains(&parts.get(id).copied().unwrap_or(0)), "building {id}: {parts:?}");
        }
    }
}
