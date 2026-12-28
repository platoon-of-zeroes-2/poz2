//! The retail 9-slice chrome and typography of every menu and HUD panel.
//!
//! Until M70 most panels were a flat `BackgroundColor` with a 1-2 px `BorderColor`. Here the
//! player's own `UIHigh.sga` supplies the plates instead (riveted dialog steel, beveled
//! buttons, seat cards, paper strips), cut into nine slices so corners and bevels keep
//! their pixels at any panel size.
//!
//! * [`Plate`] names a piece of chrome; [`Plate::spec`] says which retail sprite it is, how
//!   much baked drop shadow to trim and where the slices run.
//! * [`forged`] draws the buttons, wells, sheets and dossier cards in code, sharp at 4K.
//! * [`ChromeBank`] holds the plates. Without an install every plate is drawn
//!   procedurally in the same dark gunmetal.
//! * [`adopt_flat_boxes`] turns each bordered box the UI spawns into chrome, and
//!   [`paint_chrome`] picks its plate and state. Gameplay code keeps writing
//!   `BackgroundColor` / `BorderColor` as *meaning* (selected, locked, team colour); this
//!   module reads those colours, hides them and draws the matching plate.
//! * [`TextShadowPlugin`] gives light text the soft drop shadow retail bakes into its type.
//!
//! No retail pixel is stored in git: everything is decoded at run time.

use std::collections::HashMap;

use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::UiSystem;
use bevy::ui::widget::NodeImageMode;
use poz2_art::{GfxIconAtlas, RgbaIcon};
use poz2_vfs::Vfs;

pub(crate) mod forged;

// =======================================================================================
// Plates
// =======================================================================================

/// One piece of UI chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Plate {
    /// Full-size modal window (Options, map picker, after-action report).
    Window,
    /// Small dialog window (the Esc pause menu).
    Dialog,
    /// A large steel panel: lobby roster columns, the match sidebar, HUD deck sections.
    Panel,
    /// A slim weathered card: rows, chips, info boxes.
    Card,
    /// A recessed dark well: text fields, icon wells, list bodies.
    Well,
    /// Hover tooltips.
    Tooltip,
    /// The weathered lobby seat card, tinted per side.
    Seat,
    /// Near-white dossier paper.
    Paper,
    /// A torn paper title strip.
    PaperStrip,
    /// Greyscale beveled steel meant to be tinted: team headers, badges.
    Banner,
    /// The victory-point ticker frame, used for the HUD's thin bars.
    Ticker,
    /// Hollow wooden-steel map frame with a transparent middle.
    MapFrame,
    /// Hollow bright bezel around an icon.
    Bezel,
    /// Square command-card key.
    Tile,
    // Drawn in code at 4K resolution, see [`forged`].
    /// Dark brushed gunmetal: the plain button.
    SteelMatte,
    /// Gunmetal with a brass stripe down its left side: the second choice of a menu.
    SteelStripe,
    /// Brushed antique brass: the one button to press.
    SteelBrass,
    /// Brass-tinted steel in a two-pixel gold frame: what is chosen.
    SteelLit,
    /// The dark sheet a group of controls lies on.
    SteelPanel,
    /// The same sheet in the game's riveted steel frame: the large areas of a screen.
    RivetedFrame,
    /// The card of a commander or bulletin, by side, plain and equipped.
    Dossier,
    DossierOn,
    DossierAllies,
    DossierAlliesOn,
    DossierAxis,
    DossierAxisOn,
}

/// How a plate's pixels are changed after decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recolor {
    None,
    /// Luminance stretched to a bright neutral steel, so a tint shows its true colour.
    Steel,
}

/// Where a plate comes from and how it is sliced. All values are source pixels.
#[derive(Debug, Clone, Copy)]
pub struct PlateSpec {
    /// `SymbolClass` name in `coh2ui.gfx`.
    pub symbol: &'static str,
    /// Baked shadow or empty margin trimmed from `[left, top, right, bottom]`.
    pub trim: [u32; 4],
    /// Slice borders `[left, top, right, bottom]` after trimming.
    pub inset: [u32; 4],
    pub recolor: Recolor,
}

impl Plate {
    /// The plates cut from the install's sprites.
    pub const ALL: [Plate; 13] = [
        Plate::Window,
        Plate::Dialog,
        Plate::Panel,
        Plate::Card,
        Plate::Tooltip,
        Plate::Seat,
        Plate::Paper,
        Plate::PaperStrip,
        Plate::Banner,
        Plate::Ticker,
        Plate::MapFrame,
        Plate::Bezel,
        Plate::Tile,
    ];

    /// The plates drawn in code, install or not. The retail well is a two-pixel weave: over a
    /// card it became a black and grey checkerboard.
    pub const FORGED: [Plate; 13] = [
        Plate::Well,
        Plate::SteelMatte,
        Plate::SteelStripe,
        Plate::SteelBrass,
        Plate::SteelLit,
        Plate::SteelPanel,
        Plate::RivetedFrame,
        Plate::Dossier,
        Plate::DossierOn,
        Plate::DossierAllies,
        Plate::DossierAlliesOn,
        Plate::DossierAxis,
        Plate::DossierAxisOn,
    ];

