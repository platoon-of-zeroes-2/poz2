//! Milestone 85: structures seated in the ground.
//!
//! Every retail base structure, bunker and sandbag wall ends in a skirt: earth banked up
//! against its foot, and a rim that goes up to a metre into the ground so that it still
//! closes where the ground falls away. The model says point by point how much of the
//! structure's own surface shows there over the ground's ([`poz2_art::RgmSubmesh::own_share`],
//! retail's `coh2_terrainblend`), and nobody read it: the banks were drawn as hard-edged
//! plates of canvas and concrete, and because those looked wrong on a slope the rims were
//! cut off 15 cm down, which left the structure floating wherever the ground fell further
//! (a quarter of the base sites of the ranked maps).
//!
//! [`take_skirt`] cuts the skirt out of a part when it is uploaded. Wherever that part is
//! drawn, [`seat_parts`] hangs the skirt on it, and [`dress_skirts`] gives it the ground's
//! own material (the `COH2_SEATED` variant of `coh2_terrain.wesl`) with whatever is painted
//! on the ground there ([`PaintPatches`]).

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline};
use bevy::prelude::*;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::mesh::{MeshVertexBufferLayoutRef, PrimitiveTopology, VertexAttributeValues};
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension,
    TextureFormat,
};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::shader::ShaderRef;
use bevy::transform::TransformSystems;
use poz2_art::RgmSubmesh;

use crate::TerrainSurface;
use crate::terrain::{self, Coh2TerrainExt, Coh2TerrainGpuParams, Coh2TerrainMaterial};

/// Shader def that switches `coh2_terrain.wesl` to the foot of a structure.
const SEATED_SHADER_DEF: &str = "COH2_SEATED";
/// Relief of 1 in the relief map: the ground's shade runs from 0.45 to 1.05.
const RELIEF_SPAN: f32 = 1.25;
/// Anything of a structure deeper than this never shows: under a base the ground falls by
/// 0.95 m at the worst site of the ranked maps. Retail keeps spare parts down there.
pub(crate) const BURIED_FROM_M: f32 = -1.3;

/// Registers the seated material and hangs the skirts on what is drawn. Add after
/// [`terrain::Coh2TerrainPlugin`], whose shader it uses.
pub struct SeatedPlugin;

impl Plugin for SeatedPlugin {
    fn build(&self, app: &mut App) {
        // In the prepass ambient occlusion reads, with the structure's own shape; and a sandbag
        // wall casts its shadow to the ground.
        app.add_plugins(MaterialPlugin::<SeatedMaterial>::default());
        hang_skirts(app);
    }
}

/// The plugin without what draws the skirts.
pub(crate) fn hang_skirts(app: &mut App) {
    app.init_resource::<SkirtMeshes>()
        .init_resource::<PaintPatches>()
        .init_resource::<Ground>()
        .add_systems(
            PostUpdate,
            (
                (take_ground, seat_parts).chain().before(TransformSystems::Propagate),
                dress_skirts.after(TransformSystems::Propagate).before(bevy::asset::AssetEventSystems),
            ),
        );
}

/// The structure's own [`StandardMaterial`] going over into the ground of the map.
pub type SeatedMaterial = ExtendedMaterial<StandardMaterial, SeatedExt>;

/// The terrain's own bindings ([`Coh2TerrainExt`]), then what a skirt needs besides.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct SeatedExt {
    #[uniform(100)]
    pub params: Coh2TerrainGpuParams,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub dif: Handle<Image>,
    #[texture(103, dimension = "2d_array")]
    #[sampler(104)]
    pub nrm: Handle<Image>,
    #[texture(105, dimension = "2d_array")]
    #[sampler(106)]
    pub spc: Handle<Image>,
    #[texture(107, dimension = "2d_array")]
    #[sampler(108)]
    pub weights: Handle<Image>,
    #[texture(109)]
    #[sampler(110)]
    pub wetness: Handle<Image>,
    /// `SeatedGpuParams` of the shader, where `relief` and `paint` lie: world xz of the
    /// corner, then 1 / the size in metres (zero: there is none).
    #[uniform(111)]
    pub rects: [Vec4; 2],
    /// The terrain mesh's vertex shade ([`relief_image`]).
    #[texture(112)]
    pub relief: Handle<Image>,
    /// What lies painted on the ground ([`PaintPatch`]).
    #[texture(113)]
    #[sampler(114)]
    pub paint: Handle<Image>,
}

impl MaterialExtension for SeatedExt {
    fn fragment_shader() -> ShaderRef {
        terrain::COH2_TERRAIN_SHADER_HANDLE.into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push(SEATED_SHADER_DEF.into());
        }
        crate::plain_ground::may_be_plain(descriptor);
        Ok(())
    }
}

/// The skirt that belongs to a part's mesh.
#[derive(Resource, Default)]
pub(crate) struct SkirtMeshes(pub HashMap<AssetId<Mesh>, Handle<Mesh>>);

