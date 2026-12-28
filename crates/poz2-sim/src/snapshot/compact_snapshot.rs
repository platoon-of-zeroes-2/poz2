//! Small snapshots that leave the map out.
//!
//! * **Compact snapshots.** On Langres the world snapshot is about 5.5 MB, 4.5 MB of it
//!   the static scenario. [`crate::SimWorld::snapshot_bytes_without_map`] writes a
//!   fingerprint of the static map and only the cover grid the match changes (crushed
//!   hedges, craters, sandbags), and packs the payload with a small LZ77 + range coder.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::cell::RefCell;

use poz2_map::{CoverGrid, ScenarioMap};
use serde::{Deserialize, Serialize};
use crate::SimWorld;

// ---- compact mapless snapshots ------------------------------------------------------------

/// First bytes of a compact (mapless, packed) world snapshot.
pub const COMPACT_SNAPSHOT_MAGIC: &[u8; 8] = b"OC2SNAPM";
/// Compact snapshot layout version.
pub const COMPACT_SNAPSHOT_VERSION: u32 = 1;
/// Header: magic, version, payload FNV-1a, unpacked length.
const COMPACT_HEADER_LEN: usize = 8 + 4 + 8 + 8;
/// Largest unpacked payload a compact snapshot may claim (guards a damaged header).
const COMPACT_MAX_RAW_LEN: u64 = 1 << 31;

/// How the world's scenario map field is written and read.
#[allow(
    clippy::large_enum_variant,
    reason = "one per thread, in a thread_local RefCell"
)]
enum MapCodec {
    Full,
    /// Write a fingerprint of the static map and its live cover grid.
    Elide,
    /// Read a stub, rebuilding the map from this one.
    Restore(Option<ScenarioMap>),
}

thread_local! {
    static MAP_CODEC: RefCell<MapCodec> = const { RefCell::new(MapCodec::Full) };
}

/// Sets the map codec for the current thread until dropped.
struct MapCodecScope;

impl MapCodecScope {
    fn enter(mode: MapCodec) -> Self {
        MAP_CODEC.with(|c| *c.borrow_mut() = mode);
        Self
    }

    /// Whether the restore map is still unused (the payload carried no map field).
    fn restore_unused(&self) -> bool {
        MAP_CODEC.with(|c| matches!(&*c.borrow(), MapCodec::Restore(Some(_))))
    }
}

impl Drop for MapCodecScope {
    fn drop(&mut self) {
        MAP_CODEC.with(|c| *c.borrow_mut() = MapCodec::Full);
    }
}

#[derive(Serialize)]
struct MapStubRef<'a> {
    fingerprint: u64,
    cover: &'a CoverGrid,
}

#[derive(Deserialize)]
struct MapStub {
    fingerprint: u64,
    cover: CoverGrid,
}

/// FNV-1a over everything of `map` but its cover grid: the parts of a scenario a match
/// never changes. Two peers holding the same scenario file agree on it.
pub fn static_map_fingerprint(map: &ScenarioMap) -> Result<u64, String> {
    let parts = (
        &map.vfs_base,
        &map.info,
        &map.heightfield,
        &map.impass,
        &map.territory,
        &map.placed_entities,
        &map.terrain_layers,
        &map.terrain_decals,
        &map.terrain_splines,
    );
    crate::snapshot::world_snapshot::codec::to_bytes(&parts)
        .map(|b| crate::fnv1a(&b))
        .map_err(|e| format!("map fingerprint: {e}"))
}

/// Serde for the world's `Arc<ScenarioMap>`: the whole map, unless a compact snapshot is
/// being written or read on this thread.
pub(crate) mod serde_world_map {
    use super::{MAP_CODEC, MapCodec, MapStub, MapStubRef, static_map_fingerprint};
    use poz2_map::ScenarioMap;
    use serde::{
        Deserialize, Deserializer, Serialize, Serializer, de::Error as _, ser::Error as _,
    };
    use std::sync::Arc;

