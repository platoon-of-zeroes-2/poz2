//! Clean-room loader for CoH2's Scaleform GFx (`data/ui/bin/coh2ui.gfx`) UI icon atlases.
//!
//! Reads Tag `1009` (`DefineExternalImage2`), Tag `1008` (`DefineSubImage`), and Tag `76`
//! (`SymbolClass`) directly from the user's local `UIHigh.sga`/`UILow.sga`, then decodes only the
//! requested sub-rectangles from `data/ui/assets/textures/coh2ui_*.dds` into crisp RGBA8 icons.

use std::collections::{HashMap, HashSet};

use poz2_vfs::Vfs;

#[derive(Debug, Clone)]
pub struct RgbaIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
struct AtlasRef {
    dds_vfs_path: String,
}

#[derive(Debug, Clone, Copy)]
struct SubImageRect {
    atlas_id: u16,
    x1: u16,
    y1: u16,
    x2: u16,
    y2: u16,
}

/// One child placement decoded from a Scaleform GFx `DefineSprite` (Tag 39) frame-1 timeline.
#[derive(Debug, Clone)]
pub struct GfxSpritePlacement {
    pub depth: u16,
    pub character_id: Option<u16>,
    pub symbol_name: Option<String>,
    pub instance_name: String,
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

/// Decoded 9-slice scaling rectangle from SWF `DefineScalingGrid` (Tag 78), in pixels.
#[derive(Debug, Clone, Copy)]
pub struct GfxScale9Grid {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// Decoded frame-1 layout of a named Scaleform GFx `DefineSprite` screen or widget.
#[derive(Debug, Clone)]
pub struct GfxSpriteLayout {
    pub name: String,
    pub character_id: u16,
    pub frame_count: u16,
    pub placements: Vec<GfxSpritePlacement>,
}

pub struct GfxIconAtlas {
    atlases: HashMap<u16, AtlasRef>,
    sub_images: HashMap<u16, SubImageRect>,
    symbols: HashMap<String, u16>,
    cid_to_symbol: HashMap<u16, String>,
    sprites: HashMap<u16, (u16, Vec<GfxSpritePlacement>)>,
    scaling_grids: HashMap<u16, GfxScale9Grid>,
}

impl GfxIconAtlas {
    /// Parse `data/ui/bin/coh2ui.gfx` from the mounted CoH2 VFS.
    pub fn parse_from_vfs(vfs: &Vfs) -> Option<Self> {
        let data = vfs.read("data/ui/bin/coh2ui.gfx").ok()?;
        if data.len() < 16 || (&data[0..3] != b"GFX" && &data[0..3] != b"SWF") {
            return None;
        }
        let raw = &data[8..];
        let nbits = (raw[0] >> 3) as usize;
        let rect_bytes = (5 + nbits * 4).div_ceil(8);
        let mut pos = rect_bytes + 4; // + frame_rate(2) + frame_count(2)

        let mut atlases = HashMap::new();
        let mut sub_images = HashMap::new();
        let mut symbols = HashMap::new();
        let mut cid_to_symbol = HashMap::new();
        let mut sprites = HashMap::new();
        let mut scaling_grids = HashMap::new();

        while pos + 2 <= raw.len() {
            let hdr = u16::from_le_bytes([raw[pos], raw[pos + 1]]);
            pos += 2;
            let code = hdr >> 6;
            let mut length = (hdr & 0x3F) as usize;
            if length == 0x3F {
                if pos + 4 > raw.len() {
                    break;
                }
                length = u32::from_le_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]])
                    as usize;
                pos += 4;
            }
            if pos + length > raw.len() {
                break;
            }
            let body = &raw[pos..pos + length];
            pos += length;

