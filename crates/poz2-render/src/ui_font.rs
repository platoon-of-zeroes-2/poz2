//! The UI font (BUG-252): a full Latin-1 face (the live install's own Trebuchet MS, or a
//! system font) replaces Bevy's built-in FiraMono subset, and any glyph the font still lacks
//! is spelled in ASCII instead of drawing a tofu box.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use poz2_vfs::Vfs;

/// The live install's own UI font (`Data.sga`): Trebuchet MS, 577 glyphs, full Latin-1
/// plus the typographic dashes, quotes, bullet and ellipsis. Read at run time, never
/// copied into git.
pub const RETAIL_UI_FONT_VFS: &str = "data/font/trebuc.ttf";

/// System fonts tried in order when the install has no `trebuc.ttf` (Linux, Windows and
/// macOS paths). Every one covers Latin-1 and the dashes.
pub const SYSTEM_UI_FONT_CANDIDATES: &[&str] = &[
    // Windows (the retail font itself first).
    "C:\\Windows\\Fonts\\trebuc.ttf",
    "C:\\Windows\\Fonts\\segoeui.ttf",
    "C:\\Windows\\Fonts\\arial.ttf",
    "C:\\Windows\\Fonts\\tahoma.ttf",
    // Linux: Arch, Debian/Ubuntu, Fedora layouts.
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
    // macOS.
    "/System/Library/Fonts/Supplemental/Trebuchet MS.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
];

/// Glyphs the HUD's own strings use beyond ASCII. A font must carry them all to be
/// chosen (`Kübelwagen`, `Fallschirmjäger`, `Königstiger`, `Unterstützungs…`, the em
/// dash of the status lines, the middle-dot separators).
pub const REQUIRED_UI_GLYPHS: &str = "äöüÄÖÜß\u{2014}\u{2013}\u{00B7}\u{2018}\u{2019}\u{201C}\u{201D}\u{2026}";

/// Where the UI font came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiFontSource {
    /// The live install: a face of its UI movie (M71), or `data/font/trebuc.ttf`.
    Retail,
    /// A system font file.
    System(PathBuf),
    /// Bevy's built-in FiraMono subset (no usable font found).
    BuiltIn,
}

/// The chosen UI font: its bytes (`None` keeps Bevy's built-in) and source.
#[derive(Debug, Clone)]
pub struct UiFontChoice {
    pub bytes: Option<Vec<u8>>,
    pub source: UiFontSource,
}

/// Choose the UI font: the install's Trebuchet MS, then the first system font that parses
/// and carries [`REQUIRED_UI_GLYPHS`], else Bevy's built-in subset.
pub fn load_ui_font(vfs: Option<&Vfs>) -> UiFontChoice {
    if let Some(bytes) = vfs.and_then(|v| v.read(RETAIL_UI_FONT_VFS).ok())
        && font_covers(&bytes, REQUIRED_UI_GLYPHS)
    {
        return UiFontChoice { bytes: Some(bytes), source: UiFontSource::Retail };
    }
    load_system_ui_font(SYSTEM_UI_FONT_CANDIDATES.iter().map(Path::new))
}

/// The first of `candidates` that reads, parses and carries [`REQUIRED_UI_GLYPHS`].
pub fn load_system_ui_font<'a>(candidates: impl IntoIterator<Item = &'a Path>) -> UiFontChoice {
    for path in candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if font_covers(&bytes, REQUIRED_UI_GLYPHS) {
            return UiFontChoice { bytes: Some(bytes), source: UiFontSource::System(path.to_path_buf()) };
        }
    }
    UiFontChoice { bytes: None, source: UiFontSource::BuiltIn }
}

/// Whether the TrueType / OpenType font `data` maps every char of `glyphs` to a glyph.
pub fn font_covers(data: &[u8], glyphs: &str) -> bool {
    GlyphCoverage::from_font(data).is_some_and(|c| glyphs.chars().all(|ch| c.covers(ch)))
}

/// The characters a font maps to a real glyph, as sorted inclusive code point ranges.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct GlyphCoverage {
    ranges: Vec<(u32, u32)>,
}

