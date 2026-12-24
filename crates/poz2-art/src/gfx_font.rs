//! The fonts embedded in CoH2's own UI movie (`data/ui/bin/coh2ui.gfx`).
//!
//! Retail never draws its UI with the loose `trebuc.ttf`: the Scaleform movie carries its
//! faces as `DefineFont3` (Tag 75) outlines (PT Serif for titles, buttons and counters,
//! PT Sans for body text, Special Elite for typewritten dossiers). Both SWF and TrueType
//! outlines are quadratic Bézier curves, so a face converts to a standard in-memory
//! TrueType font without loss, at run time, from the player's own install. Nothing is
//! written to disk.

use poz2_vfs::Vfs;

/// The UI movie holding the embedded faces.
pub const UI_MOVIE_VFS: &str = "data/ui/bin/coh2ui.gfx";

/// `DefineFont3` glyphs are drawn on a 1024-pixel em in twips.
const SWF_EM: i32 = 20480;
/// TrueType allows at most 16384 units per em, so every coordinate is halved.
const TTF_EM: i32 = SWF_EM / 2;
/// A face with more glyphs than this (the movie's Asian-language fallback, 36 693) is read
/// for [`SYMBOL_GLYPHS`] only.
const FULL_FACE_MAX_GLYPHS: usize = 5000;
/// Typographic symbols a Latin face may borrow from the movie's larger ones.
pub const SYMBOL_GLYPHS: &str = "\u{2190}\u{2191}\u{2192}\u{2193}\u{2212}\u{00B7}\u{00D7}\u{2022}\u{25CF}\u{25B2}\u{25BC}\u{2605}\u{2606}\u{2713}\u{2714}";

/// One point of a quadratic outline, y up, in [`TTF_EM`] units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OutlinePoint {
    x: i16,
    y: i16,
    on_curve: bool,
}

#[derive(Debug, Clone, Default)]
struct Glyph {
    code: u16,
    advance: u16,
    contours: Vec<Vec<OutlinePoint>>,
}

impl Glyph {
    /// `(x_min, y_min, x_max, y_max)` over every point; zero for a blank glyph.
    fn bounds(&self) -> (i16, i16, i16, i16) {
        let mut pts = self.contours.iter().flatten();
        let Some(first) = pts.next() else { return (0, 0, 0, 0) };
        pts.fold((first.x, first.y, first.x, first.y), |b, p| {
            (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y))
        })
    }
}

/// One embedded face.
#[derive(Debug, Clone)]
pub struct GfxFont {
    pub character_id: u16,
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    ascent: i16,
    descent: i16,
    glyphs: Vec<Glyph>,
    /// `(left code, right code, adjustment)`, sorted by the pair.
    kerning: Vec<(u16, u16, i16)>,
}

/// Every `DefineFont3` face of the mounted install's UI movie that carries outlines.
pub fn load_gfx_fonts(vfs: &Vfs) -> Vec<GfxFont> {
    vfs.read(UI_MOVIE_VFS).map(|movie| parse_gfx_fonts(&movie)).unwrap_or_default()
}

/// The fullest face of family `name` in the given cut.
pub fn find_gfx_font<'a>(fonts: &'a [GfxFont], name: &str, bold: bool, italic: bool) -> Option<&'a GfxFont> {
    fonts
        .iter()
        .filter(|f| f.name.eq_ignore_ascii_case(name) && f.bold == bold && f.italic == italic)
        .max_by_key(|f| f.glyphs.len())
}

/// Parse every `DefineFont3` tag of an uncompressed GFx / SWF movie.
pub fn parse_gfx_fonts(movie: &[u8]) -> Vec<GfxFont> {
    let mut out = Vec::new();
    if movie.len() < 16 || (&movie[..3] != b"GFX" && &movie[..3] != b"FWS") {
        return out;
    }
    let raw = &movie[8..];
    let rect_bytes = (5 + (raw[0] >> 3) as usize * 4).div_ceil(8);
    let mut pos = rect_bytes + 4;
    while let Some(hdr) = le_u16(raw, pos) {
        pos += 2;
        let mut len = (hdr & 0x3F) as usize;
        if len == 0x3F {
            let Some(long) = le_u32(raw, pos) else { break };
            len = long as usize;
            pos += 4;
        }
        let Some(body) = pos.checked_add(len).and_then(|end| raw.get(pos..end)) else { break };
        pos += len;
        match hdr >> 6 {
            0 => break,
            75 => out.extend(parse_define_font3(body)),
            _ => {}
        }
    }
    out
}

