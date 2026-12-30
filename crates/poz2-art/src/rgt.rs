use std::io::{Cursor, Read};

use byteorder::{LittleEndian, ReadBytesExt};
use poz2_chunky::{Chunk, ChunkyFile};
use flate2::read::ZlibDecoder;

use crate::{ArtError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RgtPixelFormat {
    Bc1,   // DXT1 (TFMT format 13)
    Bc2,   // DXT3 (TFMT format 14)
    Bc3,   // DXT5 (TFMT format 15)
    Rgba8, // Uncompressed 32-bit BGRA/RGBA (TFMT format 0/2)
}

impl RgtPixelFormat {
    /// Bytes of one level of `width` × `height` texels.
    pub fn level_bytes(self, width: u32, height: u32) -> usize {
        let blocks = crate::bcn::blocks_along(width) as usize * crate::bcn::blocks_along(height) as usize;
        match self {
            Self::Bc1 => blocks * 8,
            Self::Bc2 | Self::Bc3 => blocks * 16,
            Self::Rgba8 => width as usize * height as usize * 4,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RgtTexture {
    pub width: u32,
    pub height: u32,
    pub format: RgtPixelFormat,
    /// Top-level mip (mip 0) raw GPU pixel/block bytes.
    pub data: Vec<u8>,
}

impl RgtTexture {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let (width, height, format, mut slices) = Self::parse_slices(bytes)?;
        Ok(Self {
            width,
            height,
            format,
            data: slices.swap_remove(0),
        })
    }

    /// Every slice of the texture's top mip, as one texture each.
    ///
    /// An ordinary `.rgt` has one. The `coh2_building_panel` substance sets
    /// (`substance_eastern_rural_dif` and kin, `TFMT` type 0) pack six equal slices into
    /// each mip record: one per substance of the building set, in the order of the
    /// substances' names. [`RgtTexture::parse`] returns the first slice alone.
    pub fn parse_layers(bytes: &[u8]) -> Result<Vec<Self>> {
        let (width, height, format, slices) = Self::parse_slices(bytes)?;
        Ok(slices
            .into_iter()
            .map(|data| Self {
                width,
                height,
                format,
                data,
            })
            .collect())
    }

    /// The whole mip chain as the file has it, from the full size down, still in its blocks.
    ///
    /// Ends at the first level that is missing, cannot be unpacked or is not half of the one
    /// before, so what is there can go to a graphics card as it stands. Files that pack several
    /// slices into a level give the first slice of each, as [`RgtTexture::parse`] does.
    pub fn parse_levels(bytes: &[u8]) -> Result<Vec<Self>> {
        let file = RgtFile::open(bytes)?;
        let mut levels: Vec<Self> = Vec::new();
        for record in file.records.iter().rev() {
            let Some((width, height, mut slices)) = file.unpack(record) else { break };
            let wanted = match levels.last() {
                None => (file.width, file.height),
                Some(above) => ((above.width / 2).max(1), (above.height / 2).max(1)),
            };
            let data = slices.swap_remove(0);
            if (width, height) != wanted || data.len() != file.format.level_bytes(width, height) {
                break;
            }
            levels.push(Self { width, height, format: file.format, data });
        }
        if levels.is_empty() {
            // Mip 0 by whatever way there is to it, or the reason there is none.
            levels.push(Self::parse(bytes)?);
        }
        Ok(levels)
    }

    /// Size, format and the slices of mip 0 (never empty).
    fn parse_slices(bytes: &[u8]) -> Result<(u32, u32, RgtPixelFormat, Vec<Vec<u8>>)> {
        let file = RgtFile::open(bytes)?;
        let (width, height) = (file.width, file.height);
        // Only mip 0 is kept. It comes last, so the smaller ones are unpacked only when it
        // cannot be.
        let mut best: Option<(u32, u32, Vec<Vec<u8>>)> = None;
        for record in file.records.iter().rev() {
            let Some((mw, mh, payload)) = file.unpack(record) else { continue };
            if best.as_ref().is_none_or(|b| mw > b.0) {
                best = Some((mw, mh, payload));
            }
            if (mw, mh) == (width, height) {
                break;
            }
        }

        let (bw, bh, data) =
            best.ok_or_else(|| ArtError::InvalidRgt("no decodable mip level in TDAT".into()))?;
        // Mip 0 must match the declared `TFMT` size. A smaller survivor means the full-res
        // record failed to inflate; refusing it keeps blurry low mips off the GPU (a census
        // of all 22,369 retail `DXTC` textures decodes mip 0 at exactly `TFMT` size).
        if width > 0 && height > 0 && (bw != width || bh != height) {
            return Err(ArtError::InvalidRgt(format!(
                "mip 0 {width}x{height} not decodable (largest decoded mip {bw}x{bh})"
            )));
        }
        Ok((bw, bh, file.format, data))
    }

    /// The `TFMT` (mip 0) size an `.rgt` declares, without decoding any mip data.
    pub fn declared_size(bytes: &[u8]) -> Result<(u32, u32)> {
        let chunky = ChunkyFile::parse(bytes)?;
        let dxtc = find_chunk_recursive(&chunky.chunks, "DXTC")
            .ok_or_else(|| ArtError::InvalidRgt("missing FOLD:DXTC chunk".into()))?;
        let tfmt = dxtc
            .find_child("TFMT")
            .ok_or_else(|| ArtError::InvalidRgt("missing DATA:TFMT chunk".into()))?;
        if tfmt.data.len() < 8 {
            return Err(ArtError::InvalidRgt("TFMT shorter than 8 bytes".into()));
        }
        let w = u32::from_le_bytes(tfmt.data[0..4].try_into().unwrap_or([0; 4]));
        let h = u32::from_le_bytes(tfmt.data[4..8].try_into().unwrap_or([0; 4]));
        Ok((w, h))
    }

    /// Decode BC1/BC2/BC3/RGBA8 mip data on the CPU into top-to-bottom RGBA8 pixels.
    pub fn decode_rgba8(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        if self.format == RgtPixelFormat::Rgba8 {
            return self.data.clone();
        }
        let mut out = vec![0u8; w * h * 4];
        let bw = w.div_ceil(4);
        let bh = h.div_ceil(4);
        let block_bytes = match self.format {
            RgtPixelFormat::Bc1 => 8,
            RgtPixelFormat::Bc2 | RgtPixelFormat::Bc3 => 16,
            RgtPixelFormat::Rgba8 => 4,
        };

        for by in 0..bh {
            for bx in 0..bw {
                let bidx = (by * bw + bx) * block_bytes;
                if bidx + block_bytes > self.data.len() {
                    continue;
                }
                let block = &self.data[bidx..bidx + block_bytes];
                let (color_block, alphas) = match self.format {
                    RgtPixelFormat::Bc1 => (block, [255u8; 16]),
                    RgtPixelFormat::Bc2 => (&block[8..16], decode_bc2_alpha(&block[0..8])),
                    RgtPixelFormat::Bc3 => (&block[8..16], decode_bc3_alpha(&block[0..8])),
                    RgtPixelFormat::Rgba8 => continue,
                };
                let c0 = u16::from_le_bytes([color_block[0], color_block[1]]);
                let c1 = u16::from_le_bytes([color_block[2], color_block[3]]);
                let rgb0 = rgb565_to_rgb8(c0);
                let rgb1 = rgb565_to_rgb8(c1);
                let palette = if self.format == RgtPixelFormat::Bc1 && c0 <= c1 {
                    [
                        [rgb0[0], rgb0[1], rgb0[2], 255],
                        [rgb1[0], rgb1[1], rgb1[2], 255],
                        [
                            ((u16::from(rgb0[0]) + u16::from(rgb1[0])) / 2) as u8,
                            ((u16::from(rgb0[1]) + u16::from(rgb1[1])) / 2) as u8,
                            ((u16::from(rgb0[2]) + u16::from(rgb1[2])) / 2) as u8,
                            255,
                        ],
                        [0, 0, 0, 0],
                    ]
                } else {
                    [
                        [rgb0[0], rgb0[1], rgb0[2], 255],
                        [rgb1[0], rgb1[1], rgb1[2], 255],
                        [
                            ((2 * u16::from(rgb0[0]) + u16::from(rgb1[0])) / 3) as u8,
                            ((2 * u16::from(rgb0[1]) + u16::from(rgb1[1])) / 3) as u8,
                            ((2 * u16::from(rgb0[2]) + u16::from(rgb1[2])) / 3) as u8,
                            255,
                        ],
                        [
                            ((u16::from(rgb0[0]) + 2 * u16::from(rgb1[0])) / 3) as u8,
                            ((u16::from(rgb0[1]) + 2 * u16::from(rgb1[1])) / 3) as u8,
                            ((u16::from(rgb0[2]) + 2 * u16::from(rgb1[2])) / 3) as u8,
                            255,
                        ],
                    ]
                };

                let bits = u32::from_le_bytes([
                    color_block[4],
                    color_block[5],
                    color_block[6],
                    color_block[7],
                ]);
                for py in 0..4 {
                    let y = by * 4 + py;
                    if y >= h {
                        continue;
                    }
                    for px in 0..4 {
                        let x = bx * 4 + px;
                        if x >= w {
                            continue;
                        }
                        let i = py * 4 + px;
                        let ci = ((bits >> (i * 2)) & 3) as usize;
                        let mut rgba = palette[ci];
                        if self.format != RgtPixelFormat::Bc1 {
                            rgba[3] = alphas[i];
                        }
                        let dst = (y * w + x) * 4;
                        out[dst..dst + 4].copy_from_slice(&rgba);
                    }
                }
            }
        }
        out
    }
}

/// One mip level of an `.rgt` as it lies in the file.
struct RgtRecord<'a> {
    /// Its size once unpacked, header included.
    unpacked: usize,
    stored: &'a [u8],
}

/// An `.rgt` opened up to its mip records, none of them unpacked yet.
struct RgtFile<'a> {
    width: u32,
    height: u32,
    format: RgtPixelFormat,
    /// From the smallest (1x1) to the largest (mip 0).
    records: Vec<RgtRecord<'a>>,
}

impl<'a> RgtFile<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self> {
        let chunky = ChunkyFile::parse(bytes)?;
        let dxtc = find_chunk_recursive(&chunky.chunks, "DXTC")
            .ok_or_else(|| ArtError::InvalidRgt("missing FOLD:DXTC chunk".into()))?;
        let tfmt = dxtc
            .find_child("TFMT")
            .ok_or_else(|| ArtError::InvalidRgt("missing DATA:TFMT chunk".into()))?;
        let tman = dxtc
            .find_child("TMAN")
            .ok_or_else(|| ArtError::InvalidRgt("missing DATA:TMAN chunk".into()))?;
        let tdat = dxtc
            .find_child("TDAT")
            .ok_or_else(|| ArtError::InvalidRgt("missing DATA:TDAT chunk".into()))?;

        if tfmt.data.len() < 20 {
            return Err(ArtError::InvalidRgt("TFMT shorter than 20 bytes".into()));
        }
        let mut fc = Cursor::new(tfmt.data);
        let width = fc.read_u32::<LittleEndian>()?;
        let height = fc.read_u32::<LittleEndian>()?;
        let _depth = fc.read_u32::<LittleEndian>()?;
        let _ttype = fc.read_u32::<LittleEndian>()?;
        let fmt_id = fc.read_u32::<LittleEndian>()?;

        let format = match fmt_id {
            13 | 22 => RgtPixelFormat::Bc1,
            14 | 23 => RgtPixelFormat::Bc2,
            15 | 24 => RgtPixelFormat::Bc3,
            0 | 2 => RgtPixelFormat::Rgba8,
            other => {
                return Err(ArtError::InvalidRgt(format!(
                    "unsupported RGT TFMT format id {other}"
                )));
            }
        };

        if tman.data.len() < 4 {
            return Err(ArtError::InvalidRgt("TMAN truncated".into()));
        }
        let mut mc = Cursor::new(tman.data);
        let mip_count = mc.read_u32::<LittleEndian>()? as usize;
        if mip_count == 0 || 4 + mip_count * 8 > tman.data.len() {
            return Err(ArtError::InvalidRgt(format!(
                "invalid TMAN mip_count {mip_count}"
            )));
        }

        // TMAN stores interleaved (uncompressed_rec_size, stored_rec_size) pairs per mip,
        // ordered from smallest (1x1) to largest (mip 0 = full width x height).
        let mut pairs = Vec::with_capacity(mip_count);
        for _ in 0..mip_count {
            let uncomp = mc.read_u32::<LittleEndian>()? as usize;
            let stored = mc.read_u32::<LittleEndian>()? as usize;
            pairs.push((uncomp, stored));
        }

        let mut offset = 0usize;
        let mut records = Vec::with_capacity(pairs.len());
        for (unpacked, stored) in pairs {
            let Some(data) = tdat.data.get(offset..offset + stored) else { break };
            records.push(RgtRecord { unpacked, stored: data });
            offset += stored;
        }
        Ok(Self { width, height, format, records })
    }

    /// Size and slices (never empty) of one mip level, or `None` when it cannot be unpacked.
    fn unpack(&self, record: &RgtRecord) -> Option<(u32, u32, Vec<Vec<u8>>)> {
        let slice = record.stored;
        let inflate = |head: &[u8], packed: &[u8]| -> Option<Vec<u8>> {
            let mut out = Vec::with_capacity(record.unpacked);
            out.extend_from_slice(head);
            ZlibDecoder::new(Cursor::new(packed)).read_to_end(&mut out).ok()?;
            Some(out)
        };
        // The entire record (its 16-byte mip header with it) or what follows the header may be
        // zlib-compressed.
        let mut raw = if slice.len() >= record.unpacked {
            slice.to_vec()
        } else if slice.len() >= 2 && slice[0] == 0x78 {
            inflate(&[], slice)?
        } else if slice.len() > 18 && slice[16] == 0x78 {
            inflate(&slice[..16], &slice[16..])?
        } else {
            slice.to_vec()
        };
        if raw.len() < 16 {
            return None;
        }
        // Level, width, height, bytes.
        let word = |at: usize| u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]);
        let (width, height, size) = (word(4), word(8), word(12) as usize);
        if size == 0 || 16 + size > raw.len() || width == 0 || height == 0 {
            return None;
        }
        // The header's size is one slice's; a substance set's record holds six.
        let mut payload: Vec<Vec<u8>> = if raw.len() - 16 < 2 * size {
            raw.truncate(16 + size);
            raw.drain(..16);
            vec![raw]
        } else {
            raw[16..].chunks_exact(size).map(<[u8]>::to_vec).collect()
        };
        if self.format == RgtPixelFormat::Rgba8 {
            // Convert BGRA -> RGBA
            for px in payload.iter_mut().flat_map(|slice| slice.as_chunks_mut::<4>().0) {
                px.swap(0, 2);
            }
        }
        Some((width, height, payload))
    }
}

