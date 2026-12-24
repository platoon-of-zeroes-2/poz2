//! Retail ground stamps (`data/art/stamps/*.stamp`).
//!
//! A stamp is a small piece of map: the worn ground a structure stands on. Nearly every base
//! building, bunker and emplacement lays its own when it is placed (`apply_stamp_action`), and
//! the starting bases of the US Forces and the British lay one for their whole yard, with the
//! buildings, racks, sandbags and litter that stand in it.
//!
//! Everything here is in the engine's axes, the way the map loads (`z = -z_relic`). A relic
//! heading of 0 is an engine heading of half a turn ([`STAMP_YAW`]), so a stamp as read lies
//! the way an entity drawn at that heading lays it; [`turned`] lays it for any other.

use poz2_chunky::{Chunk, ChunkyFile};

use crate::Result;

/// Heading (radians, `0` faces `+Z`) of the entity a stamp as read belongs to.
pub const STAMP_YAW: f32 = std::f32::consts::PI;

/// One retail stamp.
#[derive(Debug, Clone, Default)]
pub struct Stamp {
    /// Ground paint, in file order.
    pub splats: Vec<StampSplat>,
    /// Paths, wheel tracks and duckboards, over every splat.
    pub tracks: Vec<StampTrack>,
    /// What stands on it.
    pub objects: Vec<StampObject>,
}

/// A picture laid on the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct StampSplat {
    /// Splat texture stem, as the map's own ground decals name theirs.
    pub texture: String,
    pub x: f32,
    pub z: f32,
    pub width: f32,
    pub depth: f32,
    /// Turn in radians, from `+X` toward `+Z`.
    pub turn: f32,
    /// Blue, green, red and opacity.
    pub tint: [u8; 4],
    /// A splat with a higher number lies over one with a lower: on the ranked maps the other
    /// way round would hide small splats under large ones six times as often.
    pub order: u32,
}

/// A strip laid along a curve.
#[derive(Debug, Clone, PartialEq)]
pub struct StampTrack {
    pub texture: String,
    /// Texels of the strip per metre along the curve.
    pub texels_per_m: f32,
    /// `(x, z, width)` of each control point.
    pub points: Vec<[f32; 3]>,
    /// `(how far along, 0 to 1; blue, green, red and opacity)`, in order.
    pub shades: Vec<(f32, [u8; 4])>,
    /// Higher over lower, counted apart from the splats.
    pub order: u32,
}

impl StampTrack {
    /// Colour and opacity `t` (0 to 1) of the way along: red, green, blue, alpha.
    pub fn shade_at(&self, t: f32) -> [f32; 4] {
        let rgba = |c: [u8; 4]| [c[2], c[1], c[0], c[3]].map(|v| f32::from(v) / 255.0);
        let next = self.shades.iter().position(|s| s.0 >= t);
        match next {
            None => self.shades.last().map_or([1.0; 4], |s| rgba(s.1)),
            Some(0) => rgba(self.shades[0].1),
            Some(i) => {
                let ((t0, a), (t1, b)) = (self.shades[i - 1], self.shades[i]);
                let k = (t - t0) / (t1 - t0).max(1e-6);
                let (a, b) = (rgba(a), rgba(b));
                std::array::from_fn(|c| a[c] + (b[c] - a[c]) * k)
            }
        }
    }
}

/// An entity standing on the stamp.
#[derive(Debug, Clone, PartialEq)]
pub struct StampObject {
    /// Its blueprint, without folders (`aef_mg_nest_aef_base`).
    pub blueprint: String,
    /// Its model below `data/`, forward slashes, no extension.
    pub model: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Heading in radians, `0` facing `+Z`.
    pub yaw: f32,
}

impl Stamp {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let file = ChunkyFile::parse(bytes)?;
        let mut out = Self::default();
        for chunk in &file.chunks {
            out.collect(chunk);
        }
        Ok(out)
    }

    fn collect(&mut self, chunk: &Chunk<'_>) {
        match chunk.id_str() {
            "SPLT" => self.splats.extend(parse_splat(chunk.data)),
            "ENTY" => self.objects.extend(parse_object(chunk.data)),
            "SPLN" => self.tracks.extend(chunk.find_child("DATA").and_then(|d| parse_track(d.data))),
            _ => {
                for child in &chunk.children {
                    self.collect(child);
                }
            }
        }
    }
}

/// Where a point of a stamp lies about its own middle when an entity drawn at heading `yaw`
/// lays it.
pub fn turned([x, z]: [f32; 2], yaw: f32) -> [f32; 2] {
    let (sin, cos) = (yaw - STAMP_YAW).sin_cos();
    [x * cos + z * sin, z * cos - x * sin]
}

