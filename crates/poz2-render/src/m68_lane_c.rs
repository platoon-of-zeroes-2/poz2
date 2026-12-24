//! Milestone 68 Lane C: the render, UI and VFX half of the M68 playtest fixes.
//!
//! - BUG-252: a full Latin-1 UI font (the live install's own Trebuchet MS, or a system
//!   font) replaces Bevy's built-in FiraMono subset, and any glyph the font still lacks is
//!   spelled in ASCII instead of drawing a tofu box.
//! - BUG-255: the command-card hover tooltip sits above the F1-F5 tier tab strip.
//! - BUG-257: smooth paradrop descent between sim ticks; a readable AT gun round.
//! - BUG-258: the retail white weapon silhouettes (`Icons_weapons_*`) on the squad banner.
//! - BUG-260: an AT gun traverses only its barrel and shield inside a cone fixed to the
//!   carriage, and lifts its trails while the crew pushes it.
//! - BUG-264: camouflaged beacons and Pathfinders draw at the retail camo alpha.
//! - BUG-266: smooth tapered munition meshes (and retail `.rgm` shells where they exist).

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use poz2_sim::{Faction, SquadUpgrade};
use poz2_vfs::Vfs;

// =======================================================================================
// BUG-252: the UI font
// =======================================================================================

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
            && let Ok(font) = Font::try_from_bytes(bytes.clone())
            && let Some(mut fonts) = app.world_mut().get_resource_mut::<Assets<Font>>()
        {
            coverage = GlyphCoverage::from_font(bytes);
            fonts.insert(AssetId::<Font>::default(), font);
        }
        // Built-in (or unreadable) font: measure what it really carries.
        if coverage.is_none() {
            coverage = app
                .world()
                .get_resource::<Assets<Font>>()
                .and_then(|f| f.get(AssetId::<Font>::default()))
                .and_then(|f| GlyphCoverage::from_font(&f.data));
        }
        app.insert_resource(coverage.unwrap_or_else(GlyphCoverage::ascii));
        app.add_systems(
            PostUpdate,
            sanitize_unsupported_glyphs.before(bevy::ui::UiSystem::Prepare),
        );
    }
}

// =======================================================================================
// BUG-258: retail white weapon silhouettes
// =======================================================================================

/// Every retail white weapon silhouette in the live `coh2ui.gfx` (`Icons_weapons_*`, 50
/// symbols, each a 48 x 16 sub-image of the HUD atlas), inventoried from patch
/// 4.0.24336.0.
pub const RETAIL_WEAPON_SILHOUETTES: [&str; 50] = [
    "Icons_weapons_blow_torch",
    "Icons_weapons_churchill_crocodile",
    "Icons_weapons_dshk_hmg",
    "Icons_weapons_fg_42_lmg",
    "Icons_weapons_hetzer_flamethrower",
    "Icons_weapons_improved_fortification",
    "Icons_weapons_indicator_land_mattress_empty",
    "Icons_weapons_m1_thompson_sub_machine_gun",
    "Icons_weapons_m2_flamethrower",
    "Icons_weapons_m2hb_pintle",
    "Icons_weapons_mp40_weapon",
    "Icons_weapons_mp44_volk",
    "Icons_weapons_pickup_intelligence",
    "Icons_weapons_ppsh41",
    "Icons_weapons_ppsh_41",
    "Icons_weapons_smg_mp44_infrared",
    "Icons_weapons_svt40",
    "Icons_weapons_svt_weapon",
    "Icons_weapons_tank_flamethrower",
    "Icons_weapons_tank_kwk",
    "Icons_weapons_tank_mg42",
    "Icons_weapons_tank_quad",
    "Icons_weapons_tank_vision",
    "Icons_weapons_weapon_bar",
    "Icons_weapons_weapon_boys_at_gun",
    "Icons_weapons_weapon_bren",
    "Icons_weapons_weapon_dp_28_lmg",
    "Icons_weapons_weapon_empty_mattress",
    "Icons_weapons_weapon_firefly_tulip_rocket",
    "Icons_weapons_weapon_flamethrower",
    "Icons_weapons_weapon_gewehr43",
    "Icons_weapons_weapon_gewehr43_noscope",
    "Icons_weapons_weapon_kv_8_flamethrower",
    "Icons_weapons_weapon_lmg_mg34",
    "Icons_weapons_weapon_m1918a2_browning",
    "Icons_weapons_weapon_m1919a6",
    "Icons_weapons_weapon_m9_bazooka",
    "Icons_weapons_weapon_mg42",
    "Icons_weapons_weapon_minesweeper",
    "Icons_weapons_weapon_mp40",
    "Icons_weapons_weapon_mp44",
    "Icons_weapons_weapon_panzerfaust",
    "Icons_weapons_weapon_panzerschreck",
    "Icons_weapons_weapon_piat",
    "Icons_weapons_weapon_pps",
    "Icons_weapons_weapon_ptrs",
    "Icons_weapons_weapon_rifle_grenadier",
    "Icons_weapons_weapon_roks_3_flamethrower",
    "Icons_weapons_weapon_vickers_lmg",
    "Icons_weapons_weapon_wrench",
];

/// M75 (BUG-426, JD: "slightly smaller"): the tray's silhouettes are drawn at this share of
/// the retail icon-to-shield proportion.
pub const OVERHEAD_WEAPON_ICON_SHRINK: f32 = 0.85;
/// Drawn size (UI px) of one overhead weapon silhouette. BUG-295: the retail 48 x 16 icon at
/// 3:1, docked under the shield; at the retail 1.2 shield widths it crowded the banner, so
/// M75 draws it [`OVERHEAD_WEAPON_ICON_SHRINK`] of that (about 1.02 shield widths).
pub const OVERHEAD_WEAPON_ICON_PX: (f32, f32) =
    (39.0 * OVERHEAD_WEAPON_ICON_SHRINK, 13.0 * OVERHEAD_WEAPON_ICON_SHRINK);
/// Most weapon silhouettes stacked in one squad banner's tray.
pub const OVERHEAD_WEAPON_SLOTS: usize = 3;

/// The retail weapon silhouette of a squad weapon upgrade, or `None` for an upgrade that
/// is no hand weapon (seven-man squad, Quad .50 half-track package, ambush camouflage).
pub fn upgrade_weapon_silhouette(faction: Faction, upgrade: SquadUpgrade) -> Option<&'static str> {
    Some(match upgrade {
        SquadUpgrade::SevenMan | SquadUpgrade::QuadFifty | SquadUpgrade::AmbushCamo => return None,
        SquadUpgrade::MineSweeper => "Icons_weapons_weapon_minesweeper",
        SquadUpgrade::Flamethrower => match faction {
            Faction::Soviet => "Icons_weapons_weapon_roks_3_flamethrower",
            Faction::Wehrmacht | Faction::Okw => "Icons_weapons_weapon_flamethrower",
            Faction::UsForces | Faction::British => "Icons_weapons_m2_flamethrower",
        },
        SquadUpgrade::Ptrs => "Icons_weapons_weapon_ptrs",
        SquadUpgrade::Dp28 => "Icons_weapons_weapon_dp_28_lmg",
        SquadUpgrade::Mg42Lmg => "Icons_weapons_weapon_mg42",
        SquadUpgrade::Panzerschreck => "Icons_weapons_weapon_panzerschreck",
        SquadUpgrade::Bar => "Icons_weapons_weapon_m1918a2_browning",
        SquadUpgrade::Bazooka => "Icons_weapons_weapon_m9_bazooka",
        SquadUpgrade::Stg44 => match faction {
            Faction::Okw => "Icons_weapons_mp44_volk",
            _ => "Icons_weapons_weapon_mp44",
        },
        SquadUpgrade::Bren => "Icons_weapons_weapon_bren",
        SquadUpgrade::Piat => "Icons_weapons_weapon_piat",
    })
}

