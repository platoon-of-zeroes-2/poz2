//! One digest of every number a match is played with ([`ArmyStatsDb::content_hash`]).
//!
//! Two games in lockstep must hold the same stats, and ranked play wants the ones retail
//! ships. Both compare this digest: it changes with any hit point, cost, accuracy or cooldown
//! an edited `AttribArchive.sga`, another CoH2 patch or a local tuning file changes, and it is
//! the same on every machine that loaded the same stats, whatever its system or language.
//!
//! The digest is taken over a canonical form of the serialized [`ArmyStatsDb`], so a stat
//! added to the tables later is covered without a line here:
//!
//! - map entries and struct fields are sorted by their encoded key, never by hash order;
//! - floats go in by their bits (one zero, one NaN), integers by value whatever their width;
//! - every value carries its kind, and text its length, so no two contents look alike;
//! - what is only text for the player ([`DISPLAY_TEXT_FIELDS`]) and the counters of the load
//!   ([`LOAD_COUNTER_FIELDS`]) stay out: they follow the installed language.
//!
//! It finds broken installs, wrong patches and edited files. It is no proof against a player
//! who changes the program itself, which can claim any digest it likes.

use std::fmt;

use serde::ser::{self, Serialize};

use crate::ArmyStatsDb;

/// [`ArmyStatsDb::content_hash`] of the unmodified retail stats, `AttribArchive.sga` patch
/// 4.0.24336.0. `the_installed_game_has_the_official_stats` checks it against an install; it
/// has to be taken anew (`poz2 stats --hash`) when the loader reads or stores more than before.
pub const OFFICIAL_VANILLA_STATS_HASH: &str =
    "6a049b11ee467bea962cae91e75bef253f62078c00717c38f4f4dd0efea206b6";

/// Names and descriptions out of the game's `.ucs` text.
const DISPLAY_TEXT_FIELDS: [&str; 7] = [
    "display_name",
    "help_text",
    "brief_text",
    "extra_text",
    "ui_texts",
    "description",
    "label",
];

/// How much the loader read, which says nothing about what it read.
const LOAD_COUNTER_FIELDS: [&str; 2] = ["ucs_loaded", "rgds_loaded"];

fn is_left_out(field: &str) -> bool {
    DISPLAY_TEXT_FIELDS.contains(&field) || LOAD_COUNTER_FIELDS.contains(&field)
}

impl ArmyStatsDb {
    /// The canonical SHA-256 (64 lower-case hex digits) of every stat a match uses: squads,
    /// weapons, kits, upgrades, barrages, doctrines and what mod packs made of them. Equal
    /// stats give equal digests on every system and in every language.
    pub fn content_hash(&self) -> String {
        poz2_vfs::sha256_parts_hex([canonical_bytes(self).as_slice()])
    }
}

/// Whether `hash` is that of the unmodified retail stats.
pub fn is_official(hash: &str) -> bool {
    hash.eq_ignore_ascii_case(OFFICIAL_VANILLA_STATS_HASH)
}

/// A digest for people: its first eight digits.
pub fn short_hash(hash: &str) -> &str {
    hash.get(..8).unwrap_or(hash)
}

/// The canonical form of `value` (see the module's head).
fn canonical_bytes<T: Serialize + ?Sized>(value: &T) -> Vec<u8> {
    let mut out = Vec::new();
    // Only a type that refuses to serialize itself can fail here, and no stat does.
    value.serialize(Canonical { out: &mut out }).expect("stats serialize");
    out
}

#[derive(Debug)]
struct Error(String);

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

/// Appends one value to `out`.
struct Canonical<'a> {
    out: &'a mut Vec<u8>,
}

impl Canonical<'_> {
    fn text(self, kind: u8, bytes: &[u8]) {
        self.out.push(kind);
        self.out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.out.extend_from_slice(bytes);
    }

    fn integer(self, negative: bool, magnitude: u128) {
        self.out.push(if negative { b'-' } else { b'+' });
        self.out.extend_from_slice(&magnitude.to_le_bytes());
    }
}

/// The items of a list, in their order.
struct Items<'a> {
    out: &'a mut Vec<u8>,
}

/// The entries of a map or the fields of a struct, sorted when the last one is in.
struct Entries<'a> {
    out: &'a mut Vec<u8>,
    key: Vec<u8>,
    entries: Vec<(Vec<u8>, Vec<u8>)>,
}

impl<'a> Entries<'a> {
    fn new(out: &'a mut Vec<u8>) -> Self {
        Self { out, key: Vec::new(), entries: Vec::new() }
    }