fn parse_define_font3(body: &[u8]) -> Option<GfxFont> {
    let character_id = le_u16(body, 0)?;
    let flags = *body.get(2)?;
    let name_len = *body.get(4)? as usize;
    let name = String::from_utf8_lossy(body.get(5..5 + name_len)?).trim_end_matches('\0').to_string();
    let count_at = 5 + name_len;
    let count = le_u16(body, count_at)? as usize;
    if count == 0 {
        return None;
    }
    // Offsets are relative to the start of the offset table.
    let table = count_at + 2;
    let wide = flags & 0x08 != 0;
    let offset = |i: usize| -> Option<usize> {
        Some(table + if wide { le_u32(body, table + i * 4)? as usize } else { le_u16(body, table + i * 2)? as usize })
    };
    let codes = offset(count)?;
    let mut glyphs = Vec::with_capacity(count);
    for i in 0..count {
        let code = le_u16(body, codes + i * 2)?;
        let wanted = count <= FULL_FACE_MAX_GLYPHS
            || char::from_u32(u32::from(code)).is_some_and(|c| SYMBOL_GLYPHS.contains(c));
        let contours =
            if wanted { parse_glyph_shape(body.get(offset(i)?..offset(i + 1)?)?) } else { Vec::new() };
        glyphs.push(Glyph { code, advance: (TTF_EM / 2) as u16, contours });
    }
    let (mut ascent, mut descent) = ((TTF_EM * 4 / 5) as i16, (TTF_EM / 5) as i16);
    let mut kerning = Vec::new();
    if flags & 0x80 != 0 {
        let layout = codes + count * 2;
        ascent = (le_u16(body, layout)? / 2) as i16;
        descent = (le_u16(body, layout + 2)? / 2) as i16;
        let advances = layout + 6;
        for (i, g) in glyphs.iter_mut().enumerate() {
            g.advance = (le_u16(body, advances + i * 2)? as i16).max(0) as u16 / 2;
        }
        // Per-glyph RECTs (unused: bounds come from the outlines), then the kerning pairs.
        let mut at = advances + count * 2;
        for _ in 0..count {
            let nbits = (*body.get(at)? >> 3) as usize;
            at += (5 + nbits * 4).div_ceil(8);
        }
        kerning = parse_kerning(body, at, flags & 0x04 != 0).unwrap_or_default();
    }
    if count > FULL_FACE_MAX_GLYPHS {
        glyphs.retain(|g| !g.contours.is_empty());
    }
    Some(GfxFont {
        character_id,
        name,
        bold: flags & 0x01 != 0,
        italic: flags & 0x02 != 0,
        ascent,
        descent,
        glyphs,
        kerning,
    })
}

/// The kerning records, keyed by character code.
fn parse_kerning(body: &[u8], at: usize, wide_codes: bool) -> Option<Vec<(u16, u16, i16)>> {
    let count = le_u16(body, at)? as usize;
    let size = if wide_codes { 6 } else { 4 };
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let rec = at + 2 + i * size;
        let (l, r, adj) = if wide_codes {
            (le_u16(body, rec)?, le_u16(body, rec + 2)?, le_u16(body, rec + 4)?)
        } else {
            (u16::from(*body.get(rec)?), u16::from(*body.get(rec + 1)?), le_u16(body, rec + 2)?)
        };
        out.push((l, r, adj as i16 / 2));
    }
    out.sort_unstable();
    out.dedup_by_key(|k| (k.0, k.1));
    Some(out)
}

