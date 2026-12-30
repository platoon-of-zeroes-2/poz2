use super::*;
use crate::rgt::{decode_bc3_alpha, RgtPixelFormat, RgtTexture};

/// Numbers that look random and are the same on every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u8
    }
}

/// `side` × `side` texels of soft slopes in every channel, each its own way, with a little grain.
fn slopes(side: u32) -> Vec<u8> {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut out = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let (u, v) = (x as f32 / side as f32, y as f32 / side as f32);
            let waves = [u, v, 0.5 + 0.5 * (u * 9.0).sin() * v, 0.5 + 0.5 * (v * 7.0).cos()];
            out.extend(waves.map(|w| (w * 247.0) as u8 + dice.next() % 8));
        }
    }
    out
}

fn decoded(format: RgtPixelFormat, side: u32, data: Vec<u8>) -> Vec<u8> {
    RgtTexture { width: side, height: side, format, data }.decode_rgba8()
}

/// Root of the mean square difference of the channels `which`.
fn off(a: &[u8], b: &[u8], which: std::ops::Range<usize>) -> f64 {
    assert_eq!(a.len(), b.len());
    let n = a.len() / 4 * which.len();
    let sum: f64 = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .flat_map(|(a, b)| which.clone().map(move |c| f64::from(a[c].abs_diff(b[c])).powi(2)))
        .sum();
    (sum / n as f64).sqrt()
}

/// BC7 read back by the letter of the format: the two modes the encoder writes.
fn decode_bc7(data: &[u8], side: u32) -> Vec<u8> {
    let side = side as usize;
    let mut out = vec![0; side * side * 4];
    for (n, block) in data.as_chunks::<16>().0.iter().enumerate() {
        let all = u128::from_le_bytes(*block);
        let mut at = 0;
        let mut take = |bits: u32| {
            let v = (all >> at) as u32 & ((1 << bits) - 1);
            at += bits;
            v
        };
        let mode = all.trailing_zeros();
        take(mode + 1);
        let texels: Vec<[u8; 4]> = match mode {
            6 => {
                let mut ends = [[0u32; 4]; 2];
                for c in 0..4 {
                    for end in &mut ends {
                        end[c] = take(7) << 1;
                    }
                }
                for end in &mut ends {
                    let p = take(1);
                    end.iter_mut().for_each(|v| *v |= p);
                }
                (0..16)
                    .map(|i| {
                        let w = WEIGHTS_4[take(if i == 0 { 3 } else { 4 }) as usize];
                        std::array::from_fn(|c| ((ends[0][c] * (64 - w) + ends[1][c] * w + 32) / 64) as u8)
                    })
                    .collect()
            }
            5 => {
                let turn = take(2) as usize;
                let mut ends = [[0u32; 4]; 2];
                for c in 0..3 {
                    for end in &mut ends {
                        let v = take(7);
                        end[c] = v << 1 | v >> 6;
                    }
                }
                for end in &mut ends {
                    end[3] = take(8);
                }
                let colour: [u32; 16] = std::array::from_fn(|i| take(if i == 0 { 1 } else { 2 }));
                let single: [u32; 16] = std::array::from_fn(|i| take(if i == 0 { 1 } else { 2 }));
                (0..16)
                    .map(|i| {
                        let mut t: [u8; 4] = std::array::from_fn(|c| {
                            let w = WEIGHTS_2[if c == 3 { single[i] } else { colour[i] } as usize];
                            ((ends[0][c] * (64 - w) + ends[1][c] * w + 32) / 64) as u8
                        });
                        if turn > 0 {
                            t.swap(3, turn - 1);
                        }
                        t
                    })
                    .collect()
            }
            _ => panic!("the encoder writes no blocks of mode {mode}"),
        };
        let across = side.div_ceil(4);
        for (i, t) in texels.iter().enumerate() {
            let (x, y) = (n % across * 4 + i % 4, n / across * 4 + i / 4);
            if x < side && y < side {
                out[(y * side + x) * 4..][..4].copy_from_slice(t);
            }
        }
    }
    out
}

