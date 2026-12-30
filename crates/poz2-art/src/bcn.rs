//! Block compression on the CPU: BC1, BC3, BC5 and BC7 from RGBA8 pictures.
//!
//! Most retail textures are BC1 and BC3 already and go to the graphics card as they are
//! ([`crate::RgtTexture::parse_levels`]). This is for what POZ2 makes out of them (normals of two
//! channels, occlusion / roughness / metal maps, leaf atlases with their edges bled) and for
//! retail's few uncompressed ones. A block is 4 × 4 texels: 8 bytes in BC1, 16 in the others,
//! where RGBA8 takes 64.
//!
//! * BC1: opaque colour, two 5:6:5 end points and two steps between them.
//! * BC3: the same with an alpha channel of its own, eight steps.
//! * BC5: two channels of eight steps each, for the X and Y of a normal.
//! * BC7: modes 5 and 6 of its eight. Sixteen steps along one line through RGBA, or four steps of
//!   colour with one channel apart, whichever is nearer: for channels that have little to do with
//!   each other.
//!
//! Every function takes `width × height` texels, row by row, and gives the blocks the same way.
//! Sides that are no multiple of four repeat their last texel.

use std::sync::OnceLock;

type Block = [[u8; 4]; 16];

/// The byte nearest to `v`: the same as `v.round().clamp(0.0, 255.0) as u8`, for which most
/// processors a build has to run on need a call into a library, at every texel.
#[inline]
pub fn to_byte(v: f32) -> u8 {
    let whole = v as u8;
    // A half goes up. At 255 there is no more to go to.
    whole.saturating_add(u8::from(v - f32::from(whole) >= 0.5))
}

/// Blocks along a side of `n` texels.
pub fn blocks_along(n: u32) -> u32 {
    n.max(1).div_ceil(4)
}

/// Opaque colour, 8 bytes a block. Alpha is not looked at.
pub fn encode_bc1(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    each_block(rgba, width, height, colour_block)
}

/// Colour and alpha, 16 bytes a block.
pub fn encode_bc3(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    each_block(rgba, width, height, |b| join(channel_block(&channel(b, 3)), colour_block(b)))
}

/// The red and the green channel, 16 bytes a block.
pub fn encode_bc5(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    each_block(rgba, width, height, |b| join(channel_block(&channel(b, 0)), channel_block(&channel(b, 1))))
}

/// All four channels, 16 bytes a block.
pub fn encode_bc7(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    each_block(rgba, width, height, bc7_block)
}

fn each_block<const N: usize>(rgba: &[u8], width: u32, height: u32, encode: impl Fn(&Block) -> [u8; N]) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return Vec::new();
    }
    let texels = rgba.as_chunks::<4>().0;
    let mut out = Vec::with_capacity(w.div_ceil(4) * h.div_ceil(4) * N);
    for top in (0..h).step_by(4) {
        for left in (0..w).step_by(4) {
            let block: Block =
                std::array::from_fn(|i| texels[(top + i / 4).min(h - 1) * w + (left + i % 4).min(w - 1)]);
            out.extend_from_slice(&encode(&block));
        }
    }
    out
}

fn join(first: [u8; 8], second: [u8; 8]) -> [u8; 16] {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&first);
    out[8..].copy_from_slice(&second);
    out
}

fn channel(block: &Block, c: usize) -> [u8; 16] {
    block.map(|t| t[c])
}

// ---------------------------------------------------------------------------------------
// One channel (BC4: the alpha of BC3, each half of BC5)
// ---------------------------------------------------------------------------------------