    pub fn serialize<S: Serializer>(map: &Arc<ScenarioMap>, s: S) -> Result<S::Ok, S::Error> {
        let elide = MAP_CODEC.with(|c| matches!(&*c.borrow(), MapCodec::Elide));
        if elide {
            let fingerprint = static_map_fingerprint(map).map_err(S::Error::custom)?;
            MapStubRef {
                fingerprint,
                cover: &map.cover,
            }
            .serialize(s)
        } else {
            ScenarioMap::serialize(map, s)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<ScenarioMap>, D::Error> {
        let supplied = MAP_CODEC.with(|c| match &mut *c.borrow_mut() {
            MapCodec::Restore(slot) => Some(slot.take()),
            _ => None,
        });
        match supplied {
            None => ScenarioMap::deserialize(d).map(Arc::new),
            Some(None) => Err(D::Error::custom("compact snapshot: a second map field")),
            Some(Some(mut map)) => {
                let stub = MapStub::deserialize(d)?;
                let fingerprint = static_map_fingerprint(&map).map_err(D::Error::custom)?;
                if fingerprint != stub.fingerprint {
                    return Err(D::Error::custom(
                        "compact snapshot: the supplied map is not the snapshot's scenario",
                    ));
                }
                map.cover = stub.cover;
                Ok(Arc::new(map))
            }
        }
    }
}

impl SimWorld {
    /// The world snapshot without its static scenario map, packed: the bytes a host sends a
    /// reconnecting peer that already has the map. [`SimWorld::from_snapshot_bytes_with_map`]
    /// restores a world whose `state_hash` and every later step match this one's. The
    /// cover grid (the part of the map a match changes) travels in the snapshot; the rest is
    /// checked against the peer's map by fingerprint. The same world gives the same bytes.
    pub fn snapshot_bytes_without_map(&self) -> Result<Vec<u8>, String> {
        let raw = {
            let _scope = MapCodecScope::enter(MapCodec::Elide);
            let mut enc = crate::snapshot::world_snapshot::codec::Encoder::with_capacity(1 << 20);
            self.serialize(&mut enc)
                .map_err(|e| format!("compact snapshot: {e}"))?;
            enc.out
        };
        let packed = lz::compress(&raw);
        let mut out = Vec::with_capacity(COMPACT_HEADER_LEN + packed.len());
        out.extend_from_slice(COMPACT_SNAPSHOT_MAGIC);
        out.extend_from_slice(&COMPACT_SNAPSHOT_VERSION.to_le_bytes());
        out.extend_from_slice(&crate::fnv1a(&raw).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        out.extend_from_slice(&packed);
        Ok(out)
    }

    /// Rebuild a world from [`SimWorld::snapshot_bytes_without_map`] and the scenario `map`
    /// it was played on (as loaded from the archive). Fails when `map` is another scenario.
    pub fn from_snapshot_bytes_with_map(
        bytes: &[u8],
        map: ScenarioMap,
    ) -> Result<SimWorld, String> {
        if bytes.len() < COMPACT_HEADER_LEN || &bytes[..8] != COMPACT_SNAPSHOT_MAGIC {
            return Err("not an POZ2 compact world snapshot".into());
        }
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or_default());
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap_or_default());
        if version != COMPACT_SNAPSHOT_VERSION {
            return Err(format!(
                "compact snapshot version {version}, expected {COMPACT_SNAPSHOT_VERSION}"
            ));
        }
        let (sum, raw_len) = (word(12), word(20));
        if raw_len > COMPACT_MAX_RAW_LEN {
            return Err("compact snapshot claims an impossible size".into());
        }
        let raw = lz::decompress(&bytes[COMPACT_HEADER_LEN..], raw_len as usize)?;
        if crate::fnv1a(&raw) != sum {
            return Err("compact snapshot checksum mismatch".into());
        }
        crate::snapshot::world_snapshot::on_roomy_stack(move || {
            let scope = MapCodecScope::enter(MapCodec::Restore(Some(map)));
            let mut dec = crate::snapshot::world_snapshot::codec::Decoder::new(&raw);
            let world =
                SimWorld::deserialize(&mut dec).map_err(|e| format!("compact snapshot: {e}"))?;
            if !dec.is_empty() {
                return Err("compact snapshot has trailing bytes".into());
            }
            if scope.restore_unused() {
                return Err("compact snapshot carries no map field".into());
            }
            Ok(Box::new(world))
        })
    }
}

/// A small LZ77 coder with an adaptive binary range coder (the LZMA scheme, cut down):
/// literals coded in the context of the byte before, matches as gamma-coded lengths and
/// distances, and a repeat-last-distance match for strided tables.
pub(crate) mod lz {
    const MIN_MATCH: usize = 4;
    const MAX_MATCH: usize = 1 << 16;
    const WINDOW: usize = 1 << 21;
    const HASH_BITS: u32 = 17;
    const CHAIN: usize = 24;
    const PROB_INIT: u16 = 1024;
    const TOP: u32 = 1 << 24;