impl GlyphCoverage {
    /// Read the `cmap` table of a TrueType / OpenType font (or the first face of a
    /// collection). `None` when the bytes are no font.
    pub fn from_font(data: &[u8]) -> Option<Self> {
        let face = if data.get(0..4) == Some(b"ttcf") { be_u32(data, 12)? as usize } else { 0 };
        let num_tables = be_u16(data, face + 4)? as usize;
        let mut cmap = None;
        for i in 0..num_tables {
            let rec = face + 12 + i * 16;
            if data.get(rec..rec + 4)? == b"cmap" {
                cmap = Some(be_u32(data, rec + 8)? as usize);
                break;
            }
        }
        let cmap = cmap?;
        let n = be_u16(data, cmap + 2)? as usize;
        // Best subtable: full-repertoire format 12, else the BMP format 4.
        let mut best: Option<(u8, usize)> = None;
        for i in 0..n {
            let rec = cmap + 4 + i * 8;
            let (pid, eid) = (be_u16(data, rec)?, be_u16(data, rec + 2)?);
            let off = cmap + be_u32(data, rec + 4)? as usize;
            let format = be_u16(data, off)?;
            let rank = match (pid, eid, format) {
                (3, 10, 12) | (0, 4, 12) | (0, 6, 12) => 3,
                (3, 1, 4) | (0, 3, 4) => 2,
                (0, _, 4) => 1,
                _ => 0,
            };
            if rank > 0 && best.is_none_or(|(r, _)| rank > r) {
                best = Some((rank, off));
            }
        }
        let (_, off) = best?;
        let mut ranges = match be_u16(data, off)? {
            4 => cmap_format4(data, off)?,
            12 => cmap_format12(data, off)?,
            _ => return None,
        };
        ranges.sort_unstable();
        // Merge touching ranges.
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (a, b) in ranges {
            match merged.last_mut() {
                Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        Some(Self { ranges: merged })
    }

    /// Coverage of plain printable ASCII only (the fallback when no font can be read).
    pub fn ascii() -> Self {
        Self { ranges: vec![(0x20, 0x7E)] }
    }

    /// Whether `ch` draws as a real glyph. Whitespace and control characters always pass:
    /// the layout engine handles them without a glyph.
    pub fn covers(&self, ch: char) -> bool {
        if ch.is_whitespace() || ch.is_control() {
            return true;
        }
        let c = ch as u32;
        self.ranges
            .binary_search_by(|&(a, b)| {
                if c < a {
                    std::cmp::Ordering::Greater
                } else if c > b {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    }

    /// How many code points the font maps.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.ranges.iter().map(|(a, b)| (b - a + 1) as usize).sum()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }
}

fn be_u16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?]))
}

fn be_u32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*d.get(at)?, *d.get(at + 1)?, *d.get(at + 2)?, *d.get(at + 3)?]))
}

/// `cmap` format 4 (segment mapping to delta values): every code point whose glyph is not 0.
fn cmap_format4(d: &[u8], off: usize) -> Option<Vec<(u32, u32)>> {
    let seg_x2 = be_u16(d, off + 6)? as usize;
    let segs = seg_x2 / 2;
    let ends = off + 14;
    let starts = ends + seg_x2 + 2;
    let deltas = starts + seg_x2;
    let range_offs = deltas + seg_x2;
    let mut out = Vec::new();
    for s in 0..segs {
        let end = be_u16(d, ends + s * 2)? as u32;
        let start = be_u16(d, starts + s * 2)? as u32;
        let delta = be_u16(d, deltas + s * 2)?;
        let ro_at = range_offs + s * 2;
        let ro = be_u16(d, ro_at)? as usize;
        if start > end || start == 0xFFFF {
            continue;
        }
        let mut run: Option<(u32, u32)> = None;
        for c in start..=end {
            let gid = if ro == 0 {
                (c as u16).wrapping_add(delta)
            } else {
                let at = ro_at + ro + (c - start) as usize * 2;
                match be_u16(d, at) {
                    Some(0) | None => 0,
                    Some(g) => g.wrapping_add(delta),
                }
            };
            if gid != 0 {
                run = Some(match run {
                    Some((a, b)) if b + 1 == c => (a, c),
                    Some(r) => {
                        out.push(r);
                        (c, c)
                    }
                    None => (c, c),
                });
            }
        }
        if let Some(r) = run {
            out.push(r);
        }
    }
    Some(out)
}