/// Byte size of the classic DDS header (magic + `DDS_HEADER`).
const DDS_HEADER_LEN: usize = 128;
/// `DDS_HEADER_DXT10` extension that follows the header when the FourCC is `DX10`.
const DDS_DX10_LEN: usize = 20;
/// `DDSCAPS2_CUBEMAP`.
const DDSCAPS2_CUBEMAP: u32 = 0x200;
/// All six `DDSCAPS2_CUBEMAP_POSITIVEX .. NEGATIVEZ` face bits.
const DDSCAPS2_CUBEMAP_ALL_FACES: u32 = 0xFC00;
/// `DDPF_FOURCC`.
const DDPF_FOURCC: u32 = 0x4;
/// `DDPF_RGB`.
const DDPF_RGB: u32 = 0x40;
/// `DDSD_MIPMAPCOUNT`.
const DDSD_MIPMAPCOUNT: u32 = 0x2_0000;

/// Texel encoding of a DDS cubemap as stored on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DdsCubeFormat {
    /// `D3DFMT_A32B32G32R32F` (FourCC 116) / `DXGI_FORMAT_R32G32B32A32_FLOAT`: 16 B per texel.
    Rgba32Float,
    /// `D3DFMT_A16B16G16R16F` (FourCC 113) / `DXGI_FORMAT_R16G16B16A16_FLOAT`: 8 B per texel.
    Rgba16Float,
    /// 32-bit uncompressed `A8R8G8B8` / `A8B8G8R8` (bit masks): 4 B per texel, UNORM.
    Rgba8,
}

