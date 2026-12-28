//! Fast deterministic snapshots of the whole world.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::ScenarioMap;
use serde::{Deserialize, Serialize};
use crate::{MatchSetup, PlayerId, SimCommand, SimWorld};
use crate::match_play::match_rules::MatchRules;

// ---------------------------------------------------------------------------------------
// 4. World snapshots
// ---------------------------------------------------------------------------------------

/// First bytes of every world snapshot.
pub const SNAPSHOT_MAGIC: &[u8; 8] = b"OC2SNAP\0";
/// Snapshot layout version; bumped when the codec (not the world) changes.
pub const SNAPSHOT_VERSION: u32 = 1;

/// Runs `read` on a thread of its own. Reading a world puts several copies of it on the stack,
/// more than a caller's thread may have left: Windows gives the main thread 1 MiB.
pub(crate) fn on_roomy_stack(
    read: impl FnOnce() -> Result<Box<SimWorld>, String> + Send,
) -> Result<SimWorld, String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("snapshot".into())
            .stack_size(16 << 20)
            .spawn_scoped(scope, read)
            .map_err(|e| format!("snapshot: no thread to read it on: {e}"))?
            .join()
            .map_err(|_| "snapshot: reading it failed".to_string())?
    })
    .map(|world| *world)
}

impl SimWorld {
    /// The whole deterministic simulation state as bytes: tick, RNG, players, squads,
    /// buildings, points, defenses, charges, rules, transfer offers, AI takeover, map
    /// buildings, craters, the navigation grid with its obstacles, the scenario and the stats
    /// tables. [`SimWorld::from_snapshot_bytes`] restores a world whose `state_hash` and every
    /// later step match this one's. The same world always gives the same bytes.
    pub fn snapshot_bytes(&self) -> Result<Vec<u8>, String> {
        let mut enc = codec::Encoder::with_capacity(1 << 20);
        enc.out.extend_from_slice(SNAPSHOT_MAGIC);
        enc.out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());
        // Room for the payload checksum, filled in below.
        enc.out.extend_from_slice(&[0u8; 8]);
        self.serialize(&mut enc)
            .map_err(|e| format!("snapshot: {e}"))?;
        let sum = crate::fnv1a(&enc.out[20..]);
        enc.out[12..20].copy_from_slice(&sum.to_le_bytes());
        Ok(enc.out)
    }

    /// Per top-level field of the world: its name, encoded size and FNV-1a digest. Two
    /// peers that disagree on `state_hash` compare these to name the state that diverged
    /// (desync recovery), and the sizes show what a snapshot spends its bytes on.
    pub fn snapshot_field_digests(&self) -> Result<Vec<(&'static str, usize, u64)>, String> {
        codec::struct_field_digests(self).map_err(|e| format!("snapshot: {e}"))
    }

    /// Rebuild a world from [`SimWorld::snapshot_bytes`].
    pub fn from_snapshot_bytes(bytes: &[u8]) -> Result<SimWorld, String> {
        if bytes.len() < 20 || &bytes[..8] != SNAPSHOT_MAGIC {
            return Err("not an POZ2 world snapshot".into());
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap_or_default());
        if version != SNAPSHOT_VERSION {
            return Err(format!(
                "snapshot version {version}, expected {SNAPSHOT_VERSION}"
            ));
        }
        let sum = u64::from_le_bytes(bytes[12..20].try_into().unwrap_or_default());
        if sum != crate::fnv1a(&bytes[20..]) {
            return Err("snapshot checksum mismatch".into());
        }
        on_roomy_stack(|| {
            let mut dec = codec::Decoder::new(&bytes[20..]);
            let world = SimWorld::deserialize(&mut dec).map_err(|e| format!("snapshot: {e}"))?;
            if !dec.is_empty() {
                return Err("snapshot has trailing bytes".into());
            }
            Ok(Box::new(world))
        })
    }

    /// Replay `commands` (`(tick, player, command)`, applied at `tick` before that tick's
    /// step, as the client records them) on a fresh world up to `target_tick` and hand the
    /// world back live: every command stamped before `target_tick` is in, the ones stamped
    /// `target_tick` or later are not. Milestone 41's "Resume Live From Replay" scrubs here.
    pub fn resume_from_replay_at_tick(
        map: ScenarioMap,
        stats: crate::ArmyStatsDb,
        setup: &MatchSetup,
        commands: &[(u64, PlayerId, SimCommand)],
        target_tick: u64,
    ) -> Result<SimWorld, String> {
        Self::resume_from_replay_with_rules(
            map,
            stats,
            setup,
            &MatchRules::default(),
            commands,
            target_tick,
        )
    }

    /// [`SimWorld::resume_from_replay_at_tick`] for a match played under `rules`.
    pub fn resume_from_replay_with_rules(
        map: ScenarioMap,
        stats: crate::ArmyStatsDb,
        setup: &MatchSetup,
        rules: &MatchRules,
        commands: &[(u64, PlayerId, SimCommand)],
        target_tick: u64,
    ) -> Result<SimWorld, String> {
        if commands.windows(2).any(|w| w[1].0 < w[0].0) {
            return Err("replay commands are not in tick order".into());
        }
        if let Some(bad) = commands
            .iter()
            .find(|c| usize::from(c.1) >= setup.players.len())
        {
            return Err(format!(
                "replay command for player {} of {}",
                bad.1,
                setup.players.len()
            ));
        }
        let mut world = Self::from_map_with_rules(map, stats, setup, rules);
        let mut next = 0usize;
        while world.tick < target_tick {
            if world.winner_team.is_some() && !world.continue_after_victory {
                return Err(format!(
                    "the match ended at tick {}, before tick {target_tick}",
                    world.tick
                ));
            }
            while let Some(&(tick, pid, _)) = commands.get(next).filter(|c| c.0 <= world.tick) {
                // One `apply_commands` call per (tick, player) run, as recorded.
                let start = next;
                while commands
                    .get(next)
                    .is_some_and(|c| c.0 == tick && c.1 == pid)
                {
                    next += 1;
                }
                let batch: Vec<SimCommand> =
                    commands[start..next].iter().map(|c| c.2.clone()).collect();
                world.apply_commands(pid, &batch);
            }
            world.step();
        }
        Ok(world)
    }
}