/// A picture of what lies on a piece of ground: roads, tracks, worn earth. Its colour is
/// premultiplied by its cover.
#[derive(Clone, Debug)]
pub(crate) struct PaintPatch {
    /// World xz of its corner, and its size in metres.
    pub corner: Vec2,
    pub size: Vec2,
    pub image: Handle<Image>,
}

/// The painted pieces of ground that structures stand on, by a number that is never used
/// twice.
#[derive(Resource, Default)]
pub(crate) struct PaintPatches {
    list: Vec<(u32, PaintPatch)>,
    last: u32,
}

impl PaintPatches {
    pub fn add(&mut self, patch: PaintPatch) -> u32 {
        self.last += 1;
        self.list.push((self.last, patch));
        self.last
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    pub fn remove(&mut self, id: u32) {
        self.list.retain(|p| p.0 != id);
    }

    /// The patch that `at` lies deepest in.
    fn under(&self, at: Vec2) -> Option<&(u32, PaintPatch)> {
        let depth = |p: &PaintPatch| {
            let from = at - p.corner;
            from.min(p.size - from).min_element()
        };
        self.list
            .iter()
            .map(|p| (depth(&p.1), p))
            .filter(|(d, _)| *d > 0.0)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| p)
    }
}

/// The ground of the map being played, as the skirts wear it.
#[derive(Resource, Default)]
pub(crate) struct Ground {
    /// The terrain's layers, its vertex shade and where that lies. `None` on a map without
    /// ground layers: skirts then wear the structure's own surface.
    layers: Option<(Coh2TerrainExt, Handle<Image>, Vec4)>,
    unpainted: Handle<Image>,
    /// One material for each surface on each patch (0: none).
    worn: HashMap<(AssetId<StandardMaterial>, u32), Handle<SeatedMaterial>>,
}

impl Ground {
    /// Lets go of the map's ground, and of what wore it.
    pub fn leave(&mut self) {
        self.layers = None;
        self.worn.clear();
    }
}

/// A part that has a skirt, and the entity that draws it.
#[derive(Component)]
pub(crate) struct Seated(Entity);

/// The skirt of a part, a child of it.
#[derive(Component)]
pub(crate) struct Skirt {
    /// The material the part wears just now (its own, a charred one, a placement ghost's).
    own: Handle<StandardMaterial>,
    /// It wears the material that goes with `own` and the ground it stands on.
    dressed: bool,
}

impl Skirt {
    /// A piece of earth with no part it belongs to; `own` shows where the map has no ground
    /// layers to wear.
    pub fn of(own: Handle<StandardMaterial>) -> Self {
        Self { own, dressed: false }
    }
}

/// Puts `sub` where it stands (`shift` up) and leaves out what no map ever bares.
pub(crate) fn bury(sub: &mut RgmSubmesh, shift: f32) {
    for p in &mut sub.positions {
        p[1] += shift;
    }
    let shown = |t: &&[u32; 3]| t.iter().any(|&i| sub.positions[i as usize][1] > BURIED_FROM_M);
    let kept: Vec<u32> = sub.indices.as_chunks::<3>().0.iter().filter(shown).flatten().copied().collect();
    if kept.len() < sub.indices.len() {
        *sub = part_of(sub, kept);
    }
}

/// Cuts out of `sub` every triangle that shows any of the ground, and returns them. What is
/// left is all the structure's own and drawn as ever.
pub(crate) fn take_skirt(sub: &mut RgmSubmesh) -> Option<RgmSubmesh> {
    if sub.own_share.is_empty() || sub.own_share.len() != sub.positions.len() {
        return None;
    }
    let own = |t: &[u32; 3]| t.iter().all(|&i| sub.own_share[i as usize] == 255);
    let (own, ground): (Vec<[u32; 3]>, Vec<[u32; 3]>) = sub.indices.as_chunks().0.iter().copied().partition(own);
    if ground.is_empty() {
        return None;
    }
    let skirt = part_of(sub, ground.concat());
    *sub = part_of(sub, own.concat());
    Some(skirt)
}

/// Whether cutting left anything of `sub` to see ([`part_of`]).
pub(crate) fn is_left(sub: &RgmSubmesh) -> bool {
    sub.positions.len() > 2
}

/// The triangles `indices` of `sub` with the points they use. With no triangle left it is a
/// single point drawn as one: the graphics card takes no empty mesh.
fn part_of(sub: &RgmSubmesh, indices: Vec<u32>) -> RgmSubmesh {
    let indices = if indices.is_empty() { vec![0; 3] } else { indices };
    let mut at = vec![u32::MAX; sub.positions.len()];
    let mut used = Vec::new();
    for &i in &indices {
        if at[i as usize] == u32::MAX {
            at[i as usize] = used.len() as u32;
            used.push(i as usize);
        }
    }
    fn pick<T: Copy>(from: &[T], used: &[usize]) -> Vec<T> {
        used.iter().filter_map(|&i| from.get(i).copied()).collect()
    }
    RgmSubmesh {
        name: sub.name.clone(),
        group_name: sub.group_name.clone(),
        material_name: sub.material_name.clone(),
        part_kind: sub.part_kind,
        pivot: sub.pivot,
        positions: pick(&sub.positions, &used),
        normals: pick(&sub.normals, &used),
        uvs: pick(&sub.uvs, &used),
        uvs1: pick(&sub.uvs1, &used),
        own_share: pick(&sub.own_share, &used),
        indices: indices.iter().map(|&i| at[i as usize]).collect(),
        joint_indices: pick(&sub.joint_indices, &used),
        joint_weights: pick(&sub.joint_weights, &used),
        bone_palette: sub.bone_palette.clone(),
    }
}

