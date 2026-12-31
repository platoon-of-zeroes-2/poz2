//! The commanders' portraits, as large and as sharp as the player's own game has them.
//!
//! `icon` of an `attrib/commander` file, the name the simulation knows a commander's portrait by,
//! is a 64 x 64 sprite for retail's smallest button. The menus here show it at twice that and
//! more, which blurs it. The same file names the full picture of the same face in
//! `icon_secondary`: 144 x 192, on torn paper. The bank takes the head and shoulders out of that
//! one ([`bust`]) and keeps them under the small sprite's name, so every screen shows it.
//!
//! What is left to enlarge on a big screen is enlarged here, once, as the game is read: with
//! Lanczos-3 and a light contrast adaptive sharpening ([`sharpen`]) instead of the graphics card's
//! soft two-tap filter. All of it happens in memory; no picture is written or passed on.

use std::collections::HashMap;

use poz2_art::RgbaIcon;
use poz2_rgd::{RgdFile, RgdValue};
use poz2_vfs::Vfs;

/// A portrait is kept twice as wide as its sprite.
const ENLARGED: u32 = 2;
/// A sprite this wide is drawn no larger than it is and stays as it came.
const LARGE_ENOUGH: u32 = 256;
/// How hard edges are sharpened, `0..=1`. More shows the grain of the texture compression.
const SHARPNESS: f32 = 0.35;
/// The bust in the full picture, in parts of its width: clear of the torn edge on every side.
const BUST_SIDE: f32 = 116.0 / 144.0;
const BUST_TOP: f32 = 11.0 / 144.0;

/// The full picture of every commander by the name of the small one, from the commanders' files.
pub(crate) fn full_pictures(vfs: &Vfs) -> HashMap<String, String> {
    // data-driven-ok: the archive's own folder and file type
    let commander = |p: &str| p.starts_with("attrib/commander/") && p.ends_with(".rgd");
    let named = |entry| {
        let root = RgdFile::parse(&vfs.read_entry(entry).ok()?).ok()?.root;
        let name = |key| root.get_path(&["commander_bag", key]).and_then(RgdValue::as_str).filter(|name| !name.is_empty());
        Some((name("icon")?.to_string(), name("icon_secondary")?.to_string()))
    };
    vfs.iter().filter(|entry| commander(&entry.vfs_path)).filter_map(named).collect()
}

/// Put the best picture there is under the name of every small portrait of `full`. `icons` has
/// what could be read of both; the full ones are taken out of it.
pub(crate) fn sharpen_portraits(icons: &mut HashMap<String, RgbaIcon>, full: &HashMap<String, String>) {
    let best: Vec<(String, RgbaIcon)> = full
        .iter()
        .filter_map(|(small, large)| {
            let busts = icons.get(large).filter(|_| large != small).and_then(bust);
            let picture = busts.or_else(|| icons.get(small).cloned())?;
            Some((small.clone(), enlarge(&picture)))
        })
        .collect();
    for large in full.values().filter(|large| !full.contains_key(*large)) {
        icons.remove(large);
    }
    icons.extend(best);
}

/// Head and shoulders out of the full picture. `None` when that is not taller than wide.
fn bust(full: &RgbaIcon) -> Option<RgbaIcon> {
    let width = full.width as f32;
    let side = (width * BUST_SIDE).round() as u32;
    let (left, top) = ((full.width - side) / 2, (width * BUST_TOP).round() as u32);
    if full.height <= full.width || top + side > full.height {
        return None;
    }
    let row = |y: u32| {
        let from = ((y * full.width + left) * 4) as usize;
        full.rgba.get(from..from + side as usize * 4)
    };
    let rgba = (top..top + side).map(row).collect::<Option<Vec<_>>>()?.concat();
    Some(RgbaIcon { width: side, height: side, rgba })
}

/// [`ENLARGED`] and sharpened, unless it is large already.
fn enlarge(picture: &RgbaIcon) -> RgbaIcon {
    let (w, h) = (picture.width as usize, picture.height as usize);
    if w == 0 || h == 0 || picture.width >= LARGE_ENOUGH || picture.rgba.len() != w * h * 4 {
        return picture.clone();
    }
    let (width, height) = (picture.width * ENLARGED, picture.height * ENLARGED);
    let texels: Vec<[f32; 4]> = picture.rgba.as_chunks::<4>().0.iter().map(|p| p.map(|c| f32::from(c) / 255.0)).collect();
    let wide = lanczos_across(&texels, w, width as usize);
    // Down the columns as across the rows, by turning the picture over and back.
    let tall = lanczos_across(&turned(&wide, width as usize), h, height as usize);
    let sharp = sharpen(&turned(&tall, height as usize), width as usize, SHARPNESS);
    RgbaIcon { width, height, rgba: sharp.iter().flatten().map(|c| (c * 255.0).round() as u8).collect() }
}

