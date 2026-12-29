//! What a scenario's `.sgb` paints on its ground that `poz2_map::ScenarioMap` does not carry:
//! the colour ramp along every road strip (`RCST/COLS`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use poz2_map::{ScenarioMap, TerrainSpline};
use poz2_vfs::{Vfs, normalize_vfs_path};

/// One stop of a road strip's colour ramp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StripKey {
    /// Share of the strip's length, 0 at its first control point.
    pub at: f32,
    /// What the strip's texture is multiplied by, in linear light, and its opacity.
    pub rgba: [f32; 4],
}

impl StripKey {
    /// As a strip of a stamp has it: the share, and `[B, G, R, A]`.
    pub(crate) fn as_shade(self) -> (f32, [u8; 4]) {
        (self.at, [2, 1, 0, 3].map(|k| (self.rgba[k] * 255.0).round() as u8))
    }
}

/// The ramp at `at` of the way along the strip. A strip without stops is laid as it is.
pub(crate) fn strip_colour(keys: &[StripKey], at: f32) -> [f32; 4] {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else { return [1.0; 4] };
    if at <= first.at {
        return first.rgba;
    }
    for pair in keys.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if at <= b.at {
            let t = (at - a.at) / (b.at - a.at).max(1e-6);
            return std::array::from_fn(|k| a.rgba[k] + (b.rgba[k] - a.rgba[k]) * t);
        }
    }
    last.rgba
}

struct Strip {
    stem: String,
    points: usize,
    start: Option<(f32, f32)>,
    keys: Vec<StripKey>,
}

/// See the module. Empty for a map that has no `.sgb` in the archives.
#[derive(Default)]
pub(crate) struct ScenarioPaint {
    strips: Vec<Strip>,
}

impl ScenarioPaint {
    /// The paint of `map`, read once.
    pub(crate) fn of(vfs: &Vfs, map: &ScenarioMap) -> Arc<Self> {
        static READ: OnceLock<Mutex<HashMap<String, Arc<ScenarioPaint>>>> = OnceLock::new();
        if map.vfs_base.is_empty() {
            return Arc::default();
        }
        // A mod may put another map under the same name.
        let key = format!("{} {} {}", map.vfs_base, map.terrain_splines.len(), map.heightfield.heights.len());
        let read = READ.get_or_init(Mutex::default);
        if let Some(hit) = read.lock().ok().and_then(|r| r.get(&key).cloned()) {
            return hit;
        }
        let paint = Arc::new(match vfs.read(&format!("{}.sgb", map.vfs_base)) {
            Ok(sgb) => Self::parse(&sgb),
            Err(_) => Self::default(),
        });
        if let Ok(mut read) = read.lock() {
            read.insert(key, paint.clone());
        }
        paint
    }

    fn parse(sgb: &[u8]) -> Self {
        let Some(root) = Chunks::of_file(sgb) else { return Self::default() };
        let find = |path: &[&[u8; 4]]| path.iter().try_fold(root, |at, id| at.child(id));
        let mut strips = Vec::new();
        if let Some(rcst) = find(&[b"SCEN", b"GEWD", b"TERR", b"TTEX", b"COMP", b"RCST"]) {
            // `SDTA`, `COLS` and `STSP` follow one another, once for every strip.
            for (id, body) in rcst {
                match &id {
                    b"SDTA" => strips.push(Strip { stem: strip_stem(body), points: 0, start: None, keys: Vec::new() }),
                    b"COLS" => {
                        if let (Some(strip), Some(data)) = (strips.last_mut(), rcst.within(body).child(b"DATA")) {
                            strip.keys = strip_keys(data.bytes).unwrap_or_default();
                        }
                    }
                    b"STSP" => {
                        if let (Some(strip), Some(data)) = (strips.last_mut(), rcst.within(body).child(b"DATA")) {
                            strip.points = u32_at(data.bytes, 0).unwrap_or(0) as usize;
                            strip.start = f32_at(data.bytes, 4).zip(f32_at(data.bytes, 8));
                        }
                    }
                    _ => {}
                }
            }
        }
        Self { strips }
    }