impl DdsCubeFormat {
    fn texel_bytes(self) -> usize {
        match self {
            Self::Rgba32Float => 16,
            Self::Rgba16Float => 8,
            Self::Rgba8 => 4,
        }
    }
}

/// A decoded six-face DDS cubemap (retail `environmentmaps/<name>_dif.dds` / `_spc.dds`).
///
/// Texels are linear RGBA `f32`, laid out face-major then mip-major exactly like the
/// DDS file and like wgpu's `TextureDataOrder::LayerMajor`: for each face `+X, -X, +Y,
/// -Y, +Z, -Z`, every mip from the full `size` down. Retail CoH2 env maps are
/// 128² `A32B32G32R32F`: `_dif` carries one mip (1,572,992 B), `_spc` a full 8-mip chain
/// (2,097,248 B) whose lower mips are the pre-blurred glossy reflections.
#[derive(Debug, Clone, PartialEq)]
pub struct DdsCubemap {
    /// Edge length of mip 0 of every face, in texels.
    pub size: u32,
    /// Mips per face (at least 1).
    pub mip_count: u32,
    /// Encoding of the source file.
    pub source_format: DdsCubeFormat,
    /// `6 * sum(mip texels) * 4` linear floats (RGBA), face-major then mip-major.
    pub rgba: Vec<f32>,
}