    struct Enc {
        low: u64,
        range: u32,
        cache: u8,
        cache_size: u64,
        out: Vec<u8>,
    }

    impl Enc {
        fn new(cap: usize) -> Self {
            Self {
                low: 0,
                range: u32::MAX,
                cache: 0,
                cache_size: 1,
                out: Vec::with_capacity(cap),
            }
        }

        fn shift_low(&mut self) {
            if self.low < 0xFF00_0000 || self.low >= 1 << 32 {
                let carry = (self.low >> 32) as u8;
                let mut temp = self.cache;
                loop {
                    self.out.push(temp.wrapping_add(carry));
                    temp = 0xFF;
                    self.cache_size -= 1;
                    if self.cache_size == 0 {
                        break;
                    }
                }
                self.cache = ((self.low >> 24) & 0xFF) as u8;
            }
            self.cache_size += 1;
            self.low = (self.low & 0x00FF_FFFF) << 8;
        }

        fn bit(&mut self, p: &mut u16, b: u32) {
            let bound = (self.range >> 11) * u32::from(*p);
            if b == 0 {
                self.range = bound;
                *p += (2048 - *p) >> 5;
            } else {
                self.low += u64::from(bound);
                self.range -= bound;
                *p -= *p >> 5;
            }
            while self.range < TOP {
                self.range <<= 8;
                self.shift_low();
            }
        }

        fn direct(&mut self, v: u32, n: u32) {
            for i in (0..n).rev() {
                self.range >>= 1;
                if (v >> i) & 1 == 1 {
                    self.low += u64::from(self.range);
                }
                while self.range < TOP {
                    self.range <<= 8;
                    self.shift_low();
                }
            }
        }

        fn tree(&mut self, probs: &mut [u16], v: u32, bits: u32) {
            let mut m = 1usize;
            for i in (0..bits).rev() {
                let b = (v >> i) & 1;
                self.bit(&mut probs[m], b);
                m = (m << 1) | b as usize;
            }
        }

        fn finish(mut self) -> Vec<u8> {
            for _ in 0..5 {
                self.shift_low();
            }
            self.out
        }
    }

    struct Dec<'a> {
        src: &'a [u8],
        pos: usize,
        range: u32,
        code: u32,
    }

    impl<'a> Dec<'a> {
        fn new(src: &'a [u8]) -> Self {
            let mut d = Self {
                src,
                pos: 0,
                range: u32::MAX,
                code: 0,
            };
            for _ in 0..5 {
                d.code = (d.code << 8) | d.byte();
            }
            d
        }

        fn byte(&mut self) -> u32 {
            let b = self.src.get(self.pos).copied().unwrap_or(0);
            self.pos += 1;
            u32::from(b)
        }

        fn bit(&mut self, p: &mut u16) -> u32 {
            let bound = (self.range >> 11) * u32::from(*p);
            let b = if self.code < bound {
                self.range = bound;
                *p += (2048 - *p) >> 5;
                0
            } else {
                self.code -= bound;
                self.range -= bound;
                *p -= *p >> 5;
                1
            };
            while self.range < TOP {
                self.range <<= 8;
                self.code = (self.code << 8) | self.byte();
            }
            b
        }