/// `cmap` format 12 (segmented coverage).
fn cmap_format12(d: &[u8], off: usize) -> Option<Vec<(u32, u32)>> {
    let groups = be_u32(d, off + 12)? as usize;
    let mut out = Vec::with_capacity(groups);
    for g in 0..groups {
        let at = off + 16 + g * 12;
        let (a, b, gid) = (be_u32(d, at)?, be_u32(d, at + 4)?, be_u32(d, at + 8)?);
        if a > b {
            continue;
        }
        // A group starting at glyph 0 maps its first code point to `.notdef`.
        let a = if gid == 0 { a + 1 } else { a };
        if a <= b {
            out.push((a, b));
        }
    }
    Some(out)
}

/// The offset of the table `tag` in the font `data`.
fn table(data: &[u8], tag: &[u8; 4]) -> Option<usize> {
    let tables = be_u16(data, 4)? as usize;
    let record = (0..tables).map(|i| 12 + i * 16).find(|at| data.get(*at..at + 4) == Some(tag.as_slice()))?;
    Some(be_u32(data, record + 8)? as usize)
}

/// How many glyphs past its plain digits a Barlow keeps the ones that share a width.
const TABULAR_DIGITS: u16 = 10;
/// The width class of a face that is neither condensed nor wide.
const NORMAL_WIDTH: u16 = 5;

/// A Barlow as the menus set it. Its digits share one width, or a column of figures would not line
/// up and a clock would twitch; the text engine cannot ask the font for them itself. And it calls
/// itself of normal width, because the engine looks for a letter that a face lacks, an arrow or a
/// star, only among faces of the same width.
pub(crate) fn menu_face(face: &[u8]) -> Vec<u8> {
    let mut font = face.to_vec();
    for (at, value) in tabular_digit_patches(face).unwrap_or_default() {
        font[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }
    if let Some(class) = table(face, b"OS/2").and_then(|os2| font.get_mut(os2 + 6..os2 + 8)) {
        class.copy_from_slice(&NORMAL_WIDTH.to_be_bytes());
    }
    font
}

/// Where the character maps of `face` say which glyphs `0` to `9` are, and what they are to say.
fn tabular_digit_patches(face: &[u8]) -> Option<Vec<(usize, u16)>> {
    let cmap = table(face, b"cmap")?;
    let mut patches = Vec::new();
    for i in 0..be_u16(face, cmap + 2)? as usize {
        let map = cmap + be_u32(face, cmap + 4 + i * 8 + 4)? as usize;
        if be_u16(face, map)? != 4 {
            continue;
        }
        let size = be_u16(face, map + 6)? as usize;
        let (ends, starts) = (map + 14, map + 16 + size);
        for segment in (0..size).step_by(2) {
            let (first, last) = (be_u16(face, starts + segment)?, be_u16(face, ends + segment)?);
            let delta = starts + size + segment;
            // Two maps may be one and the same table.
            if (first, last) == (0x30, 0x39) && be_u16(face, delta + size)? == 0 && !patches.iter().any(|(at, _)| *at == delta) {
                patches.push((delta, be_u16(face, delta)?.wrapping_add(TABULAR_DIGITS)));
            }
        }
    }
    Some(patches)
}

/// The ASCII spelling of a character the UI font cannot draw: German letters lose their
/// umlaut (`ü` -> `u`, `ß` -> `ss`, as the hub already spells `Kubelwagen`), dashes and
/// separators become `-`, curly quotes straight ones, arrows `->`. Anything else unknown
/// becomes `?`, never a tofu box.
pub fn ascii_glyph_fallback(ch: char) -> &'static str {
    match ch {
        'ä' | 'à' | 'á' | 'â' | 'ã' | 'å' => "a",
        'Ä' | 'À' | 'Á' | 'Â' | 'Ã' | 'Å' => "A",
        'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' => "o",
        'Ö' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ø' => "O",
        'ü' | 'ù' | 'ú' | 'û' => "u",
        'Ü' | 'Ù' | 'Ú' | 'Û' => "U",
        'é' | 'è' | 'ê' | 'ë' => "e",
        'É' | 'È' | 'Ê' | 'Ë' => "E",
        'í' | 'ì' | 'î' | 'ï' => "i",
        'Í' | 'Ì' | 'Î' | 'Ï' => "I",
        'ñ' => "n",
        'Ñ' => "N",
        'ç' => "c",
        'Ç' => "C",
        'ß' => "ss",
        'æ' => "ae",
        'Æ' => "AE",
        '\u{2014}' | '\u{2013}' | '\u{2012}' | '\u{2212}' | '\u{00B7}' | '\u{2022}' => "-",
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' => "'",
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{2033}' => "\"",
        '\u{2026}' => "...",
        '\u{2192}' => "->",
        '\u{2190}' => "<-",
        '\u{2191}' => "^",
        '\u{2193}' => "v",
        '\u{00D7}' | '\u{2715}' | '\u{2716}' | '\u{2717}' => "x",
        '\u{2713}' | '\u{2714}' => "+",
        '\u{2605}' | '\u{2606}' => "*",
        '\u{00B0}' => " deg",
        '\u{00A0}' => " ",
        _ => "?",
    }
}

