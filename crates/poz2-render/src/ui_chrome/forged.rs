//! Chrome drawn in code at the resolution of a 4K screen: brushed gunmetal, antique brass and
//! the dossier cards of commanders and bulletins.
//!
//! [`Plate::RivetedFrame`] is the game's own frame drawn again: steel rails with a rivet in each
//! corner and beside it, round the sheet.
//!
//! The retail button is 190x32 pixels. Stretched over a 4K menu its rivets blur, its side
//! seams double and its colours follow the sprite instead of the menu. These plates are drawn
//! at two texels per UI pixel, so a 3840x2160 window shows them one to one, and in several
//! sizes, so no box squeezes or stretches one far: [`ladder`] holds the sizes of a plate and
//! [`super::ChromeBank`] picks the largest that fits. Between the slice lines runs only grain
//! along x and a slow gradient along y, which stretch without showing it.

use std::sync::OnceLock;

use poz2_art::RgbaIcon;

use super::Plate;

/// Texels per UI pixel.
pub(crate) const DPI: u32 = 2;

/// One drawn size of a plate, in texels.
#[derive(Debug, Clone)]
pub(crate) struct Sheet {
    pub icon: RgbaIcon,
    /// Slice borders `[left, top, right, bottom]` in texels.
    pub inset: [u32; 4],
}

/// The middle of [`Plate::SteelMatte`]: what a tint has to be measured against.
pub(super) const MATTE_MID: [u8; 3] = [0x2b, 0x31, 0x38];

type Rgb = [f32; 3];

