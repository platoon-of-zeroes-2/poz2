use std::collections::HashMap;

use poz2_chunky::{Chunk, ChunkKind, ChunkyFile};

use crate::{ArtError, Result};

/// A single bone animation channel decoded from a CoH2 `.rga` `DATA:CHRC` chunk.
///
/// Keyframe timestamps are normalized to `[0.0, 1.0]` over the parent clip's `duration`.
/// Rotations are stored as unit quaternions `[qx, qy, qz, qw]` in the bone's local
/// column-vector coordinate space (matching `glam::Quat::from_xyzw` directly), already
/// mirrored into engine model space ([`crate::relic_quat_to_engine`]) like the `.rgm`
/// skeleton.
#[derive(Debug, Clone)]
pub struct RgaChannel {
    pub times: Vec<f32>,
    pub rotations: Vec<[f32; 4]>,
    pub translations: Option<Vec<[f32; 3]>>,
}

impl RgaChannel {
    /// Sample the channel at normalized time `u` in `[0.0, 1.0]`.
    pub fn sample(&self, u: f32) -> ([f32; 4], Option<[f32; 3]>) {
        let n = self.rotations.len();
        if n == 0 {
            return ([0.0, 0.0, 0.0, 1.0], None);
        }
        if n == 1 || self.times.len() != n {
            return (
                self.rotations[0],
                self.translations.as_ref().and_then(|t| t.first().copied()),
            );
        }

        let u = u.clamp(0.0, 1.0);
        if u <= self.times[0] {
            return (
                self.rotations[0],
                self.translations.as_ref().map(|t| t[0]),
            );
        }
        if u >= self.times[n - 1] {
            return (
                self.rotations[n - 1],
                self.translations.as_ref().map(|t| t[n - 1]),
            );
        }

        // Binary search for the first keyframe time > u
        let hi = self.times.partition_point(|&t| t <= u).clamp(1, n - 1);
        let lo = hi - 1;
        let t0 = self.times[lo];
        let t1 = self.times[hi];
        let alpha = if (t1 - t0).abs() > 1e-6 {
            ((u - t0) / (t1 - t0)).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let rot = quat_nlerp(self.rotations[lo], self.rotations[hi], alpha);
        let trans = self.translations.as_ref().map(|ts| {
            let a = ts[lo];
            let b = ts[hi];
            [
                a[0] + (b[0] - a[0]) * alpha,
                a[1] + (b[1] - a[1]) * alpha,
                a[2] + (b[2] - a[2]) * alpha,
            ]
        });
        (rot, trans)
    }
}

/// A decoded CoH2 skeletal animation clip from a `FOLD:ANIM` chunk inside an `.rga` archive.
#[derive(Debug, Clone)]
pub struct RgaClip {
    pub name: String,
    pub duration: f32,
    /// Map from lowercase bone name (stripped of leading `"bone:"`) to its channel.
    pub channels: HashMap<String, RgaChannel>,
}

/// Parser for Relic CoH2 `.rga` (`Relic Chunky` `FOLD:ANIM` -> `FOLD:CMPS` -> `DATA:INFO` + `DATA:CHRC`) files.
pub struct RgaArchive;

impl RgaArchive {
    /// Parse only the clips whose normalized names (lowercased, `\` -> `/`) match `wanted`.
    /// This skips decoding the ~1,000 unused clips in `basemotion.rga` / `rifle.rga`,
    /// loading a full soldier animation set in a few milliseconds.
    pub fn parse_filtered(bytes: &[u8], wanted: &[&str]) -> Result<HashMap<String, RgaClip>> {
        let chunky = ChunkyFile::parse(bytes)?;
        let wanted_norm: Vec<String> = wanted.iter().map(|s| normalize_clip_name(s)).collect();
        let mut out = HashMap::new();
        collect_clips(&chunky.chunks, Some(&wanted_norm), &mut out);
        Ok(out)
    }

    /// Parse every `FOLD:ANIM` clip present in the `.rga` archive.
    pub fn parse_all(bytes: &[u8]) -> Result<HashMap<String, RgaClip>> {
        let chunky = ChunkyFile::parse(bytes)?;
        let mut out = HashMap::new();
        collect_clips(&chunky.chunks, None, &mut out);
        Ok(out)
    }