/// Eight even steps from the least to the greatest value.
fn channel_block(v: &[u8; 16]) -> [u8; 8] {
    let (lo, hi) = v.iter().fold((255, 0), |(lo, hi), x| (x.min(&lo).to_owned(), x.max(&hi).to_owned()));
    let mut out = [hi, lo, 0, 0, 0, 0, 0, 0];
    if hi == lo {
        // The first end point is every texel's.
        return out;
    }
    let span = u32::from(hi - lo);
    let mut bits = 0u64;
    for (i, x) in v.iter().enumerate() {
        let step = (u32::from(x - lo) * 14 + span) / (2 * span);
        // 0 and 1 are the end points, 2.. run down from the greater.
        let code = match step {
            7 => 0,
            0 => 1,
            s => 8 - s,
        };
        bits |= u64::from(code) << (3 * i);
    }
    out[2..].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

// ---------------------------------------------------------------------------------------
// Colour (BC1, and BC3's second half)
// ---------------------------------------------------------------------------------------

type V3 = [f32; 3];

fn dot3(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `v` (0..=255) in the 5:6:5 steps of a colour end point.
fn to_565(v: V3) -> u16 {
    let q = |x: f32, top: f32| u16::from(to_byte(x.clamp(0.0, 255.0) * top / 255.0));
    q(v[0], 31.0) << 11 | q(v[1], 63.0) << 5 | q(v[2], 31.0)
}

fn from_565(c: u16) -> V3 {
    crate::rgt::rgb565_to_rgb8(c).map(f32::from)
}

/// For a channel of `top + 1` steps, the two end points whose mix of two to one comes nearest to
/// each byte.
fn flat_table(top: u32) -> Box<[(u16, u16); 256]> {
    let expand = |q: u32| if top == 31 { q << 3 | q >> 2 } else { q << 2 | q >> 4 };
    Box::new(std::array::from_fn(|want| {
        let mut best = (u32::MAX, (0, 0));
        for a in 0..=top {
            for b in 0..=top {
                let (ea, eb) = (expand(a), expand(b));
                let off = ((2 * ea + eb) / 3).abs_diff(want as u32);
                // Cards round the mix each in their own way: end points close together keep them near.
                let cost = off * 100 + ea.abs_diff(eb);
                if cost < best.0 {
                    best = (cost, (a as u16, b as u16));
                }
            }
        }
        best.1
    }))
}

/// A block of one colour, nearer to it than any end point is.
fn flat_colour([r, g, b, _]: [u8; 4]) -> [u8; 8] {
    static FIVE: OnceLock<Box<[(u16, u16); 256]>> = OnceLock::new();
    static SIX: OnceLock<Box<[(u16, u16); 256]>> = OnceLock::new();
    let (five, six) = (FIVE.get_or_init(|| flat_table(31)), SIX.get_or_init(|| flat_table(63)));
    let (r, g, b) = (five[r as usize], six[g as usize], five[b as usize]);
    let (c0, c1) = (r.0 << 11 | g.0 << 5 | b.0, r.1 << 11 | g.1 << 5 | b.1);
    // Every texel takes two parts of `c0` and one of `c1`.
    colour_bytes(c0, c1, [2; 16])
}

/// The bytes of a colour block, turned round where need be: with the first end point the greater
/// the block has four colours, else three and a hole.
fn colour_bytes(c0: u16, c1: u16, codes: [u8; 16]) -> [u8; 8] {
    let (c0, c1, flip) = match c0.cmp(&c1) {
        std::cmp::Ordering::Less => (c1, c0, 1),
        std::cmp::Ordering::Equal => (c0, c1, 0),
        std::cmp::Ordering::Greater => (c0, c1, 0),
    };
    let codes = if c0 == c1 { [0; 16] } else { codes };
    let bits = codes.iter().enumerate().fold(0u32, |bits, (i, code)| bits | u32::from(code ^ flip) << (2 * i));
    let mut out = [0; 8];
    out[..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..].copy_from_slice(&bits.to_le_bytes());
    out
}

/// The colour half of a BC2 or BC3 block as a BC1 block of the same colours. In the former it
/// always has four of them, in the latter only with the first end point the greater.
pub fn four_colours(block: [u8; 8]) -> [u8; 8] {
    let [a, b, c, d, bits @ ..] = block;
    let (c0, c1) = (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]));
    let bits = u32::from_le_bytes(bits);
    colour_bytes(c0, c1, std::array::from_fn(|i| (bits >> (2 * i) & 3) as u8))
}

/// Whether a BC1 block leaves some of its texels clear.
pub fn has_holes(block: [u8; 8]) -> bool {
    let [a, b, c, d, bits @ ..] = block;
    let bits = u32::from_le_bytes(bits);
    u16::from_le_bytes([a, b]) <= u16::from_le_bytes([c, d]) && bits & (bits >> 1) & 0x5555_5555 != 0
}