            match code {
                0 => break,
                39 if body.len() >= 4 => {
                    // DefineSprite: cid(u16), frame_count(u16), inner tags
                    let cid = u16::from_le_bytes([body[0], body[1]]);
                    let frame_count = u16::from_le_bytes([body[2], body[3]]);
                    let placements = parse_sprite_frame1(&body[4..]);
                    sprites.insert(cid, (frame_count, placements));
                }
                78 if body.len() >= 3 => {
                    // DefineScalingGrid: cid(u16), SWF RECT (twips / 20)
                    let cid = u16::from_le_bytes([body[0], body[1]]);
                    if let Some((x0, y0, w, h)) = read_swf_rect(&body[2..]) {
                        scaling_grids.insert(
                            cid,
                            GfxScale9Grid {
                                left: x0,
                                top: y0,
                                width: w,
                                height: h,
                            },
                        );
                    }
                }
                1009 if body.len() >= 12 => {
                    // DefineExternalImage2: cid(u16), u1(u16), fmt(u16), w(u16), h(u16),
                    // target_name(len-prefixed), file_name(len-prefixed)
                    let cid = u16::from_le_bytes([body[0], body[1]]);
                    let mut p = 10;
                    if p < body.len() {
                        let nlen = body[p] as usize;
                        p += 1 + nlen;
                    }
                    if p < body.len() {
                        let flen = body[p] as usize;
                        p += 1;
                        if p + flen <= body.len() {
                            let fname = String::from_utf8_lossy(&body[p..p + flen]);
                            let stem = fname
                                .trim()
                                .trim_end_matches(".tga")
                                .trim_end_matches(".TGA")
                                .trim_end_matches(".dds")
                                .trim_end_matches(".DDS")
                                .to_ascii_lowercase();
                            let dds_vfs_path = format!("data/ui/assets/textures/{stem}.dds");
                            atlases.insert(cid, AtlasRef { dds_vfs_path });
                        }
                    }
                }
                1008 if body.len() >= 12 => {
                    // DefineSubImage: cid(u16), atlas_id(u16), x1, y1, x2, y2
                    let cid = u16::from_le_bytes([body[0], body[1]]);
                    let atlas_id = u16::from_le_bytes([body[2], body[3]]);
                    let x1 = u16::from_le_bytes([body[4], body[5]]);
                    let y1 = u16::from_le_bytes([body[6], body[7]]);
                    let x2 = u16::from_le_bytes([body[8], body[9]]);
                    let y2 = u16::from_le_bytes([body[10], body[11]]);
                    sub_images.insert(
                        cid,
                        SubImageRect {
                            atlas_id,
                            x1,
                            y1,
                            x2,
                            y2,
                        },
                    );
                }
                76 if body.len() >= 2 => {
                    // SymbolClass
                    let cnt = u16::from_le_bytes([body[0], body[1]]) as usize;
                    let mut p = 2;
                    for _ in 0..cnt {
                        if p + 2 > body.len() {
                            break;
                        }
                        let cid = u16::from_le_bytes([body[p], body[p + 1]]);
                        p += 2;
                        let Some(nul_rel) = body[p..].iter().position(|&b| b == 0) else {
                            break;
                        };
                        let name = String::from_utf8_lossy(&body[p..p + nul_rel]).into_owned();
                        p += nul_rel + 1;
                        cid_to_symbol.entry(cid).or_insert_with(|| name.clone());
                        symbols.insert(name, cid);
                    }
                }
                _ => {}
            }
        }

