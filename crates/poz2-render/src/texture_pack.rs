//! Packs a finished picture into the blocks graphics cards read as they are (BC1, 3, 5 and 7).
//!
//! A texel is 4 bytes unpacked and one half to one byte in blocks, on the card and on the way to
//! every pixel that samples it. Retail's own textures are in blocks. POZ2 used to unpack them for
//! good, because it bleeds leaf atlases, splits normals from gloss and filters its own mips.
//! It still does all that and packs the result again, and what it left as it was goes to the
//! card in retail's own blocks, bit for bit.
//!
//! A card that has no such blocks gets the picture unpacked, as before.

use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, WgpuFeatures};
use bevy::render::renderer::RenderDevice;
use poz2_art::{RgtPixelFormat, RgtTexture, bcn};

/// What is in a picture, which decides the blocks it goes into.
#[derive(Clone, Copy)]
pub(crate) enum Sheet<'a> {
    /// Colours whose alpha nobody reads. With the retail texture whose texels these are, if there
    /// is one: its blocks are the top level then.
    Opaque(Option<&'a RgtTexture>),
    /// Colours with an alpha that counts.
    Alpha(Option<&'a RgtTexture>),
    /// The first two channels, each on its own: a normal map, whose third the renderer works out.
    Pair,
    /// Numbers that are no colours: occlusion, roughness and metal, or a normal with its length.
    Data,
}

/// What a [`crate::texture_upload::TextureStore`] wants done to a picture before it is put there.
/// The work is for whoever makes the picture, away from the thread that fills the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Finish {
    /// Whether it takes blocks.
    pub blocks: bool,
    /// Longest side (px).
    pub max_px: Option<u32>,
}

/// Whether the card can read all the blocks that are used here.
pub(crate) fn takes_blocks(device: &RenderDevice) -> bool {
    device.features().contains(WgpuFeatures::TEXTURE_COMPRESSION_BC)
}

impl Finish {
    /// The same for how rough and sooty a thing is: nobody sees on Low that the shine of a wall
    /// is half as fine as its paint.
    pub fn of_shine(self) -> Self {
        Self { max_px: self.max_px.map(|px| if px <= 512 { px / 2 } else { px }), ..self }
    }

    pub fn finish(self, mut image: Image, sheet: Sheet) -> Image {
        if let Some(max) = self.max_px {
            crate::graphics_presets::cap_texture(&mut image, max);
            // Reading a texture along its slant costs a slow card more than its size does. The
            // battlefield is seen from high up: no ground lies flatter than this makes good.
            if let ImageSampler::Descriptor(sampler) = &mut image.sampler {
                sampler.anisotropy_clamp = sampler.anisotropy_clamp.min(match max {
                    ..=256 => 2,
                    257..=512 => 4,
                    _ => 16,
                });
            }
        }
        if self.blocks {
            pack(&mut image, sheet);
        }
        image
    }
}

/// The blocks of `sheet` in the format `now` is.
fn packed_format(sheet: Sheet, now: TextureFormat) -> Option<TextureFormat> {
    use TextureFormat as F;
    Some(match (sheet, now) {
        (Sheet::Opaque(_), F::Rgba8UnormSrgb) => F::Bc1RgbaUnormSrgb,
        (Sheet::Alpha(_), F::Rgba8UnormSrgb) => F::Bc3RgbaUnormSrgb,
        (Sheet::Pair, F::Rg8Unorm | F::Rgba8Unorm) => F::Bc5RgUnorm,
        (Sheet::Data, F::Rgba8Unorm) => F::Bc7RgbaUnorm,
        _ => return None,
    })
}

/// Packs every level of every layer of `image`. Left as it is when its sides are no multiple of
/// four, which is the least a card takes, or when its format is none that can be packed.
pub(crate) fn pack(image: &mut Image, sheet: Sheet) {
    let size = image.texture_descriptor.size;
    let whole = size.width.is_multiple_of(4) && size.height.is_multiple_of(4) && size.width > 0 && size.height > 0;
    let Some(to) = packed_format(sheet, image.texture_descriptor.format).filter(|_| whole) else { return };
    let texel = if image.texture_descriptor.format == TextureFormat::Rg8Unorm { 2 } else { 4 };
    let levels: Vec<(u32, u32)> = (0..image.texture_descriptor.mip_level_count)
        .map(|level| ((size.width >> level).max(1), (size.height >> level).max(1)))
        .collect();
    let layer_bytes: usize = levels.iter().map(|(w, h)| (w * h) as usize * texel).sum();
    let Some(data) = image.data.as_ref() else { return };
    let layers: Vec<&[u8]> = data.chunks_exact(layer_bytes).take(size.depth_or_array_layers as usize).collect();
    if layers.len() < size.depth_or_array_layers as usize {
        return;
    }
    let pack_layer = |layer: &[u8]| {
        let mut out = Vec::new();
        let mut rest = layer;
        for (level, (w, h)) in levels.iter().copied().enumerate() {
            let (texels, after) = rest.split_at((w * h) as usize * texel);
            rest = after;
            let own = if level == 0 { retail_blocks(sheet, texels, w, h) } else { None };
            out.extend(own.unwrap_or_else(|| match to {
                TextureFormat::Bc1RgbaUnormSrgb => bcn::encode_bc1(texels, w, h),
                TextureFormat::Bc3RgbaUnormSrgb => bcn::encode_bc3(texels, w, h),
                TextureFormat::Bc5RgUnorm if texel == 4 => bcn::encode_bc5(texels, w, h),
                TextureFormat::Bc5RgUnorm => {
                    let wide: Vec<u8> = texels.as_chunks::<2>().0.iter().flat_map(|t| [t[0], t[1], 0, 255]).collect();
                    bcn::encode_bc5(&wide, w, h)
                }
                _ => bcn::encode_bc7(texels, w, h),
            }));
        }
        out
    };
    let packed = if let [one] = layers[..] {
        pack_layer(one)
    } else {
        // The ground of a map is one array, and nothing else is being made beside it.
        std::thread::scope(|scope| {
            let packers: Vec<_> = layers.iter().map(|layer| scope.spawn(|| pack_layer(layer))).collect();
            packers.into_iter().flat_map(|p| p.join().expect("packing a layer")).collect()
        })
    };
    image.data = Some(packed);
    image.texture_descriptor.format = to;
}