/// A compact, deterministic binary serde format for world snapshots. Integers are LEB128
/// varints (zigzag for signed), floats their exact bits, structs a count of `(field-name
/// hash, value)` pairs (so `skip_serializing_if` and `#[serde(default)]` fields work), maps
/// sorted by encoded key (so `HashMap`s encode the same on every peer).
///
/// A struct is a four-byte field count, then per field the four-byte FNV-1a hash of its
/// name and the value.
pub mod codec {
    use serde::de::{self, DeserializeSeed, IntoDeserializer, MapAccess, SeqAccess, Visitor};
    use serde::ser::{self, Serialize};
    use std::fmt;

    #[derive(Debug)]
    pub struct Error(pub String);

    impl fmt::Display for Error {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for Error {}

    impl ser::Error for Error {
        fn custom<T: fmt::Display>(msg: T) -> Self {
            Self(msg.to_string())
        }
    }

    impl de::Error for Error {
        fn custom<T: fmt::Display>(msg: T) -> Self {
            Self(msg.to_string())
        }
    }

    type Result<T> = std::result::Result<T, Error>;

    /// FNV-1a of a struct field name, the key a field is written under.
    pub fn field_hash(name: &str) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        for b in name.bytes() {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    }

    pub struct Encoder {
        pub out: Vec<u8>,
    }

    impl Encoder {
        pub fn with_capacity(n: usize) -> Self {
            Self {
                out: Vec::with_capacity(n),
            }
        }

        fn varint(&mut self, mut v: u64) {
            while v >= 0x80 {
                self.out.push((v as u8) | 0x80);
                v >>= 7;
            }
            self.out.push(v as u8);
        }

        fn varint128(&mut self, mut v: u128) {
            while v >= 0x80 {
                self.out.push((v as u8) | 0x80);
                v >>= 7;
            }
            self.out.push(v as u8);
        }

        fn zigzag(&mut self, v: i64) {
            self.varint(((v << 1) ^ (v >> 63)) as u64);
        }