#[test]
fn every_level_of_a_chain_has_the_bytes_the_card_wants() {
    for side in [1, 2, 3, 4, 5, 8, 12, 64] {
        let picture = slopes(side);
        let blocks = (side.div_ceil(4) * side.div_ceil(4)) as usize;
        assert_eq!(encode_bc1(&picture, side, side).len(), blocks * 8);
        for encode in [encode_bc3, encode_bc5, encode_bc7] {
            assert_eq!(encode(&picture, side, side).len(), blocks * 16);
        }
    }
    let wide = slopes(8);
    assert_eq!(encode_bc1(&wide, 32, 2).len(), 8 * 8, "a level that is flatter than a block");
    assert!(encode_bc7(&wide, 64, 64).is_empty(), "too few texels");
    assert!(encode_bc1(&[], 0, 0).is_empty());
}

#[test]
fn colour_comes_back_near_to_what_it_was() {
    let picture = slopes(64);
    let bc1 = decoded(RgtPixelFormat::Bc1, 64, encode_bc1(&picture, 64, 64));
    assert!(off(&picture, &bc1, 0..3) < 5.0, "{}", off(&picture, &bc1, 0..3));
    assert!(bc1.as_chunks::<4>().0.iter().all(|t| t[3] == 255), "no holes in an opaque picture");
    let bc3 = decoded(RgtPixelFormat::Bc3, 64, encode_bc3(&picture, 64, 64));
    assert!(off(&picture, &bc3, 0..3) < 5.0);
    assert!(off(&picture, &bc3, 3..4) < 1.5, "{}", off(&picture, &bc3, 3..4));
}

/// A picture of one colour stays that colour, within a step: no tint on flat ground or snow.
#[test]
fn one_colour_keeps_its_tint() {
    for colour in [[0, 0, 0], [255, 255, 255], [128, 128, 128], [200, 190, 170], [17, 99, 241], [1, 2, 3]] {
        let picture: Vec<u8> = [colour[0], colour[1], colour[2], 255].repeat(16);
        let back = decoded(RgtPixelFormat::Bc1, 4, encode_bc1(&picture, 4, 4));
        for t in back.as_chunks::<4>().0 {
            for c in 0..3 {
                assert!(t[c].abs_diff(colour[c]) <= 1, "{colour:?} came back as {t:?}");
            }
        }
        assert_eq!(decode_bc7(&encode_bc7(&picture, 4, 4), 4).len(), picture.len());
        assert!(off(&picture, &decode_bc7(&encode_bc7(&picture, 4, 4), 4), 0..4) <= 1.0);
    }
}

/// What a card's own encoder gave is found again by this one, or as good.
#[test]
fn colours_that_were_in_blocks_before_lose_next_to_nothing() {
    let once = decoded(RgtPixelFormat::Bc1, 64, encode_bc1(&slopes(64), 64, 64));
    let twice = decoded(RgtPixelFormat::Bc1, 64, encode_bc1(&once, 64, 64));
    assert!(off(&once, &twice, 0..3) < 1.0, "{}", off(&once, &twice, 0..3));
}

#[test]
fn two_channels_keep_a_normal() {
    let picture = slopes(64);
    let data = encode_bc5(&picture, 64, 64);
    let mut back = Vec::new();
    for block in data.as_chunks::<16>().0 {
        let (x, y) = (decode_bc3_alpha(&block[..8]), decode_bc3_alpha(&block[8..]));
        back.push((x, y));
    }
    let mut worst = 0;
    for y in 0..64 {
        for x in 0..64 {
            let (bx, by) = &back[y / 4 * 16 + x / 4];
            let (i, t) = (y % 4 * 4 + x % 4, &picture[(y * 64 + x) * 4..]);
            worst = worst.max(bx[i].abs_diff(t[0])).max(by[i].abs_diff(t[1]));
        }
    }
    assert!(worst <= 3, "{worst}");
    // The middle, which is a normal straight up, is met exactly.
    let flat: Vec<u8> = [128, 128, 255, 255].repeat(16);
    let block = encode_bc5(&flat, 4, 4);
    assert_eq!(decode_bc3_alpha(&block[..8]), [128; 16]);
    assert_eq!(decode_bc3_alpha(&block[8..]), [128; 16]);
}