impl DdsCubemap {
    /// Edge length of `mip` (never below 1).
    pub fn mip_size(&self, mip: u32) -> u32 {
        (self.size >> mip.min(31)).max(1)
    }

    /// Float count (RGBA) of one face's whole mip chain.
    pub fn floats_per_face(&self) -> usize {
        (0..self.mip_count)
            .map(|m| {
                let s = self.mip_size(m) as usize;
                s * s * 4
            })
            .sum()
    }

    /// The RGBA floats of `face` (0..6) at `mip`.
    pub fn face_mip(&self, face: usize, mip: u32) -> &[f32] {
        let per_face = self.floats_per_face();
        let mut offset = face.min(5) * per_face;
        for m in 0..mip.min(self.mip_count.saturating_sub(1)) {
            let s = self.mip_size(m) as usize;
            offset += s * s * 4;
        }
        let s = self.mip_size(mip.min(self.mip_count.saturating_sub(1))) as usize;
        &self.rgba[offset..offset + s * s * 4]
    }

    /// Mean linear RGB of `face`'s mip 0.
    pub fn face_mean_rgb(&self, face: usize) -> [f32; 3] {
        let texels = self.face_mip(face, 0);
        let n = (texels.len() / 4).max(1) as f32;
        let mut sum = [0.0f32; 3];
        for px in texels.as_chunks::<4>().0 {
            for c in 0..3 {
                sum[c] += px[c];
            }
        }
        sum.map(|v| v / n)
    }