/// The mesh of a skirt: the share of its own surface travels in the second set of texture
/// coordinates.
pub(crate) fn skirt_mesh(skirt: RgmSubmesh) -> Mesh {
    let shares: Vec<[f32; 2]> = skirt.own_share.iter().map(|&s| [f32::from(s) / 255.0, 0.0]).collect();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, skirt.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, skirt.normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, skirt.uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, shares);
    mesh.insert_indices(bevy::mesh::Indices::U32(skirt.indices));
    mesh
}

/// The vertex shade of the terrain `mesh` as a picture, a texel a vertex, and where it lies
/// ([`SeatedExt::rects`]).
fn relief_image(mesh: &Mesh) -> Option<(Image, Vec4)> {
    let VertexAttributeValues::Float32x3(positions) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)? else { return None };
    let VertexAttributeValues::Float32x4(shades) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)? else { return None };
    let grid = terrain::TerrainMeshGrid::from_positions(positions)?;
    let texels: Vec<u8> = shades
        .iter()
        .flat_map(|c| {
            let (relief, trample) = terrain::decode_contact_shade(*c);
            [relief / RELIEF_SPAN, trample].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        })
        .collect();
    let size = Extent3d { width: grid.verts_x as u32, height: grid.verts_z as u32, depth_or_array_layers: 1 };
    let image = Image::new(size, TextureDimension::D2, texels, TextureFormat::Rg8Unorm, RenderAssetUsages::RENDER_WORLD);
    let rect = Vec4::new(
        grid.x0 - 0.5 * grid.dx,
        grid.z0 - 0.5 * grid.dz,
        1.0 / (grid.dx * grid.verts_x as f32),
        1.0 / (grid.dz * grid.verts_z as f32),
    );
    Some((image, rect))
}

/// Smooth in every direction and between its mip levels, and nothing beyond its edge.
pub(crate) fn paint_sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 8,
        ..default()
    })
}

