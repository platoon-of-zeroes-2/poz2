//! Software pictures of placed props, drawn from the very submeshes, materials
//! and alpha decisions [`super::spawn_map_props`] uploads.
//!
//! The four Crossing in the Woods screenshots (a road, a log cottage, a pine clump, a
//! capture flag) were all art that parsed and uploaded without an error yet drew wrong. A
//! unit test on a parser cannot see that; these tests rasterize the loaded model on the CPU
//! (orthographic, z-buffered, the diffuse texture sampled per pixel, the same alpha cutoff)
//! and measure the picture: how much of a pine's crown is covered by needles, what colour a
//! cottage's roof and walls are.
//!
//! Set `POZ2_M80_SHOTS=<dir>` to also write each picture there as a `.ppm`.

use super::*;

/// One rasterized view of a model.
pub(crate) struct Shot {
    pub w: usize,
    pub h: usize,
    /// sRGB, `w * h * 3`.
    pub rgb: Vec<u8>,
    /// Per pixel: the submesh drawn there (`u16::MAX` where the background shows).
    pub part: Vec<u16>,
    /// Per pixel: model-space height of the surface drawn there (m).
    pub height: Vec<f32>,
    /// Per pixel: how squarely the shading normal faces the sun (0 = lit by ambient only).
    pub lit: Vec<f32>,
    /// Pixels per metre.
    pub ppm: f32,
}

/// A decoded diffuse texture and how the material treats its alpha.
struct Skin {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    cutout: bool,
    /// Shaded with [`leaf_card_normal`] rather than the surface's own normal.
    leaf_card: bool,
    /// Drawn from both sides.
    two_sided: bool,
    /// The back is lit with the mirrored normal ([`back_faces_mirror_normal`]).
    flip_back: bool,
}

/// The view a shot is taken from.
#[derive(Clone, Copy)]
pub(crate) struct View {
    /// Compass turn of the camera round the model (degrees).
    pub yaw_deg: f32,
    /// Elevation of the camera over the ground (degrees): 90 looks straight down.
    pub pitch_deg: f32,
    pub ppm: f32,
}

impl View {
    /// Straight down.
    pub(crate) const TOP: Self = Self { yaw_deg: 0.0, pitch_deg: 90.0, ppm: 48.0 };
    /// About the RTS camera.
    pub(crate) const RTS: Self = Self { yaw_deg: 35.0, pitch_deg: 52.0, ppm: 48.0 };
    /// From the side, level.
    pub(crate) const SIDE: Self = Self { yaw_deg: 0.0, pitch_deg: 0.0, ppm: 48.0 };
}

/// Diffuse texture and alpha decision of every material of `model`, exactly as
/// [`spawn_map_props`] decides them.
fn skins(vfs: &Vfs, ebp: &str, model: &RgmModel) -> HashMap<String, Skin> {
    let ebp_lc = ebp.to_ascii_lowercase();
    let foliage = model_is_foliage(&ebp_lc, model);
    let leaf_atlases = leaf_atlas_files(&ebp_lc, model);
    let mut out = HashMap::new();
    for (mat_key, m) in &model.materials {
        let Some(tex_ref) = m.diffuse_tex.as_deref() else { continue };
        let Some(rgt) = resolve_prop_rgt(vfs, tex_ref).and_then(|p| read_prop_rgt(vfs, &p)) else {
            continue;
        };
        let punched = cutout::alpha_is_coverage(m) && texture_has_cutout_alpha(&rgt);
        let is_foliage_shader = material_is_foliage_shader(&ebp_lc, mat_key);
        let shares_atlas = shares_leaf_atlas(mat_key, tex_ref, is_foliage_shader, &leaf_atlases);
        let alpha = foliage_material_alpha(foliage, is_foliage_shader, mat_key, tex_ref, punched, shares_atlas);
        let cutout = alpha != PropAlpha::Opaque;
        let foliage_cutout = foliage && cutout;
        let two_sided = foliage_cutout || is_thin_prop(&ebp_lc);
        out.insert(
            mat_key.clone(),
            Skin {
                w: rgt.width as usize,
                h: rgt.height as usize,
                rgba: rgt.decode_rgba8(),
                cutout,
                leaf_card: foliage_cutout && alpha == PropAlpha::LeafCard,
                two_sided,
                flip_back: back_faces_mirror_normal(two_sided, foliage_cutout, alpha),
            },
        );
    }
    out
}