/// Rows for columns.
fn turned(texels: &[[f32; 4]], width: usize) -> Vec<[f32; 4]> {
    (0..width).flat_map(|x| texels.iter().skip(x).step_by(width).copied()).collect()
}

/// The Lanczos window of three lobes.
fn lanczos3(x: f32) -> f32 {
    if x.abs() < 1e-6 {
        return 1.0;
    }
    if x.abs() >= 3.0 {
        return 0.0;
    }
    let a = std::f32::consts::PI * x;
    3.0 * a.sin() * (a / 3.0).sin() / (a * a)
}

/// Every row of `from` texels made `to` long; `to` is the larger.
fn lanczos_across(texels: &[[f32; 4]], from: usize, to: usize) -> Vec<[f32; 4]> {
    let taps: Vec<[(usize, f32); 6]> = (0..to)
        .map(|x| {
            let at = (x as f32 + 0.5) * from as f32 / to as f32 - 0.5;
            let first = at.floor() as i64 - 2;
            let near = std::array::from_fn::<_, 6, _>(|i| first + i as i64);
            let sum: f32 = near.iter().map(|i| lanczos3(at - *i as f32)).sum();
            near.map(|i| (i.clamp(0, from as i64 - 1) as usize, lanczos3(at - i as f32) / sum))
        })
        .collect();
    let blend = |row: &[[f32; 4]], taps: &[(usize, f32); 6]| {
        std::array::from_fn(|c| taps.iter().map(|(i, weight)| row[*i][c] * weight).sum::<f32>().clamp(0.0, 1.0))
    };
    texels.chunks_exact(from).flat_map(|row| taps.iter().map(|taps| blend(row, taps)).collect::<Vec<_>>()).collect()
}