/// The nearest of the four colours for each texel, and how far off all of them are together.
fn colour_codes(texels: &[V3; 16], c0: u16, c1: u16) -> ([u8; 16], f32) {
    let (a, b) = (from_565(c0), from_565(c1));
    let mix = |t: f32| -> V3 { std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t) };
    let palette = [a, b, mix(1.0 / 3.0), mix(2.0 / 3.0)];
    let mut off = 0.0;
    let codes = texels.map(|t| {
        let mut best = (f32::MAX, 0);
        for (code, p) in palette.iter().enumerate() {
            let d: V3 = std::array::from_fn(|c| t[c] - p[c]);
            let far = dot3(d, d);
            if far < best.0 {
                best = (far, code as u8);
            }
        }
        off += best.0;
        best.1
    });
    (codes, off)
}

fn colour_block(block: &Block) -> [u8; 8] {
    if block.iter().all(|t| t[..3] == block[0][..3]) {
        return flat_colour(block[0]);
    }
    let texels: [V3; 16] = block.map(|t| [f32::from(t[0]), f32::from(t[1]), f32::from(t[2])]);
    let (mean, axis) = main_axis(&texels);
    let along = texels.map(|t| dot3(std::array::from_fn(|c| t[c] - mean[c]), axis));
    let (lo, hi) = along.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let at = |t: f32| -> V3 { std::array::from_fn(|c| mean[c] + axis[c] * t) };
    let (mut c0, mut c1) = (to_565(at(hi)), to_565(at(lo)));
    let (mut codes, mut off) = colour_codes(&texels, c0, c1);
    // End points that suit the texels' choice best, then the choice again.
    for _ in 0..3 {
        let Some((a, b)) = refit(&texels, &codes.map(|c| [0.0, 1.0, 1.0 / 3.0, 2.0 / 3.0][c as usize])) else { break };
        let (n0, n1) = (to_565(a), to_565(b));
        let (new, new_off) = colour_codes(&texels, n0, n1);
        if new_off >= off {
            break;
        }
        (c0, c1, codes, off) = (n0, n1, new, new_off);
    }
    if c0 == c1 {
        // All of it within one step of 5:6:5.
        return flat_colour([to_byte(mean[0]), to_byte(mean[1]), to_byte(mean[2]), 255]);
    }
    colour_bytes(c0, c1, codes)
}

/// The middle of `texels` and the direction they spread in most.
fn main_axis<const N: usize>(texels: &[[f32; N]; 16]) -> ([f32; N], [f32; N]) {
    let mean: [f32; N] = std::array::from_fn(|c| texels.iter().map(|t| t[c]).sum::<f32>() / 16.0);
    let mut spread = [[0.0f32; N]; N];
    for t in texels {
        let d: [f32; N] = std::array::from_fn(|c| t[c] - mean[c]);
        for (row, x) in spread.iter_mut().zip(d) {
            for (cell, y) in row.iter_mut().zip(d) {
                *cell += x * y;
            }
        }
    }
    // The channel that varies most is never at a right angle to the answer.
    let widest = (0..N).max_by(|a, b| spread[*a][*a].total_cmp(&spread[*b][*b])).unwrap_or(0);
    let mut axis = spread[widest];
    for _ in 0..6 {
        let next: [f32; N] = std::array::from_fn(|r| (0..N).map(|c| spread[r][c] * axis[c]).sum());
        let length = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if length < 1e-6 {
            break;
        }
        axis = next.map(|v| v / length);
    }
    let length = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length < 1e-6 {
        return (mean, std::array::from_fn(|c| if c == widest { 1.0 } else { 0.0 }));
    }
    (mean, axis.map(|v| v / length))
}

/// The two ends that come nearest to `texels` when each lies at its `share` of the way from the
/// first to the second. `None` when they all lie at one place.
#[allow(clippy::type_complexity)]
fn refit<const N: usize>(texels: &[[f32; N]; 16], share: &[f32; 16]) -> Option<([f32; N], [f32; N])> {
    let (mut aa, mut ab, mut bb) = (0.0f32, 0.0f32, 0.0f32);
    let (mut at, mut bt) = ([0.0f32; N], [0.0f32; N]);
    for (t, s) in texels.iter().zip(share) {
        let (a, b) = (1.0 - s, *s);
        aa += a * a;
        ab += a * b;
        bb += b * b;
        for c in 0..N {
            at[c] += a * t[c];
            bt[c] += b * t[c];
        }
    }
    let det = aa * bb - ab * ab;
    if det.abs() < 1e-4 {
        return None;
    }
    let a = std::array::from_fn(|c| ((at[c] * bb - bt[c] * ab) / det).clamp(0.0, 255.0));
    let b = std::array::from_fn(|c| ((bt[c] * aa - at[c] * ab) / det).clamp(0.0, 255.0));
    Some((a, b))
}