    /// Parse a single `DATA:CHRC` v1 payload directly (useful for testing).
    pub fn parse_chrc(buf: &[u8]) -> Result<HashMap<String, RgaChannel>> {
        parse_chrc_inner(buf).ok_or_else(|| ArtError::InvalidRga("malformed DATA:CHRC chunk".into()))
    }
}

pub fn normalize_clip_name(name: &str) -> String {
    name.trim()
        .trim_end_matches('\0')
        .replace('\\', "/")
        .to_ascii_lowercase()
}

fn collect_clips(
    chunks: &[Chunk<'_>],
    wanted: Option<&[String]>,
    out: &mut HashMap<String, RgaClip>,
) {
    for chunk in chunks {
        if chunk.kind == ChunkKind::Fold && chunk.id_str() == "ANIM" {
            let norm = normalize_clip_name(&chunk.name);
            let keep = match wanted {
                Some(list) => list.iter().any(|w| w == &norm),
                None => true,
            };
            if keep
                && let Some(clip) = parse_anim_folder(chunk, &norm) {
                    out.insert(norm, clip);
                }
            continue;
        }
        if chunk.kind == ChunkKind::Fold {
            collect_clips(&chunk.children, wanted, out);
        }
    }
}

fn parse_anim_folder(anim: &Chunk<'_>, norm_name: &str) -> Option<RgaClip> {
    let mut duration = 1.0f32;
    let mut channels: Option<HashMap<String, RgaChannel>> = None;

    fn walk(
        chunk: &Chunk<'_>,
        duration: &mut f32,
        channels: &mut Option<HashMap<String, RgaChannel>>,
    ) {
        for child in &chunk.children {
            if child.kind == ChunkKind::Data && child.id_str() == "INFO" && child.data.len() >= 4 {
                let d = f32::from_le_bytes(child.data[0..4].try_into().unwrap_or([0; 4]));
                if d.is_finite() && d > 0.001 && d < 600.0 {
                    *duration = d;
                }
            } else if child.kind == ChunkKind::Data && child.id_str() == "CHRC" && channels.is_none()
            {
                *channels = parse_chrc_inner(child.data);
            } else if child.kind == ChunkKind::Fold {
                walk(child, duration, channels);
            }
        }
    }

    walk(anim, &mut duration, &mut channels);
    let channels = channels?;
    if channels.is_empty() {
        return None;
    }
    Some(RgaClip {
        name: norm_name.to_string(),
        duration,
        channels,
    })
}

fn parse_chrc_inner(buf: &[u8]) -> Option<HashMap<String, RgaChannel>> {
    if buf.len() < 8 {
        return None;
    }
    let mut pos = 0usize;
    let chan_count = read_u32(buf, &mut pos)? as usize;
    let _payload_bytes = read_u32(buf, &mut pos)? as usize;
    if chan_count == 0 || chan_count > 2048 {
        return None;
    }

    struct RawChan {
        bone_key: String,
        chan_type: u32,
        key_count: usize,
        start_off: usize,
        end_off: usize,
    }

    let mut headers = Vec::with_capacity(chan_count);
    for _ in 0..chan_count {
        let name_len = read_u32(buf, &mut pos)? as usize;
        if name_len > 512 || pos + name_len + 20 > buf.len() {
            return None;
        }
        let raw_name = String::from_utf8_lossy(&buf[pos..pos + name_len]);
        pos += name_len;
        let chan_type = read_u32(buf, &mut pos)?;
        let key_count = read_u32(buf, &mut pos)? as usize;
        let start_off = read_u32(buf, &mut pos)? as usize;
        let end_off = read_u32(buf, &mut pos)? as usize;
        let _scale = read_f32(buf, &mut pos)?;

        if let Some(stripped) = raw_name.strip_prefix("bone:") {
            headers.push(RawChan {
                bone_key: stripped.trim_end_matches('\0').to_ascii_lowercase(),
                chan_type,
                key_count,
                start_off,
                end_off,
            });
        }
    }

    let payload = &buf[pos..];
    let mut out = HashMap::with_capacity(headers.len());

    for h in headers {
        if h.key_count == 0 || h.start_off > h.end_off || h.end_off > payload.len() {
            continue;
        }
        let times_end = h.end_off + h.key_count * 4;
        if times_end > payload.len() {
            continue;
        }
        let raw: Vec<u32> = payload[h.start_off..h.end_off]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let keys = match h.chan_type {
            3 => whole_keys(&raw, h.key_count, false),
            4 => whole_keys(&raw, h.key_count, true),
            5 => packed_keys(&raw, h.key_count),
            _ => None,
        };
        let Some((mut rotations, mut translations)) = keys else {
            continue;
        };
        // Keys are mirrored into engine model space like the `.rgm` skeleton they
        // drive (`S R S`, `S t`), so the rest pose and every clip stay consistent.
        for q in &mut rotations {
            *q = crate::relic_quat_to_engine(normalize_quat(*q));
        }
        for t in translations.iter_mut().flatten() {
            *t = crate::relic_vec3_to_engine(*t);
        }

        let mut times = Vec::with_capacity(h.key_count);
        let mut tp = h.end_off;
        for _ in 0..h.key_count {
            let t = f32::from_le_bytes(payload[tp..tp + 4].try_into().ok()?);
            times.push(t);
            tp += 4;
        }

        out.insert(
            h.bone_key,
            RgaChannel {
                times,
                rotations,
                translations,
            },
        );
    }

    Some(out)
}

/// The rotations of a channel, one a key, and its places if it has any.
type Keys = (Vec<[f32; 4]>, Option<Vec<[f32; 3]>>);

/// Kinds 3 and 4: every key written out, `(qx, qy, qz, qw)` and with `placed`
/// `(tx, ty, tz)` after it.
fn whole_keys(raw: &[u32], keys: usize, placed: bool) -> Option<Keys> {
    let stride = if placed { 7 } else { 4 };
    let mut rotations = Vec::with_capacity(keys);
    let mut places = Vec::with_capacity(if placed { keys } else { 0 });
    for key in raw.get(..keys * stride)?.chunks(stride) {
        rotations.push(std::array::from_fn(|i| f32::from_bits(key[i])));
        if placed {
            places.push(std::array::from_fn(|i| f32::from_bits(key[4 + i])));
        }
    }
    Some((rotations, placed.then_some(places)))
}

/// Kind 5: a rotation packed into one word a key, at a place that does not change. Retail
/// stores most limbs of its longer clips this way.
///
/// Twelve floats come first: the first rotation, how far each of its four components goes at
/// most from one key to the next, and the place. A key says how it differs from the one
/// before it; the first is empty. Its top four bits are the signs of w, z, y and x, set for
/// plus. The other twenty-eight hold how far three of the components go, as fractions of
/// their reach, in the order x, y, z, w from the lowest bit up. The fourth, which moves least
/// and has a reach of nothing, follows from them, since a rotation has a length of one.
fn packed_keys(raw: &[u32], keys: usize) -> Option<Keys> {
    let words = raw.get(..12 + keys)?;
    let head: [f64; 12] = std::array::from_fn(|i| f64::from(f32::from_bits(words[i])));
    if !head[..11].iter().all(|f| f.is_finite()) {
        return None;
    }
    let mut q: [f64; 4] = std::array::from_fn(|i| head[i]);
    let reach: [f64; 4] = std::array::from_fn(|i| head[4 + i]);
    let implied = (1..4).fold(0, |least, i| if reach[i] < reach[least] { i } else { least });
    let bits = shared_bits(reach, implied);

    let mut rotations = Vec::with_capacity(keys);
    rotations.push(q.map(|c| c as f32));
    for &key in &words[13..] {
        let plus = |i: usize| key >> (28 + i) & 1 == 1;
        let mut at = 0;
        for i in 0..4 {
            if bits[i] == 0 {
                continue;
            }
            let full = (1u32 << bits[i]) - 1;
            let step = f64::from(key >> at & full) / f64::from(full) * reach[i];
            q[i] += if plus(i) { step } else { -step };
            at += bits[i];
        }
        let others: f64 = (0..4).filter(|&i| i != implied).map(|i| q[i] * q[i]).sum();
        let own = (1.0 - others).max(0.0).sqrt();
        q[implied] = if plus(implied) { own } else { -own };
        rotations.push(q.map(|c| c as f32));
    }
    let place = std::array::from_fn(|i| head[8 + i] as f32);
    Some((rotations, Some(vec![place; keys])))
}

/// How many of a packed key's twenty-eight bits each component gets: one after the other they
/// go to the one whose steps are the coarsest, so that in the end all are about as fine.
fn shared_bits(reach: [f64; 4], implied: usize) -> [u32; 4] {
    let mut bits = [0u32; 4];
    let coarse = |bits: &[u32; 4], i: usize| reach[i] / f64::from(1u32 << bits[i]);
    for _ in 0..28 {
        let mut next = usize::from(implied == 0);
        for i in next + 1..4 {
            if i != implied && coarse(&bits, i) > coarse(&bits, next) {
                next = i;
            }
        }
        bits[next] += 1;
    }
    bits
}

fn read_u32(buf: &[u8], pos: &mut usize) -> Option<u32> {
    if *pos + 4 > buf.len() {
        return None;
    }
    let v = u32::from_le_bytes(buf[*pos..*pos + 4].try_into().ok()?);
    *pos += 4;
    Some(v)
}

fn read_f32(buf: &[u8], pos: &mut usize) -> Option<f32> {
    if *pos + 4 > buf.len() {
        return None;
    }
    let v = f32::from_le_bytes(buf[*pos..*pos + 4].try_into().ok()?);
    *pos += 4;
    Some(v)
}

fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 1e-6 && len.is_finite() {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn quat_nlerp(a: [f32; 4], mut b: [f32; 4], t: f32) -> [f32; 4] {
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    normalize_quat([
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chrc_type3_and_type4_and_samples_cleanly() {
        let mut payload = Vec::new();
        // Channel 0: type 4 (2 keys: 56B values + 8B times = 64B)
        let c0_start = 0u32;
        for &(q, t) in &[
            ([0.0f32, 0.0, 0.0, 1.0], [0.0f32, 1.0, 0.0]),
            ([0.0f32, 0.70710677, 0.0, 0.70710677], [0.0f32, 0.5, 0.2]),
        ] {
            for f in q {
                payload.extend_from_slice(&f.to_le_bytes());
            }
            for f in t {
                payload.extend_from_slice(&f.to_le_bytes());
            }
        }
        let c0_end = payload.len() as u32;
        payload.extend_from_slice(&0.0f32.to_le_bytes());
        payload.extend_from_slice(&1.0f32.to_le_bytes());

        // Channel 1: type 3 (2 keys: 32B values + 8B times = 40B)
        let c1_start = payload.len() as u32;
        for q in [[0.0f32, 0.0, 0.0, 1.0], [0.0f32, 0.0, 0.0, 1.0]] {
            for f in q {
                payload.extend_from_slice(&f.to_le_bytes());
            }
        }
        let c1_end = payload.len() as u32;
        payload.extend_from_slice(&0.0f32.to_le_bytes());
        payload.extend_from_slice(&1.0f32.to_le_bytes());

        let mut chrc = Vec::new();
        chrc.extend_from_slice(&2u32.to_le_bytes());
        chrc.extend_from_slice(&(payload.len() as u32).to_le_bytes());

        for (name, ctype, kcnt, soff, eoff) in [
            ("bone:metarig_pelvis", 4u32, 2u32, c0_start, c0_end),
            ("bone:metarig_spine1", 3u32, 2u32, c1_start, c1_end),
        ] {
            chrc.extend_from_slice(&(name.len() as u32).to_le_bytes());
            chrc.extend_from_slice(name.as_bytes());
            chrc.extend_from_slice(&ctype.to_le_bytes());
            chrc.extend_from_slice(&kcnt.to_le_bytes());
            chrc.extend_from_slice(&soff.to_le_bytes());
            chrc.extend_from_slice(&eoff.to_le_bytes());
            chrc.extend_from_slice(&1.0f32.to_le_bytes());
        }
        chrc.extend_from_slice(&payload);

        let map = RgaArchive::parse_chrc(&chrc).expect("CHRC should parse");
        let pelvis = map.get("metarig_pelvis").expect("pelvis channel present");
        let (q_mid, t_mid) = pelvis.sample(0.5);
        let t_mid = t_mid.expect("type 4 has translation");
        assert!((t_mid[1] - 0.75).abs() < 1e-4);
        assert!((t_mid[2] - 0.10).abs() < 1e-4);
        let qlen = (q_mid[0].powi(2) + q_mid[1].powi(2) + q_mid[2].powi(2) + q_mid[3].powi(2)).sqrt();
        assert!((qlen - 1.0).abs() < 1e-4);

        let spine = map.get("metarig_spine1").expect("spine channel present");
        let (_, t_spine) = spine.sample(0.5);
        assert!(t_spine.is_none());
    }

    /// Packs `path` as retail packs a limb: each key is the step from what the reader will
    /// have made of the keys before it, so that the roundings do not add up.
    fn pack(path: &[[f64; 4]], place: [f32; 3]) -> Vec<u32> {
        let mut reach = [0.0f64; 4];
        for (a, b) in path.iter().zip(&path[1..]) {
            for i in 0..4 {
                reach[i] = reach[i].max((b[i] - a[i]).abs());
            }
        }
        let implied = (0..4).min_by(|&a, &b| reach[a].total_cmp(&reach[b])).unwrap();
        // The steps have to make good the last rounding too.
        let reach: [f64; 4] = std::array::from_fn(|i| if i == implied { 0.0 } else { f64::from((reach[i] * 1.02) as f32) });
        let bits = shared_bits(reach, implied);
        assert_eq!(bits.iter().sum::<u32>(), 28, "{bits:?}");
        let mut raw: Vec<u32> = path[0].iter().map(|c| (*c as f32).to_bits()).collect();
        raw.extend(reach.iter().map(|r| (*r as f32).to_bits()));
        raw.extend(place.iter().map(|t| t.to_bits()));
        raw.extend([0, 0]);
        let mut have = path[0].map(|c| f64::from(c as f32));
        for want in &path[1..] {
            let (mut key, mut at) = (0u32, 0);
            for i in 0..4 {
                if i == implied {
                    key |= u32::from(want[i] >= 0.0) << (28 + i);
                    continue;
                }
                let step = want[i] - have[i];
                key |= u32::from(step >= 0.0) << (28 + i);
                if bits[i] == 0 {
                    continue;
                }
                let full = f64::from((1u32 << bits[i]) - 1);
                let part = (step.abs() / reach[i] * full).round().min(full);
                key |= (part as u32) << at;
                at += bits[i];
                have[i] += part / full * reach[i] * step.signum();
            }
            raw.push(key);
        }
        raw
    }

    fn turned(axis: [f64; 3], angle: f64) -> [f64; 4] {
        let (s, c) = (angle / 2.0).sin_cos();
        [axis[0] * s, axis[1] * s, axis[2] * s, c]
    }

    /// M85: a limb packed into one word a key comes out as it went in, whichever of its
    /// components stands still, and through the turn at which the implied one changes sign.
    #[test]
    fn m85_packed_keys_unpack() {
        for (axis, from, sweep) in [
            ([0.6, 0.64, 0.48], 0.3, 1.8),
            ([1.0, 0.0, 0.0], -0.4, 1.1),
            ([0.0, 0.8, 0.6], 2.6, 1.4),
            ([0.0, 0.0, 1.0], 0.0, 0.0),
            ([0.36, 0.48, 0.8], -3.6, 1.0),
        ] {
            let path: Vec<[f64; 4]> = (0..60)
                .map(|k| turned(axis, from + sweep * (f64::from(k) * 0.11).sin()))
                .collect();
            let raw = pack(&path, [0.0, 0.25, 0.5]);
            let (rotations, places) = packed_keys(&raw, path.len()).unwrap();
            assert_eq!(rotations.len(), path.len());
            assert_eq!(places, Some(vec![[0.0, 0.25, 0.5]; path.len()]));
            for (k, (got, want)) in rotations.iter().zip(&path).enumerate() {
                let dot: f64 = (0..4).map(|i| f64::from(got[i]) * want[i]).sum();
                let off = 2.0 * dot.abs().min(1.0).acos();
                // Where the implied component passes nothing, its root magnifies the roundings.
                assert!(off < 0.05, "axis {axis:?} key {k}: {off} rad off");
            }
            assert!(packed_keys(&raw[..raw.len() - 1], path.len()).is_none(), "a key is missing");
        }
    }

    /// M85: retail's clips, read live. No channel of a bone is left out, and what is unpacked
    /// holds together: a rotation is as long as a rotation must be before anything is done
    /// about it, each part of a key uses its whole range somewhere in its channel, and a limb
    /// goes no further from one key to the next than its channel allows.
    #[test]
    fn m85_every_bone_of_retails_clips_is_read() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|dir| poz2_vfs::Vfs::mount(&dir, "english").ok())
        else {
            eprintln!("skipping: no CoH2 install");
            return;
        };
        fn each<'a>(chunks: &'a [Chunk<'a>], f: &mut dyn FnMut(&'a [u8])) {
            for c in chunks {
                if c.kind == ChunkKind::Data && c.id_str() == "CHRC" {
                    f(c.data);
                }
                each(&c.children, f);
            }
        }
        let (mut archives, mut bones, mut packed) = (0, 0, 0);
        for path in vfs.iter().map(|e| e.vfs_path.to_string()).filter(|p| p.ends_with(".rga")) {
            let Ok(bytes) = vfs.read(&path) else { continue };
            let Ok(chunky) = ChunkyFile::parse(&bytes) else { continue };
            archives += 1;
            each(&chunky.chunks, &mut |buf| {
                let Some(read) = parse_chrc_inner(buf) else { return };
                let mut pos = 0;
                let count = read_u32(buf, &mut pos).unwrap() as usize;
                pos += 4;
                let mut heads = Vec::new();
                for _ in 0..count {
                    let len = read_u32(buf, &mut pos).unwrap() as usize;
                    let name = String::from_utf8_lossy(&buf[pos..pos + len]).into_owned();
                    pos += len;
                    heads.push((name, std::array::from_fn::<_, 5, _>(|_| read_u32(buf, &mut pos).unwrap() as usize)));
                }
                for (name, [kind, keys, start, end, _]) in heads {
                    let Some(bone) = name.strip_prefix("bone:") else { continue };
                    bones += 1;
                    let bone = bone.trim_end_matches('\0').to_ascii_lowercase();
                    let got = read.get(&bone).unwrap_or_else(|| panic!("{path}: {name} (kind {kind}) is left out"));
                    assert_eq!(got.rotations.len(), got.times.len(), "{path}: {name}");
                    if kind != 5 {
                        continue;
                    }
                    packed += 1;
                    let raw: Vec<u32> = buf[pos + start..pos + end]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| u32::from_le_bytes(*b))
                        .collect();
                    let (rotations, _) = packed_keys(&raw, keys).unwrap();
                    let reach: [f64; 4] = std::array::from_fn(|i| f64::from(f32::from_bits(raw[4 + i])));
                    let implied = (1..4).fold(0, |least, i| if reach[i] < reach[least] { i } else { least });
                    let bits = shared_bits(reach, implied);
                    let mut at = 0;
                    for i in (0..4).filter(|&i| bits[i] > 0) {
                        let full = (1u32 << bits[i]) - 1;
                        let most = raw[13..].iter().map(|k| k >> at & full).max().unwrap();
                        assert!(most + 1 >= full, "{path}: {name}: component {i} goes to {most} of {full}");
                        at += bits[i];
                    }
                    let furthest = reach.iter().fold(0.0f64, |a, b| a.max(*b)) as f32;
                    for pair in rotations.windows(2) {
                        let long = pair[1].iter().map(|c| c * c).sum::<f32>();
                        assert!((long - 1.0).abs() < 0.002, "{path}: {name}: a rotation of length {long}");
                        for (i, (from, to)) in pair[0].iter().zip(&pair[1]).enumerate() {
                            let step = (to - from).abs();
                            assert!(step <= furthest + 0.002, "{path}: {name}: component {i} jumps {step} of {furthest}");
                        }
                    }
                }
            });
        }
        eprintln!("{archives} archives, {bones} channels of bones, {packed} of them packed");
        assert!(archives > 1000 && packed > 50_000, "{archives} archives, {packed} packed channels");
    }
}