        Some(Self {
            atlases,
            sub_images,
            symbols,
            cid_to_symbol,
            sprites,
            scaling_grids,
        })
    }

    /// Number of decompiled `DefineSprite` UI screens/widgets in `coh2ui.gfx`.
    pub fn sprite_count(&self) -> usize {
        self.sprites.len()
    }

    /// Look up a named `DefineSprite`'s decompiled frame-1 child placements (with resolved symbol names).
    pub fn sprite_layout(&self, name: &str) -> Option<GfxSpriteLayout> {
        let &cid = self.symbols.get(name)?;
        let (frame_count, raw_placements) = self.sprites.get(&cid)?;
        let placements = raw_placements
            .iter()
            .cloned()
            .map(|mut pl| {
                if let Some(ccid) = pl.character_id {
                    pl.symbol_name = self.cid_to_symbol.get(&ccid).cloned();
                }
                pl
            })
            .collect();
        Some(GfxSpriteLayout {
            name: name.to_string(),
            character_id: cid,
            frame_count: *frame_count,
            placements,
        })
    }

    /// Look up a named symbol's 9-slice scaling grid (`DefineScalingGrid`, Tag 78) if defined.
    pub fn scaling_grid(&self, name: &str) -> Option<GfxScale9Grid> {
        let &cid = self.symbols.get(name)?;
        self.scaling_grids.get(&cid).copied()
    }

    /// Return `(width, height)` in pixels for a named `DefineSubImage` symbol.
    pub fn sub_image_size(&self, name: &str) -> Option<(u32, u32)> {
        let &cid = self.symbols.get(name)?;
        let rect = self.sub_images.get(&cid)?;
        Some((
            rect.x2.saturating_sub(rect.x1) as u32,
            rect.y2.saturating_sub(rect.y1) as u32,
        ))
    }

    /// Every exported `SymbolClass` (Tag 76) name, sorted, for auditing which retail HUD
    /// sprites and widgets the atlas really carries.
    pub fn symbol_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.symbols.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    /// Whether `name` is a drawable bitmap symbol of the atlas.
    pub fn has_icon(&self, name: &str) -> bool {
        self.symbols
            .get(name)
            .and_then(|cid| self.sub_images.get(cid))
            .is_some_and(|rect| rect.x2 > rect.x1 && rect.y2 > rect.y1)
            || self.is_external_image(name)
    }

    /// Whether `name` is a standalone (`_nopack`) image: a `DefineExternalImage2` symbol
    /// that is its own `.dds` texture instead of a rectangle of a packed atlas (the retail
    /// taskbar-bridge pieces are drawn this way).
    pub fn is_external_image(&self, name: &str) -> bool {
        self.symbols
            .get(name)
            .is_some_and(|cid| self.atlases.contains_key(cid) && !self.sub_images.contains_key(cid))
    }

    /// The drawable atlas symbol that shares the most meaningful words with `name`, for a
    /// retail icon name the atlas does not carry (a dozen commander-ability cards name
    /// symbols that were never exported to `coh2ui.gfx`). Army words count as a tie-break.
    /// Ties go to the shorter, then alphabetically first symbol, so the pick is stable.
    pub fn closest_icon(&self, name: &str) -> Option<&str> {
        const STOP: &[&str] = &[
            "icons", "icon", "commander", "cmdr", "ability", "abilities", "upgrade", "upgrades",
            "unit", "units", "vehicle", "vehicles", "mp", "on", "off", "the", "of", "small",
        ];
        const ARMY: &[&str] = &["soviet", "soviets", "german", "aef", "west", "british"];
        let words = |s: &str| -> Vec<String> {
            s.to_ascii_lowercase()
                .split(['_', '-'])
                .filter(|w| !w.is_empty() && !STOP.contains(w))
                .map(str::to_string)
                .collect()
        };
        let want = words(name);
        let mut best: Option<(u32, &str)> = None;
        for symbol in self.symbols.keys() {
            if !symbol.starts_with("Icons_") || !self.has_icon(symbol) {
                continue;
            }
            let have = words(symbol);
            let mut score = 0u32;
            for w in &want {
                if have.contains(w) {
                    score += if ARMY.contains(&w.as_str()) { 1 } else { 10 };
                }
            }
            if score < 10 {
                continue;
            }
            let better = match best {
                None => true,
                Some((s, b)) => {
                    score > s
                        || (score == s
                            && (symbol.len(), symbol.as_str()) < (b.len(), b))
                }
            };
            if better {
                best = Some((score, symbol.as_str()));
            }
        }
        best.map(|(_, symbol)| symbol)
    }

    /// Decode a batch of named CoH2 UI icons into RGBA8 images, reading each needed `.dds` sheet once.
    pub fn load_icons(&self, vfs: &Vfs, names: &[&str]) -> HashMap<String, RgbaIcon> {
        let mut needed_atlases: HashSet<u16> = HashSet::new();
        let mut resolved: Vec<(&str, SubImageRect)> = Vec::new();

        for &name in names {
            if let Some(&cid) = self.symbols.get(name) {
                if let Some(&rect) = self.sub_images.get(&cid) {
                    if rect.x2 > rect.x1 && rect.y2 > rect.y1 {
                        needed_atlases.insert(rect.atlas_id);
                        resolved.push((name, rect));
                    }
                } else if self.atlases.contains_key(&cid) {
                    // A standalone `_nopack` image: the whole texture is the sprite.
                    needed_atlases.insert(cid);
                    resolved.push((
                        name,
                        SubImageRect {
                            atlas_id: cid,
                            x1: 0,
                            y1: 0,
                            x2: u16::MAX,
                            y2: u16::MAX,
                        },
                    ));
                }
            }
        }

        let mut dds_cache: HashMap<u16, Vec<u8>> = HashMap::new();
        for atlas_id in needed_atlases {
            if let Some(aref) = self.atlases.get(&atlas_id)
                && let Ok(bytes) = vfs.read(&aref.dds_vfs_path) {
                    dds_cache.insert(atlas_id, bytes);
                }
        }

        let mut out = HashMap::new();
        for (name, rect) in resolved {
            if let Some(dds_bytes) = dds_cache.get(&rect.atlas_id)
                && let Some(icon) = decode_dds_subrect(
                    dds_bytes,
                    rect.x1 as u32,
                    rect.y1 as u32,
                    rect.x2 as u32,
                    rect.y2 as u32,
                ) {
                    out.insert(name.to_string(), icon);
                }
        }
        out
    }
}