    /// Parse a six-face DDS cubemap (classic header or `DX10` extension).
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let bad = |msg: String| ArtError::InvalidRgt(format!("DDS cubemap: {msg}"));
        if bytes.len() < DDS_HEADER_LEN || &bytes[0..4] != b"DDS " {
            return Err(bad("missing 'DDS ' magic".into()));
        }
        let u32_at = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap_or([0; 4]));
        if u32_at(4) != 124 {
            return Err(bad(format!("header size {} is not 124", u32_at(4))));
        }
        let flags = u32_at(8);
        let height = u32_at(12);
        let width = u32_at(16);
        let declared_mips = if flags & DDSD_MIPMAPCOUNT != 0 {
            u32_at(28).max(1)
        } else {
            1
        };
        let pf_flags = u32_at(80);
        let fourcc = u32_at(84);
        let rgb_bits = u32_at(88);
        let r_mask = u32_at(92);
        let caps2 = u32_at(112);
        if caps2 & DDSCAPS2_CUBEMAP == 0 || caps2 & DDSCAPS2_CUBEMAP_ALL_FACES != DDSCAPS2_CUBEMAP_ALL_FACES {
            return Err(bad(format!("not a six-face cubemap (caps2 {caps2:#x})")));
        }
        if width == 0 || width != height || width > 4096 {
            return Err(bad(format!("face size {width}x{height} is not a square <= 4096")));
        }
        let mut data_start = DDS_HEADER_LEN;
        let (format, bgra) = if pf_flags & DDPF_FOURCC != 0 {
            match fourcc {
                116 => (DdsCubeFormat::Rgba32Float, false),
                113 => (DdsCubeFormat::Rgba16Float, false),
                0x3031_5844 => {
                    // "DX10": DXGI format follows the header.
                    if bytes.len() < DDS_HEADER_LEN + DDS_DX10_LEN {
                        return Err(bad("truncated DX10 header".into()));
                    }
                    data_start += DDS_DX10_LEN;
                    match u32_at(DDS_HEADER_LEN) {
                        2 => (DdsCubeFormat::Rgba32Float, false),
                        10 => (DdsCubeFormat::Rgba16Float, false),
                        28 => (DdsCubeFormat::Rgba8, false),
                        87 => (DdsCubeFormat::Rgba8, true),
                        other => return Err(bad(format!("unsupported DXGI format {other}"))),
                    }
                }
                other => return Err(bad(format!("unsupported FourCC {other:#x}"))),
            }
        } else if pf_flags & DDPF_RGB != 0 && rgb_bits == 32 {
            // A8R8G8B8 keeps red in bits 16..24 (BGRA bytes); A8B8G8R8 in bits 0..8.
            (DdsCubeFormat::Rgba8, r_mask == 0x00FF_0000)
        } else {
            return Err(bad(format!("unsupported pixel format flags {pf_flags:#x}")));
        };
        // Clamp a declared mip count to the real chain length of `width`.
        let full_chain = 32 - width.leading_zeros();
        let mip_count = declared_mips.min(full_chain).max(1);
        let texels_per_face: usize = (0..mip_count)
            .map(|m| {
                let s = (width >> m).max(1) as usize;
                s * s
            })
            .sum();
        let need = texels_per_face * 6 * format.texel_bytes();
        let payload = bytes
            .get(data_start..data_start + need)
            .ok_or_else(|| bad(format!("payload needs {need} B, file has {}", bytes.len() - data_start)))?;
        let mut rgba = Vec::with_capacity(texels_per_face * 6 * 4);
        match format {
            DdsCubeFormat::Rgba32Float => {
                for c in payload.as_chunks::<4>().0 {
                    let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                    rgba.push(if v.is_finite() { v } else { 0.0 });
                }
            }
            DdsCubeFormat::Rgba16Float => {
                for c in payload.as_chunks::<2>().0 {
                    let v = f16_bits_to_f32(u16::from_le_bytes([c[0], c[1]]));
                    rgba.push(if v.is_finite() { v } else { 0.0 });
                }
            }
            DdsCubeFormat::Rgba8 => {
                for px in payload.as_chunks::<4>().0 {
                    let (r, b) = if bgra { (px[2], px[0]) } else { (px[0], px[2]) };
                    // UNORM bytes are sRGB-encoded colour; IBL wants linear radiance.
                    rgba.extend([
                        srgb_byte_to_linear(r),
                        srgb_byte_to_linear(px[1]),
                        srgb_byte_to_linear(b),
                        px[3] as f32 / 255.0,
                    ]);
                }
            }
        }
        Ok(Self {
            size: width,
            mip_count,
            source_format: format,
            rgba,
        })
    }
}