/// Decode one `SHAPE` into closed contours.
fn parse_glyph_shape(data: &[u8]) -> Vec<Vec<OutlinePoint>> {
    let mut bits = Bits { data, pos: 0 };
    let mut contours = Vec::new();
    let mut current: Vec<OutlinePoint> = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    let point = |x: i32, y: i32, on_curve: bool| OutlinePoint {
        x: (x / 2).clamp(-16384, 16383) as i16,
        y: (-y / 2).clamp(-16384, 16383) as i16,
        on_curve,
    };
    let mut decode = || -> Option<()> {
        let fill_bits = bits.ub(4)? as usize;
        let line_bits = bits.ub(4)? as usize;
        loop {
            if bits.ub(1)? == 0 {
                let flags = bits.ub(5)?;
                if flags == 0 {
                    return Some(());
                }
                if flags & 0x01 != 0 {
                    let n = bits.ub(5)? as usize;
                    (x, y) = (bits.sb(n)?, bits.sb(n)?);
                    close_contour(&mut current, &mut contours);
                    current.push(point(x, y, true));
                }
                if flags & 0x02 != 0 {
                    bits.ub(fill_bits)?;
                }
                if flags & 0x04 != 0 {
                    bits.ub(fill_bits)?;
                }
                if flags & 0x08 != 0 {
                    bits.ub(line_bits)?;
                }
                if flags & 0x10 != 0 {
                    // New style tables never occur inside a font glyph.
                    return None;
                }
                continue;
            }
            let straight = bits.ub(1)? != 0;
            let n = bits.ub(4)? as usize + 2;
            if current.is_empty() {
                current.push(point(x, y, true));
            }
            if straight {
                if bits.ub(1)? != 0 {
                    x += bits.sb(n)?;
                    y += bits.sb(n)?;
                } else if bits.ub(1)? != 0 {
                    y += bits.sb(n)?;
                } else {
                    x += bits.sb(n)?;
                }
            } else {
                x += bits.sb(n)?;
                y += bits.sb(n)?;
                current.push(point(x, y, false));
                x += bits.sb(n)?;
                y += bits.sb(n)?;
            }
            current.push(point(x, y, true));
        }
    };
    // A truncated record keeps the contours read so far.
    let _ = decode();
    close_contour(&mut current, &mut contours);
    contours
}

/// Finish a contour: TrueType closes it implicitly, so the repeated end point goes, and
/// anything without area is dropped.
fn close_contour(current: &mut Vec<OutlinePoint>, contours: &mut Vec<Vec<OutlinePoint>>) {
    let mut contour = std::mem::take(current);
    contour.dedup();
    if contour.len() > 1 && contour.first() == contour.last() {
        contour.pop();
    }
    if contour.len() >= 3 {
        contours.push(contour);
    }
}

impl GfxFont {
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// Whether the face maps `ch` to a glyph that draws something.
    pub fn draws(&self, ch: char) -> bool {
        u16::try_from(ch as u32)
            .ok()
            .and_then(|code| self.glyphs.iter().find(|g| g.code == code))
            .is_some_and(|g| !g.contours.is_empty())
    }

    /// Advance width of `ch` in em.
    pub fn advance_em(&self, ch: char) -> Option<f32> {
        let code = u16::try_from(ch as u32).ok()?;
        self.glyphs.iter().find(|g| g.code == code).map(|g| f32::from(g.advance) / TTF_EM as f32)
    }

    /// Add every glyph this face lacks from `other` (a sibling subset, or a larger face of
    /// the movie for the odd symbol).
    pub fn borrow_missing(&mut self, other: &GfxFont) {
        let have: std::collections::HashSet<u16> = self.glyphs.iter().map(|g| g.code).collect();
        self.glyphs.extend(other.glyphs.iter().filter(|g| !have.contains(&g.code)).cloned());
    }