        fn encode<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>> {
            let mut e = Encoder::with_capacity(16);
            value.serialize(&mut e)?;
            Ok(e.out)
        }
    }

    /// A sequence, map or struct being written.
    pub struct Compound<'a> {
        enc: &'a mut Encoder,
        mode: Mode,
    }

    enum Mode {
        /// Elements go straight to the output (known-length sequences, tuples).
        Direct,
        /// An unknown-length sequence: body and element count, written at the end.
        Buffered(Vec<u8>, u64),
        /// A struct: a fixed four-byte field count at `count_at`, patched at the end.
        Struct { count_at: usize, n: u32 },
        /// A map: entries sorted by encoded key at the end.
        Map {
            entries: Vec<(Vec<u8>, Vec<u8>)>,
            key: Option<Vec<u8>>,
        },
    }

    impl<'a> Compound<'a> {
        fn new(enc: &'a mut Encoder, mode: Mode) -> Self {
            Self { enc, mode }
        }

        fn begin_struct(enc: &'a mut Encoder) -> Self {
            let count_at = enc.out.len();
            enc.out.extend_from_slice(&[0u8; 4]);
            Self {
                enc,
                mode: Mode::Struct { count_at, n: 0 },
            }
        }

        fn element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            match &mut self.mode {
                Mode::Buffered(body, n) => {
                    let mut e = Encoder {
                        out: std::mem::take(body),
                    };
                    value.serialize(&mut e)?;
                    *body = e.out;
                    *n += 1;
                    Ok(())
                }
                _ => value.serialize(&mut *self.enc),
            }
        }

        fn field<T: Serialize + ?Sized>(&mut self, name: &'static str, value: &T) -> Result<()> {
            let Mode::Struct { n, .. } = &mut self.mode else {
                return Err(Error("struct field outside a struct".into()));
            };
            *n += 1;
            self.enc
                .out
                .extend_from_slice(&field_hash(name).to_le_bytes());
            value.serialize(&mut *self.enc)
        }