/// Little-endian reader that ends quietly at the end of the data.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn word(&mut self) -> Option<[u8; 4]> {
        self.take(4)?.try_into().ok()
    }

    fn count(&mut self) -> Option<usize> {
        let n = u32::from_le_bytes(self.word()?) as usize;
        (n <= 4096).then_some(n)
    }

    fn number(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.word()?)).filter(|v| v.is_finite())
    }

    fn numbers<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.number()?;
        }
        Some(out)
    }

    fn text(&mut self) -> Option<String> {
        let n = self.count()?;
        Some(String::from_utf8_lossy(self.take(n)?).trim_end_matches('\0').to_string())
    }
}

/// `DATA SPLT`: texture, then middle, size, turn, tint, two flags and order. The map's own
/// `RCSP/SPLT` has one more number in front and the flags behind the order.
fn parse_splat(data: &[u8]) -> Option<StampSplat> {
    let mut b = Bytes(data);
    let texture = b.text()?;
    let [x, z, width, depth, turn] = b.numbers()?;
    let tint = b.word()?;
    b.take(2)?;
    let order = u32::from_le_bytes(b.word()?);
    Some(StampSplat { texture, x, z: -z, width, depth, turn: -turn, tint, order })
}

/// `FOLD SPLN / DATA DATA`: the control points, their widths and their (unused) heights as
/// three lists, then the texture, its density and the shades along the strip.
fn parse_track(data: &[u8]) -> Option<StampTrack> {
    let mut b = Bytes(data);
    let n = b.count()?;
    let at: Vec<[f32; 2]> = (0..n).map(|_| b.numbers()).collect::<Option<_>>()?;
    let mut list = || -> Option<Vec<f32>> { (0..b.count()?).map(|_| b.number()).collect() };
    let widths = list()?;
    let _heights = list()?;
    let _one = b.word()?;
    let texture = b.text()?;
    let texels_per_m = b.number()?;
    let shades = (0..b.count()?).map(|_| Some((b.number()?, b.word()?))).collect::<Option<_>>()?;
    let order = b.take(2).and_then(|_| b.word()).map_or(0, u32::from_le_bytes);
    if n < 2 || widths.len() != n {
        return None;
    }
    let points = at.iter().zip(&widths).map(|(p, w)| [p[0], -p[1], *w]).collect();
    Some(StampTrack { texture, texels_per_m, points, shades, order })
}