    /// The face as a standard TrueType font named `family` (give each face its own family,
    /// so a font database never mistakes one for another).
    pub fn to_ttf(&self, family: &str) -> Vec<u8> {
        // Glyph 0 is `.notdef`; mapped glyphs follow in code order, one per code.
        let mut glyphs: Vec<&Glyph> = self.glyphs.iter().filter(|g| g.code != 0 && g.code != 0xFFFF).collect();
        glyphs.sort_by_key(|g| g.code);
        glyphs.dedup_by_key(|g| g.code);
        let notdef = notdef_glyph();
        let all: Vec<&Glyph> = std::iter::once(&notdef).chain(glyphs.iter().copied()).collect();

        let mut glyf = Vec::new();
        let mut loca = Vec::with_capacity(all.len() + 1);
        let mut hmtx = Vec::with_capacity(all.len() * 4);
        let (mut max_points, mut max_contours) = (0usize, 0usize);
        let mut font_box = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
        let mut max_advance = 0u16;
        let mut advance_sum = 0u64;
        for g in &all {
            loca.push(glyf.len() as u32);
            let b = g.bounds();
            put_u16(&mut hmtx, g.advance);
            put_i16(&mut hmtx, b.0);
            max_advance = max_advance.max(g.advance);
            advance_sum += u64::from(g.advance);
            if g.contours.is_empty() {
                continue;
            }
            font_box = (font_box.0.min(b.0), font_box.1.min(b.1), font_box.2.max(b.2), font_box.3.max(b.3));
            max_points = max_points.max(g.contours.iter().map(Vec::len).sum());
            max_contours = max_contours.max(g.contours.len());
            write_glyph(&mut glyf, g, b);
        }
        loca.push(glyf.len() as u32);
        let n = all.len() as u16;

        let mut head = Vec::new();
        put_u32(&mut head, 0x0001_0000);
        put_u32(&mut head, 0x0001_0000);
        put_u32(&mut head, 0); // checkSumAdjustment: patched below
        put_u32(&mut head, 0x5F0F_3CF5);
        put_u16(&mut head, 0x0003);
        put_u16(&mut head, TTF_EM as u16);
        head.extend_from_slice(&[0u8; 16]); // created, modified
        for v in [font_box.0, font_box.1, font_box.2, font_box.3] {
            put_i16(&mut head, v);
        }
        put_u16(&mut head, u16::from(self.bold) | (u16::from(self.italic) << 1));
        put_u16(&mut head, 8);
        put_i16(&mut head, 2);
        put_i16(&mut head, 1); // long loca offsets
        put_i16(&mut head, 0);

        let mut hhea = Vec::new();
        put_u32(&mut hhea, 0x0001_0000);
        put_i16(&mut hhea, self.ascent);
        put_i16(&mut hhea, -self.descent);
        put_i16(&mut hhea, 0);
        put_u16(&mut hhea, max_advance);
        put_i16(&mut hhea, font_box.0);
        put_i16(&mut hhea, 0);
        put_i16(&mut hhea, font_box.2);
        put_i16(&mut hhea, 1);
        hhea.extend_from_slice(&[0u8; 14]);
        put_u16(&mut hhea, n);

        let mut maxp = Vec::new();
        put_u32(&mut maxp, 0x0001_0000);
        for v in [n, max_points as u16, max_contours as u16, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0] {
            put_u16(&mut maxp, v);
        }

        let mut post = Vec::new();
        put_u32(&mut post, 0x0003_0000);
        put_u32(&mut post, 0);
        put_i16(&mut post, -(TTF_EM / 10) as i16);
        put_i16(&mut post, (TTF_EM / 20) as i16);
        post.extend_from_slice(&[0u8; 20]);

        let codes: Vec<u16> = glyphs.iter().map(|g| g.code).collect();
        let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
            (*b"OS/2", self.os2_table(&codes, (advance_sum / u64::from(n)) as i16)),
            (*b"cmap", cmap_table(&codes)),
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
        ];
        let gid = |code: u16| codes.binary_search(&code).ok().map(|i| i as u16 + 1);
        let pairs: Vec<(u16, u16, i16)> =
            self.kerning.iter().filter_map(|&(l, r, adj)| Some((gid(l)?, gid(r)?, adj))).collect();
        if !pairs.is_empty() {
            tables.push((*b"kern", kern_table(&pairs)));
        }
        tables.push((*b"loca", loca.iter().flat_map(|o| o.to_be_bytes()).collect()));
        tables.push((*b"maxp", maxp));
        tables.push((*b"name", name_table(family, self.bold, self.italic)));
        tables.push((*b"post", post));
        assemble_sfnt(&tables)
    }

    fn os2_table(&self, codes: &[u16], avg_advance: i16) -> Vec<u8> {
        let mut t = Vec::new();
        put_u16(&mut t, 4);
        put_i16(&mut t, avg_advance);
        put_u16(&mut t, if self.bold { 700 } else { 400 });
        put_u16(&mut t, 5);
        put_u16(&mut t, 0);
        let em = TTF_EM as i16;
        // Sub / superscript boxes, strikeout, family class.
        for v in [em / 2, em / 2, 0, em / 8, em / 2, em / 2, 0, em / 2, em / 20, em / 4, 0] {
            put_i16(&mut t, v);
        }
        t.extend_from_slice(&[0u8; 10]); // PANOSE
        for v in [3u32, 0, 0, 0] {
            put_u32(&mut t, v); // Basic Latin + Latin-1
        }
        t.extend_from_slice(b"GFX ");
        let style = if self.bold { 0x20 } else { 0 } | u16::from(self.italic);
        put_u16(&mut t, if style == 0 { 0x40 } else { style });
        put_u16(&mut t, codes.first().copied().unwrap_or(0x20));
        put_u16(&mut t, codes.last().copied().unwrap_or(0x20));
        put_i16(&mut t, self.ascent);
        put_i16(&mut t, -self.descent);
        put_i16(&mut t, 0);
        put_u16(&mut t, self.ascent.max(0) as u16);
        put_u16(&mut t, self.descent.max(0) as u16);
        put_u32(&mut t, 1);
        put_u32(&mut t, 0);
        let height = |ch: char| {
            self.glyphs.iter().find(|g| g.code == ch as u16).map_or(em / 2, |g| g.bounds().3)
        };
        put_i16(&mut t, height('x'));
        put_i16(&mut t, height('H'));
        put_u16(&mut t, 0);
        put_u16(&mut t, 0x20);
        put_u16(&mut t, 2);
        t
    }
}