/// The retail weapon silhouette of a slot weapon by its retail weapon name (picked-up
/// weapons and commander upgrades carry no [`SquadUpgrade`]).
pub fn weapon_name_silhouette(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| n.contains(k));
    Some(if has(&["minesweeper", "mine_sweeper", "mine_detector"]) {
        "Icons_weapons_weapon_minesweeper"
    } else if has(&["roks"]) {
        "Icons_weapons_weapon_roks_3_flamethrower"
    } else if has(&["m2_flame", "m2flame", "aef_flame", "lifebuoy", "wasp"]) {
        "Icons_weapons_m2_flamethrower"
    } else if has(&["flame"]) {
        "Icons_weapons_weapon_flamethrower"
    } else if has(&["mg34", "mg_34"]) {
        "Icons_weapons_weapon_lmg_mg34"
    } else if has(&["mg42", "mg_42", "lmg42"]) {
        "Icons_weapons_weapon_mg42"
    } else if has(&["dp-28", "dp_28", "dp28"]) {
        "Icons_weapons_weapon_dp_28_lmg"
    } else if has(&["bren"]) {
        "Icons_weapons_weapon_bren"
    } else if has(&["vickers"]) {
        "Icons_weapons_weapon_vickers_lmg"
    } else if has(&["m1919"]) {
        "Icons_weapons_weapon_m1919a6"
    } else if has(&["bar_", "_bar", "m1918", "browning_automatic"]) {
        "Icons_weapons_weapon_m1918a2_browning"
    } else if has(&["fg42", "fg_42", "fg-42"]) {
        "Icons_weapons_fg_42_lmg"
    } else if has(&["bazooka", "m9_"]) {
        "Icons_weapons_weapon_m9_bazooka"
    } else if has(&["schreck"]) {
        "Icons_weapons_weapon_panzerschreck"
    } else if has(&["panzerfaust"]) {
        "Icons_weapons_weapon_panzerfaust"
    } else if has(&["ptrs"]) {
        "Icons_weapons_weapon_ptrs"
    } else if has(&["piat"]) {
        "Icons_weapons_weapon_piat"
    } else if has(&["boys"]) {
        "Icons_weapons_weapon_boys_at_gun"
    } else if has(&["infrared", "vampir", "sturmgewehr_ir"]) {
        "Icons_weapons_smg_mp44_infrared"
    } else if has(&["volksgrenadier_mp44", "volk"]) && has(&["mp44", "stg"]) {
        "Icons_weapons_mp44_volk"
    } else if has(&["mp44", "stg44", "stg_44", "stg 44", "sturmgewehr"]) {
        "Icons_weapons_weapon_mp44"
    } else if has(&["thompson"]) {
        "Icons_weapons_m1_thompson_sub_machine_gun"
    } else if has(&["ppsh"]) {
        "Icons_weapons_ppsh_41"
    } else if has(&["pps"]) {
        "Icons_weapons_weapon_pps"
    } else if has(&["mp40", "mp_40"]) {
        "Icons_weapons_weapon_mp40"
    } else if has(&["g43", "gewehr43", "gewehr_43"]) {
        "Icons_weapons_weapon_gewehr43"
    } else if has(&["svt"]) {
        "Icons_weapons_svt40"
    } else {
        return None;
    })
}

/// The weapon silhouettes a squad's banner shows: one per equipped slot weapon (upgrade
/// or pickup), then any weapon upgrade not yet in a slot (a minesweeper or flamethrower
/// kit), in order, at most [`OVERHEAD_WEAPON_SLOTS`]. BUG-295: one per weapon, so an
/// upgrade and the slot weapon it put in the squad's hands never both show.
pub fn squad_weapon_silhouettes(sq: &poz2_sim::Squad, faction: Faction) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut push = |icon: Option<&'static str>| {
        if let Some(i) = icon
            && !out.iter().any(|o| crate::m70::silhouette_family(o) == crate::m70::silhouette_family(i))
            && out.len() < OVERHEAD_WEAPON_SLOTS
        {
            out.push(i);
        }
    };
    for sw in &sq.slot_weapons {
        // M79: built-in stock entity weapons (e.g. a stock USF Captain's Thompson) carry
        // `fixed: true` with no upgrade or commander upgrade; overhead weapon silhouettes
        // represent purchased upgrades and picked-up weapons only.
        if sw.fixed && sw.upgrade.is_none() && sw.commander_upgrade.is_none() {
            continue;
        }
        let icon = sw
            .upgrade
            .and_then(|u| upgrade_weapon_silhouette(faction, u))
            .or_else(|| weapon_name_silhouette(&sw.weapon.name));
        push(icon);
    }
    for up in sq.installed_upgrades() {
        push(upgrade_weapon_silhouette(faction, up));
    }
    out
}

/// A short ASCII tag for a weapon silhouette, drawn only where the install lacks the icon
/// (`Icons_weapons_weapon_mg42` -> `MG42`).
pub fn silhouette_short_tag(icon: &str) -> String {
    let stem = icon.trim_start_matches("Icons_weapons_").trim_start_matches("weapon_");
    let word = stem.split('_').find(|w| w.len() > 1 && !matches!(*w, "m1" | "m2" | "lmg" | "smg")).unwrap_or(stem);
    word.chars().take(5).collect::<String>().to_ascii_uppercase()
}

// =======================================================================================
// BUG-255: command-card tooltip placement
// =======================================================================================

#[cfg(test)]
/// An axis-aligned UI rectangle in px from the screen's bottom-right corner:
/// `right..right + w` leftwards, `bottom..bottom + h` upwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRect {
    pub right: f32,
    pub bottom: f32,
    pub w: f32,
    pub h: f32,
}

#[cfg(test)]
impl CornerRect {
    pub fn overlaps(&self, o: &CornerRect) -> bool {
        self.right < o.right + o.w
            && o.right < self.right + self.w
            && self.bottom < o.bottom + o.h
            && o.bottom < self.bottom + self.h
    }
}

/// Gap (px) between the top of the tier tab strip and the tooltip's bottom edge.
pub const COMMAND_TOOLTIP_GAP_PX: f32 = 8.0;

/// Height (px above the screen bottom) of the top edge of the command card's F1-F5 tier
/// tab strip, which overhangs the card frame (retail `_productionBuildings` at y 0, the
/// frame at y 37).
pub fn tier_tab_strip_top_px() -> f32 {
    use crate::gui::retail_card_gfx as g;
    crate::gui::FIXED_CARD_H + (g::FRAME_Y - g::TABS_Y) * crate::gui::FIXED_CARD_SCALE
}

/// BUG-255: the `bottom` (px) of the floating command tooltip: clear above the tier tab
/// strip, so hovering T1 never hides T2-T4 (the old fixed 194 px laid the tooltip over the
/// tabs and the top grid row).
pub fn command_tooltip_bottom_px() -> f32 {
    tier_tab_strip_top_px() + COMMAND_TOOLTIP_GAP_PX
}

/// The rectangles of the tier tabs (`count` tabs sharing the strip).
#[cfg(test)]
pub fn tier_tab_rects(count: usize) -> Vec<CornerRect> {
    use crate::gui::retail_card_gfx as g;
    let k = crate::gui::FIXED_CARD_SCALE;
    let strip_w = g::TABS_W * k;
    let strip_h = g::TABS_H * k;
    let strip_left_in_card = (g::TABS_X - g::FRAME_X) * k;
    let strip_right = crate::gui::FIXED_CARD_W - strip_left_in_card - strip_w;
    let bottom = tier_tab_strip_top_px() - strip_h;
    let n = count.max(1) as f32;
    let w = strip_w / n;
    (0..count)
        .map(|i| CornerRect { right: strip_right + (count - 1 - i) as f32 * w, bottom, w, h: strip_h })
        .collect()
}

// =======================================================================================
// BUG-257: smooth paradrop descent
// =======================================================================================

/// The paradrop's plane progress and parachute seconds left as drawn this frame: the sim
/// values advanced `alpha` (`0..=1`) of the way into the next 8 Hz tick at the sim's own
/// rates, so the C-47 and the swinging gun glide instead of stepping every 125 ms. The gun
/// reaches the ground exactly when the sim lands it.
pub fn paradrop_render_progress(pw: &poz2_sim::ParadropWeapon, alpha: f32) -> (f32, f32) {
    let step = poz2_sim::SIM_DT * alpha.clamp(0.0, 1.0);
    // Never cross a threshold the sim has not: the visuals despawn on the sim's own tick,
    // so a drawn value at exactly 1 (or 0) would flicker the plane (or gun) for a frame.
    let plane = if pw.plane_progress < 1.0 {
        (pw.plane_progress + step / poz2_sim::PARADROP_PLANE_SECS).min(PARADROP_DRAWN_PROGRESS_MAX)
    } else {
        pw.plane_progress
    };
    let fall = if pw.released() && pw.fall_remaining > 0.0 {
        (pw.fall_remaining - step).max(PARADROP_DRAWN_FALL_MIN_S)
    } else {
        pw.fall_remaining
    };
    (plane, fall)
}

/// Highest plane progress drawn while the sim's plane is still on its way.
const PARADROP_DRAWN_PROGRESS_MAX: f32 = 0.9999;
/// Least parachute time drawn while the sim's gun is still in the air (1 mm off the ground).
const PARADROP_DRAWN_FALL_MIN_S: f32 = 1.0e-4;

/// A copy of `pw` as drawn this frame ([`paradrop_render_progress`]).
pub fn paradrop_render_state(pw: &poz2_sim::ParadropWeapon, alpha: f32) -> poz2_sim::ParadropWeapon {
    let (plane_progress, fall_remaining) = paradrop_render_progress(pw, alpha);
    poz2_sim::ParadropWeapon { plane_progress, fall_remaining, ..pw.clone() }
}

/// [`poz2_sim::ParadropWeapon::fall_fraction`] of a drawn `fall_remaining`.
#[cfg(test)]
pub fn paradrop_fall_fraction(pw: &poz2_sim::ParadropWeapon, fall_remaining: f32) -> f32 {
    if pw.fall_total <= 0.0 { 0.0 } else { (fall_remaining / pw.fall_total).clamp(0.0, 1.0) }
}

/// BUG-257: drawn speed (m/s) of an AT gun round. Slower than the old 340 m/s streak so
/// the shot reads from barrel to target; the sim's hit timing is untouched.
pub const AT_ROUND_DRAWN_MPS: f32 = 230.0;
/// BUG-257: longest drawn flight (s) of an AT gun round.
pub const AT_ROUND_MAX_FLIGHT_S: f32 = 0.34;
/// BUG-257: scale of the glowing steel-orange AP slug (tracer cuboid 0.07 x 0.07 x 1 m).
pub const AT_ROUND_SLUG_SCALE: Vec3 = Vec3::new(2.6, 2.6, 1.7);