        fn direct(&mut self, n: u32) -> u32 {
            let mut v = 0u32;
            for _ in 0..n {
                self.range >>= 1;
                let b = if self.code >= self.range {
                    self.code -= self.range;
                    1
                } else {
                    0
                };
                v = (v << 1) | b;
                while self.range < TOP {
                    self.range <<= 8;
                    self.code = (self.code << 8) | self.byte();
                }
            }
            v
        }

        fn tree(&mut self, probs: &mut [u16], bits: u32) -> u32 {
            let mut m = 1usize;
            for _ in 0..bits {
                m = (m << 1) | self.bit(&mut probs[m]) as usize;
            }
            (m - (1 << bits)) as u32
        }
    }

    /// Adaptive probabilities shared by the coder and the decoder.
    struct Model {
        is_match: [u16; 2],
        is_rep: [u16; 2],
        literal: Vec<u16>,
        len_slot: [u16; 32],
        len_bits: [[u16; 18]; 18],
        dist_slot: [[u16; 64]; 4],
        dist_low: [[u16; 4]; 33],
    }

    impl Model {
        fn new() -> Self {
            Self {
                is_match: [PROB_INIT; 2],
                is_rep: [PROB_INIT; 2],
                literal: vec![PROB_INIT; 256 * 256],
                len_slot: [PROB_INIT; 32],
                len_bits: [[PROB_INIT; 18]; 18],
                dist_slot: [[PROB_INIT; 64]; 4],
                dist_low: [[PROB_INIT; 4]; 33],
            }
        }
    }

    fn bit_len(v: u32) -> u32 {
        32 - v.leading_zeros()
    }

    fn len_ctx(len: usize) -> usize {
        (len - MIN_MATCH).min(3)
    }

    fn encode_len(e: &mut Enc, m: &mut Model, len: usize) {
        let v = (len - MIN_MATCH + 1) as u32;
        let n = bit_len(v);
        e.tree(&mut m.len_slot, n - 1, 4);
        for i in (0..n - 1).rev() {
            e.bit(&mut m.len_bits[n as usize][i as usize], (v >> i) & 1);
        }
    }

    fn decode_len(d: &mut Dec, m: &mut Model) -> usize {
        let n = d.tree(&mut m.len_slot, 4) + 1;
        let mut v = 1u32;
        for i in (0..n - 1).rev() {
            v = (v << 1) | d.bit(&mut m.len_bits[n as usize][i as usize]);
        }
        v as usize + MIN_MATCH - 1
    }

    fn encode_dist(e: &mut Enc, m: &mut Model, dist: usize, len: usize) {
        let v = dist as u32; // >= 1
        let n = bit_len(v);
        e.tree(&mut m.dist_slot[len_ctx(len)], n - 1, 5);
        let low_bits = (n - 1).min(4);
        let high_bits = n - 1 - low_bits;
        if high_bits > 0 {
            e.direct((v >> low_bits) & ((1 << high_bits) - 1), high_bits);
        }
        for i in (0..low_bits).rev() {
            e.bit(&mut m.dist_low[n as usize][i as usize], (v >> i) & 1);
        }
    }

    fn decode_dist(d: &mut Dec, m: &mut Model, len: usize) -> usize {
        let n = d.tree(&mut m.dist_slot[len_ctx(len)], 5) + 1;
        let low_bits = (n - 1).min(4);
        let high_bits = n - 1 - low_bits;
        let mut v = 1u32;
        if high_bits > 0 {
            v = (v << high_bits) | d.direct(high_bits);
        }
        for i in (0..low_bits).rev() {
            v = (v << 1) | d.bit(&mut m.dist_low[n as usize][i as usize]);
        }
        v as usize
    }