// ---------------------------------------------------------------------------------------
// BC7
// ---------------------------------------------------------------------------------------

/// Sixty-fourths of the way from the first to the second end point, for indices of two bits...
const WEIGHTS_2: [u32; 4] = [0, 21, 43, 64];
/// ...and of four.
const WEIGHTS_4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn blend(a: u8, b: u8, weight: u32) -> u8 {
    ((u32::from(a) * (64 - weight) + u32::from(b) * weight + 32) >> 6) as u8
}

/// The bits of a block, from the lowest up.
#[derive(Default)]
struct Bits {
    value: u128,
    used: u32,
}

impl Bits {
    fn put(&mut self, value: u32, bits: u32) {
        self.value |= u128::from(value) << self.used;
        self.used += bits;
    }

    /// Sixteen indices of `bits` each; the first has its top bit left out, as it is always 0.
    fn put_indices(&mut self, indices: &[u8; 16], bits: u32) {
        for (i, index) in indices.iter().enumerate() {
            self.put(u32::from(*index), if i == 0 { bits - 1 } else { bits });
        }
    }

    fn block(self) -> [u8; 16] {
        debug_assert_eq!(self.used, 128);
        self.value.to_le_bytes()
    }
}

/// Together, about one step in every channel of every texel: nothing to look further for.
const GOOD_ENOUGH: u32 = 64;

fn bc7_block(block: &Block) -> [u8; 16] {
    let mut best = mode_6(block);
    if best.1 > GOOD_ENOUGH {
        // One channel apart from the rest: alpha itself, or the one that alpha changes places with.
        for apart in 0..4 {
            if let Some(new) = mode_5(block, apart, best.1) {
                best = new;
            }
        }
    }
    best.0
}

/// Ends of the line through `texels`, from the least to the greatest.
fn line<const N: usize>(texels: &[[f32; N]; 16]) -> ([f32; N], [f32; N]) {
    let (mean, axis) = main_axis(texels);
    let along = texels.map(|t| (0..N).map(|c| (t[c] - mean[c]) * axis[c]).sum::<f32>());
    let (lo, hi) = along.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let at = |t: f32| std::array::from_fn(|c| (mean[c] + axis[c] * t).clamp(0.0, 255.0));
    (at(lo), at(hi))
}

/// The step of `palette` nearest to each texel, and how far off they are together. One step at a
/// time against all the texels, channel by channel, which the processor does several at once.
fn nearest<const N: usize, const P: usize>(texels: &[[u8; N]; 16], palette: &[[u8; N]; P]) -> ([u8; 16], u32) {
    let channels: [[i16; 16]; N] = std::array::from_fn(|c| texels.map(|t| i16::from(t[c])));
    let (mut least, mut step) = ([i32::MAX; 16], [0i32; 16]);
    for (i, p) in palette.iter().enumerate() {
        let mut far = [0i32; 16];
        for (channel, p) in channels.iter().zip(p) {
            for (far, t) in far.iter_mut().zip(channel) {
                // At most 255 squared, which 16 bits hold without a sign.
                let d = *t - i16::from(*p);
                *far += i32::from(d.wrapping_mul(d) as u16);
            }
        }
        for ((least, step), far) in least.iter_mut().zip(&mut step).zip(far) {
            let nearer = far < *least;
            *least = if nearer { far } else { *least };
            *step = if nearer { i as i32 } else { *step };
        }
    }
    (step.map(|i| i as u8), least.iter().sum::<i32>() as u32)
}