    fn field<T: Serialize + ?Sized>(&mut self, name: &'static str, value: &T) -> Result<(), Error> {
        if !is_left_out(name) {
            let mut bytes = Vec::new();
            value.serialize(Canonical { out: &mut bytes })?;
            self.entries.push((name.as_bytes().to_vec(), bytes));
        }
        Ok(())
    }

    fn finish(mut self) {
        self.entries.sort();
        self.out.push(b'{');
        for (key, value) in &self.entries {
            Canonical { out: &mut *self.out }.text(b'k', key);
            self.out.extend_from_slice(value);
        }
        self.out.push(b'}');
    }
}

impl<'a> ser::Serializer for Canonical<'a> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Items<'a>;
    type SerializeTuple = Items<'a>;
    type SerializeTupleStruct = Items<'a>;
    type SerializeTupleVariant = Items<'a>;
    type SerializeMap = Entries<'a>;
    type SerializeStruct = Entries<'a>;
    type SerializeStructVariant = Entries<'a>;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        self.out.push(if v { b'T' } else { b'F' });
        Ok(())
    }
    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        self.serialize_i128(v.into())
    }
    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        self.serialize_i128(v.into())
    }
    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        self.serialize_i128(v.into())
    }
    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        self.serialize_i128(v.into())
    }
    fn serialize_i128(self, v: i128) -> Result<(), Error> {
        self.integer(v < 0, v.unsigned_abs());
        Ok(())
    }
    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        self.serialize_u128(v.into())
    }
    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        self.serialize_u128(v.into())
    }
    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        self.serialize_u128(v.into())
    }
    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        self.serialize_u128(v.into())
    }
    fn serialize_u128(self, v: u128) -> Result<(), Error> {
        self.integer(false, v);
        Ok(())
    }
    fn serialize_f32(self, v: f32) -> Result<(), Error> {
        let bits = match v {
            _ if v.is_nan() => 0x7fc0_0000,
            _ if v == 0.0 => 0,
            _ => v.to_bits(),
        };
        self.out.push(b'f');
        self.out.extend_from_slice(&bits.to_le_bytes());
        Ok(())
    }
    fn serialize_f64(self, v: f64) -> Result<(), Error> {
        let bits = match v {
            _ if v.is_nan() => 0x7ff8_0000_0000_0000,
            _ if v == 0.0 => 0,
            _ => v.to_bits(),
        };
        self.out.push(b'd');
        self.out.extend_from_slice(&bits.to_le_bytes());
        Ok(())
    }
    fn serialize_char(self, v: char) -> Result<(), Error> {
        self.serialize_str(v.encode_utf8(&mut [0; 4]))
    }
    fn serialize_str(self, v: &str) -> Result<(), Error> {
        self.text(b's', v.as_bytes());
        Ok(())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<(), Error> {
        self.text(b'b', v);
        Ok(())
    }
    fn serialize_none(self) -> Result<(), Error> {
        self.out.push(b'0');
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        self.out.push(b'1');
        value.serialize(Canonical { out: self.out })
    }
    fn serialize_unit(self) -> Result<(), Error> {
        self.out.push(b'u');
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        self.serialize_unit()
    }
    fn serialize_unit_variant(self, _name: &'static str, _index: u32, variant: &'static str) -> Result<(), Error> {
        self.text(b'v', variant.as_bytes());
        Ok(())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _name: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        Canonical { out: &mut *self.out }.text(b'w', variant.as_bytes());
        value.serialize(self)
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Items<'a>, Error> {
        self.out.push(b'[');
        Ok(Items { out: self.out })
    }
    fn serialize_tuple(self, len: usize) -> Result<Items<'a>, Error> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_struct(self, _name: &'static str, len: usize) -> Result<Items<'a>, Error> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Items<'a>, Error> {
        Canonical { out: &mut *self.out }.text(b'w', variant.as_bytes());
        self.serialize_seq(Some(len))
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Entries<'a>, Error> {
        Ok(Entries::new(self.out))
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Entries<'a>, Error> {
        Ok(Entries::new(self.out))
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Entries<'a>, Error> {
        Canonical { out: &mut *self.out }.text(b'w', variant.as_bytes());
        Ok(Entries::new(self.out))
    }
}

macro_rules! items {
    ($($compound:ident :: $push:ident),*) => {$(
        impl ser::$compound for Items<'_> {
            type Ok = ();
            type Error = Error;
            fn $push<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
                value.serialize(Canonical { out: &mut *self.out })
            }
            fn end(self) -> Result<(), Error> {
                self.out.push(b']');
                Ok(())
            }
        }
    )*};
}
items!(
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field
);