    fn hash4(s: &[u8], i: usize) -> usize {
        let w = u32::from_le_bytes([s[i], s[i + 1], s[i + 2], s[i + 3]]);
        (w.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    fn match_len(s: &[u8], a: usize, b: usize, max: usize) -> usize {
        let mut n = 0;
        while n < max && s[a + n] == s[b + n] {
            n += 1;
        }
        n
    }

    /// Pack `src`.
    pub fn compress(src: &[u8]) -> Vec<u8> {
        let mut e = Enc::new(src.len() / 4 + 16);
        let mut m = Model::new();
        let mut head = vec![u32::MAX; 1 << HASH_BITS];
        let mut prev = vec![u32::MAX; src.len()];
        let mut state = 0usize;
        let mut rep = 0usize;
        let mut i = 0usize;
        let insert = |head: &mut [u32], prev: &mut [u32], at: usize| {
            if at + MIN_MATCH <= src.len() {
                let h = hash4(src, at);
                prev[at] = head[h];
                head[h] = at as u32;
            }
        };
        while i < src.len() {
            let max = (src.len() - i).min(MAX_MATCH);
            let (mut best_len, mut best_dist) = (0usize, 0usize);
            let mut rep_len = 0usize;
            if max >= MIN_MATCH {
                if rep > 0 && rep <= i {
                    rep_len = match_len(src, i - rep, i, max);
                }
                let mut cand = head[hash4(src, i)];
                let mut steps = 0;
                while cand != u32::MAX && steps < CHAIN {
                    let c = cand as usize;
                    if i - c > WINDOW {
                        break;
                    }
                    let l = match_len(src, c, i, max);
                    if l > best_len {
                        best_len = l;
                        best_dist = i - c;
                        if l == max {
                            break;
                        }
                    }
                    cand = prev[c];
                    steps += 1;
                }
            }
            // A repeat match is cheaper: take it unless a new distance is clearly longer.
            let take_rep = rep_len >= MIN_MATCH && rep_len + 2 >= best_len;
            if take_rep || best_len >= MIN_MATCH {
                let (len, dist) = if take_rep {
                    (rep_len, rep)
                } else {
                    (best_len, best_dist)
                };
                e.bit(&mut m.is_match[state], 1);
                e.bit(&mut m.is_rep[state], u32::from(take_rep));
                encode_len(&mut e, &mut m, len);
                if !take_rep {
                    encode_dist(&mut e, &mut m, dist, len);
                }
                rep = dist;
                state = 1;
                for k in i..i + len {
                    insert(&mut head, &mut prev, k);
                }
                i += len;
            } else {
                e.bit(&mut m.is_match[state], 0);
                let ctx = if i > 0 { usize::from(src[i - 1]) } else { 0 };
                e.tree(
                    &mut m.literal[ctx * 256..ctx * 256 + 256],
                    u32::from(src[i]),
                    8,
                );
                state = 0;
                insert(&mut head, &mut prev, i);
                i += 1;
            }
        }
        e.finish()
    }

    /// Unpack `raw_len` bytes from `src`.
    pub fn decompress(src: &[u8], raw_len: usize) -> Result<Vec<u8>, String> {
        let mut out: Vec<u8> = Vec::with_capacity(raw_len);
        let mut d = Dec::new(src);
        let mut m = Model::new();
        let mut state = 0usize;
        let mut rep = 0usize;
        while out.len() < raw_len {
            if d.pos > src.len() + 8 {
                return Err("compact snapshot: packed data ends early".into());
            }
            if d.bit(&mut m.is_match[state]) == 0 {
                let ctx = out.last().map_or(0, |&b| usize::from(b));
                let b = d.tree(&mut m.literal[ctx * 256..ctx * 256 + 256], 8);
                out.push(b as u8);
                state = 0;
                continue;
            }
            let is_rep = d.bit(&mut m.is_rep[state]) == 1;
            let len = decode_len(&mut d, &mut m);
            let dist = if is_rep {
                rep
            } else {
                decode_dist(&mut d, &mut m, len)
            };
            if dist == 0 || dist > out.len() || len > raw_len - out.len() {
                return Err("compact snapshot: damaged packed data".into());
            }
            let from = out.len() - dist;
            for k in 0..len {
                let b = out[from + k];
                out.push(b);
            }
            rep = dist;
            state = 1;
        }
        Ok(out)
    }
}