    /// The colour ramps of `splines`, in their order. `ScenarioMap` leaves out strips it cannot
    /// read, so each is looked up by its texture and its first point, not by its number.
    pub(crate) fn ramps(&self, splines: &[TerrainSpline]) -> Vec<Vec<StripKey>> {
        let mut next = 0;
        splines
            .iter()
            .map(|spline| {
                let stem = normalize_vfs_path(&spline.texture_stem);
                let same = |strip: &Strip| {
                    strip.points == spline.points.len()
                        && strip.stem == stem
                        && spline.points.first().zip(strip.start).is_some_and(|(p, (x, z))| p.x == x && p.z == -z)
                };
                match self.strips[next..].iter().position(same) {
                    Some(k) => {
                        next += k + 1;
                        self.strips[next - 1].keys.clone()
                    }
                    None => Vec::new(),
                }
            })
            .collect()
    }
}

fn strip_stem(sdta: &[u8]) -> String {
    let name = u32_at(sdta, 4).and_then(|n| sdta.get(8..8usize.checked_add(n as usize)?)).unwrap_or(&[]);
    normalize_vfs_path(&String::from_utf8_lossy(name))
}

/// `COLS/DATA`: a count, then as many stops: a share of the length and a `D3DCOLOR`
/// (`[B, G, R, A]` in memory, as the decals' tint). The game's own minimaps show the colour
/// multiplied into the texture in linear light.
fn strip_keys(data: &[u8]) -> Option<Vec<StripKey>> {
    let count = u32_at(data, 0)? as usize;
    let stops = data.get(4..)?;
    if stops.len() != count.checked_mul(8)? {
        return None;
    }
    let mut keys: Vec<StripKey> = stops
        .as_chunks::<8>()
        .0
        .iter()
        .filter_map(|stop| {
            let at = f32_at(stop, 0).filter(|t| t.is_finite())?.clamp(0.0, 1.0);
            Some(StripKey { at, rgba: [6, 5, 4, 7].map(|k| f32::from(stop[k]) / 255.0) })
        })
        .collect();
    keys.sort_by(|a, b| a.at.total_cmp(&b.at));
    Some(keys)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(data: &[u8], at: usize) -> Option<f32> {
    u32_at(data, at).map(f32::from_bits)
}

/// The chunks that lie side by side in `bytes` of a Relic Chunky file.
#[derive(Clone, Copy)]
struct Chunks<'a> {
    bytes: &'a [u8],
    header: usize,
}

impl<'a> Chunks<'a> {
    fn of_file(file: &'a [u8]) -> Option<Self> {
        if !file.starts_with(b"Relic Chunky\r\n\x1a\0") {
            return None;
        }
        let (start, header) = (u32_at(file, 24)? as usize, u32_at(file, 28)? as usize);
        (header >= 20).then_some(Self { bytes: file.get(start..)?, header })
    }

    fn within(self, bytes: &'a [u8]) -> Self {
        Self { bytes, header: self.header }
    }