/// `text` with every character `coverage` cannot draw spelled by [`ascii_glyph_fallback`];
/// `None` when every character draws as it is.
pub fn sanitize_ui_text(text: &str, coverage: &GlyphCoverage) -> Option<String> {
    if text.chars().all(|c| coverage.covers(c)) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if coverage.covers(c) {
            out.push(c);
        } else {
            out.push_str(ascii_glyph_fallback(c));
        }
    }
    Some(out)
}

/// Respell every changed [`Text`] / [`TextSpan`] the UI font cannot draw, before Bevy
/// measures it, so no `□` ever reaches the screen.
pub fn sanitize_unsupported_glyphs(
    coverage: Option<Res<GlyphCoverage>>,
    mut texts: Query<&mut Text, Changed<Text>>,
    mut spans: Query<&mut TextSpan, Changed<TextSpan>>,
) {
    let Some(coverage) = coverage else {
        return;
    };
    for mut t in &mut texts {
        if let Some(clean) = sanitize_ui_text(&t.0, &coverage) {
            t.0 = clean;
        }
    }
    for mut s in &mut spans {
        if let Some(clean) = sanitize_ui_text(&s.0, &coverage) {
            s.0 = clean;
        }
    }
}

/// Letters a face lacks are drawn from the default font, which has every letter
/// [`sanitize_unsupported_glyphs`] leaves in a text. The text engine borrows from no font by itself.
fn lend_the_default_letters(fonts: Res<Assets<Font>>, mut text: ResMut<bevy::text::FontCx>) {
    use parley::fontique::{Script, ScriptExt};
    let Some(font) = fonts.get(AssetId::<Font>::default()) else { return };
    let text = text.bypass_change_detection();
    let Some(family) = text.collection.family_id(&font.alias) else { return };
    // All of them are forgotten together, when a font is let go.
    if text.collection.fallback_families(Script::from_bytes(*b"Latn")).next() == Some(family) {
        return;
    }
    for (script, _) in Script::all_samples() {
        text.collection.set_fallbacks(*script, std::iter::once(family));
    }
}

/// The default font is the game's own, from the player's install.
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) struct RetailBody;

/// Installs the chosen UI font as Bevy's default font (every `TextFont::default()` in the
/// client, the lobby included, draws with it) and the glyph sanitizer. Add it after
/// `DefaultPlugins`, so it overrides the built-in FiraMono subset before any text is laid
/// out.
pub struct UiFontPlugin {
    pub choice: UiFontChoice,
}