/// A hollow box, for the rare code point that slips past the HUD's glyph sanitizer.
fn notdef_glyph() -> Glyph {
    let em = TTF_EM as i16;
    let p = |x: i16, y: i16| OutlinePoint { x, y, on_curve: true };
    let (l, r, t, w) = (em / 12, em / 12 * 5, em / 10 * 7, em / 24);
    Glyph {
        code: 0,
        advance: (em / 2) as u16,
        contours: vec![
            vec![p(l, 0), p(l, t), p(r, t), p(r, 0)],
            vec![p(l + w, w), p(r - w, w), p(r - w, t - w), p(l + w, t - w)],
        ],
    }
}

fn write_glyph(out: &mut Vec<u8>, g: &Glyph, b: (i16, i16, i16, i16)) {
    put_i16(out, g.contours.len() as i16);
    for v in [b.0, b.1, b.2, b.3] {
        put_i16(out, v);
    }
    let mut end = 0u16;
    for c in &g.contours {
        end += c.len() as u16;
        put_u16(out, end - 1);
    }
    put_u16(out, 0); // no hinting instructions
    // Every delta as a full word: larger than packed deltas, but never ambiguous.
    out.extend(g.contours.iter().flatten().map(|p| u8::from(p.on_curve)));
    let mut last = 0i16;
    for p in g.contours.iter().flatten() {
        put_i16(out, p.x - last);
        last = p.x;
    }
    last = 0;
    for p in g.contours.iter().flatten() {
        put_i16(out, p.y - last);
        last = p.y;
    }
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// `cmap` with one format 4 subtable for `(Windows, BMP)`. Glyph `i + 1` is `codes[i]`.
fn cmap_table(codes: &[u16]) -> Vec<u8> {
    // Runs of consecutive codes share a delta.
    let mut runs: Vec<(u16, u16, u16)> = Vec::new();
    for (i, &code) in codes.iter().enumerate() {
        let gid = i as u16 + 1;
        match runs.last_mut() {
            Some(run) if run.1.wrapping_add(1) == code => run.1 = code,
            _ => runs.push((code, code, gid.wrapping_sub(code))),
        }
    }
    runs.push((0xFFFF, 0xFFFF, 1));
    let segs = runs.len() as u16;
    let pow = 1u16 << (15 - segs.leading_zeros());
    let mut t = Vec::new();
    for v in [0, 1, 3, 1] {
        put_u16(&mut t, v);
    }
    put_u32(&mut t, 12);
    for v in [4, 16 + segs * 8, 0, segs * 2, pow * 2, pow.trailing_zeros() as u16, (segs - pow) * 2] {
        put_u16(&mut t, v);
    }
    runs.iter().for_each(|r| put_u16(&mut t, r.1));
    put_u16(&mut t, 0);
    runs.iter().for_each(|r| put_u16(&mut t, r.0));
    runs.iter().for_each(|r| put_u16(&mut t, r.2));
    runs.iter().for_each(|_| put_u16(&mut t, 0));
    t
}

/// `kern` version 0 with horizontal format 0 subtables (each holds at most 10 900 pairs).
fn kern_table(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let chunk = &pairs[..pairs.len().min(10_900)];
    let n = chunk.len() as u16;
    let pow = 1u16 << (15 - n.leading_zeros());
    let mut t = Vec::new();
    for v in [0, 1, 0, 14 + n * 6, 1, n, pow * 6, pow.trailing_zeros() as u16, (n - pow) * 6] {
        put_u16(&mut t, v);
    }
    for &(l, r, adj) in chunk {
        put_u16(&mut t, l);
        put_u16(&mut t, r);
        put_i16(&mut t, adj);
    }
    t
}

fn name_table(family: &str, bold: bool, italic: bool) -> Vec<u8> {
    let style = match (bold, italic) {
        (false, false) => "Regular",
        (true, false) => "Bold",
        (false, true) => "Italic",
        (true, true) => "Bold Italic",
    };
    let names = [
        (1u16, family.to_string()),
        (2, style.to_string()),
        (3, format!("{family} {style}")),
        (4, format!("{family} {style}")),
        (5, "Version 1.0".to_string()),
        (6, format!("{}-{}", family.replace(' ', ""), style.replace(' ', ""))),
    ];
    let mut t = Vec::new();
    put_u16(&mut t, 0);
    put_u16(&mut t, names.len() as u16);
    put_u16(&mut t, 6 + names.len() as u16 * 12);
    let mut strings: Vec<u8> = Vec::new();
    for (id, text) in &names {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for v in [3, 1, 0x0409, *id, utf16.len() as u16, strings.len() as u16] {
            put_u16(&mut t, v);
        }
        strings.extend(utf16);
    }
    t.extend(strings);
    t
}

/// Lay the tables (already in tag order) out as one `sfnt` file with valid checksums.
fn assemble_sfnt(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let n = tables.len() as u16;
    let pow = 1u16 << (15 - n.leading_zeros());
    let mut out = Vec::new();
    put_u32(&mut out, 0x0001_0000);
    for v in [n, pow * 16, pow.trailing_zeros() as u16, (n - pow) * 16] {
        put_u16(&mut out, v);
    }
    let mut at = 12 + tables.len() * 16;
    let mut head_at = 0;
    for (tag, data) in tables {
        if tag == b"head" {
            head_at = at;
        }
        out.extend_from_slice(tag);
        put_u32(&mut out, checksum(data));
        put_u32(&mut out, at as u32);
        put_u32(&mut out, data.len() as u32);
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        out.extend_from_slice(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjust.to_be_bytes());
    out
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut word = [0u8; 4];
        word[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn ub(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.data.get(self.pos >> 3)?;
            v = (v << 1) | u32::from((byte >> (7 - (self.pos & 7))) & 1);
            self.pos += 1;
        }
        Some(v)
    }

    fn sb(&mut self, n: usize) -> Option<i32> {
        if n == 0 {
            return Some(0);
        }
        let shift = 32 - n as u32;
        Some(((self.ub(n)? << shift) as i32) >> shift)
    }
}

fn le_u16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?]))
}