    fn child(self, id: &[u8; 4]) -> Option<Self> {
        self.into_iter().find(|(name, _)| name == id).map(|(_, body)| self.within(body))
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = ([u8; 4], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let id = self.bytes.get(4..8)?.try_into().ok()?;
        let (size, name) = (u32_at(self.bytes, 12)? as usize, u32_at(self.bytes, 16)? as usize);
        let start = self.header.checked_add(name)?;
        let end = start.checked_add(size)?;
        let body = self.bytes.get(start..end)?;
        self.bytes = &self.bytes[end..];
        Some((id, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = [kind.as_slice(), id].concat();
        for v in [1, body.len() as u32, 0, 0, 0] {
            out.extend(v.to_le_bytes());
        }
        out.extend(body);
        out
    }

    fn strip(stem: &str, stops: &[(f32, [u8; 4])], points: &[(f32, f32)]) -> Vec<u8> {
        let mut sdta = [3u32.to_le_bytes(), (stem.len() as u32).to_le_bytes()].concat();
        sdta.extend(stem.as_bytes());
        sdta.extend([0; 14]);
        let mut cols = (stops.len() as u32).to_le_bytes().to_vec();
        for (at, colour) in stops {
            cols.extend(at.to_le_bytes());
            cols.extend(colour);
        }
        let mut stsp = (points.len() as u32).to_le_bytes().to_vec();
        points.iter().for_each(|(x, z)| stsp.extend([x.to_le_bytes(), z.to_le_bytes()].concat()));
        [
            chunk(b"DATA", b"SDTA", &sdta),
            chunk(b"FOLD", b"COLS", &chunk(b"DATA", b"DATA", &cols)),
            chunk(b"FOLD", b"STSP", &chunk(b"DATA", b"DATA", &stsp)),
        ]
        .concat()
    }

    fn folds(path: &[&[u8; 4]], body: Vec<u8>) -> Vec<u8> {
        path.iter().rev().fold(body, |body, id| chunk(b"FOLD", id, &body))
    }

    fn scenario() -> Vec<u8> {
        let strips = [
            strip("mud\\track", &[(0.0, [255, 255, 255, 0]), (1.0, [255; 4])], &[(1.0, 2.0), (3.0, 4.0)]),
            strip("stone\\Road", &[(0.0, [51, 102, 204, 0]), (0.5, [51, 102, 204, 255])], &[(5.0, 6.0), (7.0, 8.0)]),
        ]
        .concat();
        let gewd = folds(&[b"TERR", b"TTEX", b"COMP", b"RCST"], strips);
        let mut file = b"Relic Chunky\r\n\x1a\0".to_vec();
        for v in [3u32, 1, 36, 28, 1] {
            file.extend(v.to_le_bytes());
        }
        file.extend(folds(&[b"SCEN", b"GEWD"], gewd));
        file
    }

    fn spline(stem: &str, x: f32, z: f32) -> TerrainSpline {
        let point = |x, z| poz2_map::TerrainSplinePoint { x, z, width: 4.0, y_offset: 0.0 };
        TerrainSpline { texture_stem: stem.into(), tex_scale: 32.0, points: vec![point(x, z), point(x + 2.0, z - 2.0)] }
    }

    #[test]
    fn a_strip_finds_its_own_colour_ramp() {
        let paint = ScenarioPaint::parse(&scenario());
        // The map reader dropped the first strip; engine Z is the file's turned round.
        let ramps = paint.ramps(&[spline("stone\\road", 5.0, -6.0), spline("stone\\road", 9.0, 9.0)]);
        assert_eq!(ramps[0].len(), 2);
        assert!(ramps[1].is_empty(), "no strip starts there");
        // Blue comes first in the file.
        let [r, g, b, a] = strip_colour(&ramps[0], 0.25);
        assert!((r - 0.8).abs() < 1e-6 && (g - 0.4).abs() < 1e-6 && (b - 0.2).abs() < 1e-6, "{r} {g} {b}");
        assert!((a - 0.5).abs() < 1e-6, "{a}");
        assert_eq!(strip_colour(&ramps[0], 0.9)[3], 1.0, "the last stop holds to the end");
        assert_eq!(strip_colour(&[], 0.3), [1.0; 4]);
    }

    #[test]
    fn a_broken_file_paints_nothing() {
        let whole = scenario();
        for cut in [0, 10, 40, 90, whole.len() / 2, whole.len() - 1] {
            let paint = ScenarioPaint::parse(&whole[..cut]);
            assert!(paint.ramps(&[spline("stone\\road", 5.0, -6.0)]).len() == 1);
        }
    }
}