/// All four channels on one line of sixteen steps, end points of 7 bits and one shared by the
/// four channels of each.
fn mode_6(block: &Block) -> ([u8; 16], u32) {
    let texels: [[f32; 4]; 16] = block.map(|t| t.map(f32::from));
    let quantize = |v: [f32; 4]| -> ([u8; 4], u8) {
        let with = |p: u8| v.map(|x| to_byte((x - f32::from(p)) / 2.0).min(127) << 1 | p);
        let off = |q: [u8; 4]| q.iter().zip(v).map(|(q, x)| (f32::from(*q) - x).powi(2)).sum::<f32>();
        let (even, odd) = (with(0), with(1));
        if off(even) <= off(odd) { (even, 0) } else { (odd, 1) }
    };
    let attempt = |(a, b): ([f32; 4], [f32; 4])| {
        let (a, b) = (quantize(a), quantize(b));
        let palette: [[u8; 4]; 16] =
            std::array::from_fn(|i| std::array::from_fn(|c| blend(a.0[c], b.0[c], WEIGHTS_4[i])));
        let (indices, off) = nearest(block, &palette);
        (a, b, indices, off)
    };
    let mut best = attempt(line(&texels));
    for _ in 0..2 {
        let share = best.2.map(|i| WEIGHTS_4[i as usize] as f32 / 64.0);
        let Some(ends) = refit(&texels, &share).filter(|_| best.3 > 0) else { break };
        let new = attempt(ends);
        if new.3 >= best.3 {
            break;
        }
        best = new;
    }
    let (mut a, mut b, mut indices, off) = best;
    if indices[0] >= 8 {
        (a, b) = (b, a);
        indices = indices.map(|i| 15 - i);
    }
    let mut bits = Bits::default();
    bits.put(1 << 6, 7);
    for c in 0..4 {
        bits.put(u32::from(a.0[c] >> 1), 7);
        bits.put(u32::from(b.0[c] >> 1), 7);
    }
    bits.put(u32::from(a.1), 1);
    bits.put(u32::from(b.1), 1);
    bits.put_indices(&indices, 4);
    (bits.block(), off)
}

/// Three channels on a line of four steps, and the channel `apart` on four steps of its own. `None`
/// when that is no nearer than `beat`.
fn mode_5(block: &Block, apart: usize, beat: u32) -> Option<([u8; 16], u32)> {
    // The channel apart changes places with alpha.
    let turned = block.map(|mut t| {
        t.swap(apart, 3);
        t
    });
    // This one is quick, and by itself often further off already than all of `beat`.
    let single: [[u8; 1]; 16] = turned.map(|t| [t[3]]);
    let mut ends = single.iter().fold((255, 0), |(lo, hi), v| (v[0].min(lo), v[0].max(hi)));
    let palette: [[u8; 1]; 4] = std::array::from_fn(|i| [blend(ends.0, ends.1, WEIGHTS_2[i])]);
    let (mut steps, single_off) = nearest(&single, &palette);
    if single_off >= beat {
        return None;
    }
    let colour: [[u8; 3]; 16] = turned.map(|t| [t[0], t[1], t[2]]);
    let texels: [[f32; 3]; 16] = colour.map(|t| t.map(f32::from));
    let quantize = |v: [f32; 3]| v.map(|x| {
        let q = to_byte(x * 127.0 / 255.0);
        q << 1 | q >> 6
    });
    let attempt = |(a, b): (V3, V3)| {
        let (a, b) = (quantize(a), quantize(b));
        let palette: [[u8; 3]; 4] = std::array::from_fn(|i| std::array::from_fn(|c| blend(a[c], b[c], WEIGHTS_2[i])));
        let (indices, off) = nearest(&colour, &palette);
        (a, b, indices, off)
    };
    let mut best = attempt(line(&texels));
    let share = best.2.map(|i| WEIGHTS_2[i as usize] as f32 / 64.0);
    if let Some(ends) = refit(&texels, &share).filter(|_| best.3 > 0) {
        let new = attempt(ends);
        if new.3 < best.3 {
            best = new;
        }
    }
    if best.3 + single_off >= beat {
        return None;
    }
    let (mut a, mut b, mut indices, _) = best;
    if indices[0] >= 2 {
        (a, b) = (b, a);
        indices = indices.map(|i| 3 - i);
    }

    if steps[0] >= 2 {
        ends = (ends.1, ends.0);
        steps = steps.map(|i| 3 - i);
    }

    let mut bits = Bits::default();
    bits.put(1 << 5, 6);
    bits.put((apart as u32 + 1) % 4, 2);
    for c in 0..3 {
        bits.put(u32::from(a[c] >> 1), 7);
        bits.put(u32::from(b[c] >> 1), 7);
    }
    bits.put(u32::from(ends.0), 8);
    bits.put(u32::from(ends.1), 8);
    bits.put_indices(&indices, 2);
    bits.put_indices(&steps, 2);
    Some((bits.block(), best.3 + single_off))
}

#[cfg(test)]
#[path = "bcn_tests.rs"]
mod tests;