/// Contrast adaptive sharpening after AMD's FidelityFX CAS: less where the contrast is high
/// already. No texel leaves the range of the four beside it and itself, so no edge gets a halo.
fn sharpen(texels: &[[f32; 4]], width: usize, sharpness: f32) -> Vec<[f32; 4]> {
    let height = texels.len() / width;
    let sharp = |i: usize| {
        let (x, y) = (i % width, i / width);
        let own = texels[i];
        let beside = [
            texels[y.saturating_sub(1) * width + x],
            texels[(y + 1).min(height - 1) * width + x],
            texels[y * width + x.saturating_sub(1)],
            texels[y * width + (x + 1).min(width - 1)],
        ];
        std::array::from_fn(|c| {
            if c == 3 {
                return own[3];
            }
            let low = beside.iter().fold(own[c], |low, t| low.min(t[c]));
            let high = beside.iter().fold(own[c], |high, t| high.max(t[c]));
            let room = (low.min(1.0 - high) / high.max(1e-4)).clamp(0.0, 1.0).sqrt();
            let weight = -room / (8.0 - 3.0 * sharpness);
            let sum: f32 = beside.iter().map(|t| t[c]).sum();
            ((own[c] + weight * sum) / (1.0 + 4.0 * weight)).clamp(low, high)
        })
    };
    (0..texels.len()).map(sharp).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> RgbaIcon {
        let rgba = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).flat_map(|(x, y)| texel(x, y)).collect();
        RgbaIcon { width, height, rgba }
    }

    fn grey(level: u8) -> [u8; 4] {
        [level, level, level, 255]
    }

    /// The red of row `y`.
    fn row(icon: &RgbaIcon, y: u32) -> Vec<u8> {
        (0..icon.width).map(|x| icon.rgba[((y * icon.width + x) * 4) as usize]).collect()
    }

    #[test]
    fn an_edge_gets_no_halo() {
        // A dark and a light half with the soft step between them that a small sprite has.
        let soft = picture(32, 32, |x, _| grey(match x { 0..=14 => 60, 15 => 100, 16 => 160, _ => 200 }));
        let sharp = enlarge(&soft);
        assert_eq!((sharp.width, sharp.height, sharp.rgba.len()), (64, 64, 64 * 64 * 4));
        let line = row(&sharp, 32);
        assert!(line.iter().all(|c| (55..=205).contains(c)), "ringing: {line:?}");
        assert_eq!((line[4], line[60]), (60, 200), "the plain parts keep their colour");
        assert!(line.windows(2).all(|p| p[0] <= p[1] + 3), "one step up: {line:?}");
    }

    #[test]
    fn a_fine_line_keeps_more_of_itself_than_the_graphics_card_leaves() {
        let wrinkle = picture(32, 32, |x, _| grey(if x == 16 { 100 } else { 160 }));
        let deepest = |line: &[u8]| 160 - i32::from(*line.iter().min().unwrap());
        // Two taps, half way between the texels' middles and their edges.
        let linear = (60.0 * 0.75) as i32;
        let ours = deepest(&row(&enlarge(&wrinkle), 32));
        assert!(ours * 10 > linear * 11, "{ours} of 60 against {linear}");
        assert!(ours <= 62, "but it is not made up: {ours}");
    }

    #[test]
    fn sharpening_stays_within_what_is_beside_a_texel_and_leaves_flat_ground_alone() {
        let noise = |x: u32, y: u32| (x * 73 + y * 151 + x * y * 31) % 256;
        let texels: Vec<[f32; 4]> = (0..24 * 24).map(|i| [noise(i % 24, i / 24) as f32 / 255.0, 0.4, 1.0, 0.5]).collect();
        let sharp = sharpen(&texels, 24, 1.0);
        for (i, texel) in sharp.iter().enumerate() {
            let (x, y) = (i % 24, i / 24);
            let near = [(x, y), (x, y.saturating_sub(1)), (x, (y + 1).min(23)), (x.saturating_sub(1), y), ((x + 1).min(23), y)];
            let near = near.map(|(x, y)| texels[y * 24 + x][0]);
            let (low, high) = near.iter().fold((1.0f32, 0.0f32), |(l, h), c| (l.min(*c), h.max(*c)));
            assert!((low..=high).contains(&texel[0]), "{x},{y}: {} outside {low}..{high}", texel[0]);
            assert!((texel[1] - 0.4).abs() < 1e-5 && texel[2] == 1.0 && texel[3] == 0.5, "{texel:?}");
        }
    }

    #[test]
    fn the_small_name_shows_the_bust_of_the_full_picture() {
        // White paper round a picture whose colour tells the row.
        let torn = |x: u32, y: u32| if (10..134).contains(&x) && y >= 6 { grey(y as u8) } else { grey(255) };
        let mut icons = HashMap::from([
            ("face_small".to_string(), picture(64, 64, |_, _| grey(1))),
            ("face".to_string(), picture(144, 192, torn)),
            ("lone_small".to_string(), picture(64, 64, |_, _| grey(2))),
            ("other".to_string(), picture(8, 8, |_, _| grey(3))),
        ]);
        let full = [("face_small", "face"), ("lone_small", "not_there"), ("neither_small", "nor_this")];
        sharpen_portraits(&mut icons, &full.map(|(small, large)| (small.to_string(), large.to_string())).into());

        let face = &icons["face_small"];
        assert_eq!((face.width, face.height), (232, 232), "116 of the 144 texels, twice as large");
        assert_eq!((row(face, 100)[0], row(face, 100)[231]), (61, 61), "no torn edge at the sides");
        assert!(row(face, 0).iter().all(|c| *c < 20), "nor above");
        assert_eq!((icons["lone_small"].width, icons["lone_small"].rgba[0]), (128, 2), "the small one where there is no other");
        assert_eq!(icons["other"].width, 8);
        assert!(!icons.contains_key("face") && !icons.contains_key("neither_small"));
    }

    #[test]
    fn a_broken_or_a_large_picture_stays_as_it_is() {
        let large = picture(256, 256, |x, _| grey(x as u8));
        assert_eq!(enlarge(&large).rgba, large.rgba);
        let short = RgbaIcon { width: 64, height: 64, rgba: vec![7; 12] };
        assert_eq!(enlarge(&short).rgba.len(), 12);
        assert!(bust(&RgbaIcon { width: 144, height: 192, rgba: vec![0; 40] }).is_none());
        assert!(bust(&picture(64, 64, |_, _| grey(0))).is_none());
        assert!(bust(&RgbaIcon { width: 0, height: 0, rgba: Vec::new() }).is_none());
    }

    /// With an installed game every commander to choose has the full picture, and nothing of the
    /// torn paper round it: that is clear where a piece is missing.
    #[test]
    fn live_every_commander_has_a_full_portrait() {
        let Some(vfs) = crate::garrison_render_tests::live_vfs() else { return };
        let full = full_pictures(&vfs);
        let icons = crate::gui::PreloadedUiIcons::load_with_kits(&vfs, &[]).icons;
        for row in poz2_sim::protocol::RETAIL_COMMANDERS {
            assert!(full.contains_key(row.portrait_icon), "{}: no full picture is named", row.portrait_icon);
            let icon = &icons[row.portrait_icon];
            assert!(icon.width == icon.height && icon.width > 200, "{}: {} x {}", row.portrait_icon, icon.width, icon.height);
            // The packed art has a texel or two a hair under whole.
            assert!(icon.rgba.as_chunks::<4>().0.iter().all(|texel| texel[3] >= 250), "{}: a hole in the paper", row.portrait_icon);
        }
    }
}