/// `DATA ENTY`: a flag, the blueprint, the model, the three axes and the place.
fn parse_object(data: &[u8]) -> Option<StampObject> {
    let mut b = Bytes(data);
    b.take(1)?;
    let blueprint = b.text()?;
    let model = b.text()?;
    let m: [f32; 12] = b.numbers()?;
    let model = model.trim_start_matches("data:").replace('\\', "/").to_ascii_lowercase();
    Some(StampObject {
        blueprint: blueprint.rsplit('\\').next().unwrap_or_default().to_string(),
        model,
        x: m[9],
        y: m[10],
        z: -m[11],
        // The third axis is where it faces; its z turns with the map's.
        yaw: m[6].atan2(-m[8]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEG: f32 = std::f32::consts::PI / 180.0;

    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u32).to_le_bytes());
        out.extend(s.as_bytes());
    }

    fn numbers(out: &mut Vec<u8>, v: &[f32]) {
        v.iter().for_each(|v| out.extend(v.to_le_bytes()));
    }

    #[test]
    fn a_stamp_is_read_in_the_engines_axes() {
        let mut splat = Vec::new();
        text(&mut splat, "dirt\\pile");
        numbers(&mut splat, &[3.0, 5.0, 8.0, 6.0, 0.5]);
        splat.extend([1, 2, 3, 4]);
        splat.extend([1, 0]);
        splat.extend(7u32.to_le_bytes());
        let s = parse_splat(&splat).unwrap();
        assert_eq!((s.texture.as_str(), s.x, s.z, s.width, s.depth, s.turn), ("dirt\\pile", 3.0, -5.0, 8.0, 6.0, -0.5));
        assert_eq!((s.tint, s.order), ([1, 2, 3, 4], 7));
        assert!(parse_splat(&splat[..splat.len() - 5]).is_none(), "cut short");

        // Heading 90 degrees: the third axis lies along +x.
        let mut object = vec![1u8];
        text(&mut object, "races\\aef\\aef_barracks");
        text(&mut object, "Art\\Armies\\aef\\aef_barracks");
        numbers(&mut object, &[0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 4.0, 0.25, 9.0]);
        let o = parse_object(&object).unwrap();
        assert_eq!((o.blueprint.as_str(), o.model.as_str()), ("aef_barracks", "art/armies/aef/aef_barracks"));
        assert_eq!((o.x, o.y, o.z), (4.0, 0.25, -9.0));
        assert!((o.yaw - 90.0 * DEG).abs() < 1e-6, "{}", o.yaw);
    }

    #[test]
    fn a_track_fades_in_and_out() {
        let mut data = Vec::new();
        data.extend(2u32.to_le_bytes());
        numbers(&mut data, &[0.0, 1.0, 6.0, 1.5]);
        for v in [4.0f32, 0.0] {
            data.extend(2u32.to_le_bytes());
            numbers(&mut data, &[v, v]);
        }
        data.extend(1u32.to_le_bytes());
        text(&mut data, "wood\\boards");
        numbers(&mut data, &[32.0]);
        data.extend(3u32.to_le_bytes());
        for (t, a) in [(0.0f32, 0u8), (0.5, 255), (1.0, 0)] {
            data.extend(t.to_le_bytes());
            data.extend([10, 20, 30, a]);
        }
        data.extend([0, 0]);
        data.extend(9u32.to_le_bytes());
        let t = parse_track(&data).unwrap();
        assert_eq!(t.points, vec![[0.0, -1.0, 4.0], [6.0, -1.5, 4.0]]);
        assert_eq!((t.texels_per_m, t.order, t.shades.len()), (32.0, 9, 3));
        let mid = t.shade_at(0.25);
        assert!((mid[3] - 0.5).abs() < 1e-6 && (mid[0] - 30.0 / 255.0).abs() < 1e-6, "{mid:?}");
        assert_eq!((t.shade_at(-1.0)[3], t.shade_at(0.5)[3], t.shade_at(2.0)[3]), (0.0, 1.0, 0.0));
    }

    #[test]
    fn a_stamp_turns_with_the_building_that_lays_it() {
        // As read it belongs to an entity facing -Z.
        assert_eq!(turned([3.0, -5.0], STAMP_YAW), [3.0, -5.0]);
        // For one facing +Z everything lies half a turn round.
        let [x, z] = turned([3.0, -5.0], 0.0);
        assert!((x + 3.0).abs() < 1e-5 && (z - 5.0).abs() < 1e-5);
        // A quarter turn to the right carries what lay ahead (-Z) round to -X.
        let [x, z] = turned([0.0, -1.0], STAMP_YAW + 90.0 * DEG);
        assert!((x + 1.0).abs() < 1e-6 && z.abs() < 1e-6, "{x} {z}");
    }

    /// The two yards of the player's own game: what stands where, and the paint under it.
    #[test]
    fn the_retail_base_yards_are_read_whole() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return;
        };
        let vfs = poz2_vfs::Vfs::mount(&dir, "english").expect("mount");
        let read = |name: &str| {
            let path = format!("data/art/stamps/{name}.stamp");
            Stamp::parse(&vfs.read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).expect("a stamp")
        };
        let at = |s: &Stamp, blueprint: &str| {
            let o = s.objects.iter().find(|o| o.blueprint == blueprint).unwrap_or_else(|| panic!("{blueprint}"));
            (o.x, o.z, o.yaw / DEG)
        };
        let near = |a: (f32, f32, f32), b: (f32, f32, f32)| {
            (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01 && ((a.2 - b.2 + 540.0).rem_euclid(360.0) - 180.0).abs() < 0.2
        };

        let us = read("aefbasestamp");
        assert_eq!((us.splats.len(), us.tracks.len()), (58, 0));
        assert!(near(at(&us, "rifle_command_mp"), (-4.48, 4.76, -90.2)), "{:?}", at(&us, "rifle_command_mp"));
        assert_eq!(us.objects.iter().filter(|o| o.model.ends_with("aef_sandbagwall")).count(), 8);
        assert_eq!(us.objects.iter().filter(|o| o.model.ends_with("aef_weapon_rack")).count(), 4);
        assert_eq!(us.objects.iter().filter(|o| o.blueprint == "aef_mg_nest_aef_base").count(), 2);

        let british = read("british_base");
        assert_eq!((british.splats.len(), british.tracks.len()), (77, 21));
        assert!(near(at(&british, "british_hq_truck_mp"), (0.99, -5.63, 180.0)));
        assert!(near(at(&british, "british_building_1_unbuilt_mp"), (-10.98, 0.47, 180.0)));
        assert!(near(at(&british, "british_building_2_unbuilt_mp"), (11.70, 3.21, 0.0)));
        assert_eq!(british.tracks.iter().filter(|t| t.texture.contains("trench_boards")).count(), 8);
        // Splats are numbered in twos, tracks in ones, each on their own.
        assert!(british.splats.iter().chain(&us.splats).all(|s| s.order % 2 == 0 && s.order < 5_000), "{:?}", british.splats[0]);
        assert_eq!(british.tracks.iter().map(|t| t.order).max(), Some(377));
        for t in &british.tracks {
            assert!(t.points.len() >= 4 && t.shades.len() >= 4 && t.shades[0].0 == 0.0, "{t:?}");
            assert!(t.shades.windows(2).all(|w| w[0].0 <= w[1].0) && t.shade_at(0.0)[3] == 0.0, "{t:?}");
        }

        // One building's own patch lies round its middle.
        for name in ["soviet_hq", "german_bb1", "west_german_hq", "german_bunker"] {
            let s = read(name);
            assert!((8..40).contains(&s.splats.len()), "{name}: {}", s.splats.len());
            assert!(s.splats.iter().all(|p| p.x.hypot(p.z) < 8.0 && p.width > 1.0 && !p.texture.is_empty()), "{name}");
        }
    }
}