fn decode_dds_subrect(dds: &[u8], x1: u32, y1: u32, x2: u32, y2: u32) -> Option<RgbaIcon> {
    if dds.len() < 128 || &dds[0..4] != b"DDS " {
        return None;
    }
    let height = u32::from_le_bytes(dds[12..16].try_into().ok()?);
    let width = u32::from_le_bytes(dds[16..20].try_into().ok()?);
    let pf_flags = u32::from_le_bytes(dds[80..84].try_into().ok()?);
    let fourcc = &dds[84..88];
    let rgb_bits = u32::from_le_bytes(dds[88..92].try_into().ok()?);
    let data = &dds[128..];

    let rx1 = x1.min(width);
    let ry1 = y1.min(height);
    let rx2 = x2.min(width);
    let ry2 = y2.min(height);
    if rx2 <= rx1 || ry2 <= ry1 {
        return None;
    }
    let out_w = rx2 - rx1;
    let out_h = ry2 - ry1;
    let mut rgba = vec![0u8; (out_w * out_h * 4) as usize];

    if (pf_flags & 0x4) != 0 {
        let bw = width.div_ceil(4);
        let bh = height.div_ceil(4);
        let bx0 = rx1 / 4;
        let by0 = ry1 / 4;
        let bx1 = rx2.div_ceil(4).min(bw);
        let by1 = ry2.div_ceil(4).min(bh);

        match fourcc {
            b"DXT5" => {
                for by in by0..by1 {
                    for bx in bx0..bx1 {
                        let off = ((by * bw + bx) as usize) * 16;
                        if off + 16 > data.len() {
                            continue;
                        }
                        let blk = decode_dxt5_block(&data[off..off + 16]);
                        blit_block(&blk, bx * 4, by * 4, rx1, ry1, rx2, ry2, out_w, &mut rgba);
                    }
                }
            }
            b"DXT3" => {
                for by in by0..by1 {
                    for bx in bx0..bx1 {
                        let off = ((by * bw + bx) as usize) * 16;
                        if off + 16 > data.len() {
                            continue;
                        }
                        let blk = decode_dxt3_block(&data[off..off + 16]);
                        blit_block(&blk, bx * 4, by * 4, rx1, ry1, rx2, ry2, out_w, &mut rgba);
                    }
                }
            }
            b"DXT1" => {
                for by in by0..by1 {
                    for bx in bx0..bx1 {
                        let off = ((by * bw + bx) as usize) * 8;
                        if off + 8 > data.len() {
                            continue;
                        }
                        let blk = decode_dxt1_block(&data[off..off + 8]);
                        blit_block(&blk, bx * 4, by * 4, rx1, ry1, rx2, ry2, out_w, &mut rgba);
                    }
                }
            }
            _ => return None,
        }
    } else if rgb_bits == 32 {
        let r_mask = u32::from_le_bytes(dds[92..96].try_into().ok()?);
        let bgra = r_mask == 0x00ff_0000;
        for y in ry1..ry2 {
            for x in rx1..rx2 {
                let src = ((y * width + x) as usize) * 4;
                if src + 4 > data.len() {
                    continue;
                }
                let dst = (((y - ry1) * out_w + (x - rx1)) as usize) * 4;
                if bgra {
                    rgba[dst] = data[src + 2];
                    rgba[dst + 1] = data[src + 1];
                    rgba[dst + 2] = data[src];
                    rgba[dst + 3] = data[src + 3];
                } else {
                    rgba[dst..dst + 4].copy_from_slice(&data[src..src + 4]);
                }
            }
        }
    } else {
        return None;
    }

    Some(RgbaIcon {
        width: out_w,
        height: out_h,
        rgba,
    })
}