/// Rasterize `model` (blueprint `ebp`) from `view`.
pub(crate) fn shoot(vfs: &Vfs, ebp: &str, model: &RgmModel, view: View) -> Shot {
    shoot_with(&skins(vfs, ebp, model), model, view)
}

/// The same picture with every two-sided material lit the way it was before M80: the
/// back of a leaf card shaded with its sky-facing normal mirrored into the ground.
pub(crate) fn shoot_mirroring_leaf_backs(vfs: &Vfs, ebp: &str, model: &RgmModel, view: View) -> Shot {
    let mut skins = skins(vfs, ebp, model);
    for skin in skins.values_mut() {
        skin.flip_back = skin.two_sided;
    }
    shoot_with(&skins, model, view)
}

fn shoot_with(skins: &HashMap<String, Skin>, model: &RgmModel, view: View) -> Shot {
    let (yaw, pitch) = (view.yaw_deg.to_radians(), view.pitch_deg.to_radians());
    // The camera looks along `fwd`; `right` and `up` span the picture.
    let fwd = Vec3::new(-yaw.sin() * pitch.cos(), -pitch.sin(), -yaw.cos() * pitch.cos());
    let right = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
    let up = right.cross(fwd).normalize();
    let sun = Vec3::new(0.45, 0.80, 0.40).normalize();

    let (mut lo, mut hi) = (Vec2::MAX, Vec2::MIN);
    for sub in &model.submeshes {
        for i in &sub.indices {
            let p = Vec3::from(sub.positions[*i as usize]);
            let s = Vec2::new(p.dot(right), p.dot(up));
            lo = lo.min(s);
            hi = hi.max(s);
        }
    }
    let margin = 0.3;
    let (lo, hi) = (lo - margin, hi + margin);
    let ppm = view.ppm.min(1400.0 / (hi.x - lo.x).max(hi.y - lo.y).max(0.1));
    let w = (((hi.x - lo.x) * ppm).ceil() as usize).clamp(1, 1600);
    let h = (((hi.y - lo.y) * ppm).ceil() as usize).clamp(1, 1600);
    let mut rgb = [96u8, 104, 88].repeat(w * h);
    let mut part = vec![u16::MAX; w * h];
    let mut height = vec![f32::MIN; w * h];
    let mut lit_px = vec![0.0f32; w * h];
    let mut depth = vec![f32::MAX; w * h];

    for (si, sub) in model.submeshes.iter().enumerate() {
        let skin = skins.get(&sub.material_name.to_ascii_lowercase());
        for tri in sub.indices.as_chunks::<3>().0 {
            let p = tri.map(|i| Vec3::from(sub.positions[i as usize]));
            let uv = tri.map(|i| sub.uvs.get(i as usize).copied().unwrap_or([0.0, 0.0]));
            let s = p.map(|p| Vec2::new((p.dot(right) - lo.x) * ppm, (hi.y - p.dot(up)) * ppm));
            let z = p.map(|p| p.dot(fwd));
            let area = (s[1] - s[0]).perp_dot(s[2] - s[0]);
            if area.abs() < 1e-6 {
                continue;
            }
            let normal = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or(Vec3::Y);
            let cutout = skin.is_some_and(|k| k.cutout);
            let back = normal.dot(fwd) > 0.0;
            // One-sided parts cull their back faces, as the client does.
            if back && !skin.is_some_and(|k| k.two_sided) {
                continue;
            }
            // The normal the client shades with: the sky-facing card normal on leaf cards,
            // the surface's own elsewhere, mirrored on a back face only where the material
            // asks for it.
            let mut shading = if skin.is_some_and(|k| k.leaf_card) {
                let mean = tri
                    .iter()
                    .map(|i| {
                        let n = sub.normals.get(*i as usize).copied().unwrap_or([0.0, 1.0, 0.0]);
                        Vec3::from(leaf_card_normal(n, sub.positions[*i as usize]))
                    })
                    .sum::<Vec3>();
                mean.normalize_or(Vec3::Y)
            } else {
                normal
            };
            if back && skin.is_some_and(|k| k.flip_back) {
                shading = -shading;
            }
            let lit = shading.dot(sun).max(0.0);
            let shade = 0.50 + 0.50 * lit;
            let (x0, x1) = (
                s.iter().map(|v| v.x).fold(f32::MAX, f32::min).floor().max(0.0) as usize,
                (s.iter().map(|v| v.x).fold(f32::MIN, f32::max).ceil() as usize).min(w.saturating_sub(1)),
            );
            let (y0, y1) = (
                s.iter().map(|v| v.y).fold(f32::MAX, f32::min).floor().max(0.0) as usize,
                (s.iter().map(|v| v.y).fold(f32::MIN, f32::max).ceil() as usize).min(h.saturating_sub(1)),
            );
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let b0 = (s[1] - q).perp_dot(s[2] - q) / area;
                    let b1 = (s[2] - q).perp_dot(s[0] - q) / area;
                    let b2 = 1.0 - b0 - b1;
                    if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                        continue;
                    }
                    let d = z[0] * b0 + z[1] * b1 + z[2] * b2;
                    let at = y * w + x;
                    if d >= depth[at] {
                        continue;
                    }
                    let texel = skin.map_or([150, 150, 150, 255], |k| {
                        let u = uv[0][0] * b0 + uv[1][0] * b1 + uv[2][0] * b2;
                        let v = uv[0][1] * b0 + uv[1][1] * b1 + uv[2][1] * b2;
                        let tx = ((u - u.floor()) * k.w as f32) as usize % k.w;
                        let ty = ((v - v.floor()) * k.h as f32) as usize % k.h;
                        let i = (ty * k.w + tx) * 4;
                        [k.rgba[i], k.rgba[i + 1], k.rgba[i + 2], k.rgba[i + 3]]
                    });
                    if cutout && (texel[3] as f32) < CUTOUT_ALPHA_CUTOFF * 255.0 {
                        continue;
                    }
                    depth[at] = d;
                    part[at] = si as u16;
                    height[at] = p[0].y * b0 + p[1].y * b1 + p[2].y * b2;
                    lit_px[at] = lit;
                    for k in 0..3 {
                        rgb[at * 3 + k] = (texel[k] as f32 * shade).min(255.0) as u8;
                    }
                }
            }
        }
    }
    Shot { w, h, rgb, part, height, lit: lit_px, ppm }
}

