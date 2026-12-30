//! Packs the big textures that no loader packed.
//!
//! Units, props and the ground go through [`crate::texture_upload`], which is where most of the
//! memory is. The rest (fire and smoke sheets, rubble, shells, flags, ice, the sky) is made in a
//! dozen places that just add an [`Image`]: 340 MB on every map, unpacked. They are packed here in
//! the frame they are added, before the card sees them, so that a new place is right by itself.
//!
//! Left alone are pictures without smaller levels (what is drawn texel for texel: the interface,
//! fonts, the minimap), small ones, and those the main world still reads or writes.

use bevy::asset::{AssetEventSystems, RenderAssetUsages};
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureDimension, TextureFormat};
use bevy::render::renderer::RenderDevice;

use crate::engine_helpers::pixels;
use crate::graphics_presets::profile_of;
use crate::lobby::GameOptions;
use crate::texture_pack::{Finish, Sheet, takes_blocks};

/// Fewer texels than this are not worth the frame they take to pack.
const LEAST_TEXELS: u32 = 256 * 256;
/// A sheet of moving pictures has several to a side, so it may be this many times as big as one
/// texture of the preset.
const PICTURES_A_SIDE: u32 = 2;

pub(crate) struct LooseSheetsPlugin;

impl Plugin for LooseSheetsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, pack_new_sheets.after(AssetEventSystems));
    }
}

/// What `image` is, if it is one to pack.
fn kind_of(image: &Image) -> Option<Sheet<'static>> {
    let made = &image.texture_descriptor;
    let theirs = image.asset_usage != RenderAssetUsages::RENDER_WORLD
        || made.dimension != TextureDimension::D2
        || made.size.depth_or_array_layers != 1
        || made.mip_level_count < 2
        || made.size.width * made.size.height < LEAST_TEXELS;
    if theirs || image.data.is_none() {
        return None;
    }
    match made.format {
        TextureFormat::Rgba8UnormSrgb => {
            let solid = pixels(image).iter().skip(3).step_by(4).all(|a| *a == 255);
            Some(if solid { Sheet::Opaque(None) } else { Sheet::Alpha(None) })
        }
        TextureFormat::Rg8Unorm => Some(Sheet::Pair),
        TextureFormat::Rgba8Unorm => Some(Sheet::Data),
        _ => None,
    }
}

fn pack_new_sheets(
    mut added: MessageReader<AssetEvent<Image>>,
    mut images: ResMut<Assets<Image>>,
    device: Option<Res<RenderDevice>>,
    options: Option<Res<GameOptions>>,
) {
    let Some(device) = device else { return };
    let new: Vec<_> = added
        .read()
        .filter_map(|event| if let AssetEvent::Added { id } = event { Some(*id) } else { None })
        .filter(|id| images.get(*id).is_some_and(|image| kind_of(image).is_some()))
        .collect();
    if new.is_empty() {
        return;
    }
    let max_px = profile_of(options.as_deref()).texture_px.map(|px| px * PICTURES_A_SIDE);
    let finish = Finish { blocks: takes_blocks(&device), max_px };
    // Taken out and put back, for as many at a time as there are cores to pack them.
    let mut taken: Vec<_> = new
        .into_iter()
        .filter_map(|id| {
            let image = images.get_mut_untracked(id)?;
            Some((id, std::mem::replace(image, Image::default_uninit())))
        })
        .collect();
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 12);
    let share = taken.len().div_ceil(workers);
    std::thread::scope(|scope| {
        for some in taken.chunks_mut(share) {
            scope.spawn(move || some.iter_mut().for_each(|(_, image)| pack_one(image, finish)));
        }
    });
    for (id, image) in taken {
        if let Some(place) = images.get_mut_untracked(id) {
            *place = image;
        }
    }
}

fn pack_one(image: &mut Image, finish: Finish) {
    let Some(sheet) = kind_of(image) else { return };
    image.texture_descriptor.label.get_or_insert("effects and set pieces");
    let whole = std::mem::replace(image, Image::default_uninit());
    *image = finish.finish(whole, sheet);
}

#[cfg(test)]
#[path = "loose_sheets_tests.rs"]
mod tests;