#[allow(clippy::too_many_arguments)]
fn blit_block(
    blk: &[[u8; 4]; 16],
    bx_px: u32,
    by_px: u32,
    rx1: u32,
    ry1: u32,
    rx2: u32,
    ry2: u32,
    out_w: u32,
    rgba: &mut [u8],
) {
    for py in 0..4u32 {
        let y = by_px + py;
        if y < ry1 || y >= ry2 {
            continue;
        }
        for px in 0..4u32 {
            let x = bx_px + px;
            if x < rx1 || x >= rx2 {
                continue;
            }
            let dst = (((y - ry1) * out_w + (x - rx1)) as usize) * 4;
            let p = blk[(py * 4 + px) as usize];
            rgba[dst..dst + 4].copy_from_slice(&p);
        }
    }
}

fn rgb565(c: u16) -> [u8; 3] {
    let r = (((c >> 11) & 0x1f) * 255 / 31) as u8;
    let g = (((c >> 5) & 0x3f) * 255 / 63) as u8;
    let b = ((c & 0x1f) * 255 / 31) as u8;
    [r, g, b]
}

fn decode_dxt1_block(b: &[u8]) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let p0 = rgb565(c0);
    let p1 = rgb565(c1);
    let mut pal = [[0u8; 4]; 4];
    pal[0] = [p0[0], p0[1], p0[2], 255];
    pal[1] = [p1[0], p1[1], p1[2], 255];
    if c0 > c1 {
        pal[2] = [
            ((2 * p0[0] as u16 + p1[0] as u16) / 3) as u8,
            ((2 * p0[1] as u16 + p1[1] as u16) / 3) as u8,
            ((2 * p0[2] as u16 + p1[2] as u16) / 3) as u8,
            255,
        ];
        pal[3] = [
            ((p0[0] as u16 + 2 * p1[0] as u16) / 3) as u8,
            ((p0[1] as u16 + 2 * p1[1] as u16) / 3) as u8,
            ((p0[2] as u16 + 2 * p1[2] as u16) / 3) as u8,
            255,
        ];
    } else {
        pal[2] = [
            ((p0[0] as u16 + p1[0] as u16) / 2) as u8,
            ((p0[1] as u16 + p1[1] as u16) / 2) as u8,
            ((p0[2] as u16 + p1[2] as u16) / 2) as u8,
            255,
        ];
        pal[3] = [0, 0, 0, 0];
    }
    let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let mut out = [[0u8; 4]; 16];
    for (i, pix) in out.iter_mut().enumerate() {
        *pix = pal[((idx >> (i * 2)) & 3) as usize];
    }
    out
}