impl Shot {
    /// Write the picture as `<dir>/<name>.ppm` when `POZ2_M80_SHOTS=<dir>` is set.
    pub(crate) fn save(&self, name: &str) {
        let Ok(dir) = std::env::var("POZ2_M80_SHOTS") else { return };
        let mut bytes = format!("P6\n{} {}\n255\n", self.w, self.h).into_bytes();
        bytes.extend_from_slice(&self.rgb);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), bytes);
    }

    /// Share of the picture's pixels within `rows` (as fractions of its height, 0 at the
    /// top) that some part of the model covers.
    pub(crate) fn coverage(&self, rows: std::ops::Range<f32>) -> f32 {
        let (a, b) = ((rows.start * self.h as f32) as usize, ((rows.end * self.h as f32) as usize).min(self.h));
        let band = &self.part[a * self.w..b * self.w];
        band.iter().filter(|p| **p != u16::MAX).count() as f32 / band.len().max(1) as f32
    }

    /// Mean sRGB colour of the drawn pixels that satisfy `pick(submesh index, x as a
    /// fraction of the width)`, and how many there are.
    pub(crate) fn mean_rgb(&self, pick: impl Fn(usize, f32) -> bool) -> ([f32; 3], usize) {
        let (mut sum, mut n) = ([0.0f64; 3], 0usize);
        for (i, p) in self.part.iter().enumerate() {
            if *p != u16::MAX && pick(*p as usize, (i % self.w) as f32 / self.w as f32) {
                for (k, acc) in sum.iter_mut().enumerate() {
                    *acc += self.rgb[i * 3 + k] as f64;
                }
                n += 1;
            }
        }
        (sum.map(|s| (s / n.max(1) as f64) as f32), n)
    }

    /// Of the drawn pixels of the submeshes `pick` accepts: how many there are, and the
    /// share lit by ambient only (the shading normal faces away from the sun).
    pub(crate) fn unlit_share(&self, pick: impl Fn(usize) -> bool) -> (usize, f32) {
        let (mut n, mut dark) = (0usize, 0usize);
        for (i, p) in self.part.iter().enumerate() {
            if *p != u16::MAX && pick(*p as usize) {
                n += 1;
                dark += usize::from(self.lit[i] <= 0.02);
            }
        }
        (n, dark as f32 / n.max(1) as f32)
    }
}