impl Plugin for UiFontPlugin {
    fn build(&self, app: &mut App) {
        let mut coverage = None;
        if let Some(bytes) = &self.choice.bytes
            && let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>()
        {
            coverage = GlyphCoverage::from_font(bytes);
            crate::engine_helpers::put(&mut fonts, &Handle::default(), Font::from_bytes(bytes.clone()));
            if self.choice.source == UiFontSource::Retail {
                app.insert_resource(RetailBody);
            }
        }
        // Built-in (or unreadable) font: measure what it really carries.
        if coverage.is_none() {
            coverage = app
                .world()
                .get_resource::<Assets<Font>>()
                .and_then(|f| f.get(AssetId::<Font>::default()))
                .and_then(|f| GlyphCoverage::from_font(f.data.as_ref()));
        }
        app.insert_resource(coverage.unwrap_or_else(GlyphCoverage::ascii));
        app.add_systems(
            PostUpdate,
            (
                sanitize_unsupported_glyphs.before(bevy::ui::UiSystems::Prepare),
                lend_the_default_letters
                    .after(bevy::text::load_font_assets_into_font_collection)
                    .before(bevy::ui::UiSystems::Content),
            ),
        );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn retail_vfs() -> Option<Vfs> {
        let dir = std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        dir.exists().then(|| Vfs::mount(dir, "english").ok()).flatten()
    }

    /// How wide `0` to `9` run in `face`.
    pub(crate) fn digit_widths(face: &[u8]) -> Vec<u16> {
        let last = be_u16(face, table(face, b"hhea").unwrap() + 34).unwrap() - 1;
        let hmtx = table(face, b"hmtx").unwrap();
        let cmap = table(face, b"cmap").unwrap();
        let map = (0..be_u16(face, cmap + 2).unwrap() as usize)
            .map(|i| cmap + be_u32(face, cmap + 8 + i * 8).unwrap() as usize)
            .find(|map| be_u16(face, *map) == Some(4))
            .unwrap();
        let size = be_u16(face, map + 6).unwrap() as usize;
        let segment = (0..size).step_by(2).find(|s| be_u16(face, map + 16 + size + s) == Some(0x30)).unwrap();
        let delta = be_u16(face, map + 16 + 2 * size + segment).unwrap();
        (0x30..=0x39u16).map(|c| be_u16(face, hmtx + usize::from(c.wrapping_add(delta).min(last)) * 4).unwrap()).collect()
    }

    pub(crate) fn width_class(face: &[u8]) -> u16 {
        be_u16(face, table(face, b"OS/2").unwrap() + 6).unwrap()
    }

    /// Whether Bevy's text engine finds a face in the font file.
    pub(crate) fn bevy_takes(font: &[u8]) -> bool {
        let font = Font::from_bytes(font.to_vec());
        !bevy::text::FontCx::default().collection.register_fonts(font.data, None).is_empty()
    }

    #[test]
    fn bug252_ascii_fallback_spells_every_hud_glyph_without_tofu() {
        let ascii = GlyphCoverage::ascii();
        let out = sanitize_ui_text("K\u{fc}belwagen", &ascii).unwrap();
        assert_eq!(out, "Kubelwagen");
        assert_eq!(sanitize_ui_text("Fallschirmj\u{e4}ger", &ascii).unwrap(), "Fallschirmjager");
        assert_eq!(sanitize_ui_text("Stra\u{df}e", &ascii).unwrap(), "Strasse");
        assert_eq!(sanitize_ui_text("Vet 1 \u{2014} 120 XP", &ascii).unwrap(), "Vet 1 - 120 XP");
        assert_eq!(sanitize_ui_text("\u{2192} HE", &ascii).unwrap(), "-> HE");
        assert!(sanitize_ui_text("plain ASCII", &ascii).is_none(), "no rewrite when nothing is missing");
        for s in [REQUIRED_UI_GLYPHS, "\u{2715}\u{2713}\u{00D7}\u{2026}"] {
            let clean = sanitize_ui_text(s, &ascii).unwrap();
            assert!(clean.is_ascii(), "{clean}");
            assert!(!clean.contains('\u{25A1}'));
        }
    }

    #[test]
    fn bug252_coverage_reads_real_cmaps_and_rejects_junk() {
        assert!(GlyphCoverage::from_font(b"not a font at all").is_none());
        assert!(!font_covers(b"", "a"));
        // Bevy's own embedded subset is what the client fell back to: it has no `ü`.
        let ascii = GlyphCoverage::ascii();
        assert!(ascii.covers('A') && ascii.covers(' ') && !ascii.covers('\u{fc}'));
        // A system font, when this machine has one (CI may not).
        let sys = load_system_ui_font(SYSTEM_UI_FONT_CANDIDATES.iter().map(Path::new));
        if let Some(bytes) = &sys.bytes {
            let cov = GlyphCoverage::from_font(bytes).expect("system cmap");
            for ch in REQUIRED_UI_GLYPHS.chars() {
                assert!(cov.covers(ch), "{:?} lacks {ch:?}", sys.source);
            }
            assert!(cov.len() > 200 && !cov.is_empty());
            assert!(crate::ui_font::tests::bevy_takes(bytes));
        }
    }

    /// BUG-252 live: the install's own Trebuchet MS carries every HUD glyph, and the plugin
    /// makes it Bevy's default font with full coverage.
    #[test]
    fn bug252_live_retail_trebuchet_draws_kubelwagen_and_em_dash() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let choice = load_ui_font(Some(&vfs));
        assert_eq!(choice.source, UiFontSource::Retail);
        let bytes = choice.bytes.clone().expect("trebuc.ttf");
        let cov = GlyphCoverage::from_font(&bytes).expect("cmap");
        assert!(cov.len() >= 500, "full Latin-1: {} code points", cov.len());
        for s in ["K\u{fc}belwagen", "ENEMY", "Fallschirmj\u{e4}ger", "K\u{f6}nigstiger", "\u{2014}\u{2013}\u{00B7}"] {
            assert!(sanitize_ui_text(s, &cov).is_none(), "{s} draws as it is");
        }
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        app.init_asset::<Font>();
        app.add_plugins(UiFontPlugin { choice });
        let fonts = app.world().resource::<Assets<Font>>();
        let def = fonts.get(AssetId::<Font>::default()).expect("default font replaced");
        assert_eq!(def.data.len(), bytes.len());
        assert!(app.world().resource::<GlyphCoverage>().covers('\u{fc}'));
    }