fn decode_dxt3_block(b: &[u8]) -> [[u8; 4]; 16] {
    let mut out = decode_dxt1_color_opaque(&b[8..16]);
    for i in 0..16 {
        let byte = b[i / 2];
        let nib = if i % 2 == 0 { byte & 0x0f } else { byte >> 4 };
        out[i][3] = nib * 17;
    }
    out
}

fn decode_dxt5_block(b: &[u8]) -> [[u8; 4]; 16] {
    let mut out = decode_dxt1_color_opaque(&b[8..16]);
    let a0 = b[0] as u16;
    let a1 = b[1] as u16;
    let mut apal = [0u8; 8];
    apal[0] = a0 as u8;
    apal[1] = a1 as u8;
    if a0 > a1 {
        for i in 1..=6u16 {
            apal[i as usize + 1] = (((7 - i) * a0 + i * a1) / 7) as u8;
        }
    } else {
        for i in 1..=4u16 {
            apal[i as usize + 1] = (((5 - i) * a0 + i * a1) / 5) as u8;
        }
        apal[6] = 0;
        apal[7] = 255;
    }
    let mut abits: u64 = 0;
    for i in 0..6 {
        abits |= (b[2 + i] as u64) << (i * 8);
    }
    for (i, pix) in out.iter_mut().enumerate() {
        let code = ((abits >> (i * 3)) & 7) as usize;
        pix[3] = apal[code];
    }
    out
}

fn decode_dxt1_color_opaque(b: &[u8]) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let p0 = rgb565(c0);
    let p1 = rgb565(c1);
    let pal = [
        [p0[0], p0[1], p0[2], 255],
        [p1[0], p1[1], p1[2], 255],
        [
            ((2 * p0[0] as u16 + p1[0] as u16) / 3) as u8,
            ((2 * p0[1] as u16 + p1[1] as u16) / 3) as u8,
            ((2 * p0[2] as u16 + p1[2] as u16) / 3) as u8,
            255,
        ],
        [
            ((p0[0] as u16 + 2 * p1[0] as u16) / 3) as u8,
            ((p0[1] as u16 + 2 * p1[1] as u16) / 3) as u8,
            ((p0[2] as u16 + 2 * p1[2] as u16) / 3) as u8,
            255,
        ],
    ];
    let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let mut out = [[0u8; 4]; 16];
    for (i, pix) in out.iter_mut().enumerate() {
        *pix = pal[((idx >> (i * 2)) & 3) as usize];
    }
    out
}

struct SwfBitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> SwfBitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn read_ub(&mut self, n: usize) -> Option<u32> {
        if n > 32 || self.bit_pos + n > self.data.len() * 8 {
            return None;
        }
        let mut val = 0u32;
        for _ in 0..n {
            let byte = self.data[self.bit_pos >> 3];
            let bit = (byte >> (7 - (self.bit_pos & 7))) & 1;
            val = (val << 1) | u32::from(bit);
            self.bit_pos += 1;
        }
        Some(val)
    }

    fn read_sb(&mut self, n: usize) -> Option<i32> {
        if n == 0 {
            return Some(0);
        }
        let v = self.read_ub(n)?;
        if n < 32 && (v & (1 << (n - 1))) != 0 {
            Some((v as i32) - (1 << n))
        } else {
            Some(v as i32)
        }
    }

    fn byte_pos_aligned(&self) -> usize {
        self.bit_pos.div_ceil(8)
    }
}