/// Retail's own blocks for the top level of `sheet`, if it is that big. `texels` are what they
/// hold, with the alpha POZ2 wants.
fn retail_blocks(sheet: Sheet, texels: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let (Sheet::Opaque(Some(rgt)) | Sheet::Alpha(Some(rgt))) = sheet else { return None };
    let data = rgt.data.get(..rgt.format.level_bytes(width, height))?;
    if (rgt.width, rgt.height) != (width, height) {
        return None;
    }
    match (sheet, rgt.format) {
        (Sheet::Alpha(_), RgtPixelFormat::Bc3) => Some(data.to_vec()),
        // A few sheets that are no cutouts have clear texels all the same. They would be holes in
        // whatever is drawn see-through, such as a gun under camouflage.
        (Sheet::Opaque(_), RgtPixelFormat::Bc1) => {
            let across = (width as usize).div_ceil(4);
            let blocks = data.as_chunks::<8>().0.iter().enumerate().map(|(i, block)| {
                if !bcn::has_holes(*block) {
                    return *block;
                }
                let (left, top) = (i % across * 4, i / across * 4);
                let rows = (top..top + 4).map(|y| (y * width as usize + left) * 4);
                let filled: Vec<u8> = rows.flat_map(|at| texels[at..at + 16].iter().copied()).collect();
                bcn::encode_bc1(&filled, 4, 4).try_into().unwrap_or(*block)
            });
            Some(blocks.flatten().collect())
        }
        (Sheet::Opaque(_), RgtPixelFormat::Bc2 | RgtPixelFormat::Bc3) => {
            Some(data.as_chunks::<16>().0.iter().flat_map(|b| bcn::four_colours(b[8..].try_into().unwrap_or([0; 8]))).collect())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_helpers::pixels;
    use crate::props::{MipMode, drop_top_mips, normal_image_rg8, prop_linear_image};

    const BLOCKS: Finish = Finish { blocks: true, max_px: None };

    fn picture(w: u32, h: u32) -> Vec<u8> {
        (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 90, 255]).collect()
    }

    fn colour(w: u32, h: u32) -> Image {
        let mut image = prop_linear_image(w, h, picture(w, h), MipMode::Color);
        image.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
        image
    }

    /// Bytes of a whole chain of `block`-byte blocks.
    fn chain(mut w: u32, mut h: u32, levels: u32, block: u32) -> usize {
        let mut bytes = 0;
        for _ in 0..levels {
            bytes += w.div_ceil(4) * h.div_ceil(4) * block;
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        bytes as usize
    }

    #[test]
    fn every_kind_of_sheet_goes_into_its_blocks_down_to_the_last_level() {
        use TextureFormat as F;
        let normal = || normal_image_rg8(64, 32, picture(64, 32));
        let data = || prop_linear_image(64, 32, picture(64, 32), MipMode::Linear);
        assert_eq!(
            pixels(&BLOCKS.finish(data(), Sheet::Pair)).len(),
            chain(64, 32, 7, 16),
            "two of four channels go alone"
        );
        for (image, sheet, format, block) in [
            (colour(64, 32), Sheet::Opaque(None), F::Bc1RgbaUnormSrgb, 8),
            (colour(64, 32), Sheet::Alpha(None), F::Bc3RgbaUnormSrgb, 16),
            (normal(), Sheet::Pair, F::Bc5RgUnorm, 16),
            (data(), Sheet::Data, F::Bc7RgbaUnorm, 16),
        ] {
            let levels = image.texture_descriptor.mip_level_count;
            assert_eq!(levels, 7);
            let packed = BLOCKS.finish(image, sheet);
            assert_eq!(packed.texture_descriptor.format, format);
            assert_eq!(packed.texture_descriptor.mip_level_count, levels);
            assert_eq!(pixels(&packed).len(), chain(64, 32, levels, block), "{format:?}");
        }
    }

    #[test]
    fn only_the_small_presets_halve_the_shine() {
        for (max_px, shine) in [(None, None), (Some(1024), Some(1024)), (Some(512), Some(256)), (Some(256), Some(128))] {
            assert_eq!(Finish { blocks: true, max_px }.of_shine(), Finish { blocks: true, max_px: shine });
        }
    }

    /// wgpu takes no blocks for a picture whose sides are no multiple of four.
    #[test]
    fn a_picture_that_does_not_fall_into_blocks_stays_as_it_is() {
        for (w, h) in [(2, 2), (6, 4), (4, 10), (1, 1)] {
            let image = BLOCKS.finish(colour(w, h), Sheet::Opaque(None));
            assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb, "{w}x{h}");
            assert_eq!(pixels(&image), pixels(&colour(w, h)));
        }
        // A card without blocks, and a sheet that is not what it is said to be.
        assert_eq!(pixels(&Finish::default().finish(colour(64, 64), Sheet::Opaque(None))), pixels(&colour(64, 64)));
        assert_eq!(BLOCKS.finish(colour(8, 8), Sheet::Pair).texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
    }

    #[test]
    fn the_cap_leaves_whole_levels_in_blocks_or_out_of_them() {
        for blocks in [false, true] {
            let small = Finish { blocks, max_px: Some(16) }.finish(colour(64, 32), Sheet::Opaque(None));
            assert_eq!(small.size(), UVec2::new(16, 8));
            // Cut after it was packed it is the same picture.
            let mut late = Finish { blocks, max_px: None }.finish(colour(64, 32), Sheet::Opaque(None));
            drop_top_mips(&mut late, 16);
            assert_eq!(late.texture_descriptor, small.texture_descriptor);
            assert_eq!(pixels(&late), pixels(&small));
        }
        // Blocks are never cut below one of them.
        let mut tiny = BLOCKS.finish(colour(64, 32), Sheet::Opaque(None));
        drop_top_mips(&mut tiny, 1);
        assert_eq!(tiny.size(), UVec2::new(8, 4));
    }

    #[test]
    fn retail_blocks_are_the_top_level_bit_for_bit() {
        let data = bcn::encode_bc1(&picture(16, 16), 16, 16);
        let rgt = RgtTexture { width: 16, height: 16, format: RgtPixelFormat::Bc1, data };
        let mut image = prop_linear_image(16, 16, rgt.decode_rgba8(), MipMode::Color);
        image.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
        let packed = BLOCKS.finish(image.clone(), Sheet::Opaque(Some(&rgt)));
        assert_eq!(pixels(&packed)[..rgt.data.len()], rgt.data);
        // Not when the picture was cut smaller than the file.
        let cut = Finish { blocks: true, max_px: Some(8) }.finish(image, Sheet::Opaque(Some(&rgt)));
        assert_eq!(cut.size(), UVec2::splat(8));
        assert_eq!(pixels(&cut).len(), chain(8, 8, 4, 8));
    }

    /// A clear texel in a sheet that is no cutout is dark and solid on the card, as it is in the
    /// picture; the blocks round it stay retail's.
    #[test]
    fn a_solid_sheet_has_no_holes() {
        let mut data = bcn::encode_bc1(&picture(16, 8), 16, 8);
        // The fifth block, the first of the second row: three colours, and every texel clear.
        data[32..40].copy_from_slice(&[0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        let rgt = RgtTexture { width: 16, height: 8, format: RgtPixelFormat::Bc1, data };
        let mut rgba = rgt.decode_rgba8();
        assert!(rgba.as_chunks::<4>().0.iter().any(|t| t[3] == 0));
        rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|t| t[3] = 255);
        let mut image = prop_linear_image(16, 8, rgba.clone(), MipMode::Color);
        image.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
        let packed = pixels(&BLOCKS.finish(image, Sheet::Opaque(Some(&rgt))))[..64].to_vec();
        assert_eq!((&packed[..32], &packed[40..]), (&rgt.data[..32], &rgt.data[40..]));
        assert_eq!(RgtTexture { data: packed, ..rgt }.decode_rgba8(), rgba);
    }

    /// Layers follow one another, each with its own levels.
    #[test]
    fn the_layers_of_an_array_are_packed_one_by_one() {
        let one = prop_linear_image(8, 8, picture(8, 8), MipMode::Linear);
        let mut both = one.clone();
        both.data = Some([pixels(&one), pixels(&one)].concat());
        both.texture_descriptor.size.depth_or_array_layers = 2;
        let (one, both) = (BLOCKS.finish(one, Sheet::Data), BLOCKS.finish(both, Sheet::Data));
        assert_eq!(pixels(&both), [pixels(&one), pixels(&one)].concat());
    }
}