macro_rules! fields {
    ($($compound:ident),*) => {$(
        impl ser::$compound for Entries<'_> {
            type Ok = ();
            type Error = Error;
            fn serialize_field<T: Serialize + ?Sized>(&mut self, name: &'static str, value: &T) -> Result<(), Error> {
                self.field(name, value)
            }
            fn end(self) -> Result<(), Error> {
                self.finish();
                Ok(())
            }
        }
    )*};
}
fields!(SerializeStruct, SerializeStructVariant);

impl ser::SerializeMap for Entries<'_> {
    type Ok = ();
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        self.key.clear();
        key.serialize(Canonical { out: &mut self.key })
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let mut bytes = Vec::new();
        value.serialize(Canonical { out: &mut bytes })?;
        self.entries.push((std::mem::take(&mut self.key), bytes));
        Ok(())
    }
    fn end(self) -> Result<(), Error> {
        self.finish();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_vfs::Vfs;

    fn installed_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    /// Loaded alike means hashed alike, whatever order the maps of two copies are in.
    #[test]
    fn the_same_stats_hash_alike() {
        let hash = ArmyStatsDb::defaults().content_hash();
        assert_eq!(hash.len(), 64);
        assert!(hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{hash}");
        for _ in 0..3 {
            assert_eq!(ArmyStatsDb::defaults().content_hash(), hash);
        }
        let mut shuffled = ArmyStatsDb::defaults();
        let mut rows: Vec<_> = shuffled.extended_roster.drain().collect();
        rows.reverse();
        shuffled.extended_roster = rows.into_iter().collect();
        assert_eq!(shuffled.content_hash(), hash);
    }

    #[test]
    fn a_hundredth_of_any_stat_changes_the_whole_hash() {
        let hash = ArmyStatsDb::defaults().content_hash();
        type Edit = fn(&mut ArmyStatsDb);
        let edits: [(&str, Edit); 11] = [
            ("health", |d| d.german_grenadier.hp_per_model += 0.01),
            ("cost", |d| d.soviet_conscript.cost_mp += 0.01),
            ("weapon damage", |d| d.german_tiger.weapon.damage += 0.01),
            ("a doctrine's price", |d| d.doctrine_abilities.values_mut().next().unwrap().cost_mun += 0.01),
            ("a doctrine's squad", |d| d.doctrine_units.values_mut().next().unwrap().speed += 0.01),
            ("another roster squad", |d| d.extended_roster.values_mut().next().unwrap().weapon.reload_secs += 0.01),
            ("a squad's button", |d| {
                let kits = std::sync::Arc::make_mut(&mut d.squad_kits);
                kits.values_mut().find_map(|k| k.abilities.first_mut()).unwrap().cost_mun += 0.01;
            }),
            ("income", |d| d.manpower_income_mult += 0.01),
            ("damage of everything", |d| d.damage_mult += 0.01),
            ("population", |d| d.popcap_override = Some(101)),
            ("a new faction", |d| {
                d.mods.added_squads.insert("my_squad".into(), "conscript_squad_mp".into());
            }),
        ];
        let mut seen = vec![hash.clone()];
        for (what, edit) in edits {
            let mut stats = ArmyStatsDb::defaults();
            edit(&mut stats);
            let edited = stats.content_hash();
            assert!(!seen.contains(&edited), "{what}");
            // Not a digit here and there: about one in sixteen stays by chance.
            let same = edited.bytes().zip(hash.bytes()).filter(|(a, b)| a == b).count();
            assert!(same < 24, "{what}: {same} of 64 digits unchanged");
            seen.push(edited);
        }
    }

    #[test]
    fn words_and_load_counters_are_no_stats() {
        let mut stats = ArmyStatsDb::defaults();
        stats.german_tiger.display_name = "Tigre I".into();
        stats.german_tiger.help_text = "Char lourd".into();
        stats.german_tiger.extra_text = "Contre les chars".into();
        stats.ui_texts = std::sync::Arc::new(
            [("ability:frag".to_string(), crate::ui_text::UiText::default())].into(),
        );
        stats.ucs_loaded += 7;
        stats.rgds_loaded += 7;
        assert_eq!(stats.content_hash(), ArmyStatsDb::defaults().content_hash());
    }

    #[test]
    fn different_values_never_look_alike() {
        let distinct: Vec<Vec<u8>> = vec![
            canonical_bytes(&("ab", "c")),
            canonical_bytes(&("a", "bc")),
            canonical_bytes(&vec!["abc"]),
            canonical_bytes("abc"),
            canonical_bytes(&Some("abc")),
            canonical_bytes(&None::<u8>),
            canonical_bytes(&()),
            canonical_bytes(&1u8),
            canonical_bytes(&-1i8),
            canonical_bytes(&1.0f32),
            canonical_bytes(&1.0f64),
            canonical_bytes(&true),
            canonical_bytes(&vec![vec![1u8], vec![]]),
            canonical_bytes(&vec![vec![], vec![1u8]]),
        ];
        for (i, a) in distinct.iter().enumerate() {
            assert!(distinct[i + 1..].iter().all(|b| a != b), "{i}");
        }
        assert_eq!(canonical_bytes(&0.0f32), canonical_bytes(&-0.0f32));
        assert_eq!(canonical_bytes(&f32::NAN), canonical_bytes(&-f32::NAN));
        assert_eq!(canonical_bytes(&7u8), canonical_bytes(&7i64));
    }

    #[test]
    fn the_official_hash_is_a_hash() {
        assert_eq!(OFFICIAL_VANILLA_STATS_HASH.len(), 64);
        assert!(is_official(OFFICIAL_VANILLA_STATS_HASH) && !is_official(""));
        assert_eq!(short_hash(OFFICIAL_VANILLA_STATS_HASH).len(), 8);
        assert_eq!((short_hash(""), short_hash("abc")), ("", "abc"));
        assert!(!is_official(&ArmyStatsDb::defaults().content_hash()), "the offline table is not the game");
    }

    /// Where two canonical forms part: the tables and fields on the way there.
    fn first_difference(a: &ArmyStatsDb, b: &ArmyStatsDb) -> Option<String> {
        let (a, b) = (canonical_bytes(a), canonical_bytes(b));
        let at = a.iter().zip(&b).position(|(x, y)| x != y).or((a.len() != b.len()).then_some(a.len().min(b.len())))?;
        let near = |bytes: &[u8]| {
            let from = at.saturating_sub(600);
            let to = (at + 60).min(bytes.len());
            bytes[from..to].iter().map(|&c| if c.is_ascii_graphic() { c as char } else { ' ' }).collect::<String>()
        };
        Some(format!("at byte {at}:\n{}\n{}", near(&a), near(&b)))
    }

    /// A folder with the game's text and a mark on every line of it, as a translation has.
    struct Translated(std::path::PathBuf);

    impl Translated {
        fn of(vfs: &Vfs) -> Option<Self> {
            let text = std::path::Path::new("CoH2").join("Locale").join("English");
            let file = text.join("RelicCoH2.English.ucs");
            let bytes = std::fs::read(vfs.root_dir.join(&file)).ok()?;
            let units: Vec<u16> = bytes.as_chunks().0.iter().copied().map(u16::from_le_bytes).collect();
            // A blank name hides a button, so what is blank stays so.
            let mark = |line: &str| match line.trim_end().split_once('\t') {
                Some((id, word)) if !word.trim().is_empty() => format!("{id}\t{word} ~\r\n"),
                _ => format!("{}\r\n", line.trim_end_matches('\r')),
            };
            let words: String = String::from_utf16_lossy(&units).lines().map(mark).collect();
            let dir = Self(std::env::temp_dir().join(format!("poz2-stats-hash-{}", std::process::id())));
            std::fs::create_dir_all(dir.0.join(&text)).ok()?;
            std::fs::write(dir.0.join(&file), words.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).ok()?;
            // The names of the archive's keys come out of the program.
            std::fs::copy(vfs.root_dir.join("RelicCoH2.exe"), dir.0.join("RelicCoH2.exe")).ok()?;
            Some(dir)
        }
    }

    impl Drop for Translated {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The digest of the installed game's stats is the baked one, and other words on the
    /// same units leave it alone.
    #[test]
    fn the_installed_game_has_the_official_stats() {
        let Some(mut vfs) = installed_vfs() else { return };
        let stats = ArmyStatsDb::load_from_vfs(&vfs);
        if let Some(translated) = Translated::of(&vfs) {
            vfs.root_dir.clone_from(&translated.0);
            // Nothing is cached for this folder, so everything is read a second time.
            let other_words = ArmyStatsDb::load_from_vfs(&vfs);
            assert_ne!(stats.german_tiger.display_name, other_words.german_tiger.display_name);
            assert_eq!(first_difference(&stats, &other_words), None);
        }
        assert_eq!(stats.content_hash(), OFFICIAL_VANILLA_STATS_HASH);
    }
}