fn read_swf_rect(data: &[u8]) -> Option<(f32, f32, f32, f32)> {
    let mut br = SwfBitReader::new(data);
    let nbits = br.read_ub(5)? as usize;
    let xmin = br.read_sb(nbits)? as f32 / 20.0;
    let xmax = br.read_sb(nbits)? as f32 / 20.0;
    let ymin = br.read_sb(nbits)? as f32 / 20.0;
    let ymax = br.read_sb(nbits)? as f32 / 20.0;
    Some((xmin, ymin, xmax - xmin, ymax - ymin))
}

fn read_swf_matrix(data: &[u8]) -> Option<(f32, f32, f32, f32, usize)> {
    let mut br = SwfBitReader::new(data);
    let mut sx = 1.0f32;
    let mut sy = 1.0f32;
    if br.read_ub(1)? != 0 {
        let nb = br.read_ub(5)? as usize;
        sx = br.read_sb(nb)? as f32 / 65536.0;
        sy = br.read_sb(nb)? as f32 / 65536.0;
    }
    if br.read_ub(1)? != 0 {
        let nb = br.read_ub(5)? as usize;
        br.read_sb(nb)?;
        br.read_sb(nb)?;
    }
    let nb = br.read_ub(5)? as usize;
    let tx = br.read_sb(nb)? as f32 / 20.0;
    let ty = br.read_sb(nb)? as f32 / 20.0;
    Some((tx, ty, sx, sy, br.byte_pos_aligned()))
}

