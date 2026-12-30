//! Small things this crate asks of Bevy in many places.

use std::marker::PhantomData;

use bevy::asset::uuid::Uuid;
use bevy::prelude::*;
use bevy::text::RemSize;
use bevy::ui::{CalculatedClip, RelativeCursorPosition};

/// A handle with a fixed name: what a constant or a test calls an asset by. It keeps nothing
/// alive, and points at nothing until an asset is put under it.
pub(crate) const fn handle_from_u128<A: Asset>(name: u128) -> Handle<A> {
    Handle::Uuid(Uuid::from_u128(name), PhantomData)
}

/// Puts the WESL text of one of our own shaders under its fixed handle.
pub(crate) fn add_shader(shaders: &mut Assets<Shader>, handle: &Handle<Shader>, text: &'static str, file: &str) {
    put(shaders, handle, Shader::from_wesl(text, file));
}

/// Puts `asset` under `handle`, in place of what was there. Nothing happens when the asset the
/// handle stood for has been dropped for good, which no handle that is still held can see.
pub(crate) fn put<A: Asset>(assets: &mut Assets<A>, handle: &Handle<A>, asset: A) {
    if let Err(e) = assets.insert(handle, asset) {
        warn!("an asset came too late: {e}");
    }
}

/// The pixels of a picture that has any: those that live on the graphics card alone have none.
pub(crate) fn pixels(image: &Image) -> &[u8] {
    image.data.as_deref().unwrap_or_default()
}

/// The mesh `id`, if its points can still be read. One that is for the graphics card alone keeps
/// its place among the assets once the card has it, with nothing in it, and Bevy panics when
/// anybody asks that for its points.
pub(crate) fn readable_mesh(meshes: &Assets<Mesh>, id: impl Into<AssetId<Mesh>>) -> Option<&Mesh> {
    use bevy::mesh::MeshAccessError::ExtractedToRenderWorld;
    let there = |mesh: &&Mesh| !matches!(mesh.try_attribute(Mesh::ATTRIBUTE_POSITION), Err(ExtractedToRenderWorld));
    meshes.get(id).filter(there)
}

/// Where the pointer is over a node, from (0, 0) at its top left to (1, 1) at its bottom right.
/// Bevy counts from the middle of the node.
pub(crate) fn cursor_share(cursor: &RelativeCursorPosition) -> Option<Vec2> {
    cursor.normalized.map(|from_middle| from_middle + 0.5)
}

/// The box that is left of a node once everything that clips it has: none of our boxes that clip
/// is turned, so the cuts are boxes along the screen, in physical pixels.
pub(crate) fn clip_box(clip: &CalculatedClip) -> Rect {
    let Some(cuts) = clip.rects() else { return Rect::default() };
    cuts.iter().fold(Rect::from_center_half_size(Vec2::ZERO, Vec2::splat(f32::MAX)), |left, cut| {
        // Axis by axis: a box that cuts one way only has no end the other way, and an endless
        // side times the nothing of a turn is no number.
        let (size, at) = (cut.world_to_clip_local.matrix2, cut.world_to_clip_local.translation);
        let size = Vec2::new(size.x_axis.x, size.y_axis.y);
        left.intersect(Rect::from_corners((cut.rect.min - at) / size, (cut.rect.max - at) / size))
    })
}

/// The size of a text's font in logical pixels. Every text of ours is given one.
pub(crate) fn font_px(font: &TextFont) -> f32 {
    match font.font_size {
        FontSize::Px(px) => px,
        other => other.eval(Vec2::ZERO, RemSize::default()),
    }
}

/// Texts may not have a least size of their own: Bevy sets the words at that size, not at the one
/// they want, so a least width of nothing puts every letter on a line of its own. The box around
/// the text takes it instead.
#[cfg(any(test, debug_assertions))]
pub(crate) fn find_texts_with_a_least_size(texts: Query<(Entity, &Text, &Node), Or<(Added<Text>, Changed<Node>)>>) {
    for (entity, text, node) in &texts {
        if (node.min_width, node.min_height) != (Val::Auto, Val::Auto) {
            let found = format!("text {entity} {:?} has a least size of {:?} x {:?}", text.0, node.min_width, node.min_height);
            if cfg!(test) {
                panic!("{found}");
            }
            error!("{found}");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Cameras that work out what they see, in an app that draws nothing.
    pub(crate) struct CameraPlugin;

    impl Plugin for CameraPlugin {
        fn build(&self, app: &mut App) {
            app.init_resource::<bevy::render::texture::ManualTextureViews>().add_plugins(bevy::render::camera::CameraPlugin);
        }
    }

    /// The world place of everything, as Bevy works it out after every update.
    pub(crate) fn propagate_transforms(world: &mut World) {
        use bevy::transform::systems::{
            StaticTransformOptimizations, mark_dirty_trees, propagate_parent_transforms, sync_simple_transforms,
        };
        world.init_resource::<StaticTransformOptimizations>();
        let mut schedule = Schedule::default();
        schedule.add_systems((mark_dirty_trees, propagate_parent_transforms, sync_simple_transforms).chain());
        schedule.run(world);
    }
}