    /// The retail sprite and slice lines of this plate. The numbers were measured on the
    /// decoded sprites' edge profiles (patch 4.0.24336.0): `trim` ends where the baked
    /// shadow does, `inset` lies just inside the frame's inner lip.
    pub const fn spec(self) -> PlateSpec {
        const fn spec(symbol: &'static str, trim: [u32; 4], inset: [u32; 4]) -> PlateSpec {
            PlateSpec { symbol, trim, inset, recolor: Recolor::None }
        }
        match self {
            Plate::Window => spec("Dialogs_Structure_Options_904x868", [13, 0, 11, 8], [40, 40, 40, 40]),
            Plate::Dialog => spec("Dialogs_Structure_320x380", [12, 0, 12, 26], [32, 32, 32, 32]),
            Plate::Panel => spec("Multiplayer_Frame_Options", [4, 2, 4, 4], [24, 24, 24, 24]),
            Plate::Card => spec("GameList_PlayerSlotLocalGreyMini", [4, 2, 4, 3], [10, 10, 10, 10]),
            Plate::Tooltip => spec("Tooltips_Tooltip_Title_560x44", [1, 1, 1, 2], [5, 5, 5, 5]),
            Plate::Seat => spec("COH2FrameStyles_Prestige_Player_Level0", [28, 29, 28, 35], [10, 8, 10, 8]),
            Plate::Paper => spec("Dialogs_Paper_1", [6, 3, 6, 0], [12, 12, 12, 8]),
            Plate::PaperStrip => spec("Multiplayer_Title_1", [8, 4, 8, 10], [10, 6, 10, 6]),
            Plate::Banner => PlateSpec {
                symbol: "COH2ButtonStyles_Button_Horizontal_Neutral_190x32",
                trim: [0, 0, 0, 0],
                inset: [4, 4, 4, 4],
                recolor: Recolor::Steel,
            },
            Plate::Ticker => spec("COH2HUDStyles_VP_Frame_290x36", [10, 0, 11, 15], [6, 6, 6, 6]),
            Plate::MapFrame => spec("LoadingScreen_MapFrame", [7, 13, 8, 13], [16, 14, 16, 14]),
            Plate::Bezel => spec("COH2FrameStyles_ItemFrame", [4, 4, 4, 5], [6, 6, 6, 7]),
            Plate::Tile => spec("COH2HUDStyles_Button_Frame_84x84", [4, 2, 4, 6], [9, 9, 9, 9]),
            // No sprite of the game's: drawn by [`forged`].
            _ => spec("", [0, 0, 0, 0], PROCEDURAL_INSET),
        }
    }

    pub(crate) const fn is_dossier(self) -> bool {
        matches!(
            self,
            Plate::Dossier
                | Plate::DossierOn
                | Plate::DossierAllies
                | Plate::DossierAlliesOn
                | Plate::DossierAxis
                | Plate::DossierAxisOn
        )
    }

    /// Whether the middle is see-through (the plate frames something drawn under it).
    pub const fn is_hollow(self) -> bool {
        matches!(self, Plate::MapFrame | Plate::Bezel)
    }
}

/// Middle pixels kept by a plate's compact copy.
const COMPACT_MIDDLE: u32 = 12;

/// A decoded plate: the sprite itself, and a copy whose stretchable middle is collapsed to
/// [`COMPACT_MIDDLE`] pixels. Bevy shrinks the corners of any node smaller than its slice
/// texture, so boxes smaller than the sprite draw the compact copy and keep 1:1 bevels.
#[derive(Debug, Clone)]
pub struct PlateArt {
    pub full: RgbaIcon,
    pub compact: RgbaIcon,
    pub inset: [u32; 4],
    /// `true` when the pixels come from the install (the live-install test checks it).
    #[cfg_attr(not(test), allow(dead_code))]
    pub retail: bool,
}

/// Every [`Plate`]: from the install where it has the sprite, else procedural.
pub fn load_plates(vfs: Option<&Vfs>) -> HashMap<Plate, PlateArt> {
    let names: Vec<&str> = Plate::ALL.iter().map(|p| p.spec().symbol).collect();
    let mut icons = vfs
        .and_then(|v| GfxIconAtlas::parse_from_vfs(v).map(|atlas| atlas.load_icons(v, &names)))
        .unwrap_or_default();
    // Two plates may share one sprite, so sprites are cloned out of the map.
    let art = Plate::ALL
        .iter()
        .map(|&plate| {
            let spec = plate.spec();
            let retail = icons.get(spec.symbol).and_then(|icon| trim_icon(icon, spec.trim)).map(|mut icon| {
                recolor_icon(&mut icon, spec.recolor);
                icon
            });
            let retail = retail.filter(|i| insets_fit(spec.inset, i.width, i.height));
            let is_retail = retail.is_some();
            let (full, inset) = match retail {
                Some(icon) => (icon, spec.inset),
                None => (procedural_plate(plate), PROCEDURAL_INSET),
            };
            let compact = collapse_middle(&full, inset);
            (plate, PlateArt { full, compact, inset, retail: is_retail })
        })
        .collect();
    icons.clear();
    art
}

/// `left + right < width` and `top + bottom < height`.
pub const fn insets_fit(inset: [u32; 4], width: u32, height: u32) -> bool {
    inset[0] + inset[2] < width && inset[1] + inset[3] < height
}

fn trim_icon(icon: &RgbaIcon, trim: [u32; 4]) -> Option<RgbaIcon> {
    let width = icon.width.checked_sub(trim[0] + trim[2]).filter(|w| *w > 0)?;
    let height = icon.height.checked_sub(trim[1] + trim[3]).filter(|h| *h > 0)?;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let from = (((y + trim[1]) * icon.width + trim[0]) * 4) as usize;
        rgba.extend_from_slice(icon.rgba.get(from..from + (width * 4) as usize)?);
    }
    Some(RgbaIcon { width, height, rgba })
}

fn recolor_icon(icon: &mut RgbaIcon, recolor: Recolor) {
    if recolor == Recolor::None {
        return;
    }
    for px in icon.rgba.as_chunks_mut::<4>().0 {
        let luma = (f32::from(px[0]) * 0.30 + f32::from(px[1]) * 0.59 + f32::from(px[2]) * 0.11) / 255.0;
        let rgb = match recolor {
            Recolor::None => return,
            // Retail's neutral button averages a quarter grey; lift it to three quarters.
            Recolor::Steel => [(luma * 1.5 + 0.34).min(1.0); 3],
        };
        for (c, v) in px.iter_mut().zip(rgb) {
            *c = (v * 255.0).round() as u8;
        }
    }
}