impl Shot {
    /// The picture as text, `cols` cells wide: per cell the mean height over the ground
    /// (one digit per metre, `.` where nothing is drawn) and, beside it, the mean
    /// colour as `r/g/b` sixteenths. For reading a shot without opening the image.
    pub(crate) fn ascii(&self, cols: usize) -> String {
        let cell = (self.w / cols.max(1)).max(1);
        let rows = self.h / (cell * 2).max(1);
        let (mut heights, mut tones) = (String::new(), String::new());
        for row in 0..rows {
            for col in 0..self.w / cell {
                let (mut sum, mut rgb, mut n) = (0.0f32, [0u32; 3], 0u32);
                for y in row * cell * 2..(row + 1) * cell * 2 {
                    for x in col * cell..(col + 1) * cell {
                        let i = y * self.w + x;
                        if self.part[i] != u16::MAX {
                            sum += self.height[i];
                            for (k, acc) in rgb.iter_mut().enumerate() {
                                *acc += self.rgb[i * 3 + k] as u32;
                            }
                            n += 1;
                        }
                    }
                }
                if n * 3 < (cell * cell * 2) as u32 {
                    heights.push('.');
                    tones.push_str(" ...");
                } else {
                    let m = (sum / n as f32).clamp(0.0, 35.0) as u32;
                    heights.push(char::from_digit(m, 36).unwrap_or('?'));
                    let hex = |v: u32| char::from_digit((v / n / 16).min(15), 16).unwrap_or('?');
                    tones.push(' ');
                    tones.extend(rgb.map(hex));
                }
            }
            heights.push('\n');
            tones.push('\n');
        }
        format!("{heights}\n{tones}")
    }
}

const COH2_DIR: &str = "/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2";

pub(crate) fn live_vfs() -> Option<Vfs> {
    let dir = std::path::Path::new(COH2_DIR);
    dir.join("RelicCoH2.module").is_file().then(|| Vfs::mount(dir, "english").ok()).flatten()
}

/// The drawn model of `ebp`, as a placed prop loads.
pub(crate) fn drawn(vfs: &Vfs, index: &BlueprintArtIndex, ebp: &str) -> Option<RgmModel> {
    match load_prop_art(vfs, index, ebp) {
        PropArt::Drawn(model) => Some(model),
        _ => None,
    }
}

/// Dev probe: pictures of the props named in `POZ2_M80_PROPS` (comma separated).
#[test]
fn m80_shoot_named_props() {
    let (Ok(names), Some(vfs)) = (std::env::var("POZ2_M80_PROPS"), live_vfs()) else { return };
    let index = BlueprintArtIndex::build(&vfs);
    for ebp in names.split(',') {
        let Some(model) = drawn(&vfs, &index, ebp) else {
            println!("{ebp}: not drawn");
            continue;
        };
        println!("{ebp}: {} submeshes", model.submeshes.len());
        for (i, s) in model.submeshes.iter().enumerate() {
            let (lo, hi) = s.positions.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| {
                (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p)))
            });
            println!(
                "  [{i}] {:60} grp={:14} mat={:36} tris={:5} y={:.2}..{:.2}",
                s.name,
                s.group_name,
                s.material_name,
                s.indices.len() / 3,
                lo.y,
                hi.y
            );
        }
        for (mat, skin) in skins(&vfs, ebp, &model) {
            let clear = skin.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] < 128).count() as f32 / (skin.w * skin.h) as f32;
            println!("  skin {mat:30} {}x{} cutout={} clear texels={:.0}%", skin.w, skin.h, skin.cutout, clear * 100.0);
        }
        for (tag, view) in [("top", View::TOP), ("rts", View::RTS), ("side", View::SIDE)] {
            let shot = shoot(&vfs, ebp, &model, view);
            shot.save(&format!("{ebp}_{tag}"));
            if std::env::var("POZ2_M80_ASCII").is_ok_and(|v| v.split(',').any(|t| t == tag)) {
                println!("{ebp} {tag} ({} px/m):\n{}", shot.ppm, shot.ascii(40));
            }
        }
    }
}