/// Drawn flight seconds of an AT gun round over `dist` m.
pub fn at_round_flight_secs(dist: f32) -> f32 {
    (dist / AT_ROUND_DRAWN_MPS).clamp(0.04, AT_ROUND_MAX_FLIGHT_S)
}

// =======================================================================================
// BUG-260: AT gun carriage, barrel and trails
// =======================================================================================

/// Trail lift (rad) while the crew pushes the gun: 14 deg, trail ends up, muzzle down,
/// pivoting on the wheel axle.
pub const AT_GUN_TRAIL_LIFT_RAD: f32 = 14.0 * std::f32::consts::PI / 180.0;
/// How far behind the gun's origin (m) the pushing gunner and loader grip the trails.
pub const AT_GUN_PUSH_BEHIND_M: f32 = 3.0;
/// Half the spread (m) between the two pushers.
pub const AT_GUN_PUSH_SIDE_M: f32 = 0.45;
/// Forward lean (rad) of a crewman pushing the gun.
pub const AT_GUN_PUSH_LEAN_RAD: f32 = 0.24;
/// Traverse root bones of the retail towed-gun rigs (`cnt_at_gun_yaw` on the ZiS-3, PaK 40,
/// M1 57 mm / 6-pounder and M-42; `bone_at_gun_yaw` on the Raketenwerfer).
pub const AT_GUN_TRAVERSE_ROOT_BONES: [&str; 2] = ["cnt_at_gun_yaw", "bone_at_gun_yaw"];
/// Name prefix of a towed gun's split traversing part (barrel, cradle, shield, breech).
pub const AT_GUN_TRAVERSE_PART_PREFIX: &str = "m68traverse:";

/// The sim's own towed-gun pose ([`poz2_sim::Squad::at_gun_motion_state`], M68b): the
/// carriage heading the firing cone hangs on, the barrel heading inside it, and how far
/// the trails are off the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtGunMotionHint {
    /// Carriage heading (rad): the cone's axis.
    pub carriage_yaw: f32,
    /// Barrel, cradle and shield heading (rad).
    pub barrel_yaw: f32,
    /// Half the retail firing cone (rad).
    pub cone_half_angle_rad: f32,
    /// Trails off the ground (more than half lifted).
    pub trails_lifted: bool,
    /// 0 = trails down and braced, 1 = fully lifted.
    pub trail_lift: f32,
    /// Trail drop progress, 0 .. 1 (1 = set up).
    pub setup_progress: f32,
    /// Trail lift progress, 0 .. 1 (1 = lifted, or not tearing down).
    pub teardown_progress: f32,
}

impl AtGunMotionHint {
    /// A hint with both yaws and no trail lift (a set-up gun).
    #[cfg(test)]
    pub fn yaws(carriage_yaw: f32, barrel_yaw: f32) -> Self {
        Self {
            carriage_yaw,
            barrel_yaw,
            cone_half_angle_rad: std::f32::consts::PI,
            trails_lifted: false,
            trail_lift: 0.0,
            setup_progress: 1.0,
            teardown_progress: 1.0,
        }
    }

    /// The same pose re-anchored on the frame's interpolated carriage heading: the barrel
    /// keeps its offset off the carriage, so the cone never steps at the 8 Hz sim rate.
    pub fn rebased(self, carriage_yaw: f32) -> Self {
        let rel = wrap_pi(self.barrel_yaw - self.carriage_yaw);
        Self { carriage_yaw, barrel_yaw: carriage_yaw + rel, ..self }
    }
}

/// How an AT gun is drawn this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtGunVisualPose {
    /// World yaw of the carriage (wheels, trails): the firing cone's axis.
    pub carriage_yaw: f32,
    /// Barrel and shield yaw relative to the carriage, inside the cone.
    pub barrel_rel_yaw: f32,
    /// Trail lift (rad) about the axle.
    pub trail_lift: f32,
}

/// BUG-260: the drawn pose of an AT gun. `carriage_yaw` is the interpolated facing and
/// `traverse` the barrel's clamped swing off it ([`crate::crew_gun_traverse`]); a pushed
/// (carried) gun lifts its trails and keeps its barrel centred. With the sim's `hint`
/// ([`at_gun_motion_hint`]) the cone hangs strictly on the hint's carriage, only the
/// barrel swings (inside the narrower of `half_arc` and the retail cone), and the trails
/// follow the sim: up to 14 deg while tearing down or moving, back down while setting up.
pub fn at_gun_visual_pose(
    carriage_yaw: f32,
    traverse: f32,
    carried: bool,
    half_arc: f32,
    hint: Option<AtGunMotionHint>,
) -> AtGunVisualPose {
    let half = if half_arc.is_finite() { half_arc.clamp(0.0, std::f32::consts::PI) } else { 0.0 };
    match hint {
        Some(h) => {
            let cone = if h.cone_half_angle_rad.is_finite() { half.min(h.cone_half_angle_rad.max(0.0)) } else { half };
            let lift = if carried { 1.0 } else { h.trail_lift.clamp(0.0, 1.0) };
            // Trails fully up: the barrel rides centred over them.
            let rel = if lift >= 0.999 { 0.0 } else { wrap_pi(h.barrel_yaw - h.carriage_yaw).clamp(-cone, cone) };
            AtGunVisualPose {
                carriage_yaw: h.carriage_yaw,
                barrel_rel_yaw: rel,
                trail_lift: lift * AT_GUN_TRAIL_LIFT_RAD,
            }
        }
        None => AtGunVisualPose {
            carriage_yaw,
            barrel_rel_yaw: if carried { 0.0 } else { traverse.clamp(-half, half) },
            trail_lift: if carried { AT_GUN_TRAIL_LIFT_RAD } else { 0.0 },
        },
    }
}

/// The yaw the AT gun's ground cone opens along: always the carriage, never the barrel.
pub fn at_gun_cone_yaw(pose: &AtGunVisualPose) -> f32 {
    pose.carriage_yaw
}

/// BUG-254 / BUG-260 / BUG-265: the sim's towed-gun pose
/// ([`poz2_sim::Squad::at_gun_motion_state`]) for squad `sq`; `None` for any other squad.
pub fn at_gun_motion_hint(_world: &poz2_sim::SimWorld, sq: &poz2_sim::Squad) -> Option<AtGunMotionHint> {
    let m = sq.at_gun_motion_state()?;
    Some(AtGunMotionHint {
        carriage_yaw: m.carriage_yaw,
        barrel_yaw: m.barrel_yaw,
        cone_half_angle_rad: m.cone_half_angle_rad,
        trails_lifted: m.trails_lifted,
        trail_lift: m.trail_lift,
        setup_progress: m.setup_progress,
        teardown_progress: m.teardown_progress,
    })
}

/// Where pushing crewman `slot` (`0` gunner, `1` loader) grips the lifted trails of a gun
/// whose origin is at `gun` and whose carriage faces `yaw`: [`AT_GUN_PUSH_BEHIND_M`]
/// behind it, either side of the trail.
pub fn at_gun_pusher_spot(gun: Vec2, yaw: f32, slot: usize) -> Option<Vec2> {
    if slot > 1 {
        return None;
    }
    let fwd = Vec2::new(yaw.sin(), yaw.cos());
    // Right of forward `(s, c)` is `(-c, s)`.
    let right = Vec2::new(-fwd.y, fwd.x);
    let side = if slot == 0 { 1.0 } else { -1.0 };
    Some(gun - fwd * AT_GUN_PUSH_BEHIND_M + right * (side * AT_GUN_PUSH_SIDE_M))
}

/// Root-local rotation of the trail-lift pivot: trail ends up, muzzle down (model +Z is
/// the muzzle, so a positive turn about +X raises `-Z`).
pub fn trail_lift_rotation(lift: f32) -> Quat {
    Quat::from_rotation_x(lift)
}