#[test]
fn four_channels_with_little_in_common_stay_apart() {
    let picture = slopes(64);
    let back = decode_bc7(&encode_bc7(&picture, 64, 64), 64);
    assert!(off(&picture, &back, 0..4) < 4.0, "{}", off(&picture, &back, 0..4));

    // One channel of noise beside steady ones is what the turned blocks are for.
    let mut dice = Dice(77);
    for noisy in 0..4 {
        let picture: Vec<u8> = (0..16 * 16)
            .flat_map(|_| {
                let mut t = [90, 160, 30, 255];
                t[noisy] = if dice.next() < 128 { 20 } else { 220 };
                t
            })
            .collect();
        let back = decode_bc7(&encode_bc7(&picture, 16, 16), 16);
        assert!(off(&picture, &back, 0..4) < 1.5, "channel {noisy}: {}", off(&picture, &back, 0..4));
    }
}

/// The colours of a BC3 block are the same ones once they stand alone, however its end points lie.
#[test]
fn colours_taken_out_of_a_bc3_block_stay_what_they_were() {
    let mut dice = Dice(31);
    for round in 0..200 {
        let mut block: [u8; 16] = std::array::from_fn(|_| dice.next());
        if round % 10 == 0 {
            // Both end points alike: BC1 would have a hole there.
            (block[10], block[11]) = (block[8], block[9]);
        }
        let alone = four_colours(block[8..].try_into().unwrap());
        let (whole, alone) = (decoded(RgtPixelFormat::Bc3, 4, block.to_vec()), decoded(RgtPixelFormat::Bc1, 4, alone.to_vec()));
        assert_eq!(off(&whole, &alone, 0..3), 0.0);
        assert!(alone.as_chunks::<4>().0.iter().all(|t| t[3] == 255));
    }
}

/// Every block there can be has a sound mode and all its bits.
#[test]
fn noise_does_not_break_a_block() {
    let mut dice = Dice(5);
    let noise: Vec<u8> = (0..64 * 64 * 4).map(|_| dice.next()).collect();
    assert_eq!(decode_bc7(&encode_bc7(&noise, 64, 64), 64).len(), noise.len());
    let bc3 = decoded(RgtPixelFormat::Bc3, 64, encode_bc3(&noise, 64, 64));
    assert!(off(&noise, &bc3, 3..4) < 12.0);
}

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

/// The chain in the files is whole: each level half the one before, down to a single texel.
#[test]
fn retail_mip_chains_unpack_from_the_full_size_down() {
    let Some(vfs) = live_vfs() else { return };
    let mut seen = 0;
    let files = vfs.iter().map(|e| e.vfs_path.clone()).filter(|p| p.ends_with("_dif.rgt"));
    for path in files.step_by(97).take(60) {
        let Ok(bytes) = vfs.read(&path) else { continue };
        let Ok(top) = RgtTexture::parse(&bytes) else { continue };
        let levels = RgtTexture::parse_levels(&bytes).unwrap();
        assert_eq!((levels[0].width, levels[0].height), (top.width, top.height));
        assert_eq!(levels[0].data, top.data, "{path}: mip 0 is what `parse` gives");
        for pair in levels.windows(2) {
            assert_eq!(pair[1].width, (pair[0].width / 2).max(1), "{path}");
            assert_eq!(pair[1].data.len(), pair[1].format.level_bytes(pair[1].width, pair[1].height));
        }
        seen += 1;
    }
    assert!(seen > 0);
}

#[test]
fn a_byte_is_rounded_as_the_library_does_it() {
    let edges = (0..=256).flat_map(|n| [n as f32 - 0.5, n as f32]).flat_map(|v| [v.next_down(), v, v.next_up()]);
    let others = (0..=u32::MAX).step_by(65_521).map(f32::from_bits);
    for v in edges.chain(others) {
        assert_eq!(to_byte(v), v.round().clamp(0.0, 255.0) as u8, "{v}");
    }
}