/// `icon` with the area between the slice borders averaged down to [`COMPACT_MIDDLE`]
/// pixels per axis. Borders are copied untouched.
fn collapse_middle(icon: &RgbaIcon, inset: [u32; 4]) -> RgbaIcon {
    let axis = |len: u32, lo: u32, hi: u32| -> Vec<(u32, u32)> {
        let middle = len - lo - hi;
        let bins = middle.min(COMPACT_MIDDLE);
        (0..lo)
            .map(|i| (i, i + 1))
            .chain((0..bins).map(|b| (lo + b * middle / bins, lo + (b + 1) * middle / bins)))
            .chain((len - hi..len).map(|i| (i, i + 1)))
            .collect()
    };
    let cols = axis(icon.width, inset[0], inset[2]);
    let rows = axis(icon.height, inset[1], inset[3]);
    let mut rgba = Vec::with_capacity(cols.len() * rows.len() * 4);
    for &(y0, y1) in &rows {
        for &(x0, x1) in &cols {
            // Alpha-weighted, so transparent texels do not darken the average.
            let (mut sum, mut alpha) = ([0u64; 3], 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let at = ((y * icon.width + x) * 4) as usize;
                    let a = u64::from(icon.rgba[at + 3]);
                    for (s, c) in sum.iter_mut().zip(&icon.rgba[at..at + 3]) {
                        *s += u64::from(*c) * a;
                    }
                    alpha += a;
                }
            }
            let n = u64::from((y1 - y0) * (x1 - x0));
            let first = ((y0 * icon.width + x0) * 4) as usize;
            for (s, own) in sum.iter().zip(&icon.rgba[first..first + 3]) {
                rgba.push(s.checked_div(alpha).map_or(*own, |v| v as u8));
            }
            rgba.push((alpha / n) as u8);
        }
    }
    RgbaIcon { width: cols.len() as u32, height: rows.len() as u32, rgba }
}

const PROCEDURAL_INSET: [u32; 4] = [8, 8, 8, 8];
const PROCEDURAL_SIZE: u32 = 40;

/// A pressed gunmetal plate with clipped corners, a lit top-left lip, a shaded
/// bottom-right one and a light grain, for a machine without the game.
fn procedural_plate(plate: Plate) -> RgbaIcon {
    let base: [f32; 3] = match plate {
        Plate::Window | Plate::Dialog | Plate::Panel => [27.0, 33.0, 42.0],
        Plate::Card | Plate::Seat => [35.0, 42.0, 52.0],
        Plate::Tooltip | Plate::Ticker | Plate::Tile => [14.0, 17.0, 21.0],
        Plate::Paper | Plate::PaperStrip => [218.0, 209.0, 186.0],
        Plate::Banner => [168.0, 170.0, 172.0],
        Plate::MapFrame | Plate::Bezel => [96.0, 102.0, 108.0],
        _ => [43.0, 49.0, 56.0],
    };
    let n = PROCEDURAL_SIZE;
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x.min(n - 1 - x), y.min(n - 1 - y));
            let edge = dx.min(dy);
            let grain = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177) >> 29;
            let mut v = 1.10 - 0.28 * y as f32 / n as f32 + grain as f32 * 0.008;
            let lit = y == edge || (x == edge && y < n - 1 - edge);
            match edge {
                0 => v = 0.12,
                1 => v = if lit { 2.3 } else { 0.45 },
                2 => v *= if lit { 1.25 } else { 0.8 },
                _ => {}
            }
            let hollow = plate.is_hollow() && edge >= 5;
            let alpha = if dx + dy < 2 || hollow { 0 } else { 255 };
            rgba.extend(base.map(|c| (c * v).clamp(0.0, 255.0) as u8));
            rgba.push(alpha);
        }
    }
    RgbaIcon { width: n, height: n, rgba }
}

// =======================================================================================
// Textures
// =======================================================================================

/// Image mode that keeps a retail picture's corners and edges in proportion when its box has
/// another aspect: `insets` are the left, top, right and bottom borders in picture pixels.
pub fn nine_slice([left, top, right, bottom]: [f32; 4]) -> NodeImageMode {
    NodeImageMode::Sliced(TextureSlicer {
        border: BorderRect { left, right, top, bottom },
        ..default()
    })
}