/// Screenshot 2 (the log cottage by the barrels on Crossing in the Woods): its roof and
/// walls wore the attic floor's dirty boards, because every panel was drawn with the first
/// slice of the six-slice substance textures. Each panel now wears its own substance.
#[test]
fn m80_log_cottage_panels_wear_their_own_substance() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let ebp = "log_thatched_2x3x1_cottage_02";
    let model = drawn(&vfs, &index, ebp).expect("the cottage draws");
    let mut worn: HashMap<String, usize> = HashMap::new();
    for sub in model.submeshes.iter().filter(|s| s.group_name == "panels") {
        let mat = &model.materials[&sub.material_name.to_ascii_lowercase()];
        let dif = mat.diffuse_tex.as_deref().expect("a panel is textured");
        // (That it is the slice retail stored with the panel: `building_texture_audit`.)
        let layer = split_layer_tex_ref(dif).1;
        // The normal map is the same slice, so a thatch roof is not lit as floorboards.
        let nrm = mat.normal_tex.as_deref().expect("a panel has a normal map");
        assert_eq!(split_layer_tex_ref(nrm).1, layer, "{nrm}");
        *worn.entry(sub.material_name.to_ascii_lowercase()).or_default() += 1;
    }
    for (substance, layer) in [
        ("substance_eastern_rural_roof_thatch", 1),
        ("substance_eastern_rural_wall_log", 3),
        ("substance_eastern_rural_floor_wooden", 0),
    ] {
        assert!(worn.get(substance).is_some_and(|n| *n > 0), "{substance} panels: {worn:?}");
        let dif = model.materials[substance].diffuse_tex.clone().unwrap();
        assert_eq!(split_layer_tex_ref(&dif).1, layer, "{substance} -> {dif}");
        // Every slice the cottage names resolves and decodes at the set's own size.
        let path = resolve_prop_rgt(&vfs, &dif).unwrap_or_else(|| panic!("{dif} resolves"));
        let slice = read_prop_rgt(&vfs, &path).unwrap_or_else(|| panic!("{path} decodes"));
        let whole = read_prop_rgt(&vfs, &split_layer_tex_ref(&path).0).expect("slice 0 decodes");
        assert_eq!((slice.width, slice.height), (whole.width, whole.height));
        assert!(layer == 0 || slice.data != whole.data, "slice {layer} is its own picture");
    }

    // The picture: seen from above, the roof is one straw colour from end to end. Drawn
    // with the floor slice its right half was grey boards (red and blue alike) and the two
    // halves did not match.
    let shot = shoot(&vfs, ebp, &model, View::TOP);
    shot.save("m80_cottage_02_top");
    let thatch = |i: usize| model.submeshes[i].material_name.eq_ignore_ascii_case("substance_eastern_rural_roof_thatch");
    let (left, n_left) = shot.mean_rgb(|i, x| thatch(i) && x < 0.5);
    let (right, n_right) = shot.mean_rgb(|i, x| thatch(i) && x >= 0.5);
    let drawn_px = shot.part.iter().filter(|p| **p != u16::MAX).count();
    assert!(
        (n_left + n_right) * 2 > drawn_px,
        "thatch covers most of the cottage from above: {n_left} + {n_right} of {drawn_px}"
    );
    for (side, rgb) in [("left", left), ("right", right)] {
        assert!(rgb[0] > rgb[2] + 12.0, "{side} half of the roof is straw, not grey: {rgb:?}");
    }
    // One slope faces the sun and one does not, so compare the hue, not the brightness.
    let hue = |c: [f32; 3]| c.map(|v| v / (c[0] + c[1] + c[2]).max(1.0));
    let (hl, hr) = (hue(left), hue(right));
    for k in 0..3 {
        assert!((hl[k] - hr[k]).abs() < 0.03, "roof halves match: {left:?} / {right:?}");
    }
}

/// Every substance set the panel loader knows holds exactly one slice per substance, and
/// buildings of the other retail sets draw their panels on substances of their own set.
#[test]
fn m80_substance_sets_hold_one_slice_per_substance() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let mut sets_seen: HashSet<String> = HashSet::new();
    let mut slice_of: HashMap<(String, String), usize> = HashMap::new();
    for ebp in [
        "log_thatched_2x3x1_cottage_02",
        "plank_wooden_2x3x1_cottage_01",
        "brick01_1x1_01",
        "multisub_3x3x2_01",
        "brick01_3x2x3_01",
        "ardenes_brick_01_2x2x2_4sided_01",
    ] {
        let Some(model) = drawn(&vfs, &index, ebp) else { continue };
        for sub in model.submeshes.iter().filter(|s| s.group_name == "panels") {
            let mat = &model.materials[&sub.material_name.to_ascii_lowercase()];
            let Some(dif) = mat.diffuse_tex.as_deref() else { continue };
            let (plain, layer) = split_layer_tex_ref(dif);
            let substance = sub.material_name.to_ascii_lowercase();
            if substance != "interior" {
                let known = *slice_of.entry((plain.clone(), substance.clone())).or_insert(layer);
                assert_eq!(known, layer, "{ebp}: {} wears {substance} from two slices of {plain}", sub.name);
            }
            let Some(path) = resolve_prop_rgt(&vfs, &plain) else { continue };
            if sets_seen.insert(path.clone()) {
                let bytes = vfs.read(&path).expect("substance set reads");
                let slices = RgtTexture::parse_layers(&bytes).expect("substance set decodes");
                assert_eq!(slices.len(), 6, "{path}");
                assert!(slices.iter().all(|s| (s.width, s.height) == (slices[0].width, slices[0].height)));
                assert!(slices.iter().all(texture_is_gpu_safe), "{path}: every slice uploads");
            }
        }
    }
    assert!(sets_seen.len() >= 3, "several substance sets were checked: {sets_seen:?}");
}

