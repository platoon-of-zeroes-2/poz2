use std::collections::HashMap;
use std::path::Path;

use crate::{Result, RgdError};

/// Lookup table for Company of Heroes 2 localized strings (`RelicCoH2.<Locale>.ucs`).
///
/// The UCS file is plain UTF-16LE text with lines formatted as `<id>\t<text>`.
#[derive(Debug, Clone, Default)]
pub struct UcsTable {
    entries: HashMap<i32, String>,
}

impl UcsTable {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 2 {
            return Ok(Self::default());
        }
        let mut start = 0usize;
        if bytes[0] == 0xFF && bytes[1] == 0xFE {
            start = 2;
        }
        let body = &bytes[start..];
        let mut units = Vec::with_capacity(body.len() / 2);
        for chunk in body.as_chunks::<2>().0 {
            units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        let text = String::from_utf16_lossy(&units);
        let mut entries = HashMap::with_capacity(100_000);
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if let Some((id_str, val)) = line.split_once('\t')
                && let Ok(id) = id_str.trim().parse::<i32>()
            {
                entries.insert(id, val.to_string());
            }
        }
        Ok(Self { entries })
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(RgdError::Io)?;
        Self::parse(&bytes)
    }

    /// Locate and load `CoH2/Locale/<Locale>/RelicCoH2.<Locale>.ucs` from a CoH2 install root.
    pub fn load_from_coh2_dir(coh2_dir: &Path, locale: &str) -> Result<Self> {
        let mut cap = String::with_capacity(locale.len());
        for (i, ch) in locale.chars().enumerate() {
            if i == 0 {
                for up in ch.to_uppercase() {
                    cap.push(up);
                }
            } else {
                for lo in ch.to_lowercase() {
                    cap.push(lo);
                }
            }
        }
        let candidates = [
            coh2_dir
                .join("CoH2")
                .join("Locale")
                .join(&cap)
                .join(format!("RelicCoH2.{cap}.ucs")),
            coh2_dir
                .join("CoH2")
                .join("Locale")
                .join("English")
                .join("RelicCoH2.English.ucs"),
        ];
        for p in &candidates {
            if p.is_file() {
                return Self::from_file(p);
            }
        }
        Err(RgdError::Invalid(format!(
            "RelicCoH2.{cap}.ucs not found under {}",
            coh2_dir.display()
        )))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: i32) -> Option<&str> {
        self.entries.get(&id).map(String::as_str)
    }

    /// Resolve a CoH2 RGD locstring such as `"$11079600"` or `"11079600"`.
    pub fn resolve_locstring<'a>(&'a self, raw: &'a str) -> Option<&'a str> {
        let trimmed = raw.trim();
        let num = trimmed.strip_prefix('$').unwrap_or(trimmed);
        let id = num.parse::<i32>().ok()?;
        if id == 0 {
            return None;
        }
        self.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utf16le_ucs() {
        let sample = "11079600\tConscript Squad\r\n11005116\tMolotov Cocktail\r\n";
        let mut bytes = vec![0xFF, 0xFE];
        for u in sample.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let ucs = UcsTable::parse(&bytes).unwrap();
        assert_eq!(ucs.len(), 2);
        assert_eq!(ucs.get(11079600), Some("Conscript Squad"));
        assert_eq!(ucs.resolve_locstring("$11005116"), Some("Molotov Cocktail"));
        assert_eq!(ucs.resolve_locstring("$0"), None);
    }
}
