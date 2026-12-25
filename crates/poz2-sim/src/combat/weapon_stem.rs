//! The inline weapon name carried by every shot event.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::stats::WeaponStats;

// ---------------------------------------------------------------------------------------
// Weapon stems
// ---------------------------------------------------------------------------------------

/// Longest weapon blueprint stem a [`WeaponStem`] holds (the longest retail stem is 52).
pub const WEAPON_STEM_MAX: usize = 63;

/// A retail weapon blueprint stem (`panzer_4_75mm_mp`) stored inline, so [`ShotEvent`]
/// stays `Copy`. Reads like a `&str` (`as_str`, `Deref`, `==`); serializes as a string.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WeaponStem {
    pub(crate) len: u8,
    bytes: [u8; WEAPON_STEM_MAX],
}

impl WeaponStem {
    /// No weapon (offline, legacy and scripted shots).
    pub const EMPTY: Self = Self {
        len: 0,
        bytes: [0; WEAPON_STEM_MAX],
    };

    /// `stem`, cut at [`WEAPON_STEM_MAX`] bytes on a character boundary.
    pub fn new(stem: &str) -> Self {
        let mut end = stem.len().min(WEAPON_STEM_MAX);
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0u8; WEAPON_STEM_MAX];
        bytes[..end].copy_from_slice(&stem.as_bytes()[..end]);
        Self {
            len: end as u8,
            bytes,
        }
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for WeaponStem {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl std::fmt::Debug for WeaponStem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl std::fmt::Display for WeaponStem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::ops::Deref for WeaponStem {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl From<&str> for WeaponStem {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl PartialEq<str> for WeaponStem {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for WeaponStem {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl Serialize for WeaponStem {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WeaponStem {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(Self::new(&s))
    }
}

/// The stem a [`ShotEvent`] reports for `w`: its retail blueprint stem, else empty.
pub fn shot_stem(w: &WeaponStats) -> WeaponStem {
    WeaponStem::new(&w.weapon_stem)
}