/// A UI texture with linear filtering. `mips` adds a premultiplied mip chain, so retail
/// 64-128 px art drawn at 20-40 px stays crisp instead of sparkling; sliced plates must not
/// have one (their texture coordinates jump at the slice lines).
pub fn ui_texture(width: u32, height: u32, mut rgba: Vec<u8>, mips: bool) -> Image {
    bleed_transparent_texels(width, height, &mut rgba);
    let mut levels = 1;
    if mips {
        let (mut w, mut h) = (width, height);
        let mut level = rgba.clone();
        // Four pixels is the smallest useful icon.
        while w.min(h) >= 8 {
            level = half_size(w, h, &level);
            (w, h) = (w / 2, h / 2);
            rgba.extend_from_slice(&level);
            levels += 1;
        }
    }
    let mut image = Image::new_fill(
        Extent3d { width, height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[0; 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.data = rgba;
    image.texture_descriptor.mip_level_count = levels;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// Give fully transparent texels the colour of their visible neighbours, so linear
/// filtering at a cut-out's edge does not mix in black (the dark fringe around icons).
fn bleed_transparent_texels(width: u32, height: u32, rgba: &mut [u8]) {
    let (w, h) = (width as i32, height as i32);
    let mut fixes = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let at = ((y * w + x) * 4) as usize;
            if rgba[at + 3] != 0 {
                continue;
            }
            let (mut sum, mut n) = ([0u32; 3], 0u32);
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let from = ((ny * w + nx) * 4) as usize;
                if rgba[from + 3] > 0 {
                    for (s, c) in sum.iter_mut().zip(&rgba[from..from + 3]) {
                        *s += u32::from(*c);
                    }
                    n += 1;
                }
            }
            if n > 0 {
                fixes.push((at, sum.map(|s| (s / n) as u8)));
            }
        }
    }
    for (at, rgb) in fixes {
        rgba[at..at + 3].copy_from_slice(&rgb);
    }
}

/// Halve an image with a sharpening 4x4 filter (weights -1, 9, 9, -1 per axis) over
/// alpha-weighted, gamma-decoded colour. A plain box would soften small icons.
fn half_size(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    const TAPS: [(i64, f32); 4] = [(-1, -1.0 / 16.0), (0, 9.0 / 16.0), (1, 9.0 / 16.0), (2, -1.0 / 16.0)];
    let (nw, nh) = (w / 2, h / 2);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..i64::from(nh) {
        for x in 0..i64::from(nw) {
            let (mut rgb, mut alpha) = ([0f32; 3], 0f32);
            for (dy, wy) in TAPS {
                for (dx, wx) in TAPS {
                    let sx = (x * 2 + dx).clamp(0, i64::from(w) - 1);
                    let sy = (y * 2 + dy).clamp(0, i64::from(h) - 1);
                    let at = ((sy * i64::from(w) + sx) * 4) as usize;
                    let a = f32::from(rgba[at + 3]) * wx * wy;
                    alpha += a;
                    for c in 0..3 {
                        rgb[c] += f32::from(rgba[at + c]).powi(2) * a;
                    }
                }
            }
            let near = (((y * 2) * i64::from(w) + x * 2) * 4) as usize;
            for c in 0..3 {
                // Nothing visible here: keep the bled colour.
                let v = if alpha > 1.0 { (rgb[c] / alpha).max(0.0).sqrt() } else { f32::from(rgba[near + c]) };
                out.push(v.round().min(255.0) as u8);
            }
            out.push(alpha.round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

/// Black whose alpha grows from the centre to the corners, stretched over a backdrop.
fn vignette_texture() -> Image {
    const SIZE: UVec2 = UVec2::new(160, 90);
    let half = SIZE.as_vec2() / 2.0;
    let rgba = (0..SIZE.y)
        .flat_map(|y| (0..SIZE.x).map(move |x| (UVec2::new(x, y).as_vec2() + 0.5 - half) / half))
        .flat_map(|p| {
            let t = ((p.length() - 0.45) / 0.95).clamp(0.0, 1.0);
            let alpha = 0.20 + 0.66 * t * t * (3.0 - 2.0 * t);
            [4, 6, 9, (alpha * 255.0).round() as u8]
        })
        .collect();
    ui_texture(SIZE.x, SIZE.y, rgba, false)
}

/// The upper square of a `width` x `height` sprite, or `None` when it is already square.
fn portrait_rect(width: f32, height: f32) -> Option<Rect> {
    let spare = height - width;
    (spare > 1.0).then(|| {
        let top = spare * 0.2;
        Rect::new(0.0, top, width, top + width)
    })
}

/// Keep every [`PortraitCrop`] on the upper square of its current sprite.
pub fn crop_portraits(images: Res<Assets<Image>>, mut pictures: Query<&mut ImageNode, With<PortraitCrop>>) {
    for mut picture in &mut pictures {
        let rect = images
            .get(&picture.image)
            .and_then(|image| portrait_rect(image.width() as f32, image.height() as f32));
        if picture.rect != rect {
            picture.rect = rect;
        }
    }
}

/// Swap each flat [`Vignette`] wash for the radial one.
pub fn paint_vignettes(
    mut commands: Commands,
    bank: Option<Res<ChromeBank>>,
    mut washes: Query<(Entity, &mut BackgroundColor), Added<Vignette>>,
) {
    let Some(bank) = bank else { return };
    for (entity, mut fill) in &mut washes {
        fill.0 = Color::NONE;
        commands.entity(entity).insert(ImageNode {
            image: bank.vignette.clone(),
            image_mode: NodeImageMode::Stretch,
            ..default()
        });
    }
}

/// The uploaded plates.
#[derive(Resource, Default)]
pub struct ChromeBank {
    /// Each plate in its sizes, smallest first.
    plates: HashMap<Plate, Vec<UploadedPlate>>,
    vignette: Handle<Image>,
    tick: Handle<Image>,
    arrow: Handle<Image>,
}

struct UploadedPlate {
    image: Handle<Image>,
    /// The smallest box it is drawn on without shrinking its corners, in UI pixels.
    fits: Vec2,
    slicer: TextureSlicer,
}

impl ChromeBank {
    pub fn upload(art: HashMap<Plate, PlateArt>, images: &mut Assets<Image>) -> Self {
        let mut add = |icon: RgbaIcon, inset: [u32; 4], texels_per_px: f32| {
            let [left, top, right, bottom] = inset.map(|v| v as f32);
            UploadedPlate {
                fits: Vec2::new(icon.width as f32, icon.height as f32) / texels_per_px,
                image: images.add(ui_texture(icon.width, icon.height, icon.rgba, false)),
                slicer: TextureSlicer {
                    border: BorderRect { left, right, top, bottom },
                    center_scale_mode: SliceScaleMode::Stretch,
                    sides_scale_mode: SliceScaleMode::Stretch,
                    max_corner_scale: 1.0 / texels_per_px,
                },
            }
        };
        let mut plates: HashMap<_, _> = art
            .into_iter()
            .map(|(plate, art)| (plate, vec![add(art.compact, art.inset, 1.0), add(art.full, art.inset, 1.0)]))
            .collect();
        for (plate, sheets) in forged::ladder() {
            let sheets = sheets.iter().map(|s| add(s.icon.clone(), s.inset, forged::DPI as f32)).collect();
            plates.insert(*plate, sheets);
        }
        let (tick, arrow) = (forged::tick(), forged::arrow());
        Self {
            plates,
            vignette: images.add(vignette_texture()),
            tick: images.add(ui_texture(tick.width, tick.height, tick.rgba, true)),
            arrow: images.add(ui_texture(arrow.width, arrow.height, arrow.rgba, true)),
        }
    }

    /// The texture for `plate` on a box of `size` logical pixels: the largest that fits it.
    fn texture(&self, plate: Plate, size: Vec2) -> Option<(&Handle<Image>, &TextureSlicer)> {
        let sizes = self.plates.get(&plate)?;
        let fitting = sizes.iter().filter(|p| size.cmpge(p.fits).all());
        let best = fitting.max_by(|a, b| a.fits.element_product().total_cmp(&b.fits.element_product()));
        let best = best.or(sizes.first())?;
        Some((&best.image, &best.slicer))
    }
}

// =======================================================================================
// Painting
// =======================================================================================

/// Draws this node with retail chrome instead of its flat colours.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[require(ChromePaint)]
pub enum Chrome {
    /// Pick the plate from the box's size, colours and whether it is a button.
    Auto,
    /// Always this plate.
    Plate(Plate),
    /// A command-card key: square tile art with an icon on top.
    Tile,
    /// A pick slot holding a framed picture and a caption: dark when empty, warm when its
    /// edge is lit.
    Slot(Side),
    /// A button of the main menu, whose rank says what it is made of.
    Steel(Rank),
    /// A command-card tile that only informs: a recessed readout, not a key. It looks the
    /// same under the pointer and while pressed.
    Info,
}

/// Whose card a pick slot is: the colour of the strip along its top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    Neutral,
    Allies,
    Axis,
}

impl Side {
    pub fn of(faction_code: &str) -> Self {
        match poz2_net::ladder::faction_is_allied(faction_code) {
            Some(true) => Side::Allies,
            Some(false) => Side::Axis,
            None => Side::Neutral,
        }
    }
}

/// What a button of the main menu is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rank {
    /// The one thing to do: brass.
    Hero,
    /// Another way to play: gunmetal with a brass stripe.
    Play,
    /// Everything else: plain gunmetal.
    Utility,
    /// Plain gunmetal that turns crimson under the pointer.
    Quit,
}

/// A square picture of a taller sprite: shows the upper square (the face of a 3:4 commander
/// portrait) instead of squashing the whole sprite into the box.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct PortraitCrop;

/// Darkens the screen's rim over a painted backdrop. Flat until the [`ChromeBank`] is
/// loaded, then a soft radial falloff.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Vignette;

/// Fills its node with a tick mark. The faces of the game have no such glyph.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Tick;

/// Fills its node with an arrow.
#[derive(Component, Debug, Clone, Copy)]
pub struct Arrow {
    pub left: bool,
}

/// Draw each new [`Tick`] and [`Arrow`].
pub fn paint_ticks(
    mut commands: Commands,
    bank: Option<Res<ChromeBank>>,
    ticks: Query<Entity, Added<Tick>>,
    arrows: Query<(Entity, &Arrow), Added<Arrow>>,
) {
    let Some(bank) = bank else { return };
    for entity in &ticks {
        commands.entity(entity).insert(ImageNode { image: bank.tick.clone(), ..default() });
    }
    for (entity, arrow) in &arrows {
        commands.entity(entity).insert(ImageNode { image: bank.arrow.clone(), flip_x: arrow.left, ..default() });
    }
}

/// Keeps a bordered node flat (bars, pips, cooldown sweeps, selection marquees).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct NoChrome;

/// The colours gameplay code last gave a chromed node.
#[derive(Component, Debug, Clone, Copy)]
pub struct ChromePaint {
    pub fill: Color,
    pub edge: Color,
    /// The plate drawn last frame.
    pub plate: Option<Plate>,
}

impl Default for ChromePaint {
    fn default() -> Self {
        Self { fill: Color::NONE, edge: Color::NONE, plate: None }
    }
}

/// Written over the colours of a chromed node: invisible, and distinct from every colour
/// the UI uses, so the painter can tell its own write from a new one.
const HIDDEN: Color = Color::srgba(0.123, 0.456, 0.789, 0.0);

/// Boxes thinner than this are bars, pips and rules, not panels.
const MIN_CHROME_PX: f32 = 13.0;

/// Mark every newly spawned bordered box or button as [`Chrome::Auto`]. Image nodes, round
/// nodes and anything marked [`NoChrome`] stay as they are.
#[allow(clippy::type_complexity)]
pub fn adopt_flat_boxes(
    mut commands: Commands,
    boxes: Query<
        (Entity, &Node, &BorderRadius, Has<Button>),
        (Added<Node>, Without<Chrome>, Without<NoChrome>, Without<ImageNode>, Without<Text>),
    >,
) {
    for (entity, node, radius, button) in &boxes {
        let solid = |v: Val| matches!(v, Val::Px(px) if px > 0.0);
        let b = node.border;
        let boxed = solid(b.left) && solid(b.right) && solid(b.top) && solid(b.bottom);
        let fixed_thin = [node.width, node.height].iter().any(|v| matches!(v, Val::Px(px) if *px < MIN_CHROME_PX));
        if (boxed || button) && *radius == BorderRadius::DEFAULT && !fixed_thin {
            commands.entity(entity).insert(Chrome::Auto);
        }
    }
}

/// What to draw for a chromed box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub plate: Plate,
    pub tint: Color,
}

/// Hue (degrees), saturation and value of `c`.
fn hsv(c: Color) -> (f32, f32, f32) {
    let h = Hsva::from(c);
    (h.hue, h.saturation, h.value)
}

/// The full-brightness version of `c`'s hue, mixed `amount` of the way from white.
fn hue_tint(c: Color, amount: f32) -> Color {
    let (h, s, _) = hsv(c);
    Color::WHITE.mix(&Color::hsv(h, (s * 1.1).min(1.0), 1.0), amount)
}

fn scaled(c: Color, k: f32) -> Color {
    let c = c.to_srgba();
    Color::srgba(c.red * k, c.green * k, c.blue * k, c.alpha)
}

/// Brass, gold and amber.
fn is_gold(c: Color) -> bool {
    let (h, s, _) = hsv(c);
    (28.0..62.0).contains(&h) && s > 0.45
}

/// Under the pointer steel catches a warm light; pressed it falls into the shade.
fn pointer_tint(interaction: Interaction) -> Color {
    match interaction {
        Interaction::None => Color::WHITE,
        Interaction::Hovered => Color::linear_rgb(1.75, 1.6, 1.3),
        Interaction::Pressed => Color::linear_rgb(0.62, 0.6, 0.56),
    }
}

fn times(a: Color, b: Color) -> Color {
    let (a, b) = (a.to_linear(), b.to_linear());
    Color::linear_rgb(a.red * b.red, a.green * b.green, a.blue * b.blue)
}

/// The tint that turns [`Plate::SteelMatte`] into brushed steel of colour `fill`.
fn matte_tint(fill: Color) -> Color {
    let [r, g, b] = forged::MATTE_MID;
    let (fill, mid) = (fill.to_linear(), Color::srgb_u8(r, g, b).to_linear());
    let part = |f: f32, m: f32| (f / m).clamp(0.25, 7.0);
    Color::linear_rgb(part(fill.red, mid.red), part(fill.green, mid.green), part(fill.blue, mid.blue))
}

/// The look of a push button whose flat style was `fill` / `edge`.
pub fn button_look(fill: Color, edge: Color, interaction: Interaction) -> Look {
    let (hue, sat, val) = hsv(fill);
    // Off-white fills are a lit filter tab with ink lettering.
    if val > 0.7 && sat < 0.4 && (25.0..70.0).contains(&hue) {
        let pressed = interaction == Interaction::Pressed;
        return Look { plate: Plate::Paper, tint: if pressed { scaled(Color::WHITE, 0.85) } else { Color::WHITE } };
    }
    let light = pointer_tint(interaction);
    // The near-black fill of text fields and locked cards.
    if val < 0.08 {
        return Look { plate: Plate::Well, tint: times(light, lit_edge_tint(edge)) };
    }
    if is_gold(fill) && val >= 0.45 && is_gold(edge) {
        return Look { plate: Plate::SteelBrass, tint: light };
    }
    // Unavailable (a neutral near-black; idle steel keeps a blue cast): the plate stays,
    // unlit, and does not answer the pointer.
    if val < 0.14 && sat < 0.1 {
        return Look { plate: Plate::SteelMatte, tint: Color::srgb(0.52, 0.52, 0.54) };
    }
    if is_gold(fill) {
        return Look { plate: Plate::SteelLit, tint: light };
    }
    if sat > 0.42 {
        return Look { plate: Plate::SteelMatte, tint: times(matte_tint(fill), light) };
    }
    Look { plate: Plate::SteelMatte, tint: light }
}

/// The look of a main menu button of this `rank`.
pub fn steel_look(rank: Rank, interaction: Interaction) -> Look {
    let plate = match rank {
        Rank::Hero => Plate::SteelBrass,
        Rank::Play => Plate::SteelStripe,
        Rank::Utility | Rank::Quit => Plate::SteelMatte,
    };
    let tint = match (rank, interaction) {
        (Rank::Quit, Interaction::Hovered) => matte_tint(Color::srgb(0.40, 0.13, 0.12)),
        (Rank::Quit, Interaction::Pressed) => matte_tint(Color::srgb(0.27, 0.08, 0.08)),
        _ => pointer_tint(interaction),
    };
    Look { plate, tint }
}

/// The retail look of a passive box of `size` logical pixels.
pub fn box_look(fill: Color, edge: Color, size: Vec2) -> Look {
    let (hue, sat, val) = hsv(fill);
    if val > 0.7 && sat < 0.4 && (25.0..70.0).contains(&hue) {
        return Look { plate: Plate::Paper, tint: Color::WHITE };
    }
    if sat > 0.42 && val > 0.2 {
        return Look { plate: Plate::Banner, tint: banner_tint(fill) };
    }
    let plate = if size.x >= 600.0 && size.y >= 400.0 {
        Plate::Window
    } else if size.x >= 180.0 && size.y >= 120.0 {
        Plate::SteelPanel
    } else if val < 0.08 {
        Plate::Well
    } else {
        Plate::Card
    };
    Look { plate, tint: lit_edge_tint(edge) }
}

/// The tint that gives bright [`Plate::Banner`] steel the colour `fill` asked for.
fn banner_tint(fill: Color) -> Color {
    let (_, sat, val) = hsv(fill);
    scaled(hue_tint(fill, if sat > 0.42 { 0.85 } else { sat }), (val * 1.2).clamp(0.3, 0.85))
}

/// A lit edge means "selected" or "alert": warm the whole frame with it.
fn lit_edge_tint(edge: Color) -> Color {
    let (_, sat, val) = hsv(edge);
    if val > 0.8 && sat > 0.4 && edge.alpha() > 0.5 {
        scaled(hue_tint(edge, 0.7), 1.7)
    } else {
        Color::WHITE
    }
}

/// The look of a pick slot (commander and bulletin tiles, loadout cards): a dossier card with
/// its side's strip, framed in gold once equipped.
pub fn slot_look(side: Side, edge: Color, interaction: Interaction) -> Look {
    let (_, sat, val) = hsv(edge);
    let equipped = val > 0.8 && sat > 0.4;
    let plate = match (side, equipped) {
        (Side::Neutral, false) => Plate::Dossier,
        (Side::Neutral, true) => Plate::DossierOn,
        (Side::Allies, false) => Plate::DossierAllies,
        (Side::Allies, true) => Plate::DossierAlliesOn,
        (Side::Axis, false) => Plate::DossierAxis,
        (Side::Axis, true) => Plate::DossierAxisOn,
    };
    Look { plate, tint: pointer_tint(interaction) }
}

/// The look of a command-card key. A lit edge (active order, finished research) warms the
/// steel in its colour, a near-black fill is an unavailable key, and the retail highlight
/// sprite drawn over the key answers the pointer together with the brighter plate.
pub fn tile_look(fill: Color, edge: Color, interaction: Interaction) -> Look {
    let (_, sat, val) = hsv(edge);
    let lit = val > 0.6 && sat > 0.35 && edge.alpha() > 0.5;
    let disabled = hsv(fill).2 < 0.08;
    let base = if lit { hue_tint(edge, 0.8) } else { Color::WHITE };
    let k = match interaction {
        _ if disabled => 0.55,
        Interaction::Pressed => 0.7,
        Interaction::Hovered => 1.55,
        Interaction::None if lit => 1.5,
        Interaction::None => 1.0,
    };
    Look { plate: Plate::Tile, tint: scaled(base, k) }
}

/// The look of an information tile: the recessed well, warmed when its edge is lit (an owned
/// passive), whatever the pointer does.
pub fn info_look(edge: Color) -> Look {
    Look { plate: Plate::Well, tint: lit_edge_tint(edge) }
}

/// Draw every chromed node's plate: read the flat colours gameplay code wrote, hide them,
/// and set the matching sliced image. Runs after layout, so the plate fits the real size.
#[allow(clippy::type_complexity)]
pub fn paint_chrome(
    mut commands: Commands,
    bank: Option<Res<ChromeBank>>,
    mut nodes: Query<(
        Entity,
        &Chrome,
        &mut ChromePaint,
        &ComputedNode,
        &mut BackgroundColor,
        &mut BorderColor,
        Option<&Interaction>,
        Option<&mut ImageNode>,
        Has<Button>,
    )>,
) {
    let Some(bank) = bank else { return };
    for (entity, chrome, mut paint, computed, mut fill, mut edge, interaction, image, button) in &mut nodes {
        if fill.0 != HIDDEN {
            paint.fill = fill.0;
            fill.0 = HIDDEN;
        }
        if edge.0 != HIDDEN {
            paint.edge = edge.0;
            edge.0 = HIDDEN;
        }
        let size = computed.size() * computed.inverse_scale_factor();
        if size.min_element() <= 0.0 {
            continue;
        }
        let interaction = interaction.copied().unwrap_or(Interaction::None);
        let mut look = match *chrome {
            Chrome::Plate(plate) => {
                let tint = match plate {
                    Plate::Banner => banner_tint(paint.fill),
                    _ => lit_edge_tint(paint.edge),
                };
                Look { plate, tint }
            }
            Chrome::Tile => tile_look(paint.fill, paint.edge, interaction),
            Chrome::Slot(side) => slot_look(side, paint.edge, interaction),
            Chrome::Steel(rank) => steel_look(rank, interaction),
            Chrome::Info => info_look(paint.edge),
            Chrome::Auto if button => button_look(paint.fill, paint.edge, interaction),
            Chrome::Auto => box_look(paint.fill, paint.edge, size),
        };
        // A box gameplay code made see-through stays see-through.
        let solid = paint.fill.alpha().max(if matches!(chrome, Chrome::Auto) { 0.0 } else { paint.edge.alpha() });
        let alpha = if solid < 0.25 { 0.0 } else { (solid * 1.35).min(1.0) };
        look.tint = look.tint.with_alpha(alpha);
        paint.plate = (alpha > 0.0).then_some(look.plate);

        let Some((texture, slicer)) = bank.texture(look.plate, size) else { continue };
        match image {
            Some(mut image) => {
                if image.image != *texture {
                    image.image = texture.clone();
                    image.image_mode = NodeImageMode::Sliced(slicer.clone());
                }
                if image.color != look.tint {
                    // The tint alone never changes layout.
                    image.bypass_change_detection().color = look.tint;
                }
            }
            None => {
                let mut node = commands.entity(entity);
                node.insert(ImageNode {
                    image: texture.clone(),
                    color: look.tint,
                    image_mode: NodeImageMode::Sliced(slicer.clone()),
                    ..default()
                });
                // Windows float above the screen on a soft shadow.
                if matches!(look.plate, Plate::Window | Plate::Dialog | Plate::Tooltip) {
                    node.insert(BoxShadow {
                        color: Color::srgba(0.0, 0.0, 0.0, 0.6),
                        x_offset: Val::Px(0.0),
                        y_offset: Val::Px(5.0),
                        spread_radius: Val::Px(0.0),
                        blur_radius: Val::Px(12.0),
                    });
                }
            }
        }
    }
}

/// Loads the plates and runs the chrome systems. Add after `DefaultPlugins`.
pub struct UiChromePlugin {
    art: std::sync::Mutex<Option<HashMap<Plate, PlateArt>>>,
}

impl UiChromePlugin {
    pub fn new(vfs: Option<&Vfs>) -> Self {
        Self { art: std::sync::Mutex::new(Some(load_plates(vfs))) }
    }
}

impl Plugin for UiChromePlugin {
    fn build(&self, app: &mut App) {
        let art = self.art.lock().ok().and_then(|mut art| art.take()).unwrap_or_default();
        if let Some(mut images) = app.world_mut().get_resource_mut::<Assets<Image>>() {
            let bank = ChromeBank::upload(art, &mut images);
            app.insert_resource(bank);
        }
        app.add_systems(
            PostUpdate,
            ((adopt_flat_boxes, paint_vignettes, paint_ticks, crop_portraits).before(UiSystem::Prepare), paint_chrome.after(UiSystem::Layout)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEEL: Color = Color::srgba(0.137, 0.165, 0.204, 0.94);
    const EDGE: Color = Color::srgb(0.23, 0.27, 0.33);

    #[test]
    fn m71_button_states_pick_distinct_plates() {
        let idle = button_look(STEEL, EDGE, Interaction::None);
        assert_eq!(idle, Look { plate: Plate::SteelMatte, tint: Color::WHITE });
        let over = button_look(STEEL, EDGE, Interaction::Hovered);
        let down = button_look(STEEL, EDGE, Interaction::Pressed);
        assert_eq!((over.plate, down.plate), (Plate::SteelMatte, Plate::SteelMatte), "the same steel in another light");
        assert!(over.tint.luminance() > idle.tint.luminance(), "lit under the pointer");
        assert!(down.tint.luminance() < idle.tint.luminance() && idle.tint.luminance() < over.tint.luminance(), "pressed sinks");
        let amber = button_look(Color::srgb(0.52, 0.38, 0.12), Color::srgb(0.93, 0.74, 0.34), Interaction::None);
        assert_eq!(amber.plate, Plate::SteelBrass);
        let chosen = button_look(Color::srgba(0.42, 0.32, 0.12, 0.96), EDGE, Interaction::None);
        assert_eq!(chosen.plate, Plate::SteelLit);
        // A stop button is crimson steel, not another sprite.
        let stop = button_look(Color::srgb(0.42, 0.12, 0.10), EDGE, Interaction::None);
        let tint = stop.tint.to_linear();
        assert!(stop.plate == Plate::SteelMatte && tint.red > tint.green * 3.0, "{stop:?}");
        // A greyed button is dim and stays dim under the pointer.
        let dim = Color::srgba(0.12, 0.125, 0.13, 0.92);
        assert_eq!(button_look(dim, EDGE, Interaction::None), button_look(dim, EDGE, Interaction::Hovered));
        assert!(button_look(dim, EDGE, Interaction::None).tint.luminance() < 0.5);
        // The match-rule selectors' idle steel is almost as dark, yet not disabled.
        let rule = button_look(Color::srgba(0.11, 0.118, 0.128, 0.94), EDGE, Interaction::None);
        assert_eq!(rule.tint, Color::WHITE);
    }

    #[test]
    fn m71_command_key_states_are_distinct() {
        let (fill, edge) = (Color::srgb(0.09, 0.11, 0.14), Color::srgb(0.54, 0.62, 0.70));
        let light = |f, e, i| tile_look(f, e, i).tint.to_linear().luminance();
        let idle = light(fill, edge, Interaction::None);
        assert!(light(fill, edge, Interaction::Hovered) > idle * 1.2);
        assert!(light(fill, edge, Interaction::Pressed) < idle);
        let off = Color::srgba(0.05, 0.06, 0.07, 0.82);
        assert!(light(off, EDGE, Interaction::None) < idle * 0.6);
        assert_eq!(light(off, EDGE, Interaction::None), light(off, EDGE, Interaction::Hovered));
        let active = tile_look(fill, Color::srgb(0.98, 0.85, 0.35), Interaction::None).tint.to_srgba();
        assert!(active.red > active.blue * 1.5, "an active order glows gold: {active:?}");
        // M73: an information tile is no key: another plate, and no pointer state at all.
        assert_eq!(info_look(edge).plate, Plate::Well);
        assert_ne!(info_look(edge).plate, tile_look(fill, edge, Interaction::None).plate);
    }

    #[test]
    fn m71_icon_mips_cover_the_chain_and_keep_brightness() {
        let rgba: Vec<u8> = (0..64 * 64).flat_map(|i| if i % 2 == 0 { [200, 120, 40, 255] } else { [40, 120, 200, 255] }).collect();
        let image = ui_texture(64, 64, rgba, true);
        assert_eq!(image.texture_descriptor.mip_level_count, 5);
        let texels: usize = [64, 32, 16, 8, 4].iter().map(|n| n * n).sum();
        assert_eq!(image.data.len(), texels * 4);
        let last = &image.data[image.data.len() - 4 * 4 * 4..];
        assert!(last.as_chunks::<4>().0.iter().all(|px| px[3] == 255 && px[1].abs_diff(120) <= 2), "{last:?}");
        // Slice plates carry the sprite only.
        assert_eq!(ui_texture(64, 64, vec![9; 64 * 64 * 4], false).texture_descriptor.mip_level_count, 1);
    }

    #[test]
    fn m71_cut_out_edges_take_their_neighbours_colour() {
        // One red texel in transparent black.
        let mut rgba = vec![0u8; 3 * 3 * 4];
        rgba[16..20].copy_from_slice(&[255, 0, 0, 255]);
        bleed_transparent_texels(3, 3, &mut rgba);
        for px in rgba.as_chunks::<4>().0.iter().enumerate().filter(|(i, _)| *i != 4).map(|(_, px)| px) {
            assert_eq!(*px, [255, 0, 0, 0]);
        }
    }

    #[test]
    fn m71_portraits_are_cropped_square_not_squashed() {
        let crop = portrait_rect(144.0, 192.0).expect("3:4 portrait");
        assert_eq!(crop.width(), crop.height());
        assert!(crop.min.y >= 0.0 && crop.max.y <= 192.0);
        assert!(portrait_rect(64.0, 64.0).is_none());
    }

    /// Bordered boxes and buttons are adopted; bars, round nodes and opt-outs are not.
    #[test]
    fn m71_flat_boxes_are_adopted_once() {
        let mut app = App::new();
        app.add_systems(Update, adopt_flat_boxes);
        let boxed = |w| Node { width: Val::Px(w), height: Val::Px(40.0), border: UiRect::all(Val::Px(1.0)), ..default() };
        let panel = app.world_mut().spawn(boxed(200.0)).id();
        let button = app.world_mut().spawn((Button, Node::default())).id();
        let bar = app.world_mut().spawn(boxed(6.0)).id();
        let round = app.world_mut().spawn((boxed(40.0), BorderRadius::MAX)).id();
        let opted = app.world_mut().spawn((boxed(200.0), NoChrome)).id();
        app.update();
        let has = |e| app.world().get::<Chrome>(e).copied();
        assert_eq!((has(panel), has(button)), (Some(Chrome::Auto), Some(Chrome::Auto)));
        assert_eq!((has(bar), has(round), has(opted)), (None, None, None));
    }
}