fn parse_sprite_frame1(data: &[u8]) -> Vec<GfxSpritePlacement> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 2 <= data.len() {
        let hdr = u16::from_le_bytes([data[pos], data[pos + 1]]);
        pos += 2;
        let code = hdr >> 6;
        let mut length = (hdr & 0x3F) as usize;
        if length == 0x3F {
            if pos + 4 > data.len() {
                break;
            }
            length = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
                as usize;
            pos += 4;
        }
        if code == 0 || code == 1 || pos + length > data.len() {
            break;
        }
        let tag = &data[pos..pos + length];
        pos += length;

        if code != 26 && code != 70 {
            continue;
        }
        let min_hdr = if code == 70 { 4 } else { 3 };
        if tag.len() < min_hdr {
            continue;
        }
        let flags = tag[0];
        let mut tp = if code == 70 { 2 } else { 1 };
        let depth = u16::from_le_bytes([tag[tp], tag[tp + 1]]);
        tp += 2;
        if code == 70 && (tag[1] & 0x08) != 0 {
            let Some(nul) = tag[tp..].iter().position(|&b| b == 0) else {
                continue;
            };
            tp += nul + 1;
        }
        let character_id = if (flags & 0x02) != 0 && tp + 2 <= tag.len() {
            let c = u16::from_le_bytes([tag[tp], tag[tp + 1]]);
            tp += 2;
            Some(c)
        } else {
            None
        };
        let (x, y, scale_x, scale_y) = if (flags & 0x04) != 0 && tp < tag.len() {
            if let Some((tx, ty, sx, sy, used)) = read_swf_matrix(&tag[tp..]) {
                tp += used;
                (tx, ty, sx, sy)
            } else {
                continue;
            }
        } else {
            (0.0, 0.0, 1.0, 1.0)
        };
        if (flags & 0x08) != 0 && tp < tag.len() {
            // Skip CXFORMWITHALPHA
            let mut br = SwfBitReader::new(&tag[tp..]);
            let (Some(ha), Some(hm), Some(nb)) =
                (br.read_ub(1), br.read_ub(1), br.read_ub(4))
            else {
                continue;
            };
            let n = nb as usize;
            if hm != 0 {
                for _ in 0..4 {
                    if br.read_sb(n).is_none() {
                        break;
                    }
                }
            }
            if ha != 0 {
                for _ in 0..4 {
                    if br.read_sb(n).is_none() {
                        break;
                    }
                }
            }
            tp += br.byte_pos_aligned();
        }
        if (flags & 0x10) != 0 {
            tp = tp.saturating_add(2);
        }
        let instance_name = if (flags & 0x20) != 0 && tp < tag.len() {
            if let Some(nul) = tag[tp..].iter().position(|&b| b == 0) {
                String::from_utf8_lossy(&tag[tp..tp + nul]).into_owned()
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        if character_id.is_some() || !instance_name.is_empty() {
            out.push(GfxSpritePlacement {
                depth,
                character_id,
                symbol_name: None,
                instance_name,
                x,
                y,
                scale_x,
                scale_y,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_swf_matrix_translation_and_sprite_placement() {
        // PlaceObject2 (tag 26): flags = HasCharacter(0x02) | HasMatrix(0x04) | HasName(0x20) = 0x26
        // depth=3, cid=42, matrix=(has_scale=0, has_rotate=0, nbits=12, tx=1540 twips=77px, ty=0), name="_ability2\0"
        let mut tag_body = Vec::new();
        tag_body.push(0x26);
        tag_body.extend_from_slice(&3u16.to_le_bytes());
        tag_body.extend_from_slice(&42u16.to_le_bytes());
        // Pack bits: 0 (scale) | 0 (rot) | 01100 (12 bits) | 011000000100 (1540) | 000000000000 (0) | 0 (pad) = 32 bits
        let bits: u32 = (0b01100 << 25) | (1540u32 << 13);
        tag_body.extend_from_slice(&bits.to_be_bytes());
        tag_body.extend_from_slice(b"_ability2\0");

        let mut stream = Vec::new();
        let hdr = (26u16 << 6) | (tag_body.len() as u16);
        stream.extend_from_slice(&hdr.to_le_bytes());
        stream.extend_from_slice(&tag_body);
        stream.extend_from_slice(&0u16.to_le_bytes()); // End tag

        let placements = parse_sprite_frame1(&stream);
        assert_eq!(placements.len(), 1);
        assert_eq!(placements[0].depth, 3);
        assert_eq!(placements[0].character_id, Some(42));
        assert_eq!(placements[0].instance_name, "_ability2");
        assert!((placements[0].x - 77.0).abs() < 0.05);
        assert!((placements[0].y - 0.0).abs() < 0.05);
    }

    /// With a CoH2 install present, the standalone `_nopack` taskbar-bridge textures decode
    /// whole (they are not rectangles of a packed atlas).
    #[test]
    fn live_nopack_bridge_images_decode_whole() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let Ok(vfs) = Vfs::mount(&dir, "english") else {
            return;
        };
        let Some(atlas) = GfxIconAtlas::parse_from_vfs(&vfs) else {
            return;
        };
        let names = [
            "COH2SeasonalStyles_HUD_Summer_Taskbar_nopack",
            "COH2SeasonalStyles_HUD_Summer_Bridge_Left_nopack",
            "COH2SeasonalStyles_TaskbarBridgeLeftJoin_nopack",
        ];
        for n in names {
            assert!(atlas.is_external_image(n), "{n}");
            assert!(atlas.has_icon(n), "{n}");
        }
        assert!(atlas.symbol_names().contains(&"COH2HUDStyles_CommandCard_GlowState"));
        let icons = atlas.load_icons(&vfs, &names);
        let center = &icons["COH2SeasonalStyles_HUD_Summer_Taskbar_nopack"];
        assert_eq!((center.width, center.height), (744, 228));
        let cap = &icons["COH2SeasonalStyles_HUD_Summer_Bridge_Left_nopack"];
        assert_eq!((cap.width, cap.height), (36, 228));
        assert_eq!(icons["COH2SeasonalStyles_TaskbarBridgeLeftJoin_nopack"].width, 1);
    }
}