const fn hex(v: u32) -> Rgb {
    [((v >> 16) & 0xff) as f32, ((v >> 8) & 0xff) as f32, (v & 0xff) as f32]
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

const INK: Rgb = hex(0x08_0a0c);
const GOLD: Rgb = hex(0xd6_a954);
const GOLD_PALE: Rgb = hex(0xf2_d493);
const BLUE: Rgb = hex(0x5b_93c4);
const CRIMSON: Rgb = hex(0xa8_3c36);
const PEWTER: Rgb = hex(0x7d_8791);

/// How a plate is drawn.
struct Recipe {
    /// Body colour at the top and at the bottom.
    body: [Rgb; 2],
    /// The line it is cut out along, and its width in UI pixels.
    rim: Rgb,
    rim_px: f32,
    /// The bright line under the upper rim.
    specular: Option<Rgb>,
    /// Darkness of the two pixels above the lower rim, 0 to 1.
    shade: f32,
    /// Strength of the brushed grain.
    grain: f32,
    /// A coloured strip inside the rim: down the left side, or along the top.
    left: Option<Rgb>,
    top: Option<Rgb>,
    /// Fine diagonal lines, as on a dossier's cover.
    hash: f32,
}

const STRIPE_PX: f32 = 3.0;

fn recipe(plate: Plate) -> Recipe {
    let matte = Recipe {
        body: [hex(0x37_3e46), hex(0x20_242a)],
        rim: INK,
        rim_px: 1.0,
        specular: Some(hex(0x73_7d87)),
        shade: 0.55,
        grain: 0.055,
        left: None,
        top: None,
        hash: 0.0,
    };
    let dossier = |accent: Rgb, equipped: bool| Recipe {
        body: if equipped { [hex(0x3a_3527), hex(0x1f_1c16)] } else { [hex(0x2b_3036), hex(0x17_1a1e)] },
        rim: if equipped { GOLD } else { hex(0x3f_464e) },
        rim_px: if equipped { 2.0 } else { 1.0 },
        specular: None,
        shade: 0.35,
        grain: 0.03,
        left: None,
        top: Some(accent),
        hash: 0.05,
    };
    match plate {
        Plate::SteelStripe => Recipe { left: Some(GOLD), ..matte },
        Plate::SteelBrass => Recipe {
            body: [hex(0x8e_6c2e), hex(0x4d_3712)],
            rim: GOLD,
            specular: Some(GOLD_PALE),
            shade: 0.45,
            ..matte
        },
        Plate::SteelLit => Recipe {
            body: [hex(0x5a_4822), hex(0x33_2812)],
            rim: GOLD,
            rim_px: 2.0,
            specular: None,
            shade: 0.4,
            ..matte
        },
        Plate::SteelPanel => Recipe {
            body: [hex(0x1d_2229), hex(0x14_181d)],
            rim: hex(0x3b_434d),
            specular: None,
            shade: 0.25,
            grain: 0.035,
            ..matte
        },
        Plate::Well => Recipe {
            body: [hex(0x0c_0e11), hex(0x12_1519)],
            rim: hex(0x33_3a42),
            specular: None,
            shade: 0.0,
            grain: 0.02,
            ..matte
        },
        Plate::Dossier => dossier(PEWTER, false),
        Plate::DossierOn => dossier(GOLD, true),
        Plate::DossierAllies => dossier(BLUE, false),
        Plate::DossierAlliesOn => dossier(BLUE, true),
        Plate::DossierAxis => dossier(CRIMSON, false),
        Plate::DossierAxisOn => dossier(CRIMSON, true),
        _ => matte,
    }
}

/// UI-pixel sizes a plate is drawn in.
fn sizes(plate: Plate) -> Vec<(u32, u32)> {
    match plate {
        Plate::SteelPanel => vec![(20, 20), (96, 40), (96, 96), (200, 160), (320, 320), (480, 480)],
        Plate::RivetedFrame => vec![(48, 48), (96, 56), (96, 96), (200, 160), (320, 320), (480, 480)],
        p if p.is_dossier() => {
            vec![(20, 20), (20, 48), (96, 32), (96, 48), (160, 64), (160, 88), (240, 112), (240, 160), (300, 220)]
        }
        _ => [16, 22, 28, 34, 40, 48, 56, 72].into_iter().flat_map(|h| [(16, h), (96, h)]).collect(),
    }
}

/// A repeatable value from 0 to 1.
fn noise(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65_535.0
}

/// Brushed metal: every line of texels has its own shade, which drifts slowly along it.
fn grain(x: u32, y: u32) -> f32 {
    const RUN: u32 = 48;
    let (cell, t) = (x / RUN, (x % RUN) as f32 / RUN as f32);
    let along = noise(cell, y) * (1.0 - t) + noise(cell + 1, y) * t;
    along * 0.65 + noise(9_999, y) * 0.35 - 0.5
}

fn slice_px(plate: Plate) -> [u32; 4] {
    if plate == Plate::RivetedFrame {
        return [CORNER_PX; 4];
    }
    if plate.is_dossier() { [4, 8, 4, 5] } else { [6, 4, 4, 5] }
}

/// The rails of the riveted frame are this wide, and its corners this large, in UI pixels. What
/// lies on the sheet keeps clear of [`FRAME_PX`].
const RAIL_PX: f32 = 8.0;
pub(crate) const FRAME_PX: f32 = 10.0;
const CORNER_PX: u32 = 22;
/// The rivets of a corner: distances from its two edges.
const RIVETS: [(f32, f32); 3] = [(5.0, 5.0), (16.5, 5.0), (5.0, 16.5)];
const RIVET_R: f32 = 2.3;

/// The riveted frame at a point: `None` on the sheet inside it.
fn frame_at(at: [f32; 2], size: [f32; 2], grain: f32) -> Option<Rgb> {
    let [left, top] = at;
    let (right, bottom) = (size[0] - left, size[1] - top);
    let (dx, dy) = (left.min(right), top.min(bottom));
    let edge = dx.min(dy);
    if edge >= FRAME_PX {
        return None;
    }
    // A thin black gap parts the frame from the screen, and a wider one from the sheet.
    if !(1.0..RAIL_PX).contains(&edge) {
        return Some(INK);
    }
    for (rx, ry) in RIVETS {
        let (x, y) = (dx - rx, dy - ry);
        let r = x.hypot(y);
        if r < RIVET_R + 0.7 {
            // Lit from the upper left of the screen, whichever corner this is.
            let x = if left < right { x } else { -x };
            let y = if top < bottom { y } else { -y };
            let light = 0.5 - (x + y) / (RIVET_R * 2.8);
            return Some(if r < RIVET_R { mix(hex(0x3a_4149), hex(0xb4_bdc6), light.clamp(0.0, 1.0)) } else { hex(0x12_1518) });
        }
    }
    let rail = mix(hex(0x59_626c), hex(0x3a_4149), top / size[1]).map(|v| v * (1.0 + grain));
    let upper = edge == top || edge == left;
    let outer = edge < 2.0;
    let inner = edge >= RAIL_PX - 1.0;
    Some(match (outer, inner, upper) {
        (true, _, true) | (_, true, false) => mix(rail, hex(0xa3_adb7), 0.6),
        (true, _, false) | (_, true, true) => rail.map(|v| v * 0.55),
        _ => rail,
    })
}

/// `plate` at `w` x `h` UI pixels.
fn draw(plate: Plate, w: u32, h: u32) -> RgbaIcon {
    let framed = plate == Plate::RivetedFrame;
    let look = recipe(if framed { Plate::SteelPanel } else { plate });
    let (tw, th) = (w * DPI, h * DPI);
    let mut rgba = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        for x in 0..tw {
            // Distances to the edges in UI pixels, from the middle of the texel.
            let px = |v: u32| (v as f32 + 0.5) / DPI as f32;
            let (left, top) = (px(x), px(y));
            let (right, bottom) = (w as f32 - left, h as f32 - top);
            let edge = left.min(top).min(right).min(bottom);
            let frame = framed.then(|| frame_at([left, top], [w as f32, h as f32], grain(x, y) * 0.16)).flatten();
            let color = if let Some(steel) = frame {
                steel
            } else if edge < look.rim_px {
                look.rim
            } else {
                let mut c = mix(look.body[0], look.body[1], top / h as f32);
                let mut light = 1.0 + grain(x, y) * 2.0 * look.grain;
                if look.hash > 0.0 && (x + y) % 12 < 2 {
                    light += look.hash * 2.0;
                }
                if bottom < look.rim_px + 2.0 {
                    light *= 1.0 - look.shade;
                }
                c = c.map(|v| v * light);
                let inside = |d: f32, wide: f32| d < look.rim_px + wide;
                if let Some(line) = look.specular.filter(|_| inside(top, 1.0)) {
                    c = line;
                }
                if let Some(strip) = look.left.filter(|_| inside(left, STRIPE_PX)) {
                    c = mix(strip, strip.map(|v| v * 0.62), top / h as f32);
                }
                if let Some(strip) = look.top.filter(|_| inside(top, STRIPE_PX)) {
                    c = strip;
                }
                c
            };
            rgba.extend(color.map(|v| v.round().clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    RgbaIcon { width: tw, height: th, rgba }
}

/// A pale gold tick on nothing, drawn large for a box of any size.
pub(super) fn tick() -> RgbaIcon {
    const BEND: [f32; 2] = [0.40, 0.80];
    strokes(&[([0.14, 0.54], BEND), (BEND, [0.87, 0.21])])
}

/// The same pen: an arrow pointing right.
pub(super) fn arrow() -> RgbaIcon {
    const TIP: [f32; 2] = [0.88, 0.50];
    strokes(&[([0.12, 0.50], TIP), ([0.56, 0.18], TIP), ([0.56, 0.82], TIP)])
}

/// Lines from point to point (0 to 1 of the picture), with round ends.
fn strokes(lines: &[([f32; 2], [f32; 2])]) -> RgbaIcon {
    const N: u32 = 64;
    const STROKE: f32 = 0.085;
    let away = |p: [f32; 2], (a, b): ([f32; 2], [f32; 2])| {
        let (d, q) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
        let t = ((q[0] * d[0] + q[1] * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
        (q[0] - d[0] * t).hypot(q[1] - d[1] * t)
    };
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let p = [x, y].map(|v| (v as f32 + 0.5) / N as f32);
            let d = lines.iter().map(|&line| away(p, line)).fold(f32::MAX, f32::min);
            let cover = ((STROKE - d) * N as f32 + 0.5).clamp(0.0, 1.0);
            rgba.extend(GOLD_PALE.map(|v| v as u8));
            rgba.push((cover * 255.0) as u8);
        }
    }
    RgbaIcon { width: N, height: N, rgba }
}

/// Every drawn plate in its sizes. Drawn once per process.
pub(crate) fn ladder() -> &'static [(Plate, Vec<Sheet>)] {
    static LADDER: OnceLock<Vec<(Plate, Vec<Sheet>)>> = OnceLock::new();
    LADDER.get_or_init(|| {
        Plate::FORGED
            .iter()
            .map(|&plate| {
                let inset = slice_px(plate).map(|v| v * DPI);
                let sheets = sizes(plate).into_iter().map(|(w, h)| Sheet { icon: draw(plate, w, h), inset }).collect();
                (plate, sheets)
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texel(icon: &RgbaIcon, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * icon.width + x) * 4) as usize;
        [icon.rgba[at], icon.rgba[at + 1], icon.rgba[at + 2]]
    }

    fn luma(c: [u8; 3]) -> f32 {
        f32::from(c[0]) * 0.3 + f32::from(c[1]) * 0.59 + f32::from(c[2]) * 0.11
    }

    /// Every size is solid, slices cleanly, and is drawn at two texels per UI pixel.
    #[test]
    fn forged_plates_are_drawn_for_a_4k_screen() {
        assert_eq!(ladder().len(), Plate::FORGED.len());
        for (plate, sheets) in ladder() {
            assert!(sheets.len() >= 6, "{plate:?}");
            for Sheet { icon, inset } in sheets {
                assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
                assert!(super::super::insets_fit(*inset, icon.width, icon.height), "{plate:?} {}x{}", icon.width, icon.height);
                assert!(icon.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255), "{plate:?} has a hole");
            }
        }
    }

    /// One bright line on top, a dark foot, and nothing on the sides: no doubled seams.
    #[test]
    fn a_steel_button_has_one_lit_line_and_no_side_seams() {
        let icon = draw(Plate::SteelMatte, 96, 48);
        let mid = icon.width / 2;
        let body = luma(texel(&icon, mid, icon.height / 2));
        assert!(luma(texel(&icon, mid, DPI)) > body * 2.0, "the lit line");
        assert!(luma(texel(&icon, mid, icon.height - DPI - 1)) < body * 0.7, "the shaded foot");
        for x in [DPI, DPI + 1, 8, icon.width - DPI - 1, icon.width - 8] {
            let side = luma(texel(&icon, x, icon.height / 2));
            assert!((side / body - 1.0).abs() < 0.15, "a seam at {x}: {side} beside {body}");
        }
        let striped = draw(Plate::SteelStripe, 96, 48);
        for x in DPI..DPI + STRIPE_PX as u32 * DPI {
            let c = texel(&striped, x, striped.height / 2);
            assert!(c[0] > c[2] * 2 && c[0] > 130, "brass at {x}: {c:?}");
        }
        assert_eq!(texel(&striped, mid, 40), texel(&icon, mid, 40), "else the same steel");
    }

    /// Rails on every side, a rivet in every corner, the dark sheet inside, and nothing but the
    /// rails between the corners: they stretch without a rivet growing long.
    #[test]
    fn the_riveted_frame_keeps_its_rivets_in_the_corners() {
        for (w, h) in sizes(Plate::RivetedFrame) {
            let icon = draw(Plate::RivetedFrame, w, h);
            let (tw, th) = (icon.width, icon.height);
            let sheet = luma(texel(&icon, tw / 2, th / 2));
            for (x, y) in [(tw / 2, 8), (tw / 2, th - 9), (8, th / 2), (tw - 9, th / 2)] {
                assert!(luma(texel(&icon, x, y)) > sheet * 1.8, "{w}x{h}: no rail at {x},{y}");
            }
            for (x, y) in [(9, 9), (tw - 11, 9), (9, th - 11), (tw - 11, th - 11)] {
                assert!(luma(texel(&icon, x, y)) > 90.0, "{w}x{h}: no rivet at {x},{y}");
            }
            let inset = CORNER_PX * DPI;
            for x in inset..tw - inset {
                let step = luma(texel(&icon, x, 10)) - luma(texel(&icon, x - 1, 10));
                assert!(step.abs() < 12.0, "{w}x{h}: the rail jumps {step} at {x}");
            }
        }
    }

    /// The retail well was a two-pixel weave blown up into a checkerboard. Neighbouring
    /// texels of a card stay close, whatever its size.
    #[test]
    fn dossier_cards_have_no_checkerboard() {
        for plate in [Plate::Well, Plate::Dossier, Plate::DossierAllies, Plate::DossierAxis] {
            let icon = draw(plate, 240, 112);
            for y in 20..icon.height - 14 {
                for x in 12..icon.width - 12 {
                    let step = luma(texel(&icon, x, y)) - luma(texel(&icon, x + 1, y));
                    assert!(step.abs() < 9.0, "{plate:?} jumps {step} at {x},{y}");
                }
            }
        }
        let top = |p| texel(&draw(p, 240, 112), 240, 1 + DPI);
        let (allies, axis) = (top(Plate::DossierAllies), top(Plate::DossierAxis));
        assert!(allies[2] > allies[0] && axis[0] > axis[2] * 2, "{allies:?} {axis:?}");
        let rim = texel(&draw(Plate::DossierAxisOn, 240, 112), 0, 100);
        assert!(rim[0] > 200 && rim[2] < 100, "equipped is framed in gold: {rim:?}");
    }
}