/// Screenshot 3 (the pine clump): half of the needle cards drew near-black. Leaf cards are
/// lit by a sky-facing normal and drawn from both sides; mirrored on the back face it
/// pointed into the ground. No card of a pine's crown is left in ambient light now, and
/// the crown is as full as the retail cards make it.
#[test]
fn m80_pine_needle_cards_are_lit_from_both_sides() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    for ebp in ["grove_pine_l_01_spring", "pine_l_02", "pine_s_russia_02_spring"] {
        let model = drawn(&vfs, &index, ebp).unwrap_or_else(|| panic!("{ebp} draws"));
        let cards = |i: usize| model.submeshes[i].group_name == "scatter_cards";
        assert!(
            model.submeshes.iter().any(|s| s.group_name == "scatter_cards"),
            "{ebp}: needle cards are expanded to their authored size"
        );
        let now = shoot(&vfs, ebp, &model, View::RTS);
        now.save(&format!("m80_{ebp}_rts"));
        let before = shoot_mirroring_leaf_backs(&vfs, ebp, &model, View::RTS);
        let (n, dark) = now.unlit_share(cards);
        let (_, dark_before) = before.unlit_share(cards);
        assert!(n > 400, "{ebp}: needle cards show from the RTS camera ({n} px)");
        assert!(dark < 0.02, "{ebp}: {:.0}% of needle-card pixels are unlit", dark * 100.0);
        assert!(
            dark_before > 0.15,
            "{ebp}: the mirrored back faces were the dark cards ({:.0}%)",
            dark_before * 100.0
        );
    }
    // The grove's crowns: needles cover a good share of the upper half of its side view,
    // not bare trunks with a few tufts.
    let model = drawn(&vfs, &index, "grove_pine_l_01_spring").expect("grove draws");
    let side = shoot(&vfs, "grove_pine_l_01_spring", &model, View::SIDE);
    let crown = side.coverage(0.0..0.5);
    assert!(crown > 0.12, "grove crown coverage {crown:.3}");
}

#[test]
fn m80_leaf_card_backs_keep_the_sky_facing_normal() {
    // Leaf cards: two-sided, never mirrored.
    assert!(!back_faces_mirror_normal(true, true, PropAlpha::LeafCard));
    // Alpha-tested bark and branch cards keep real normals, so their backs mirror.
    assert!(back_faces_mirror_normal(true, true, PropAlpha::AlphaTestedWood));
    // Thin non-foliage cutouts (fences, clotheslines) too.
    assert!(back_faces_mirror_normal(true, false, PropAlpha::LeafCard));
    // One-sided materials have no back to light.
    assert!(!back_faces_mirror_normal(false, false, PropAlpha::Opaque));
}

#[test]
fn m80_texture_slice_marks_round_trip() {
    let dif = r"art\environment\buildings\eastern_rural\shared_textures\substances\substance_eastern_rural_dif";
    assert_eq!(layer_tex_ref(dif, 0), dif);
    let marked = layer_tex_ref(dif, 3);
    assert!(marked.ends_with("substance_eastern_rural@3_dif"), "{marked}");
    assert_eq!(split_layer_tex_ref(&marked), (dif.to_string(), 3));
    // The mark sits before the kind suffix, so a marked normal map still reads as one.
    let nrm = layer_tex_ref("a/b/substance_eastern_rural_nrm.rgt", 5);
    assert_eq!(nrm, "a/b/substance_eastern_rural@5_nrm.rgt");
    assert!(is_normal_map_path(&nrm));
    assert_eq!(split_layer_tex_ref(&nrm), ("a/b/substance_eastern_rural_nrm.rgt".to_string(), 5));
    // Unmarked references and stray marks in a folder name are left alone.
    assert_eq!(split_layer_tex_ref("a/b/c_dif"), ("a/b/c_dif".to_string(), 0));
    assert_eq!(split_layer_tex_ref("a@2/b/c_dif"), ("a@2/b/c_dif".to_string(), 0));
}