fn le_u32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes([*d.get(at)?, *d.get(at + 1)?, *d.get(at + 2)?, *d.get(at + 3)?]))
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_i16(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Append `n` bits of `v` to a bit string.
    fn push(bits: &mut Vec<bool>, v: i32, n: u32) {
        bits.extend((0..n).rev().map(|i| (v >> i) & 1 == 1));
    }

    fn pack(bits: &[bool]) -> Vec<u8> {
        bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, &on)| b | (u8::from(on) << (7 - i)))).collect()
    }

    /// A square glyph: move to (0, 0), right 2000, up 2000, left 2000, close.
    fn square() -> Vec<u8> {
        let mut b = Vec::new();
        push(&mut b, 1, 4);
        push(&mut b, 0, 4);
        push(&mut b, 0, 1);
        push(&mut b, 0b00101, 5); // fill 1 + move
        push(&mut b, 1, 5);
        push(&mut b, 0, 1);
        push(&mut b, 0, 1);
        push(&mut b, 1, 1);
        for (vertical, delta) in [(0, 2000), (1, -2000), (0, -2000), (1, 2000)] {
            push(&mut b, 0b11, 2);
            push(&mut b, 12 - 2, 4);
            push(&mut b, 0, 1);
            push(&mut b, vertical, 1);
            push(&mut b, delta, 12);
        }
        push(&mut b, 0, 6);
        pack(&b)
    }

    #[test]
    fn swf_square_becomes_one_closed_truetype_contour() {
        let contours = parse_glyph_shape(&square());
        assert_eq!(contours.len(), 1);
        let pts: Vec<_> = contours[0].iter().map(|p| (p.x, p.y, p.on_curve)).collect();
        assert_eq!(pts, [(0, 0, true), (1000, 0, true), (1000, 1000, true), (0, 1000, true)]);
    }

    #[test]
    fn generated_font_file_is_checksummed_and_maps_its_codes() {
        let glyph = |code| Glyph { code, advance: 1200, contours: parse_glyph_shape(&square()) };
        let font = GfxFont {
            character_id: 1,
            name: "Test".into(),
            bold: true,
            italic: false,
            ascent: 9000,
            descent: 2000,
            glyphs: vec![glyph(65), glyph(66), glyph(0x2014)],
            kerning: vec![(65, 66, -50)],
        };
        let ttf = font.to_ttf("Unit Test");
        assert_eq!(checksum(&ttf), 0xB1B0_AFBA, "whole-file checksum");
        assert!(font.draws('A') && font.draws('\u{2014}') && !font.draws('C'));
        assert!((font.advance_em('A').unwrap() - 1200.0 / 10240.0).abs() < 1e-6);
    }

    #[test]
    fn a_face_borrows_only_the_glyphs_it_lacks() {
        let face = |codes: &[u16], advance| GfxFont {
            character_id: 1,
            name: "Test".into(),
            bold: false,
            italic: false,
            ascent: 1,
            descent: 1,
            glyphs: codes.iter().map(|&code| Glyph { code, advance, contours: parse_glyph_shape(&square()) }).collect(),
            kerning: Vec::new(),
        };
        let mut a = face(&[65], 100);
        a.borrow_missing(&face(&[65, 0xB7], 200));
        assert_eq!(a.glyph_count(), 2);
        assert!((a.advance_em('A').unwrap() - 100.0 / 10240.0).abs() < 1e-6, "its own A stays");
        assert!(a.draws('\u{B7}'));
    }

    /// The live movie's three retail families convert with their counters wound the right
    /// way, every Latin-1 letter and the typographic dashes.
    #[test]
    fn live_movie_carries_the_retail_families() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else { return };
        let Ok(vfs) = Vfs::mount(&dir, "english") else { return };
        let fonts = load_gfx_fonts(&vfs);
        assert!(fonts.len() >= 10, "{} faces", fonts.len());
        for (name, bold) in [("PT Serif", true), ("PT Serif", false), ("PT Sans", false), ("PT Sans", true), ("Special Elite", false)] {
            let face = find_gfx_font(&fonts, name, bold, false)
                .unwrap_or_else(|| panic!("{name} bold={bold}: {:?}", fonts.iter().map(|f| (&f.name, f.bold, f.italic, f.glyphs.len())).collect::<Vec<_>>()));
            assert!(face.glyph_count() > 200, "{name}: {}", face.glyph_count());
            for ch in "ABCxyz0123456789&%:/+-äöüß\u{2014}\u{2026}".chars() {
                assert!(face.draws(ch), "{name} bold={bold} lacks {ch:?}");
            }
            // The hole of an `O` turns against its outline, or it would fill solid.
            let o = face.glyphs.iter().find(|g| g.code == u16::from(b'O')).unwrap();
            let areas: Vec<f64> = o.contours.iter().map(|c| signed_area(c)).collect();
            assert!(areas.iter().any(|a| *a > 0.0) && areas.iter().any(|a| *a < 0.0), "{name}: {areas:?}");
            assert_eq!(checksum(&face.to_ttf("X")), 0xB1B0_AFBA);
        }
    }

    fn signed_area(c: &[OutlinePoint]) -> f64 {
        (0..c.len())
            .map(|i| {
                let (a, b) = (c[i], c[(i + 1) % c.len()]);
                f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y)
            })
            .sum::<f64>()
            / 2.0
    }
}