    /// The menu faces have no star and no Cyrillic. The default font lends them.
    #[test]
    fn a_menu_face_borrows_the_letters_it_lacks() {
        let choice = load_ui_font(retail_vfs().as_ref());
        let Some(bytes) = &choice.bytes else { return };
        let lent = GlyphCoverage::from_font(bytes).unwrap();
        let mut app = crate::ui_chrome_tests::ui_app(800.0, 600.0);
        app.add_plugins(UiFontPlugin { choice }).init_resource::<crate::ui_theme::UiFonts>();
        let menu = app.world().resource::<crate::ui_theme::UiFonts>().body.clone();
        let own = GlyphCoverage::from_font(app.world().resource::<Assets<Font>>().get(&menu).unwrap().data.as_ref()).unwrap();
        for letter in ['\u{2605}', '\u{448}'].into_iter().filter(|c| lent.covers(*c)) {
            assert!(!own.covers(letter), "{letter} is lent");
            let [borrowed, lender] = [menu.clone(), Handle::default()].map(|font| {
                let e = app.world_mut().spawn((Text::new(letter), TextFont { font: font.into(), ..default() })).id();
                (0..3).for_each(|_| app.update());
                let glyph = app.world().get::<bevy::text::TextLayoutInfo>(e).unwrap().glyphs[0].clone();
                (glyph.atlas_info.texture, glyph.atlas_info.rect)
            });
            assert_eq!(borrowed, lender, "{letter} is the default font's own");
        }
    }

    #[test]
    fn bug252_sanitizer_system_rewrites_only_missing_glyphs() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(GlyphCoverage::ascii());
        app.add_systems(Update, sanitize_unsupported_glyphs);
        let e = app.world_mut().spawn(Text::new("K\u{fc}belwagen \u{2014} ENEMY")).id();
        let ok = app.world_mut().spawn(Text::new("Riflemen")).id();
        app.update();
        assert_eq!(app.world().get::<Text>(e).unwrap().0, "Kubelwagen - ENEMY");
        assert_eq!(app.world().get::<Text>(ok).unwrap().0, "Riflemen");
    }
}