fn srgb_byte_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// IEEE 754 half (binary16) bits to `f32`.
pub fn f16_bits_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1F) as u32;
    let frac = (h & 0x3FF) as u32;
    let bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut f = frac;
            while f & 0x400 == 0 {
                f <<= 1;
                e -= 1;
            }
            (sign << 31) | ((e as u32) << 23) | ((f & 0x3FF) << 13)
        }
    } else if exp == 0x1F {
        (sign << 31) | 0x7F80_0000 | (frac << 13)
    } else {
        (sign << 31) | ((exp + 127 - 15) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
}

/// `f32` to IEEE 754 half (binary16) bits, round-to-nearest-even, saturating to ±65504
/// (env-map radiance must never become `inf` on the GPU).
pub fn f32_to_f16_bits(v: f32) -> u16 {
    if v.is_nan() {
        return 0x7E00;
    }
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let abs = v.abs();
    if abs >= 65504.0 {
        return sign | 0x7BFF;
    }
    if abs < 6.103_515_6e-5 {
        // Subnormal half (or zero): value / 2^-24.
        let m = (abs / 5.960_464_5e-8).round() as u16;
        return sign | m.min(0x3FF);
    }
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let mant = bits & 0x7F_FFFF;
    let mut half = ((exp as u32) << 10) | (mant >> 13);
    let rem = mant & 0x1FFF;
    if rem > 0x1000 || (rem == 0x1000 && (half & 1) == 1) {
        half += 1;
    }
    sign | (half.min(0x7BFF) as u16)
}

pub(crate) fn rgb565_to_rgb8(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 0x1f) as u8;
    let g = ((c >> 5) & 0x3f) as u8;
    let b = (c & 0x1f) as u8;
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

fn decode_bc2_alpha(b: &[u8]) -> [u8; 16] {
    let mut out = [255u8; 16];
    for row in 0..4 {
        let word = u16::from_le_bytes([b[row * 2], b[row * 2 + 1]]);
        for col in 0..4 {
            let a4 = ((word >> (col * 4)) & 0x0f) as u8;
            out[row * 4 + col] = (a4 << 4) | a4;
        }
    }
    out
}

pub(crate) fn decode_bc3_alpha(b: &[u8]) -> [u8; 16] {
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

fn find_chunk_recursive<'b, 'a>(chunks: &'b [Chunk<'a>], id: &str) -> Option<&'b Chunk<'a>> {
    for c in chunks {
        if c.id_str() == id {
            return Some(c);
        }
        if let Some(found) = find_chunk_recursive(&c.children, id) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M80: a building's substance textures hold one slice per substance in every mip
    /// record (six per set). `parse` reads the first, `parse_layers` all of them; an
    /// ordinary texture is a single slice.
    #[test]
    fn retail_substance_sets_decode_one_slice_per_substance() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            eprintln!("skipping: VFS mount failed");
            return;
        };
        let base = "data/art/environment/buildings/eastern_rural/shared_textures/substances/substance_eastern_rural";
        for kind in ["dif", "nrm"] {
            let bytes = vfs.read(&format!("{base}_{kind}.rgt")).expect("substance set reads");
            let first = RgtTexture::parse(&bytes).expect("first slice");
            let slices = RgtTexture::parse_layers(&bytes).expect("all slices");
            assert_eq!(slices.len(), 6, "{kind}: one slice per substance");
            assert_eq!(slices[0].data, first.data, "{kind}: `parse` is the first slice");
            for (i, slice) in slices.iter().enumerate() {
                assert_eq!((slice.width, slice.height, slice.format), (first.width, first.height, first.format));
                assert_eq!(slice.data.len(), first.data.len(), "{kind} slice {i}");
                assert!(i == 0 || slice.data != first.data, "{kind} slice {i} is its own picture");
            }
        }
        let plain = vfs
            .read("data/art/armies/soviet/soldiers/conscript/conscript_dif.rgt")
            .expect("conscript texture reads");
        assert_eq!(RgtTexture::parse_layers(&plain).expect("decodes").len(), 1);
    }

    /// Every texture the unit renderer leans on decodes at its full `TFMT` (mip 0) size.
    #[test]
    fn retail_unit_textures_decode_full_resolution_mip0() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            eprintln!("skipping: VFS mount failed");
            return;
        };
        for (path, w, h) in [
            (
                "data/art/armies/soviet/soldiers/conscript/conscript_dif.rgt",
                1024u32,
                1024u32,
            ),
            (
                "data/art/armies/soviet/soldiers/conscript/conscript_nrm.rgt",
                1024,
                1024,
            ),
            (
                "data/art/armies/soviet/soldiers/conscript/conscript_head_dif.rgt",
                512,
                256,
            ),
            (
                "data/art/armies/common/base/basehead/base_head_04_dif.rgt",
                512,
                256,
            ),
            (
                "data/art/armies/common/base/basehead/base_head_04_nrm.rgt",
                512,
                256,
            ),
            (
                "data/art/armies/soviet/vehicles/t34_76/t34_76_dif.rgt",
                2048,
                2048,
            ),
            (
                "data/art/armies/soviet/vehicles/t34_76/t34_76_nrm.rgt",
                2048,
                2048,
            ),
            (
                "data/art/armies/british/structures/base_hq/base_hq_dif.rgt",
                2048,
                2048,
            ),
            (
                "data/art/armies/british/structures/base_hq/base_hq_nrm.rgt",
                2048,
                2048,
            ),
        ] {
            let bytes = vfs.read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert_eq!(
                RgtTexture::declared_size(&bytes).unwrap(),
                (w, h),
                "{path} TFMT"
            );
            let tex = RgtTexture::parse(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert_eq!((tex.width, tex.height), (w, h), "{path} decoded mip");
            let blocks = (w as usize / 4) * (h as usize / 4);
            let bpb = if tex.format == RgtPixelFormat::Bc1 {
                8
            } else {
                16
            };
            assert_eq!(tex.data.len(), blocks * bpb, "{path} mip 0 payload");
            assert_eq!(tex.decode_rgba8().len(), (w * h * 4) as usize);
        }
    }

    /// Retail `_nrm` maps carry spec in R and gloss in B (DXT5nm normal in A/G).
    #[test]
    fn retail_vehicle_normal_map_is_packed_dxt5nm() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let tex = RgtTexture::parse(
            &vfs.read("data/art/armies/soviet/vehicles/t34_76/t34_76_nrm.rgt")
                .unwrap(),
        )
        .unwrap();
        let un = crate::pbr::unpack_normal_map(&tex);
        let gloss = un.gloss.expect("packed gloss");
        let spec = un.specular.expect("packed spec");
        assert_eq!(gloss.len(), 2048 * 2048);
        let g_mean = gloss.iter().map(|&v| v as f64).sum::<f64>() / gloss.len() as f64;
        let s_mean = spec.iter().map(|&v| v as f64).sum::<f64>() / spec.len() as f64;
        assert!((40.0..120.0).contains(&g_mean), "gloss mean {g_mean}");
        assert!(s_mean < 40.0, "painted hull spec mean {s_mean}");
        // Unit-length reconstructed normals.
        for px in un.normal_rgba.as_chunks::<4>().0.iter().step_by(9973) {
            let v: Vec<f32> = px[..3].iter().map(|&c| c as f32 / 127.5 - 1.0).collect();
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((len - 1.0).abs() < 0.08, "normal length {len}");
        }
    }
    fn live_vfs() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    /// M27: retail `_dif` / `_spc` environment maps decode as six-face 128² RGBA32F
    /// cubemaps (`_dif` one mip, `_spc` the full 8-mip glossy chain) with real radiance.
    #[test]
    fn retail_environment_cubemaps_decode_six_faces() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for name in ["spring_morning_clear", "winter_evening_frozen"] {
            for (suffix, mips, len) in [("dif", 1u32, 1_572_992usize), ("spc", 8, 2_097_248)] {
                let path = format!("data/art/scenarios/textures/environmentmaps/{name}_{suffix}.dds");
                let bytes = vfs.read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
                assert_eq!(bytes.len(), len, "{path} size");
                let cube = DdsCubemap::parse(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
                assert_eq!(cube.size, 128, "{path} face size");
                assert_eq!(cube.mip_count, mips, "{path} mips");
                assert_eq!(cube.source_format, DdsCubeFormat::Rgba32Float, "{path} format");
                assert_eq!(cube.rgba.len(), 6 * cube.floats_per_face(), "{path} payload");
                for face in 0..6 {
                    let px = cube.face_mip(face, 0);
                    assert_eq!(px.len(), 128 * 128 * 4, "{path} face {face}");
                    assert!(px.iter().all(|v| v.is_finite() && *v >= 0.0), "{path} face {face} finite");
                    let mean = cube.face_mean_rgb(face);
                    assert!(mean.iter().sum::<f32>() > 0.05, "{path} face {face} non-zero {mean:?}");
                    // Smallest mip is a single texel.
                    assert_eq!(cube.face_mip(face, mips - 1).len(), if mips == 1 { 128 * 128 * 4 } else { 4 });
                }
                // +Y (sky) is brighter than -Y (ground) in every retail env map.
                let up: f32 = cube.face_mean_rgb(2).iter().sum();
                let down: f32 = cube.face_mean_rgb(3).iter().sum();
                assert!(up > down, "{path}: sky {up} brighter than ground {down}");
            }
        }
    }

    #[test]
    fn dds_cubemap_rejects_non_cubes_and_round_trips_halfs() {
        assert!(DdsCubemap::parse(b"not a dds").is_err());
        let mut header = vec![0u8; 128 + 6 * 16];
        header[0..4].copy_from_slice(b"DDS ");
        header[4..8].copy_from_slice(&124u32.to_le_bytes());
        header[12..16].copy_from_slice(&1u32.to_le_bytes());
        header[16..20].copy_from_slice(&1u32.to_le_bytes());
        header[80..84].copy_from_slice(&DDPF_FOURCC.to_le_bytes());
        header[84..88].copy_from_slice(&116u32.to_le_bytes());
        // No cube caps: rejected.
        assert!(DdsCubemap::parse(&header).is_err());
        header[112..116].copy_from_slice(&(DDSCAPS2_CUBEMAP | DDSCAPS2_CUBEMAP_ALL_FACES).to_le_bytes());
        for face in 0..6 {
            let off = 128 + face * 16;
            header[off..off + 4].copy_from_slice(&(face as f32).to_le_bytes());
        }
        let cube = DdsCubemap::parse(&header).unwrap();
        assert_eq!((cube.size, cube.mip_count), (1, 1));
        assert_eq!(cube.face_mip(5, 0)[0], 5.0);
        for v in [0.0f32, 1.0, -2.5, 0.333, 1.0e-6, 3.4, 60_000.0] {
            let back = f16_bits_to_f32(f32_to_f16_bits(v));
            assert!((back - v).abs() <= v.abs() * 1.0e-3 + 1.0e-7, "{v} -> {back}");
        }
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(1.0e9)), 65504.0);
    }

}