fn wrap_pi(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    let mut a = (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI;
    if a < -std::f32::consts::PI {
        a += t;
    }
    a
}

/// Split a retail towed gun's skinned submeshes into the carriage and a traversing gun:
/// every triangle whose vertices mostly ride a bone under the traverse root
/// ([`AT_GUN_TRAVERSE_ROOT_BONES`]) moves into a part named
/// [`AT_GUN_TRAVERSE_PART_PREFIX`]`<name>` whose `pivot` is that bone's rest position.
/// Returns the pivot, or `None` when the rig has no traverse bone (nothing changes).
pub fn split_towed_gun_traverse(model: &mut poz2_art::RgmModel) -> Option<Vec3> {
    let bones = &model.bones;
    let root = bones
        .iter()
        .position(|b| AT_GUN_TRAVERSE_ROOT_BONES.iter().any(|r| b.name.eq_ignore_ascii_case(r)))?;
    // Every bone under the traverse root.
    let mut under = vec![false; bones.len()];
    under[root] = true;
    for _ in 0..bones.len() {
        let mut changed = false;
        for (i, b) in bones.iter().enumerate() {
            if !under[i] && b.parent >= 0 && under.get(b.parent as usize).copied().unwrap_or(false) {
                under[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let names: std::collections::HashSet<String> = bones
        .iter()
        .zip(&under)
        .filter(|(_, u)| **u)
        .map(|(b, _)| b.name.to_ascii_lowercase())
        .collect();
    // Rest position of the traverse root.
    let mut world = Vec::with_capacity(bones.len());
    for b in bones.iter() {
        let local = Mat4::from_rotation_translation(
            Quat::from_xyzw(b.local_rot[0], b.local_rot[1], b.local_rot[2], b.local_rot[3]).normalize(),
            Vec3::from_array(b.local_pos),
        );
        let w = if b.parent >= 0 && (b.parent as usize) < world.len() {
            world[b.parent as usize] * local
        } else {
            local
        };
        world.push(w);
    }
    let mut pivot = world[root].w_axis.truncate();

    let mut out = Vec::new();
    let mut moved_any = false;
    let mut traverse_xz = Vec::new();
    for mut sub in std::mem::take(&mut model.submeshes) {
        // Back into plain model space a part `RgmModel` recentred on a turret ring.
        if sub.pivot != [0.0; 3] && !sub.name.starts_with("wheel:") {
            let p0 = Vec3::from_array(sub.pivot);
            for p in &mut sub.positions {
                *p = (Vec3::from_array(*p) + p0).to_array();
            }
            sub.pivot = [0.0; 3];
            sub.part_kind = poz2_art::MeshPartKind::Body;
        }
        let skinned = !sub.bone_palette.is_empty()
            && sub.joint_indices.len() == sub.positions.len()
            && sub.joint_weights.len() == sub.positions.len();
        let special = ["wheel:", "rgo:", "pintle:"].iter().any(|p| sub.name.starts_with(p));
        if !skinned || special {
            out.push(sub);
            continue;
        }
        let on_gun: Vec<bool> = sub
            .joint_indices
            .iter()
            .zip(&sub.joint_weights)
            .map(|(ji, jw)| {
                let mut best = 0;
                for k in 1..4 {
                    if jw[k] > jw[best] {
                        best = k;
                    }
                }
                sub.bone_palette
                    .get(ji[best] as usize)
                    .is_some_and(|pb| names.contains(&pb.name.to_ascii_lowercase()))
            })
            .collect();
        let (mut keep, mut gun) = (Vec::new(), Vec::new());
        for tri in sub.indices.as_chunks::<3>().0 {
            let votes = tri.iter().filter(|&&i| on_gun.get(i as usize).copied().unwrap_or(false)).count();
            if votes >= 2 {
                gun.extend_from_slice(tri);
            } else {
                keep.extend_from_slice(tri);
            }
        }
        if gun.is_empty() {
            out.push(sub);
            continue;
        }
        moved_any = true;
        let gun_part = compact_submesh(&sub, &gun, format!("{AT_GUN_TRAVERSE_PART_PREFIX}{}", sub.name));
        traverse_xz.extend(gun_part.positions.iter().map(|p| Vec2::new(p[0], p[2])));
        if !keep.is_empty() {
            out.push(compact_submesh(&sub, &keep, sub.name.clone()));
        }
        out.push(gun_part);
    }
    model.submeshes = out;
    if !moved_any {
        return None;
    }
    // A pivot far off the gun's own parts (a rig in another space) falls back onto their
    // centre line: the traverse axis stands over the axle, on the bore line.
    if !traverse_xz.is_empty() {
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for p in &traverse_xz {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        let inside = pivot.x.is_finite()
            && pivot.z.is_finite()
            && (lo.x - 0.5..=hi.x + 0.5).contains(&pivot.x)
            && (lo.y - 0.5..=hi.y + 0.5).contains(&pivot.z);
        if !inside {
            pivot = Vec3::new((lo.x + hi.x) * 0.5, 0.0, (lo.y + hi.y) * 0.5);
        }
    }
    for s in &mut model.submeshes {
        if s.name.starts_with(AT_GUN_TRAVERSE_PART_PREFIX) {
            s.pivot = pivot.to_array();
        }
    }
    Some(pivot)
}

/// A copy of `sub` holding only triangles `tris` and the vertices they use.
fn compact_submesh(sub: &poz2_art::RgmSubmesh, tris: &[u32], name: String) -> poz2_art::RgmSubmesh {
    let mut remap = std::collections::HashMap::<u32, u32>::new();
    let mut out = poz2_art::RgmSubmesh {
        name,
        group_name: sub.group_name.clone(),
        material_name: sub.material_name.clone(),
        part_kind: poz2_art::MeshPartKind::Body,
        pivot: [0.0; 3],
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        uvs1: Vec::new(),
        own_share: Vec::new(),
        indices: Vec::with_capacity(tris.len()),
        joint_indices: Vec::new(),
        joint_weights: Vec::new(),
        bone_palette: sub.bone_palette.clone(),
    };
    for &i in tris {
        let ni = *remap.entry(i).or_insert_with(|| {
            let iu = i as usize;
            out.positions.push(sub.positions.get(iu).copied().unwrap_or_default());
            out.normals.push(sub.normals.get(iu).copied().unwrap_or([0.0, 1.0, 0.0]));
            out.uvs.push(sub.uvs.get(iu).copied().unwrap_or_default());
            if let Some(s) = sub.own_share.get(iu) {
                out.own_share.push(*s);
            }
            if let Some(j) = sub.joint_indices.get(iu) {
                out.joint_indices.push(*j);
            }
            if let Some(w) = sub.joint_weights.get(iu) {
                out.joint_weights.push(*w);
            }
            (out.positions.len() - 1) as u32
        });
        out.indices.push(ni);
    }
    out
}

// =======================================================================================
// BUG-264: camouflage alpha
// =======================================================================================

/// Retail camouflage see-through alpha for a camouflaged friendly sniper, Pathfinder squad
/// or radio beacon (camo mines draw at 0.38).
pub const RETAIL_CAMO_ALPHA: f32 = 0.42;

/// Whether the viewer draws radio beacon `b` see-through: camouflaged (no enemy has it
/// revealed) and drawn at all, i.e. the viewer's own team or an observer. The live draw
/// reads the sim's camouflage API through [`crate::m68b::beacon_render_alpha`].
#[cfg(test)]
pub fn beacon_draws_camouflaged(b: &poz2_sim::RadioBeacon, viewer: Option<u8>) -> bool {
    !b.revealed && viewer.is_none_or(|team| team == b.team)
}

// =======================================================================================
// BUG-266: munitions
// =======================================================================================

/// Retail on-map howitzer shell (`aef_artillery_203mm_b4`, 118 vertices, textured): the
/// on-map `shell_artillery_onmap` / `aef_shell` / `tiger_upgrade_shell` the retail
/// projectiles name are 20-vertex pyramids, so the M8 Scott, field-gun and tank lob shells
/// borrow this proper round.
pub const RETAIL_GUN_SHELL_RGM: &str =
    "data/art/armies/aef/projectiles/aef_artillery_203mm_b4/aef_artillery_203mm_b4.rgm";
/// Retail off-map heavy shell (`aef_offmap_artillery`, 135 vertices): too coarse to fly in
/// view, so [`artillery_shell_mesh`] is drawn instead (BUG-481, M84b).
#[cfg(test)]
pub const RETAIL_HEAVY_SHELL_RGM: &str =
    "data/art/armies/aef/projectiles/aef_offmap_artillery/aef_offmap_artillery.rgm";
/// Retail finned mortar bomb (`shell_mortar_medium`, 139 vertices).
pub const RETAIL_MORTAR_SHELL_RGM: &str =
    "data/art/armies/common/projectiles/shell_mortar_medium/shell_mortar_medium.rgm";
/// Retail Katyusha rocket (`aef_katyusha_rocket`, 76 vertices).
#[cfg(test)]
pub const RETAIL_ROCKET_RGM: &str = "data/art/armies/aef/projectiles/aef_katyusha_rocket/aef_katyusha_rocket.rgm";

/// Drawn length (m) of each munition. M75 (BUG-416): about the retail round's own size
/// times [`crate::m75_ordnance::ORDNANCE_DRAWN_SCALE`]; the M68 rounds were ~2.5x real
/// and read as fat, blurry stand-ins (the 82 mm bomb 0.62 m, the Katyusha rocket 3 m).
pub const DRAWN_GUN_SHELL_LEN_M: f32 = 0.7;
pub const DRAWN_HEAVY_SHELL_LEN_M: f32 = 0.9;
pub const DRAWN_MORTAR_SHELL_LEN_M: f32 = 0.46;
pub const DRAWN_ROCKET_LEN_M: f32 = 2.1;

/// A smooth body of revolution around local Z with its nose on `-Z` (the way a projectile
/// root `look_to`s its flight), from a profile of `(z, radius)` points listed nose first.
/// `segments` facets around the axis, smooth normals, caps where the radius is non-zero.
pub fn lathe_mesh(profile: &[(f32, f32)], segments: u32) -> Mesh {
    let seg = segments.max(6);
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let n = profile.len();
    // Smooth profile normals (in the (r, z) plane).
    let prof_normal = |i: usize| -> Vec2 {
        let a = profile[i.saturating_sub(1)];
        let b = profile[(i + 1).min(n - 1)];
        let t = Vec2::new(b.0 - a.0, b.1 - a.1);
        // Outward normal of the silhouette: rotate the tangent (dz, dr) by -90 deg.
        Vec2::new(-t.y, t.x).normalize_or(Vec2::Y)
    };
    for (i, &(z, r)) in profile.iter().enumerate() {
        let pn = prof_normal(i);
        for s in 0..=seg {
            let a = s as f32 / seg as f32 * std::f32::consts::TAU;
            let (sa, ca) = a.sin_cos();
            positions.push([ca * r, sa * r, z]);
            // `pn.x` is along z, `pn.y` along the radius.
            normals.push(Vec3::new(ca * pn.y, sa * pn.y, pn.x).normalize_or(Vec3::Z).to_array());
            uvs.push([s as f32 / seg as f32, i as f32 / (n - 1).max(1) as f32]);
        }
    }
    let ring = seg + 1;
    for i in 0..n.saturating_sub(1) {
        for s in 0..seg {
            let a = i as u32 * ring + s;
            let b = a + ring;
            indices.extend_from_slice(&[a, a + 1, b, b, a + 1, b + 1]);
        }
    }
    // Flat caps on an open end.
    for (end, nz) in [(0usize, -1.0f32), (n - 1, 1.0)] {
        let (z, r) = profile[end];
        if r <= 1.0e-4 {
            continue;
        }
        let centre = positions.len() as u32;
        positions.push([0.0, 0.0, z]);
        normals.push([0.0, 0.0, nz]);
        uvs.push([0.5, 0.5]);
        let start = positions.len() as u32;
        for s in 0..=seg {
            let a = s as f32 / seg as f32 * std::f32::consts::TAU;
            positions.push([a.cos() * r, a.sin() * r, z]);
            normals.push([0.0, 0.0, nz]);
            uvs.push([0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]);
        }
        for s in 0..seg {
            if nz < 0.0 {
                indices.extend_from_slice(&[centre, start + s + 1, start + s]);
            } else {
                indices.extend_from_slice(&[centre, start + s, start + s + 1]);
            }
        }
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// An ogive (tangent-arc) nose from the tip at `z0` back to full radius `r` over `len`.
fn ogive(z0: f32, len: f32, r: f32, steps: usize) -> Vec<(f32, f32)> {
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            // Smooth tangent ogive: radius grows as sqrt-like then flattens.
            let rr = r * (1.0 - (1.0 - t).powi(2)).sqrt().min(1.0) * (0.15 + 0.85 * t.powf(0.35)).min(1.0);
            (z0 + len * t, rr.max(if i == 0 { 0.0 } else { r * 0.04 }))
        })
        .collect()
}

/// Profile of a high-explosive gun shell `len` m long (nose on `-Z`): pointed ogive,
/// bourrelet, body, copper driving band, boat-tail base.
pub fn gun_shell_profile(len: f32) -> Vec<(f32, f32)> {
    let r = len * 0.1;
    let z0 = -len * 0.5;
    let mut p = ogive(z0, len * 0.38, r, 10);
    let zb = z0 + len * 0.38;
    p.extend_from_slice(&[
        (zb + len * 0.40, r),
        (zb + len * 0.41, r * 1.09),
        (zb + len * 0.47, r * 1.09),
        (zb + len * 0.48, r),
        (z0 + len * 0.94, r * 0.9),
        (z0 + len, r * 0.78),
    ]);
    p
}

/// Facets around the heavy artillery shell (BUG-481, M84b): round at any zoom.
pub const ARTILLERY_SHELL_SEGMENTS: u32 = 64;
/// Length of the heavy artillery shell in calibres (a 25-pounder HE shell is 4.4).
const ARTILLERY_SHELL_CALIBRES: f32 = 4.4;

/// A finish of the heavy artillery shell, as `[r, g, b]` in sRGB.
type ShellFinish = [f32; 3];
const FINISH_BRASS: ShellFinish = [0.83, 0.66, 0.33];
const FINISH_OLIVE_STEEL: ShellFinish = [0.37, 0.39, 0.27];
const FINISH_COPPER: ShellFinish = [0.80, 0.52, 0.29];
const FINISH_BARE_STEEL: ShellFinish = [0.55, 0.55, 0.53];

/// The heavy artillery shell `len` m long, nose first on `-Z`: a brass nose fuze, the long
/// olive-steel ogive and body, a bare-steel bourrelet, the copper driving band and a
/// boat-tailed base. `(z, radius, finish)`; a repeated point is a hard edge between two
/// finishes.
fn artillery_shell_profile(len: f32) -> Vec<(f32, f32, ShellFinish)> {
    let r = len / ARTILLERY_SHELL_CALIBRES * 0.5;
    let z = |t: f32| (t - 0.5) * len;
    let mut p = Vec::new();
    // The fuze: a rounded tip and a short cone with a flat lip.
    for (t, k) in [(0.0, 0.0), (0.004, 0.07), (0.012, 0.115), (0.024, 0.15), (0.09, 0.30), (0.115, 0.34), (0.12, 0.34)] {
        p.push((z(t), r * k, FINISH_BRASS));
    }
    // The ogive: a circular arc from the fuze's lip to the bourrelet, tangent to the body.
    let (nose, shoulder, lip) = (0.12, 0.47, 0.36);
    for i in 0..=16 {
        let u = i as f32 / 16.0;
        let k = lip + (1.0 - lip) * (1.0 - (1.0 - u) * (1.0 - u));
        p.push((z(nose + (shoulder - nose) * u), r * k, FINISH_OLIVE_STEEL));
    }
    let mut band = |from: f32, to: f32, k: f32, finish: ShellFinish| {
        p.push((z(from), r * k, finish));
        p.push((z(to), r * k, finish));
    };
    band(0.47, 0.50, 1.02, FINISH_BARE_STEEL);
    band(0.50, 0.80, 0.985, FINISH_OLIVE_STEEL);
    band(0.80, 0.86, 1.06, FINISH_COPPER);
    band(0.86, 0.90, 0.985, FINISH_OLIVE_STEEL);
    p.push((z(0.90), r * 0.985, FINISH_BARE_STEEL));
    p.push((z(0.99), r * 0.86, FINISH_BARE_STEEL));
    p.push((z(1.0), r * 0.82, FINISH_BARE_STEEL));
    p
}

/// BUG-481 (M84b): the heavy artillery shell (25-pounder, 105 mm, off-map howitzers),
/// smooth, with its finishes in the vertex colours ([`artillery_shell_material`]).
pub fn artillery_shell_mesh(len: f32) -> Mesh {
    let profile = artillery_shell_profile(len);
    let outline: Vec<(f32, f32)> = profile.iter().map(|&(z, r, _)| (z, r)).collect();
    let mut mesh = lathe_mesh(&outline, ARTILLERY_SHELL_SEGMENTS);
    let linear = |c: ShellFinish| Color::srgb(c[0], c[1], c[2]).to_linear().to_f32_array();
    let ring = ARTILLERY_SHELL_SEGMENTS as usize + 1;
    let mut colors: Vec<[f32; 4]> =
        profile.iter().flat_map(|&(_, _, c)| std::iter::repeat_n(linear(c), ring)).collect();
    // What is left is the flat cap on the base.
    colors.resize(mesh.count_vertices(), linear(FINISH_BARE_STEEL));
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh
}

/// The heavy artillery shell's material: polished metal tinted by the mesh's own colours.
pub fn artillery_shell_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        metallic: 0.6,
        perceptual_roughness: 0.3,
        reflectance: 0.55,
        ..default()
    }
}

/// Profile of a finned mortar bomb `len` m long: teardrop body tapering to the tail boom.
pub fn mortar_shell_profile(len: f32) -> Vec<(f32, f32)> {
    let r = len * 0.17;
    let z0 = -len * 0.5;
    let mut p = ogive(z0, len * 0.3, r, 8);
    p.extend_from_slice(&[
        (z0 + len * 0.42, r),
        (z0 + len * 0.62, r * 0.55),
        (z0 + len * 0.66, r * 0.26),
        (z0 + len, r * 0.24),
    ]);
    p
}

/// Profile of an artillery rocket `len` m long: blunt warhead, long motor tube, nozzle.
pub fn rocket_profile(len: f32) -> Vec<(f32, f32)> {
    let r = len * 0.045;
    let z0 = -len * 0.5;
    let mut p = ogive(z0, len * 0.12, r * 1.35, 8);
    p.extend_from_slice(&[
        (z0 + len * 0.24, r * 1.35),
        (z0 + len * 0.27, r),
        (z0 + len * 0.95, r),
        (z0 + len, r * 0.82),
    ]);
    p
}

/// Facets around a lathe munition: smooth at RTS zoom.
pub const MUNITION_LATHE_SEGMENTS: u32 = 28;

/// A retail projectile `.rgm` as one drawn munition mesh: every submesh merged, centred
/// on its long (Z) axis, scaled to `target_len` m and turned nose to `-Z` (the way a
/// projectile root `look_to`s its flight). The nose is the narrower end. `None` for a
/// model with no geometry.
pub fn munition_mesh_from_rgm(model: &poz2_art::RgmModel, target_len: f32) -> Option<Mesh> {
    let mut pos: Vec<Vec3> = Vec::new();
    let mut nrm: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    for sub in &model.submeshes {
        if sub.indices.len() < 3 || sub.positions.is_empty() {
            continue;
        }
        let base = pos.len() as u32;
        let pivot = Vec3::from_array(sub.pivot);
        for (i, p) in sub.positions.iter().enumerate() {
            pos.push(Vec3::from_array(*p) + pivot);
            nrm.push(sub.normals.get(i).map_or(Vec3::Y, |n| Vec3::from_array(*n)));
            uvs.push(sub.uvs.get(i).copied().unwrap_or_default());
        }
        idx.extend(sub.indices.iter().filter(|&&i| (i as usize) < sub.positions.len()).map(|i| i + base));
    }
    if idx.len() < 3 {
        return None;
    }
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in &pos {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let len = hi.z - lo.z;
    if len < 1.0e-3 {
        return None;
    }
    let centre = (lo + hi) * 0.5;
    let end_radius = |front: bool| {
        pos.iter()
            .filter(|p| if front { p.z >= hi.z - len * 0.08 } else { p.z <= lo.z + len * 0.08 })
            .map(|p| Vec2::new(p.x - centre.x, p.y - centre.y).length())
            .fold(0.0f32, f32::max)
    };
    // Retail noses sit on +Z; flip (180 deg about Y) whenever the +Z end is the narrow one.
    let flip = end_radius(true) <= end_radius(false);
    let k = target_len / len;
    let turn = |v: Vec3| if flip { Vec3::new(-v.x, v.y, -v.z) } else { v };
    let positions: Vec<[f32; 3]> = pos.iter().map(|p| (turn(*p - centre) * k).to_array()).collect();
    let normals: Vec<[f32; 3]> = nrm.iter().map(|n| turn(*n).normalize_or(Vec3::Y).to_array()).collect();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(idx));
    Some(mesh)
}

/// The four drawn munition bodies: retail gun shell and mortar bomb where the install has
/// them, smooth lathe rounds otherwise. `retail` counts the retail ones (for the log).
pub struct MunitionMeshes {
    pub gun_shell: Mesh,
    pub heavy_shell: Mesh,
    pub mortar_shell: Mesh,
    pub rocket: Mesh,
    pub retail: usize,
}

/// BUG-266: build [`MunitionMeshes`] from the mounted install (or lathes without one).
pub fn build_munition_meshes(vfs: Option<&Vfs>) -> MunitionMeshes {
    let mut retail = 0;
    let mut pick = |path: &str, len: f32, lathe: fn(f32) -> Vec<(f32, f32)>| {
        let from_retail = vfs
            .and_then(|v| v.read(path).ok())
            .and_then(|b| poz2_art::RgmModel::parse(&b).ok())
            .and_then(|m| munition_mesh_from_rgm(&m, len));
        match from_retail {
            Some(m) => {
                retail += 1;
                m
            }
            None => lathe_mesh(&lathe(len), MUNITION_LATHE_SEGMENTS),
        }
    };
    let gun_shell = pick(RETAIL_GUN_SHELL_RGM, DRAWN_GUN_SHELL_LEN_M, gun_shell_profile);
    let mortar_shell = pick(RETAIL_MORTAR_SHELL_RGM, DRAWN_MORTAR_SHELL_LEN_M, mortar_shell_profile);
    // BUG-481 (M84b): retail's 135-vertex heavy shell read as a low-poly lump in flight.
    let heavy_shell = artillery_shell_mesh(DRAWN_HEAVY_SHELL_LEN_M);
    // The Katyusha / Panzerwerfer body stays a clean lathe rocket: retail rockets are
    // 76-310 vertex placeholders under their exhaust sprites.
    let rocket = lathe_mesh(&rocket_profile(DRAWN_ROCKET_LEN_M), MUNITION_LATHE_SEGMENTS);
    MunitionMeshes { gun_shell, heavy_shell, mortar_shell, rocket, retail }
}

/// Bright machined steel for a flying munition: it catches the light against the ground.
pub fn munition_steel_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(0.42, 0.42, 0.38),
        metallic: 0.88,
        perceptual_roughness: 0.32,
        reflectance: 0.55,
        ..default()
    }
}

/// Where a lathe rocket's exhaust flame sits (local, behind the tail on `+Z`).
pub fn rocket_tail_local() -> Vec3 {
    Vec3::Z * (DRAWN_ROCKET_LEN_M * 0.5 + 0.12)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retail_vfs() -> Option<Vfs> {
        let dir = std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        dir.exists().then(|| Vfs::mount(dir, "english").ok()).flatten()
    }

    // ------------------------------------------------------------------ BUG-252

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
            assert!(Font::try_from_bytes(bytes.clone()).is_ok());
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

    // ------------------------------------------------------------------ BUG-255

    #[test]
    fn bug255_tooltip_clears_every_tier_tab_and_the_card() {
        let bottom = command_tooltip_bottom_px();
        let tip = CornerRect { right: 12.0, bottom, w: 410.0, h: 240.0 };
        for n in [5usize, 6] {
            for (i, tab) in tier_tab_rects(n).iter().enumerate() {
                assert!(!tip.overlaps(tab), "tooltip covers tab {i} of {n}: {tip:?} vs {tab:?}");
            }
        }
        let card = CornerRect { right: 0.0, bottom: 0.0, w: crate::gui::FIXED_CARD_W, h: crate::gui::FIXED_CARD_H };
        assert!(!tip.overlaps(&card), "tooltip covers the command grid");
        // The old fixed anchor did cover the tabs (the bug).
        let old = CornerRect { right: 12.0, bottom: 194.0, w: 410.0, h: 240.0 };
        assert!(tier_tab_rects(6).iter().any(|t| old.overlaps(t)));
        // The tabs themselves sit side by side without gaps or overlap.
        let tabs = tier_tab_rects(6);
        for w in tabs.windows(2) {
            assert!(!w[0].overlaps(&w[1]));
        }
    }

    // ------------------------------------------------------------------ BUG-257

    fn drop_at(plane: f32, fall: f32) -> poz2_sim::ParadropWeapon {
        poz2_sim::ParadropWeapon {
            id: 1,
            owner: 0,
            faction: Faction::UsForces,
            role: poz2_sim::SquadRole::MachineGun,
            retail_squad: String::new(),
            x: 0.0,
            z: 0.0,
            plane_progress: plane,
            fall_remaining: fall,
            fall_total: poz2_sim::PARADROP_FALL_SECS,
            plane_yaw: 0.0,
            display_name: String::new(),
            weapon: None,
        }
    }

    #[test]
    fn bug257_paradrop_descends_smoothly_between_ticks() {
        let dt = poz2_sim::SIM_DT;
        let release = poz2_sim::PARADROP_RELEASE_PROGRESS + 0.01;
        // Two consecutive sim ticks, drawn at 8 frames each.
        let mut heights = Vec::new();
        for tick in 0..3 {
            let pw = drop_at(release, poz2_sim::PARADROP_FALL_SECS - 1.0 - dt * tick as f32);
            for f in 0..8 {
                let (_, fall) = paradrop_render_progress(&pw, f as f32 / 8.0);
                heights.push(paradrop_fall_fraction(&pw, fall));
            }
        }
        let steps: Vec<f32> = heights.windows(2).map(|w| w[0] - w[1]).collect();
        let expect = dt / 8.0 / poz2_sim::PARADROP_FALL_SECS;
        for s in &steps {
            assert!((s - expect).abs() < 1e-4, "uniform frame steps, got {s} vs {expect}");
        }
        // The last tick before landing reaches the ground, never below it.
        let pw = drop_at(release, dt * 0.5);
        let (_, fall) = paradrop_render_progress(&pw, 1.0);
        assert!(fall > 0.0 && fall <= 1.0e-3, "lands flush without crossing the sim: {fall}");
        let landed = drop_at(1.0, 0.0);
        assert_eq!(paradrop_render_progress(&landed, 0.7), (1.0, 0.0));
        // Still in the plane: no fall yet, plane glides.
        let pw = drop_at(0.1, poz2_sim::PARADROP_FALL_SECS);
        let (p0, f0) = paradrop_render_progress(&pw, 0.0);
        let (p1, f1) = paradrop_render_progress(&pw, 0.5);
        assert!(p1 > p0 && f0 == f1);
    }

    #[test]
    fn bug257_at_round_is_slower_brighter_and_still_brief() {
        for d in [15.0f32, 40.0, 70.0] {
            let f = at_round_flight_secs(d);
            assert!(f > d / 340.0, "slower than the old 340 m/s streak at {d} m");
            assert!(f <= AT_ROUND_MAX_FLIGHT_S);
        }
        assert!(AT_ROUND_SLUG_SCALE.x * 0.07 > 0.15, "a slug thick enough to track");
    }

    // ------------------------------------------------------------------ BUG-258

    #[test]
    fn bug258_every_weapon_upgrade_maps_to_a_retail_silhouette() {
        use SquadUpgrade as U;
        let weapons = [
            U::MineSweeper, U::Flamethrower, U::Ptrs, U::Dp28, U::Mg42Lmg, U::Panzerschreck, U::Bar,
            U::Bazooka, U::Stg44, U::Bren, U::Piat,
        ];
        for f in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
            for u in weapons {
                let icon = upgrade_weapon_silhouette(f, u).expect("weapon silhouette");
                assert!(RETAIL_WEAPON_SILHOUETTES.contains(&icon), "{icon}");
            }
            for u in [U::SevenMan, U::QuadFifty, U::AmbushCamo] {
                assert!(upgrade_weapon_silhouette(f, u).is_none());
            }
        }
        assert_eq!(upgrade_weapon_silhouette(Faction::Wehrmacht, U::Mg42Lmg), Some("Icons_weapons_weapon_mg42"));
        for (name, icon) in [
            ("grenadier_mg42lmg_mp", "Icons_weapons_weapon_mg42"),
            ("guard_troop_dp-28_light_machine_gun_mp", "Icons_weapons_weapon_dp_28_lmg"),
            ("tommy_bren_light_machine_gun_mp", "Icons_weapons_weapon_bren"),
            ("riflemen_bar_30_06_light_machine_gun_mp", "Icons_weapons_weapon_m1918a2_browning"),
            ("volksgrenadier_mp44_smg_mp", "Icons_weapons_mp44_volk"),
            ("fallschirmjager_fg42_mp", "Icons_weapons_fg_42_lmg"),
            ("m1_thompson_sub_machine_gun_mp", "Icons_weapons_m1_thompson_sub_machine_gun"),
            ("panzerschreck_obersoldaten", "Icons_weapons_weapon_panzerschreck"),
            ("ppsh41_shock", "Icons_weapons_ppsh_41"),
        ] {
            assert_eq!(weapon_name_silhouette(name), Some(icon), "{name}");
        }
        assert!(weapon_name_silhouette("kar98k_rifle").is_none());
        assert_eq!(silhouette_short_tag("Icons_weapons_weapon_mg42"), "MG42");
        assert_eq!(silhouette_short_tag("Icons_weapons_m2_flamethrower"), "FLAME");
        assert_eq!(silhouette_short_tag("Icons_weapons_weapon_bren"), "BREN");
    }

    /// BUG-258 live: all 50 retail `Icons_weapons_*` silhouettes are in `coh2ui.gfx`,
    /// 48 x 16 each, and decode to a white weapon in a black outline.
    #[test]
    fn bug258_live_retail_weapon_silhouettes_are_in_coh2ui_gfx() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let atlas = poz2_art::GfxIconAtlas::parse_from_vfs(&vfs).expect("coh2ui.gfx");
        let mut live: Vec<&str> = atlas.symbol_names().into_iter().filter(|s| s.starts_with("Icons_weapons_")).collect();
        live.sort_unstable();
        live.dedup();
        let mut want = RETAIL_WEAPON_SILHOUETTES.to_vec();
        want.sort_unstable();
        assert_eq!(live, want, "the full retail weapon silhouette set");
        for name in RETAIL_WEAPON_SILHOUETTES {
            assert_eq!(atlas.sub_image_size(name), Some((48, 16)), "{name}");
        }
        let icons = atlas.load_icons(&vfs, &RETAIL_WEAPON_SILHOUETTES);
        assert_eq!(icons.len(), RETAIL_WEAPON_SILHOUETTES.len());
        let mg = &icons["Icons_weapons_weapon_mg42"];
        let lit: Vec<&[u8; 4]> = mg.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).collect();
        assert!(lit.len() > 40, "a real silhouette, {} opaque px", lit.len());
        // Retail draws each weapon white inside a 1 px black outline: every opaque pixel
        // is neutral, the fill white, the rest the outline.
        let neutral = lit.iter().filter(|p| (p[0] as i32 - p[2] as i32).abs() < 30).count();
        let white = lit.iter().filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200).count();
        let black = lit.iter().filter(|p| p[0] < 40 && p[1] < 40 && p[2] < 40).count();
        assert_eq!(neutral, lit.len(), "no tint");
        assert!(white * 4 >= lit.len(), "white fill: {white}/{}", lit.len());
        assert_eq!(white + black, lit.len(), "white fill and black outline only");
    }

    // ------------------------------------------------------------------ BUG-260

    #[test]
    fn bug260_carriage_cone_stays_put_while_only_the_barrel_tracks() {
        let half = 30f32.to_radians();
        let pose = at_gun_visual_pose(0.4, 0.3, false, half, None);
        assert_eq!(at_gun_cone_yaw(&pose), 0.4, "cone on the carriage");
        assert!((pose.barrel_rel_yaw - 0.3).abs() < 1e-6);
        assert_eq!(pose.trail_lift, 0.0);
        // A wild barrel bearing is held to the cone edge.
        let pose = at_gun_visual_pose(0.0, 1.4, false, half, None);
        assert!((pose.barrel_rel_yaw - half).abs() < 1e-6);
        // Lane A's motion state drives both yaws once wired.
        let hint = AtGunMotionHint::yaws(1.0, 1.2);
        let pose = at_gun_visual_pose(0.0, 0.0, false, half, Some(hint));
        assert_eq!(at_gun_cone_yaw(&pose), 1.0);
        assert!((pose.barrel_rel_yaw - 0.2).abs() < 1e-5);
        // Pushed: trails up 12-16 deg, barrel centred.
        let pushed = at_gun_visual_pose(0.0, 0.3, true, half, None);
        assert!((12f32.to_radians()..=16f32.to_radians()).contains(&pushed.trail_lift));
        assert_eq!(pushed.barrel_rel_yaw, 0.0);
        let trail_end = trail_lift_rotation(pushed.trail_lift) * Vec3::new(0.0, 0.0, -3.0);
        assert!(trail_end.y > 0.6, "trail ends lift {:.2} m", trail_end.y);
        let muzzle = trail_lift_rotation(pushed.trail_lift) * Vec3::new(0.0, 0.0, 3.0);
        assert!(muzzle.y < 0.0, "muzzle dips");
        // Pushers stand behind the gun, either side of the trail.
        let g = Vec2::new(10.0, 5.0);
        let a = at_gun_pusher_spot(g, 0.0, 0).unwrap();
        let b = at_gun_pusher_spot(g, 0.0, 1).unwrap();
        assert!(a.y < g.y - 2.5 && b.y < g.y - 2.5);
        assert!((a.x - b.x).abs() > 0.6);
        assert!(at_gun_pusher_spot(g, 0.0, 2).is_none());
    }

    /// BUG-260 live: every retail towed AT gun rig splits into a carriage and a traversing
    /// gun (barrel, cradle, shield) pivoting over the axle.
    #[test]
    fn bug260_live_retail_at_guns_split_barrel_from_carriage() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for path in [
            "data/art/armies/soviet/weapons/artillery_76mm_zis3/artillery_76mm_zis3.rgm",
            "data/art/armies/german/weapons/antitank_75mm_pak40/antitank_75mm_pak40.rgm",
            "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgm",
            "data/art/armies/soviet/weapons/antitank_45mm_m1942/antitank_45mm_m1942.rgm",
        ] {
            let bytes = vfs.read(path).expect(path);
            let mut model = crate::units::parse_vehicle_rgm(&bytes, |_| false, &[]).expect(path);
            let before: usize = model.submeshes.iter().map(|s| s.indices.len()).sum();
            let pivot = split_towed_gun_traverse(&mut model).unwrap_or_else(|| panic!("{path}: no traverse"));
            let after: usize = model.submeshes.iter().map(|s| s.indices.len()).sum();
            assert_eq!(before, after, "{path}: every triangle kept");
            let gun: Vec<_> = model.submeshes.iter().filter(|s| s.name.starts_with(AT_GUN_TRAVERSE_PART_PREFIX)).collect();
            let gun_tris: usize = gun.iter().map(|s| s.indices.len() / 3).sum();
            assert!(gun_tris * 5 > after / 3, "{path}: the barrel and shield are a real share ({gun_tris})");
            assert!(gun_tris * 10 < after / 3 * 9, "{path}: the carriage stays ({gun_tris} of {})", after / 3);
            // The traverse axis stands on the gun's centre line over the axle.
            assert!(pivot.x.abs() < 0.3, "{path}: pivot x {pivot}");
            assert!(pivot.z.abs() < 1.2, "{path}: pivot z {pivot}");
            // The traversing part reaches forward (the barrel), the carriage back (trails).
            let max_z = gun.iter().flat_map(|s| s.positions.iter()).map(|p| p[2]).fold(f32::MIN, f32::max);
            let carriage_min_z = model
                .submeshes
                .iter()
                .filter(|s| !s.name.starts_with(AT_GUN_TRAVERSE_PART_PREFIX))
                .flat_map(|s| s.positions.iter())
                .map(|p| p[2])
                .fold(f32::MAX, f32::min);
            assert!(max_z > 1.5, "{path}: barrel forward {max_z}");
            assert!(carriage_min_z < -1.5, "{path}: trails behind {carriage_min_z}");
        }
    }

    // ------------------------------------------------------------------ BUG-264

    #[test]
    fn bug264_beacons_camouflage_until_revealed() {
        let mut b = poz2_sim::RadioBeacon {
            id: 1,
            owner: 0,
            team: 0,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
            hp: 100.0,
            max_hp: 100.0,
            built_progress: 1.0,
            revealed: false,
            planted_by: 1,
            planted_tick: 0,
        };
        assert!(beacon_draws_camouflaged(&b, Some(0)));
        assert!(beacon_draws_camouflaged(&b, None));
        b.revealed = true;
        assert!(!beacon_draws_camouflaged(&b, Some(0)), "crisp once an enemy is near");
        assert!(!beacon_draws_camouflaged(&b, Some(1)));
        assert!((0.38..=0.45).contains(&RETAIL_CAMO_ALPHA));
        assert!((0.38..=0.45).contains(&crate::units::STEALTH_ALPHA), "snipers and Pathfinders match");
    }

    // ------------------------------------------------------------------ BUG-266

    #[test]
    fn bug266_without_an_install_every_munition_is_a_smooth_lathe_round() {
        let built = build_munition_meshes(None);
        assert_eq!(built.retail, 0);
        for m in [&built.gun_shell, &built.heavy_shell, &built.mortar_shell, &built.rocket] {
            assert!(m.indices().unwrap().len() / 3 >= 300);
        }
        assert!(rocket_tail_local().z > DRAWN_ROCKET_LEN_M * 0.5);
    }

    #[test]
    fn bug266_lathe_munitions_are_smooth_tapered_rounds() {
        for (profile, len) in [
            (gun_shell_profile(DRAWN_GUN_SHELL_LEN_M), DRAWN_GUN_SHELL_LEN_M),
            (mortar_shell_profile(DRAWN_MORTAR_SHELL_LEN_M), DRAWN_MORTAR_SHELL_LEN_M),
            (rocket_profile(DRAWN_ROCKET_LEN_M), DRAWN_ROCKET_LEN_M),
        ] {
            // Nose (radius ~0) on -Z, full length, monotone along Z.
            assert!(profile[0].1 < 1e-3 && profile[0].0 < 0.0);
            let span = profile.last().unwrap().0 - profile[0].0;
            assert!((span - len).abs() < 1e-3, "{span} vs {len}");
            assert!(profile.windows(2).all(|w| w[1].0 >= w[0].0));
            // A real taper: the nose third is narrower than the body.
            let rmax = profile.iter().map(|p| p.1).fold(0.0, f32::max);
            assert!(profile[2].1 < rmax * 0.9);
            let mesh = lathe_mesh(&profile, MUNITION_LATHE_SEGMENTS);
            let tris = mesh.indices().unwrap().len() / 3;
            assert!(tris >= 300, "smooth, not a 20-vertex pyramid: {tris} tris");
            let pos = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().len();
            assert!(pos > 100);
            let nrm = mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap().len();
            assert_eq!(pos, nrm);
        }
    }

    /// BUG-481: the heavy artillery shell is a round, high-poly 25-pounder: 4.4 calibres
    /// long, brass fuze on the nose, olive steel body, copper driving band as its widest
    /// part, every vertex coloured and every normal pointing outward.
    #[test]
    fn bug481_heavy_shell_is_a_smooth_brass_and_olive_round() {
        use bevy::render::mesh::VertexAttributeValues as V;
        let len = DRAWN_HEAVY_SHELL_LEN_M;
        let mesh = build_munition_meshes(None).heavy_shell;
        let tris = mesh.indices().unwrap().len() / 3;
        assert!((3_000..=6_000).contains(&tris), "{tris} triangles");
        let (Some(V::Float32x3(pos)), Some(V::Float32x3(nrm)), Some(V::Float32x4(col))) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.attribute(Mesh::ATTRIBUTE_COLOR),
        ) else {
            panic!("positions, normals and colours");
        };
        assert!(pos.len() == nrm.len() && pos.len() == col.len());
        let radius = |v: &[f32; 3]| v[0].hypot(v[1]);
        let widest = pos.iter().map(radius).fold(0.0, f32::max);
        let calibres = len / (2.0 * widest);
        assert!((3.9..=4.6).contains(&calibres), "{calibres} calibres long");
        let near = |c: &[f32; 4], f: ShellFinish| {
            let want = Color::srgb(f[0], f[1], f[2]).to_linear().to_f32_array();
            c.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4)
        };
        for ((p, n), c) in pos.iter().zip(nrm).zip(col) {
            assert!((Vec3::from_array(*n).length() - 1.0).abs() < 1e-3);
            let out = n[0] * p[0] + n[1] * p[1];
            assert!(out >= -1e-5, "normal {n:?} at {p:?} points outward");
            if p[2] < -len * 0.45 {
                assert!(near(c, FINISH_BRASS), "brass nose");
            }
            if radius(p) > widest * 0.99 {
                assert!(near(c, FINISH_COPPER), "the driving band is the widest part");
            }
        }
        assert!(col.iter().filter(|c| near(c, FINISH_OLIVE_STEEL)).count() * 2 > col.len(), "olive steel body");
        let mat = artillery_shell_material();
        assert!(mat.metallic > 0.5 && mat.perceptual_roughness < 0.4 && mat.base_color == Color::WHITE);
    }

    /// BUG-266 live: the retail on-map shell models are 20-vertex pyramids (why the M8's
    /// round looked like an octahedron); the howitzer, heavy, mortar and rocket meshes the
    /// render uses instead are real rounds.
    #[test]
    fn bug266_live_retail_munition_meshes() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let verts = |p: &str| -> usize {
            poz2_art::RgmModel::parse(&vfs.read(p).expect(p)).expect(p).submeshes.iter().map(|s| s.positions.len()).sum()
        };
        assert!(verts("data/art/armies/common/projectiles/shell_artillery_onmap/shell_artillery_onmap.rgm") <= 24);
        for (p, min) in [(RETAIL_GUN_SHELL_RGM, 100), (RETAIL_HEAVY_SHELL_RGM, 120), (RETAIL_MORTAR_SHELL_RGM, 120), (RETAIL_ROCKET_RGM, 70)] {
            assert!(verts(p) >= min, "{p}");
        }
        // Built for the game: gun shell and mortar bomb retail, the heavy shell our own
        // (BUG-481), each its drawn length, nose on -Z.
        let built = build_munition_meshes(Some(&vfs));
        assert_eq!(built.retail, 2);
        for (mesh, len) in [
            (&built.gun_shell, DRAWN_GUN_SHELL_LEN_M),
            (&built.heavy_shell, DRAWN_HEAVY_SHELL_LEN_M),
            (&built.mortar_shell, DRAWN_MORTAR_SHELL_LEN_M),
        ] {
            let Some(bevy::render::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
                panic!("positions");
            };
            let (zmin, zmax) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v[2]), b.max(v[2])));
            assert!(((zmax - zmin) - len).abs() < 1e-3, "length {} vs {len}", zmax - zmin);
            let r_at = |front: bool| {
                p.iter()
                    .filter(|v| if front { v[2] <= zmin + len * 0.08 } else { v[2] >= zmax - len * 0.08 })
                    .map(|v| (v[0] * v[0] + v[1] * v[1]).sqrt())
                    .fold(0.0f32, f32::max)
            };
            assert!(r_at(true) < r_at(false), "nose (narrow end) on -Z");
        }
    }

    /// M79: a stock USF Captain's fixed Thompson never shows an overhead weapon silhouette,
    /// while a purchased BAR upgrade or picked-up weapon does.
    #[test]
    fn m79_stock_captain_hides_fixed_thompson_silhouette() {
        let mut world = crate::m20_replay_tests::flat_world(79);
        let id = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
        let mut sq = world.squads[&id].clone();
        sq.slot_weapons.clear();
        let mut thompson = sq.weapon.clone();
        thompson.name = "M1A1 Thompson SMG".into();
        sq.slot_weapons.push(poz2_sim::SlotWeapon {
            upgrade: None,
            commander_upgrade: None,
            weapon: thompson,
            carriers: 1,
            cooldown_secs: 0.0,
            mag_remaining: 30,
            fixed: true,
            item_slots: 0,
        });
        assert!(
            squad_weapon_silhouettes(&sq, Faction::UsForces).is_empty(),
            "stock fixed Thompson must not show a silhouette"
        );
        // Adding a BAR upgrade shows the BAR silhouette only.
        let mut bar = sq.weapon.clone();
        bar.name = "M1918A2 BAR".into();
        sq.slot_weapons.push(poz2_sim::SlotWeapon {
            upgrade: Some(SquadUpgrade::Bar),
            commander_upgrade: None,
            weapon: bar,
            carriers: 1,
            cooldown_secs: 0.0,
            mag_remaining: 20,
            fixed: false,
            item_slots: 1,
        });
        assert_eq!(
            squad_weapon_silhouettes(&sq, Faction::UsForces),
            vec!["Icons_weapons_weapon_m1918a2_browning"]
        );
    }

    /// M79: dyed retail capture flags stamp the holding army's emblem and woven grain
    /// instead of a flat solid team-color rectangle.
    #[test]
    fn m79_dyed_capture_flag_stamps_emblem_and_weave() {
        let flat = vec![200u8; 64 * 32 * 4];
        let purple = [130, 50, 170];
        let whole = crate::m71_points::ClothUv::whole(1.5);
        let plain = crate::m71_points::cloth_banner_rgba(&flat, 64, 32, &whole, purple, crate::FlagEmblem::None);
        let iron = crate::m71_points::cloth_banner_rgba(&flat, 64, 32, &whole, purple, crate::FlagEmblem::IronCross);
        assert_ne!(plain, iron, "emblem must stamp onto dyed flag cloth");
        let unique_lumas: std::collections::HashSet<u8> = plain.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        assert!(unique_lumas.len() > 4, "woven grain + folds must vary across the cloth");
    }
}