/// A new map came up: take its ground and forget the old one's materials.
fn take_ground(
    surfaces: Query<(&Mesh3d, Option<&MeshMaterial3d<Coh2TerrainMaterial>>), Added<TerrainSurface>>,
    terrains: Option<Res<Assets<Coh2TerrainMaterial>>>,
    meshes: Res<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut ground: ResMut<Ground>,
    mut skirts: Query<&mut Skirt>,
) {
    let Some((mesh, material)) = surfaces.iter().last() else { return };
    let layers = material.and_then(|m| terrains.as_ref()?.get(&m.0)).map(|m| m.extension.clone());
    let relief = meshes.get(&mesh.0).and_then(relief_image);
    ground.layers = layers.zip(relief).map(|(l, (relief, rect))| (l, images.add(relief), rect));
    if images.get(&ground.unpainted).is_none() {
        let mut clear = Image::new_fill(
            Extent3d::default(),
            TextureDimension::D2,
            &[0; 4],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        clear.sampler = paint_sampler();
        ground.unpainted = images.add(clear);
    }
    ground.worn.clear();
    for mut skirt in &mut skirts {
        skirt.dressed = false;
    }
}

/// Hangs its skirt on every part that has one and hands on what the part wears.
pub(crate) fn seat_parts(
    mut commands: Commands,
    meshes: Res<SkirtMeshes>,
    parts: Query<
        (Entity, &Mesh3d, &MeshMaterial3d<StandardMaterial>, Option<&Seated>, Option<&SkinnedMesh>),
        (Or<(Changed<Mesh3d>, Changed<MeshMaterial3d<StandardMaterial>>)>, Without<Skirt>),
    >,
    mut skirts: Query<(&mut Skirt, &mut Mesh3d), Without<Seated>>,
) {
    for (part, mesh, own, seated, bones) in &parts {
        let skirt = meshes.0.get(&mesh.0.id());
        match (skirt, seated.and_then(|s| Some((s.0, skirts.get_mut(s.0).ok()?)))) {
            (None, None) => {}
            (None, Some((worn, _))) => {
                commands.entity(worn).despawn();
                commands.entity(part).remove::<Seated>();
            }
            (Some(skirt), Some((_, (mut worn, mut mesh)))) => {
                mesh.set_if_neq(Mesh3d(skirt.clone()));
                if worn.own != own.0 {
                    *worn = Skirt { own: own.0.clone(), dressed: false };
                }
            }
            (Some(skirt), None) => {
                let child = commands
                    .spawn((
                        Skirt { own: own.0.clone(), dressed: false },
                        Mesh3d(skirt.clone()),
                        Transform::IDENTITY,
                        Visibility::Inherited,
                    ))
                    .id();
                if let Some(bones) = bones {
                    commands.entity(child).insert((bones.clone(), NoFrustumCulling));
                }
                commands.entity(part).add_child(child).insert(Seated(child));
            }
        }
    }
}

/// Gives every new or changed skirt the ground it stands on.
pub(crate) fn dress_skirts(
    mut commands: Commands,
    mut skirts: Query<(Entity, &mut Skirt, &GlobalTransform)>,
    patches: Res<PaintPatches>,
    mut ground: ResMut<Ground>,
    own_materials: Res<Assets<StandardMaterial>>,
    mut materials: ResMut<Assets<SeatedMaterial>>,
) {
    let repainted = patches.is_changed();
    if repainted {
        let there: Vec<u32> = patches.list.iter().map(|p| p.0).collect();
        ground.worn.retain(|(_, patch), _| *patch == 0 || there.contains(patch));
    }
    for (entity, mut skirt, place) in &mut skirts {
        if skirt.dressed && !repainted {
            continue;
        }
        let Some(own) = own_materials.get(&skirt.own) else { continue };
        skirt.bypass_change_detection().dressed = true;
        // A see-through ghost, or a map without ground layers: the structure's own surface.
        let solid = matches!(own.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_));
        let Ground { layers, unpainted, worn } = &mut *ground;
        let Some((layers, relief, relief_rect)) = layers.as_ref().filter(|_| solid) else {
            commands
                .entity(entity)
                .remove::<MeshMaterial3d<SeatedMaterial>>()
                .insert(MeshMaterial3d(skirt.own.clone()));
            continue;
        };
        let at = place.translation();
        let patch = patches.under(Vec2::new(at.x, at.z));
        let material = worn.entry((skirt.own.id(), patch.map_or(0, |p| p.0))).or_insert_with(|| {
            let paint_rect = patch.map_or(Vec4::ZERO, |(_, p)| (p.corner, p.size.recip()).into());
            materials.add(SeatedMaterial {
                base: own.clone(),
                extension: SeatedExt {
                    params: layers.params,
                    dif: layers.dif.clone(),
                    nrm: layers.nrm.clone(),
                    spc: layers.spc.clone(),
                    weights: layers.weights.clone(),
                    wetness: layers.wetness.clone(),
                    rects: [*relief_rect, paint_rect],
                    relief: relief.clone(),
                    paint: patch.map_or_else(|| unpainted.clone(), |(_, p)| p.image.clone()),
                },
            })
        });
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert(MeshMaterial3d(material.clone()));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
    use poz2_art::MeshPartKind;
    use poz2_map::ScenarioMap;
    use poz2_vfs::Vfs;

    use super::*;
    use crate::test_pictures::Stage;
    use crate::units::{PreloadedUnitArt, UnitArtKind, UnitRenderLibrary};

    /// Four steps of a bank, one metre wide each: all ground, half, and twice the structure.
    fn bank() -> RgmSubmesh {
        let edge = |x: f32, y: f32| [[x, y, 0.0], [x, y, 1.0]];
        let positions: Vec<[f32; 3]> =
            [edge(0.0, -1.0), edge(1.0, 0.0), edge(2.0, 0.4), edge(3.0, 0.6), edge(4.0, 0.8)].concat();
        let step = |i: u32| [i, i + 1, i + 2, i + 2, i + 1, i + 3];
        RgmSubmesh {
            name: "bank".into(),
            group_name: "bank".into(),
            material_name: "earth".into(),
            part_kind: MeshPartKind::Body,
            pivot: [0.0; 3],
            normals: vec![[0.0, 1.0, 0.0]; positions.len()],
            uvs: positions.iter().map(|p| [p[0], p[2]]).collect(),
            uvs1: Vec::new(),
            own_share: [0, 0, 128, 255, 255].iter().flat_map(|&s| [s; 2]).collect(),
            indices: [0, 2, 4, 6].into_iter().flat_map(step).collect(),
            positions,
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        }
    }

    #[test]
    fn m85_a_skirt_is_cut_off_where_the_structure_begins() {
        let whole = bank();
        let mut own = bank();
        let skirt = take_skirt(&mut own).expect("a skirt");
        assert_eq!((skirt.indices.len(), own.indices.len()), (18, 6), "three steps show some ground, one none");
        assert!(own.own_share.iter().all(|&s| s == 255) && own.positions.len() == 4);
        // Every triangle is still there, in one part or the other.
        let corners = |s: &RgmSubmesh| -> Vec<[[f32; 3]; 3]> {
            s.indices.as_chunks::<3>().0.iter().map(|t| [0, 1, 2].map(|k| s.positions[t[k] as usize])).collect()
        };
        assert_eq!([corners(&skirt), corners(&own)].concat(), corners(&whole));
        // Its share travels with it.
        let mesh = skirt_mesh(skirt.clone());
        let Some(VertexAttributeValues::Float32x2(shares)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else {
            panic!("the share is the second set of coordinates");
        };
        for (p, s) in skirt.positions.iter().zip(shares) {
            let want = [0.0, 0.0, 128.0 / 255.0, 1.0][p[0] as usize];
            assert!((s[0] - want).abs() < 1e-6, "{p:?}: {s:?}");
        }
        // A part that is all skirt leaves a point behind, never an empty mesh.
        let mut all = bank();
        all.own_share = vec![9; all.positions.len()];
        assert_eq!(take_skirt(&mut all).unwrap().indices.len(), 24);
        assert_eq!((all.indices.as_slice(), all.positions.len()), ([0, 0, 0].as_slice(), 1));
        // And one without any is left as it is.
        let mut none = bank();
        none.own_share = vec![255; none.positions.len()];
        assert!(take_skirt(&mut none).is_none());
        none.own_share.clear();
        assert!(take_skirt(&mut none).is_none() && none.indices == whole.indices);
    }

    #[test]
    fn m85_only_what_no_map_ever_bares_is_left_out() {
        let mut sub = bank();
        // A spare part 20 m down, as `aef_barracks` has one.
        sub.positions.extend([[0.0, -20.0, 0.0], [1.0, -20.0, 0.0], [0.0, -20.0, 1.0]]);
        sub.normals.extend([[0.0, 1.0, 0.0]; 3]);
        sub.uvs.extend([[0.0; 2]; 3]);
        sub.own_share.extend([255; 3]);
        sub.indices.extend([10, 11, 12]);
        bury(&mut sub, 0.25);
        assert_eq!(sub.indices.len(), 24, "the bank stays whole, its rim a metre down");
        assert_eq!(sub.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min), -0.75, "shifted, not cut");
    }

    /// Models of `kinds` as the client uploads them, and what they were read from.
    pub(crate) fn upload(
        world: &mut World,
        vfs: &Vfs,
        kinds: &[UnitArtKind],
    ) -> (UnitRenderLibrary, HashMap<UnitArtKind, Vec<RgmSubmesh>>) {
        let targets = PreloadedUnitArt::retail_targets().into_iter().filter(|t| kinds.contains(&t.0));
        let mut art = PreloadedUnitArt::load_targets(vfs, targets);
        let read = art.models.iter().map(|(k, m)| (*k, m.submeshes.clone())).collect();
        let lib = world
            .run_system_once(
                move |mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      mut images: ResMut<Assets<Image>>,
                      mut poses: ResMut<Assets<SkinnedMeshInverseBindposes>>| {
                    UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut poses)
                },
            )
            .expect("the upload runs");
        (lib, read)
    }

    fn bare_world() -> World {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<SkinnedMeshInverseBindposes>>();
        world
    }

    fn retail() -> Option<Vfs> {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return None;
        };
        Some(Vfs::mount(&dir, "english").expect("mount"))
    }

    fn positions(mesh: &Mesh) -> &[[f32; 3]] {
        match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(p)) => p,
            _ => panic!("a mesh has positions"),
        }
    }

    /// Every structure of every army that retail seats in the ground has its skirt, and the
    /// skirt goes as deep as retail's.
    #[test]
    fn m85_every_base_structure_keeps_its_skirt() {
        use UnitArtKind as K;
        let Some(vfs) = retail() else { return };
        let grounded: Vec<K> = PreloadedUnitArt::retail_targets().iter().map(|t| t.0).filter(|k| k.anchors_to_ground()).collect();
        let mut world = bare_world();
        let (lib, _) = upload(&mut world, &vfs, &grounded);
        let meshes = world.resource::<Assets<Mesh>>();
        let mut seated: Vec<(K, f32)> = Vec::new();
        for &kind in &grounded {
            let Some(parts) = lib.parts.get(&kind) else { continue };
            let skirts: Vec<&Mesh> =
                parts.iter().filter_map(|(m, _)| meshes.get(lib.skirts.get(&m.id())?)).collect();
            if skirts.is_empty() {
                continue;
            }
            let depth = skirts.iter().flat_map(|m| positions(m)).map(|p| p[1]).fold(f32::MAX, f32::min);
            let triangles: usize = skirts.iter().map(|m| m.indices().map_or(0, |i| i.len() / 3)).sum();
            println!("{kind:?}: {triangles} triangles of skirt in {} parts, {depth:.2} m deep", skirts.len());
            seated.push((kind, depth));
        }
        for (kind, at_least) in [
            (K::UsfBuilding1, 0.35),
            (K::UsfBuilding2, 0.3),
            (K::UsfBuilding3, 0.45),
            (K::UsfMgNest, 0.1),
            (K::UsfBaseSandbagWall, 0.2),
            (K::UsfWeaponRack, 0.2),
            (K::BritishHq, 0.7),
            (K::BritishBuilding1, 0.6),
            (K::BritishBuilding2, 0.6),
            (K::BritishWeaponRackBren, 0.35),
            (K::BritishWeaponRackPiat, 0.35),
            (K::SovietHq, 0.3),
            (K::SovietBuilding1, 0.2),
            (K::SovietBuilding2, 0.2),
            (K::SovietMotorPool, 0.2),
            (K::SovietTankDepot, 0.2),
            (K::GermanHq, 0.2),
            (K::GermanBuilding1, 0.2),
            (K::GermanTankDepot, 0.2),
            (K::GermanBunker, 0.2),
        ] {
            let depth = seated.iter().find(|s| s.0 == kind).unwrap_or_else(|| panic!("{kind:?} has no skirt")).1;
            assert!(-depth >= at_least && depth > BURIED_FROM_M - 1.0, "{kind:?}: its skirt goes to {depth:.2} m");
        }
        assert!(seated.len() >= 25, "{} kinds of structure are seated", seated.len());
    }

    /// A part gets its skirt when it is spawned, the skirt wears what the part wears, and it
    /// goes with it.
    #[test]
    fn m85_a_skirt_follows_what_it_hangs_on() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<Shader>()
            .init_asset::<StandardMaterial>()
            .init_asset::<SeatedMaterial>();
        hang_skirts(&mut app);
        let world = app.world_mut();
        let [part_mesh, skirt, plain_mesh] = [0; 3].map(|_| world.resource_mut::<Assets<Mesh>>().add(skirt_mesh(bank())));
        world.resource_mut::<SkirtMeshes>().0.insert(part_mesh.id(), skirt.clone());
        let mut own = world.resource_mut::<Assets<StandardMaterial>>();
        let [canvas, charred] = [0.8, 0.1].map(|v| own.add(StandardMaterial { base_color: Color::srgb(v, v, v), ..default() }));
        let ghost = own.add(StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() });
        let layers = Coh2TerrainExt {
            params: Coh2TerrainGpuParams {
                layer_count: 1,
                world_w: 100.0,
                world_h: 100.0,
                pad: 0.0,
                layer_params: [Vec4::ZERO; terrain::MAX_TERRAIN_LAYERS],
                layer_scale_v: [Vec4::ZERO; 4],
                wet_rect: Vec4::ZERO,
                surface: Vec4::ZERO,
            },
            dif: Handle::default(),
            nrm: Handle::default(),
            spc: Handle::default(),
            weights: Handle::default(),
            wetness: Handle::default(),
        };
        world.resource_mut::<Ground>().layers = Some((layers, Handle::default(), Vec4::ONE));
        let root = world.spawn((Transform::from_xyz(30.0, 0.0, -12.0), Visibility::Visible)).id();
        let part = world.spawn((Mesh3d(part_mesh.clone()), MeshMaterial3d(canvas.clone()), Transform::IDENTITY)).id();
        let plain = world.spawn((Mesh3d(plain_mesh.clone()), MeshMaterial3d(canvas.clone()), Transform::IDENTITY)).id();
        world.entity_mut(root).add_children(&[part, plain]);

        /// The skirt's mesh, the seated material it wears, and the plain one.
        type Worn = (AssetId<Mesh>, Option<Handle<SeatedMaterial>>, Option<Handle<StandardMaterial>>);
        fn worn(app: &mut App, part: Entity) -> Option<Worn> {
            app.update();
            let world = app.world();
            let children = world.get::<Children>(part).filter(|c| !c.is_empty())?;
            assert_eq!(children.len(), 1, "one skirt to a part");
            let e = world.entity(children[0]);
            assert!(e.contains::<Skirt>());
            Some((
                e.get::<Mesh3d>().unwrap().id(),
                e.get::<MeshMaterial3d<SeatedMaterial>>().map(|m| m.0.clone()),
                e.get::<MeshMaterial3d<StandardMaterial>>().map(|m| m.0.clone()),
            ))
        }
        let look = |app: &App, m: &Handle<SeatedMaterial>| {
            let m = app.world().resource::<Assets<SeatedMaterial>>().get(m).unwrap();
            (m.base.base_color, m.extension.rects[1])
        };

        let (mesh, seated, standard) = worn(&mut app, part).expect("the part has a skirt");
        assert_eq!((mesh, standard), (skirt.id(), None));
        let seated = seated.expect("it wears the ground");
        assert_eq!(look(&app, &seated), (Color::srgb(0.8, 0.8, 0.8), Vec4::ZERO), "nothing is painted there");
        assert!(worn(&mut app, plain).is_none(), "a part without a skirt gets none");
        assert_eq!(worn(&mut app, part).unwrap().1.as_ref(), Some(&seated), "and it is left alone");

        // The yard it stands in is painted; another one, elsewhere, is not its own.
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
        let patch = |x: f32, z: f32| PaintPatch { corner: Vec2::new(x, z), size: Vec2::splat(40.0), image: image.clone() };
        let mut patches = app.world_mut().resource_mut::<PaintPatches>();
        patches.add(patch(-200.0, -200.0));
        let shallow = patches.add(patch(29.0, -30.0));
        let yard = patches.add(patch(10.0, -30.0));
        assert!(yard != shallow);
        let painted = worn(&mut app, part).unwrap().1.unwrap();
        assert_eq!(look(&app, &painted).1, Vec4::new(10.0, -30.0, 1.0 / 40.0, 1.0 / 40.0), "it lies deepest in its yard");
        app.world_mut().resource_mut::<PaintPatches>().remove(yard);
        let other = worn(&mut app, part).unwrap().1.unwrap();
        assert_eq!(look(&app, &other).1.x, 29.0);

        // Burnt out, it is charred to the ground; as a placement ghost it is see-through.
        app.world_mut().entity_mut(part).insert(MeshMaterial3d(charred));
        let burnt = worn(&mut app, part).unwrap().1.expect("still seated");
        assert_eq!(look(&app, &burnt).0, Color::srgb(0.1, 0.1, 0.1));
        app.world_mut().entity_mut(part).insert(MeshMaterial3d(ghost.clone()));
        let (_, seated, standard) = worn(&mut app, part).unwrap();
        assert_eq!((seated, standard), (None, Some(ghost)));
        app.world_mut().entity_mut(part).insert(MeshMaterial3d(canvas));
        assert!(matches!(worn(&mut app, part).unwrap(), (_, Some(_), None)));

        // Another mesh without a skirt takes it off, and the structure takes it along.
        app.world_mut().entity_mut(part).insert(Mesh3d(plain_mesh));
        assert!(worn(&mut app, part).is_none());
        app.world_mut().entity_mut(part).insert(Mesh3d(part_mesh));
        assert!(worn(&mut app, part).is_some());
        app.world_mut().entity_mut(root).despawn();
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&Skirt>().iter(world).count(), 0);
    }

    /// What a model is drawn with.
    pub(crate) type Parts = [(Handle<Mesh>, Handle<StandardMaterial>)];

    /// The ground of a retail map in the game's own light (without shadows), with nothing on
    /// it yet, in an app with the plugins `more` adds.
    pub(crate) fn real_ground(vfs: &Vfs, name: &str, width: u32, height: u32, more: impl FnOnce(&mut App)) -> Option<(Stage, ScenarioMap)> {
        let mut stage = Stage::new(width, height, |app| {
            app.add_plugins((terrain::Coh2TerrainPlugin, SeatedPlugin, crate::ground_sheets::GroundSheetsPlugin));
            more(app);
        })?;
        let map = ScenarioMap::load_from_vfs(vfs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let pbr = terrain::build_terrain_pbr_data(&map, vfs).expect("the map has ground layers");
        let world = stage.app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(terrain::build_terrain_mesh(&map, true));
        let material = terrain::create_terrain_pbr_material(pbr, &mut world.resource_mut::<Assets<Image>>());
        let material = world.resource_mut::<Assets<Coh2TerrainMaterial>>().add(material);
        world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::IDENTITY, TerrainSurface));
        world.insert_resource(GlobalAmbientLight { color: Color::srgb(0.72, 0.76, 0.84), brightness: 300.0, ..default() });
        world.spawn((
            DirectionalLight { illuminance: 6_000.0, color: Color::srgb(0.95, 0.89, 0.78), ..default() },
            Transform::from_xyz(140.0, 210.0, 105.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        Some((stage, map))
    }

    /// Stands the retail model of `parts` on the ground at `(x, z)`, the way the client spawns
    /// them.
    pub(crate) fn stand(world: &mut World, parts: &Parts, map: &ScenarioMap, [x, z]: [f32; 2], yaw: f32) -> Entity {
        let at = Transform::from_xyz(x, map.heightfield.sample_world(x, z), z).with_rotation(Quat::from_rotation_y(yaw));
        let root = world.spawn((at, Visibility::Visible)).id();
        for (mesh, material) in parts {
            let part = world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), Transform::IDENTITY)).id();
            world.entity_mut(root).add_child(part);
        }
        root
    }

    /// From straight above, the earth at the foot of a structure is the ground it covers: the
    /// same map drawn with and without the structure has the same colour there.
    #[test]
    fn m85_the_foot_of_a_structure_is_the_ground_it_stands_on() {
        use UnitArtKind as K;
        const PX: u32 = 512;
        const VIEW_M: f32 = 24.0;
        let Some(vfs) = retail() else { return };
        let Some((mut stage, map)) = real_ground(&vfs, "langres", PX, PX, |_| {}) else { return };
        let kinds = [
            K::UsfBuilding2,
            K::UsfMgNest,
            K::UsfWeaponRack,
            K::UsfBaseSandbagWall,
            K::BritishMgPit,
            K::FightingPosition,
            K::MortarPit,
            K::SovietSandbagWall,
            K::GermanTankDepot,
        ];
        let (lib, models) = upload(stage.app.world_mut(), &vfs, &kinds);
        let skirts = lib.skirts.clone();
        stage.app.world_mut().resource_mut::<SkirtMeshes>().0.extend(skirts);
        let (sx, sz) = map.starting_positions()[0];
        let above = Transform::from_xyz(sx, 200.0, sz).looking_at(Vec3::new(sx, 0.0, sz), Vec3::NEG_Z);
        stage.look(above, VIEW_M, VIEW_M);
        // A bank is lit by its own slope. Light from everywhere leaves the colours alone.
        let world = stage.app.world_mut();
        let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world).unwrap();
        world.despawn(sun);
        world.resource_mut::<GlobalAmbientLight>().brightness = 5_000.0;
        let bare = stage.shoot();
        let pixel = |p: Vec3| {
            let at = |d: f32| ((d / VIEW_M + 0.5) * PX as f32) as i32;
            let (x, y) = (at(p.x - sx), at(p.z - sz));
            ((8..PX as i32 - 8).contains(&x) && (8..PX as i32 - 8).contains(&y)).then_some((x as u32, y as u32))
        };
        // How far the picture of the structure is off the bare ground's at its foot: in the
        // middle, and nine times in ten.
        let off = |stage: &mut Stage, kind: K| {
            let root = stand(stage.app.world_mut(), &lib.parts[&kind], &map, [sx, sz], 0.6);
            let seated = stage.shoot();
            let place = *stage.app.world().get::<GlobalTransform>(root).unwrap();
            let mut off: Vec<i32> = bare_earth(&models[&kind], &place, &map)
                .into_iter()
                .filter_map(pixel)
                .map(|(x, y)| (0..3).map(|c| (bare.at(x, y)[c] - seated.at(x, y)[c]).abs()).max().unwrap())
                .collect();
            stage.app.world_mut().entity_mut(root).despawn();
            off.sort_unstable();
            assert!(off.len() > 50, "{kind:?}: {} points of earth", off.len());
            (off[off.len() / 2], off[off.len() * 9 / 10])
        };
        for kind in kinds {
            let (middle, most) = off(&mut stage, kind);
            println!("{kind:?}: off by {middle} and {most} of 255");
            assert!(middle <= 4 && most <= 10, "{kind:?}: its foot is {middle} and {most} of 255 off the ground's colour");
        }
        // The same foot in the structure's own canvas, as it was drawn before.
        stage.app.world_mut().resource_mut::<Ground>().layers = None;
        let (middle, _) = off(&mut stage, K::UsfMgNest);
        assert!(middle > 20, "a foot without the ground is {middle} of 255 off");
    }

    /// Points at the foot of a structure standing at `place` that are all ground, show above
    /// the terrain and have nothing of the structure over them, nor within a pixel of them.
    pub(crate) fn bare_earth(model: &[RgmSubmesh], place: &GlobalTransform, map: &ScenarioMap) -> Vec<Vec3> {
        let foot = |s: &RgmSubmesh, t: &[u32]| t.iter().all(|&i| s.own_share[i as usize] == 0 && s.positions[i as usize][1] < 0.7);
        let corner = |s: &RgmSubmesh, i: u32| place.transform_point(Vec3::from_array(s.positions[i as usize]));
        let mut all: Vec<[Vec3; 3]> = Vec::new();
        let mut earth: Vec<[Vec3; 3]> = Vec::new();
        for s in model {
            for t in s.indices.as_chunks::<3>().0 {
                let tri = [corner(s, t[0]), corner(s, t[1]), corner(s, t[2])];
                all.push(tri);
                let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or_zero();
                if !s.own_share.is_empty() && foot(s, t) && n.y.abs() > 0.5 {
                    earth.push(tri);
                }
            }
        }
        // Height of a triangle over (or under) `p`.
        let over = |tri: &[Vec3; 3], p: Vec3| -> Option<f32> {
            let [a, b, c] = tri.map(|v| Vec2::new(v.x, v.z));
            let q = Vec2::new(p.x, p.z);
            let d = (b - a).perp_dot(c - a);
            if d.abs() < 1e-7 {
                return None;
            }
            let (u, v) = ((q - a).perp_dot(c - a) / d, (b - a).perp_dot(q - a) / d);
            (u >= -0.02 && v >= -0.02 && u + v <= 1.02).then(|| tri[0].y + (tri[1].y - tri[0].y) * u + (tri[2].y - tri[0].y) * v)
        };
        let spots: Vec<(f32, f32)> =
            (1..5).flat_map(|i| (1..6 - i).map(move |j| (i as f32 / 6.0, j as f32 / 6.0))).collect();
        earth
            .iter()
            .flat_map(|t| spots.iter().map(|&(u, v)| t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v))
            .filter(|&p| p.y > map.heightfield.sample_world(p.x, p.z) + 0.02)
            .filter(|&p| {
                [Vec2::ZERO, Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y].iter().all(|beside| {
                    let q = p + Vec3::new(beside.x, 0.0, beside.y) * 0.05;
                    all.iter().all(|t| over(t, q).is_none_or(|y| y < p.y + 0.01 + 0.03 * beside.length()))
                })
            })
            .collect()
    }
}