        fn finish(self) -> Result<()> {
            match self.mode {
                Mode::Direct => {}
                Mode::Buffered(body, n) => {
                    self.enc.varint(n);
                    self.enc.out.extend_from_slice(&body);
                }
                Mode::Struct { count_at, n } => {
                    self.enc.out[count_at..count_at + 4].copy_from_slice(&n.to_le_bytes());
                }
                Mode::Map { mut entries, .. } => {
                    entries.sort_by(|a, b| a.0.cmp(&b.0));
                    if entries.windows(2).any(|w| w[0].0 == w[1].0) {
                        return Err(Error("map has two equal keys".into()));
                    }
                    self.enc.varint(entries.len() as u64);
                    for (k, v) in entries {
                        self.enc.out.extend_from_slice(&k);
                        self.enc.out.extend_from_slice(&v);
                    }
                }
            }
            Ok(())
        }
    }

    impl<'a> ser::Serializer for &'a mut Encoder {
        type Ok = ();
        type Error = Error;
        type SerializeSeq = Compound<'a>;
        type SerializeTuple = Compound<'a>;
        type SerializeTupleStruct = Compound<'a>;
        type SerializeTupleVariant = Compound<'a>;
        type SerializeMap = Compound<'a>;
        type SerializeStruct = Compound<'a>;
        type SerializeStructVariant = Compound<'a>;

        fn serialize_bool(self, v: bool) -> Result<()> {
            self.out.push(u8::from(v));
            Ok(())
        }
        fn serialize_i8(self, v: i8) -> Result<()> {
            self.out.push(v as u8);
            Ok(())
        }
        fn serialize_i16(self, v: i16) -> Result<()> {
            self.zigzag(i64::from(v));
            Ok(())
        }
        fn serialize_i32(self, v: i32) -> Result<()> {
            self.zigzag(i64::from(v));
            Ok(())
        }
        fn serialize_i64(self, v: i64) -> Result<()> {
            self.zigzag(v);
            Ok(())
        }
        fn serialize_i128(self, v: i128) -> Result<()> {
            self.varint128(((v << 1) ^ (v >> 127)) as u128);
            Ok(())
        }
        fn serialize_u8(self, v: u8) -> Result<()> {
            self.out.push(v);
            Ok(())
        }
        fn serialize_u16(self, v: u16) -> Result<()> {
            self.varint(u64::from(v));
            Ok(())
        }
        fn serialize_u32(self, v: u32) -> Result<()> {
            self.varint(u64::from(v));
            Ok(())
        }
        fn serialize_u64(self, v: u64) -> Result<()> {
            self.varint(v);
            Ok(())
        }
        fn serialize_u128(self, v: u128) -> Result<()> {
            self.varint128(v);
            Ok(())
        }
        fn serialize_f32(self, v: f32) -> Result<()> {
            self.out.extend_from_slice(&v.to_bits().to_le_bytes());
            Ok(())
        }
        fn serialize_f64(self, v: f64) -> Result<()> {
            self.out.extend_from_slice(&v.to_bits().to_le_bytes());
            Ok(())
        }
        fn serialize_char(self, v: char) -> Result<()> {
            self.varint(u64::from(u32::from(v)));
            Ok(())
        }
        fn serialize_str(self, v: &str) -> Result<()> {
            self.varint(v.len() as u64);
            self.out.extend_from_slice(v.as_bytes());
            Ok(())
        }
        fn serialize_bytes(self, v: &[u8]) -> Result<()> {
            self.varint(v.len() as u64);
            self.out.extend_from_slice(v);
            Ok(())
        }
        fn serialize_none(self) -> Result<()> {
            self.out.push(0);
            Ok(())
        }
        fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
            self.out.push(1);
            value.serialize(self)
        }
        fn serialize_unit(self) -> Result<()> {
            Ok(())
        }
        fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
            Ok(())
        }
        fn serialize_unit_variant(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
        ) -> Result<()> {
            self.varint(u64::from(index));
            Ok(())
        }
        fn serialize_newtype_struct<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            value: &T,
        ) -> Result<()> {
            value.serialize(self)
        }
        fn serialize_newtype_variant<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
            value: &T,
        ) -> Result<()> {
            self.varint(u64::from(index));
            value.serialize(self)
        }
        fn serialize_seq(self, len: Option<usize>) -> Result<Compound<'a>> {
            match len {
                Some(n) => {
                    self.varint(n as u64);
                    Ok(Compound::new(self, Mode::Direct))
                }
                None => Ok(Compound::new(self, Mode::Buffered(Vec::new(), 0))),
            }
        }
        fn serialize_tuple(self, _len: usize) -> Result<Compound<'a>> {
            Ok(Compound::new(self, Mode::Direct))
        }
        fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Compound<'a>> {
            Ok(Compound::new(self, Mode::Direct))
        }
        fn serialize_tuple_variant(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Compound<'a>> {
            self.varint(u64::from(index));
            Ok(Compound::new(self, Mode::Direct))
        }
        fn serialize_map(self, _len: Option<usize>) -> Result<Compound<'a>> {
            Ok(Compound::new(
                self,
                Mode::Map {
                    entries: Vec::new(),
                    key: None,
                },
            ))
        }
        fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Compound<'a>> {
            Ok(Compound::begin_struct(self))
        }
        fn serialize_struct_variant(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Compound<'a>> {
            self.varint(u64::from(index));
            Ok(Compound::begin_struct(self))
        }
        fn is_human_readable(&self) -> bool {
            false
        }
    }

    impl ser::SerializeSeq for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeTuple for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeTupleStruct for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeTupleVariant for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeMap for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
            let Mode::Map { key: slot, .. } = &mut self.mode else {
                return Err(Error("map key outside a map".into()));
            };
            *slot = Some(Encoder::encode(key)?);
            Ok(())
        }
        fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            let Mode::Map { entries, key } = &mut self.mode else {
                return Err(Error("map value outside a map".into()));
            };
            let key = key
                .take()
                .ok_or_else(|| Error("map value without a key".into()))?;
            entries.push((key, Encoder::encode(value)?));
            Ok(())
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeStruct for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<()> {
            self.field(key, value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeStructVariant for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<()> {
            self.field(key, value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    pub struct Decoder<'de> {
        input: &'de [u8],
    }

    impl<'de> Decoder<'de> {
        pub fn new(input: &'de [u8]) -> Self {
            Self { input }
        }

        pub fn is_empty(&self) -> bool {
            self.input.is_empty()
        }

        fn take(&mut self, n: usize) -> Result<&'de [u8]> {
            if self.input.len() < n {
                return Err(Error("snapshot ends early".into()));
            }
            let (head, tail) = self.input.split_at(n);
            self.input = tail;
            Ok(head)
        }

        fn byte(&mut self) -> Result<u8> {
            Ok(self.take(1)?[0])
        }

        fn varint(&mut self) -> Result<u64> {
            let mut v: u64 = 0;
            for shift in (0..64).step_by(7) {
                let b = self.byte()?;
                v |= u64::from(b & 0x7f) << shift;
                if b & 0x80 == 0 {
                    return Ok(v);
                }
            }
            Err(Error("varint too long".into()))
        }

        fn varint128(&mut self) -> Result<u128> {
            let mut v: u128 = 0;
            for shift in (0..128).step_by(7) {
                let b = self.byte()?;
                v |= u128::from(b & 0x7f) << shift;
                if b & 0x80 == 0 {
                    return Ok(v);
                }
            }
            Err(Error("varint too long".into()))
        }

        fn zigzag(&mut self) -> Result<i64> {
            let v = self.varint()?;
            Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
        }

        fn len(&mut self) -> Result<usize> {
            let n = self.varint()?;
            usize::try_from(n)
                .ok()
                .filter(|&n| n <= self.input.len().saturating_mul(8).max(64))
                .ok_or_else(|| Error(format!("implausible length {n}")))
        }

        fn field_count(&mut self) -> Result<usize> {
            let b = self.take(4)?;
            Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        }

        fn int<T: TryFrom<u64>>(&mut self) -> Result<T> {
            let v = self.varint()?;
            T::try_from(v).map_err(|_| Error(format!("integer {v} out of range")))
        }

        fn sint<T: TryFrom<i64>>(&mut self) -> Result<T> {
            let v = self.zigzag()?;
            T::try_from(v).map_err(|_| Error(format!("integer {v} out of range")))
        }

        fn str(&mut self) -> Result<&'de str> {
            let n = self.len()?;
            std::str::from_utf8(self.take(n)?).map_err(|e| Error(e.to_string()))
        }
    }

    struct Seq<'a, 'de> {
        de: &'a mut Decoder<'de>,
        left: usize,
    }

    impl<'de> SeqAccess<'de> for Seq<'_, 'de> {
        type Error = Error;
        fn next_element_seed<T: DeserializeSeed<'de>>(
            &mut self,
            seed: T,
        ) -> Result<Option<T::Value>> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            seed.deserialize(&mut *self.de).map(Some)
        }
        fn size_hint(&self) -> Option<usize> {
            Some(self.left)
        }
    }

    struct Map<'a, 'de> {
        de: &'a mut Decoder<'de>,
        left: usize,
    }

    impl<'de> MapAccess<'de> for Map<'_, 'de> {
        type Error = Error;
        fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            seed.deserialize(&mut *self.de).map(Some)
        }
        fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
            seed.deserialize(&mut *self.de)
        }
        fn size_hint(&self) -> Option<usize> {
            Some(self.left)
        }
    }

    /// A struct's `(field-name hash, value)` pairs, handed to the derived visitor as a map
    /// keyed by field name.
    struct Fields<'a, 'de> {
        de: &'a mut Decoder<'de>,
        fields: &'static [&'static str],
        left: usize,
        /// Where the next field is looked for first: fields arrive in declaration order
        /// unless one was skipped, so this finds each in one hash.
        cursor: usize,
    }

    impl<'de> MapAccess<'de> for Fields<'_, 'de> {
        type Error = Error;
        fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            let raw = self.de.take(4)?;
            let hash = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let n = self.fields.len();
            let Some(i) = (0..n)
                .map(|k| (self.cursor + k) % n)
                .find(|&i| field_hash(self.fields[i]) == hash)
            else {
                return Err(Error(format!(
                    "unknown struct field #{hash:08x} (fields {:?})",
                    self.fields
                )));
            };
            self.cursor = i + 1;
            let name = self.fields[i];
            seed.deserialize(de::value::StrDeserializer::<Error>::new(name))
                .map(Some)
        }
        fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
            seed.deserialize(&mut *self.de)
        }
        fn size_hint(&self) -> Option<usize> {
            Some(self.left)
        }
    }

    struct Enum<'a, 'de> {
        de: &'a mut Decoder<'de>,
    }

    impl<'de, 'a> de::EnumAccess<'de> for Enum<'a, 'de> {
        type Error = Error;
        type Variant = Self;
        fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self)> {
            let index: u32 = self.de.int()?;
            let v = seed.deserialize(index.into_deserializer())?;
            Ok((v, self))
        }
    }

    impl<'de> de::VariantAccess<'de> for Enum<'_, 'de> {
        type Error = Error;
        fn unit_variant(self) -> Result<()> {
            Ok(())
        }
        fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
            seed.deserialize(&mut *self.de)
        }
        fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
            visitor.visit_seq(Seq {
                de: self.de,
                left: len,
            })
        }
        fn struct_variant<V: Visitor<'de>>(
            self,
            fields: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value> {
            let left = self.de.field_count()?;
            visitor.visit_map(Fields {
                de: self.de,
                fields,
                left,
                cursor: 0,
            })
        }
    }

    impl<'de> de::Deserializer<'de> for &mut Decoder<'de> {
        type Error = Error;

        fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value> {
            Err(Error(
                "snapshots are not self-describing (deserialize_any)".into(),
            ))
        }
        fn deserialize_ignored_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value> {
            Err(Error("snapshots cannot skip unknown values".into()))
        }
        fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            match self.byte()? {
                0 => visitor.visit_bool(false),
                1 => visitor.visit_bool(true),
                b => Err(Error(format!("bad bool {b}"))),
            }
        }
        fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i8(self.byte()? as i8)
        }
        fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i16(self.sint()?)
        }
        fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i32(self.sint()?)
        }
        fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i64(self.zigzag()?)
        }
        fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let v = self.varint128()?;
            visitor.visit_i128(((v >> 1) as i128) ^ -((v & 1) as i128))
        }
        fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u8(self.byte()?)
        }
        fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u16(self.int()?)
        }
        fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u32(self.int()?)
        }
        fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u64(self.varint()?)
        }
        fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u128(self.varint128()?)
        }
        fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let b = self.take(4)?;
            visitor.visit_f32(f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
        }
        fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let b = self.take(8)?;
            let mut a = [0u8; 8];
            a.copy_from_slice(b);
            visitor.visit_f64(f64::from_bits(u64::from_le_bytes(a)))
        }
        fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let v: u32 = self.int()?;
            visitor.visit_char(char::from_u32(v).ok_or_else(|| Error(format!("bad char {v}")))?)
        }
        fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_borrowed_str(self.str()?)
        }
        fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_borrowed_str(self.str()?)
        }
        fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let n = self.len()?;
            visitor.visit_borrowed_bytes(self.take(n)?)
        }
        fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            self.deserialize_bytes(visitor)
        }
        fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            match self.byte()? {
                0 => visitor.visit_none(),
                1 => visitor.visit_some(self),
                b => Err(Error(format!("bad option tag {b}"))),
            }
        }
        fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_unit()
        }
        fn deserialize_unit_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_unit()
        }
        fn deserialize_newtype_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_newtype_struct(self)
        }
        fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let left = self.len()?;
            visitor.visit_seq(Seq { de: self, left })
        }
        fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
            visitor.visit_seq(Seq {
                de: self,
                left: len,
            })
        }
        fn deserialize_tuple_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            len: usize,
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_seq(Seq {
                de: self,
                left: len,
            })
        }
        fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let left = self.len()?;
            visitor.visit_map(Map { de: self, left })
        }
        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            fields: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value> {
            let left = self.field_count()?;
            visitor.visit_map(Fields {
                de: self,
                fields,
                left,
                cursor: 0,
            })
        }
        fn deserialize_enum<V: Visitor<'de>>(
            self,
            _name: &'static str,
            _variants: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_enum(Enum { de: self })
        }
        fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u32(self.int()?)
        }
        fn is_human_readable(&self) -> bool {
            false
        }
    }

    /// Name, encoded size and FNV-1a digest of each field of a struct value.
    pub fn struct_field_digests<T: Serialize + ?Sized>(
        value: &T,
    ) -> Result<Vec<(&'static str, usize, u64)>> {
        let mut splitter = FieldSplitter { fields: Vec::new() };
        value.serialize(&mut splitter)?;
        Ok(splitter.fields)
    }

    struct FieldSplitter {
        fields: Vec<(&'static str, usize, u64)>,
    }

    fn not_a_struct<T>() -> Result<T> {
        Err(Error("field digests need a struct".into()))
    }

    impl ser::SerializeStruct for &mut FieldSplitter {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<()> {
            let bytes = Encoder::encode(value)?;
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in &bytes {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
            self.fields.push((key, bytes.len(), h));
            Ok(())
        }
        fn end(self) -> Result<()> {
            Ok(())
        }
    }

    impl<'a> ser::Serializer for &'a mut FieldSplitter {
        type Ok = ();
        type Error = Error;
        type SerializeSeq = ser::Impossible<(), Error>;
        type SerializeTuple = ser::Impossible<(), Error>;
        type SerializeTupleStruct = ser::Impossible<(), Error>;
        type SerializeTupleVariant = ser::Impossible<(), Error>;
        type SerializeMap = ser::Impossible<(), Error>;
        type SerializeStruct = &'a mut FieldSplitter;
        type SerializeStructVariant = ser::Impossible<(), Error>;

        fn serialize_struct(
            self,
            _name: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeStruct> {
            Ok(self)
        }
        fn serialize_bool(self, _v: bool) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i8(self, _v: i8) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i16(self, _v: i16) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i32(self, _v: i32) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i64(self, _v: i64) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u8(self, _v: u8) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u16(self, _v: u16) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u32(self, _v: u32) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u64(self, _v: u64) -> Result<()> {
            not_a_struct()
        }
        fn serialize_f32(self, _v: f32) -> Result<()> {
            not_a_struct()
        }
        fn serialize_f64(self, _v: f64) -> Result<()> {
            not_a_struct()
        }
        fn serialize_char(self, _v: char) -> Result<()> {
            not_a_struct()
        }
        fn serialize_str(self, _v: &str) -> Result<()> {
            not_a_struct()
        }
        fn serialize_bytes(self, _v: &[u8]) -> Result<()> {
            not_a_struct()
        }
        fn serialize_none(self) -> Result<()> {
            not_a_struct()
        }
        fn serialize_some<T: Serialize + ?Sized>(self, _value: &T) -> Result<()> {
            not_a_struct()
        }
        fn serialize_unit(self) -> Result<()> {
            not_a_struct()
        }
        fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
            not_a_struct()
        }
        fn serialize_unit_variant(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
        ) -> Result<()> {
            not_a_struct()
        }
        fn serialize_newtype_struct<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            value: &T,
        ) -> Result<()> {
            value.serialize(self)
        }
        fn serialize_newtype_variant<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
            _value: &T,
        ) -> Result<()> {
            not_a_struct()
        }
        fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq> {
            not_a_struct()
        }
        fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple> {
            not_a_struct()
        }
        fn serialize_tuple_struct(
            self,
            _name: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeTupleStruct> {
            not_a_struct()
        }
        fn serialize_tuple_variant(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeTupleVariant> {
            not_a_struct()
        }
        fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap> {
            not_a_struct()
        }
        fn serialize_struct_variant(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeStructVariant> {
            not_a_struct()
        }
    }

    /// Encode any serde value with the snapshot codec.
    pub fn to_bytes<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>> {
        Encoder::encode(value)
    }

    /// Decode a value written by [`to_bytes`].
    pub fn from_bytes<'de, T: serde::Deserialize<'de>>(bytes: &'de [u8]) -> Result<T> {
        let mut d = Decoder::new(bytes);
        let v = T::deserialize(&mut d)?;
        if !d.is_empty() {
            return Err(Error("trailing bytes".into()));
        }
        Ok(v)
    }
}
