//! Makes the corners of a model small before they go to the card.
//!
//! A corner of a tank is 48 bytes as retail's models are read, and one of a soldier 72: every
//! place, direction and weight in full 32-bit numbers. Bevy's own shaders also read directions as
//! two 16-bit numbers, and weights and texture coordinates in 16 bits each: 24 and 40 bytes. A
//! direction is off by less than a hundredth of a degree. Corners no triangle has are left out.
//!
//! Places stay as they are. Bevy 0.20 can pack them too, but forgets the box they are shares of
//! when a mesh goes to the card for good (`Mesh::take_gpu_data`), and the model falls into a
//! point.
//!
//! Only for a mesh nobody reads again, and after everything that wants plain numbers
//! ([`crate::props`] joins its parts first).

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{
    AttributeQuantization, Indices, MeshAttributeCompressionFlags as Small, MeshCompressionArgs, PrimitiveTopology,
    VertexAttributeValues,
};
use bevy::prelude::*;
use bevy::render::mesh::allocator::MeshAllocatorSettings;

/// A sheet that repeats more often than this over one part keeps its coordinates whole: they are
/// kept as shares of their range, which is 1/16 of a texel here on a sheet of 1024.
const MOST_REPEATS: f32 = 8.0;

/// Takes the room for meshes in smaller steps than Bevy does.
///
/// Bevy keeps meshes in buffers that grow by half when they are full, up to 512 MB, and never
/// shrink: a third of that lay idle, and one mesh that stays keeps the room of a whole map.
pub(crate) struct MeshRoomPlugin;

impl Plugin for MeshRoomPlugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) else { return };
        let mut room = MeshAllocatorSettings::default();
        room.slab_allocator_settings.max_slab_size = 64 << 20;
        room.slab_allocator_settings.large_threshold = 32 << 20;
        room.slab_allocator_settings.growth_factor = 1.2;
        render.insert_resource(room);
    }
}

/// `mesh` with small corners and indices.
pub(crate) fn small(mut mesh: Mesh) -> Mesh {
    make_small(&mut mesh);
    mesh
}

/// See the [module](self). A mesh the main world still reads stays as it is.
pub(crate) fn make_small(mesh: &mut Mesh) {
    if mesh.asset_usage != RenderAssetUsages::RENDER_WORLD || mesh.count_vertices() == 0 {
        return;
    }
    leave_out_unused(mesh);
    let mut parts = Small::COMPRESS_NORMAL | Small::COMPRESS_TANGENT;
    for (attribute, part) in [(Mesh::ATTRIBUTE_UV_0, Small::COMPRESS_UV0), (Mesh::ATTRIBUTE_UV_1, Small::COMPRESS_UV1)] {
        parts.set(part, mesh.attribute(attribute).and_then(repeats).is_some_and(|times| times <= MOST_REPEATS));
    }
    let mut shares = vec![(Mesh::ATTRIBUTE_JOINT_WEIGHT.id, AttributeQuantization::Unorm16)];
    if let Some(VertexAttributeValues::Float32x4(colours)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        && colours.iter().flatten().all(|c| (0.0..=1.0).contains(c))
    {
        shares.push((Mesh::ATTRIBUTE_COLOR.id, AttributeQuantization::Unorm16));
    }
    let how =
        MeshCompressionArgs { compress_indices: true, quantize_attributes: shares.into(), compress_attributes: parts };
    if let Err(errors) = mesh.compress_mesh(&how) {
        warn!("a mesh keeps some of its big numbers: {errors:?}");
    }
}

/// Drops the corners no triangle has. Retail's flags are one model of which each cloth draws a
/// few triangles, and a gun in pieces has all of its corners in every piece.
fn leave_out_unused(mesh: &mut Mesh) {
    let count = mesh.count_vertices();
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return;
    }
    let Some(indices) = mesh.indices() else { return };
    let mut place = vec![u32::MAX; count];
    let mut kept: Vec<usize> = Vec::new();
    let mut moved: Vec<u32> = Vec::with_capacity(indices.len());
    for i in indices.iter() {
        let Some(at) = place.get_mut(i) else { return };
        if *at == u32::MAX {
            *at = kept.len() as u32;
            kept.push(i);
        }
        moved.push(*at);
    }
    let known = |values: &VertexAttributeValues| {
        use VertexAttributeValues as V;
        matches!(values, V::Float32x2(_) | V::Float32x3(_) | V::Float32x4(_) | V::Uint16x4(_)) && values.len() == count
    };
    if kept.len() == count || kept.is_empty() || !mesh.attributes().all(|(_, values)| known(values)) {
        return;
    }
    fn only<T: Copy>(all: &mut Vec<T>, kept: &[usize]) {
        *all = kept.iter().map(|i| all[*i]).collect();
    }
    for (_, values) in mesh.attributes_mut() {
        match values {
            VertexAttributeValues::Float32x2(all) => only(all, &kept),
            VertexAttributeValues::Float32x3(all) => only(all, &kept),
            VertexAttributeValues::Float32x4(all) => only(all, &kept),
            VertexAttributeValues::Uint16x4(all) => only(all, &kept),
            _ => {}
        }
    }
    mesh.insert_indices(Indices::U32(moved));
}

/// How often a sheet repeats along the longer side of what these coordinates cover.
fn repeats(uvs: &VertexAttributeValues) -> Option<f32> {
    let VertexAttributeValues::Float32x2(uvs) = uvs else { return None };
    let (lo, hi) = uvs.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), uv| (lo.min((*uv).into()), hi.max((*uv).into())));
    Some((hi - lo).max_element()).filter(|times| times.is_finite())
}

/// Makes the meshes `handles` stand for small, each once, as long as they are still here.
pub(crate) fn make_all_small(meshes: &mut Assets<Mesh>, ids: impl IntoIterator<Item = AssetId<Mesh>>) {
    let ids: std::collections::HashSet<_> = ids.into_iter().collect();
    for id in ids {
        if crate::engine_helpers::readable_mesh(meshes, id).is_some()
            && let Some(mesh) = meshes.get_mut_untracked(id)
        {
            make_small(mesh);
        }
    }
}

#[cfg(test)]
#[path = "mesh_pack_tests.rs"]
mod tests;
