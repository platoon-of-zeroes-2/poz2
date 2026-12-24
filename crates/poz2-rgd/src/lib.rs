pub mod hash;
pub mod ucs;

use std::io::Cursor;

use byteorder::{LittleEndian, ReadBytesExt};
use poz2_chunky::ChunkyFile;
use serde_json::{Map, Number, Value};

pub use hash::{KeyDictionary, lookup2, rgd_key_hash};
pub use ucs::UcsTable;

#[derive(Debug, thiserror::Error)]
pub enum RgdError {
    #[error("Chunky container error: {0}")]
    Chunky(#[from] poz2_chunky::ChunkyError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("missing DATA:AEGD chunk in RGD file")]
    MissingAegd,
    #[error("invalid RGD data: {0}")]
    Invalid(String),
    #[error("AEGD CRC32 mismatch: expected {expected:#010x}, got {actual:#010x}")]
    CrcMismatch { expected: u32, actual: u32 },
}

pub type Result<T> = std::result::Result<T, RgdError>;

#[derive(Debug, Clone)]
pub enum RgdValue {
    Float(f32),
    Int(i32),
    Bool(bool),
    String(String),
    WString(String),
    Table(RgdTable),
    List(RgdTable),
    Unknown { type_id: u32, raw_offset: usize },
}

#[derive(Debug, Clone)]
pub struct RgdEntry {
    pub key_hash: u32,
    pub value: RgdValue,
}

#[derive(Debug, Clone)]
pub struct RgdTable {
    pub entries: Vec<RgdEntry>,
}

impl RgdTable {
    pub fn get_by_hash(&self, hash: u32) -> Option<&RgdValue> {
        self.entries
            .iter()
            .find(|e| e.key_hash == hash)
            .map(|e| &e.value)
    }

    pub fn get(&self, key: &str) -> Option<&RgdValue> {
        self.get_by_hash(rgd_key_hash(key))
    }

    /// Return all values stored under a repeated key hash (RGD encodes lists as repeated keys).
    pub fn get_all_by_hash(&self, hash: u32) -> impl Iterator<Item = &RgdValue> {
        self.entries
            .iter()
            .filter(move |e| e.key_hash == hash)
            .map(|e| &e.value)
    }

    /// Return all values stored under a repeated key name.
    pub fn get_all(&self, key: &str) -> impl Iterator<Item = &RgdValue> {
        self.get_all_by_hash(rgd_key_hash(key))
    }

    /// Walk nested tables by key path (e.g. `&["weapon_bag", "damage", "max"]`).
    pub fn get_path(&self, path: &[&str]) -> Option<&RgdValue> {
        let (&first, rest) = path.split_first()?;
        let val = self.get(first)?;
        if rest.is_empty() {
            Some(val)
        } else {
            val.as_table()?.get_path(rest)
        }
    }

    pub fn to_json(&self, dict: &KeyDictionary) -> Value {
        let mut obj = Map::new();
        for entry in &self.entries {
            let k = dict.format_key(entry.key_hash);
            let v = entry.value.to_json(dict);
            match obj.get_mut(&k) {
                None => {
                    obj.insert(k, v);
                }
                Some(Value::Array(arr)) => {
                    arr.push(v);
                }
                Some(existing) => {
                    let prev = std::mem::replace(existing, Value::Null);
                    *existing = Value::Array(vec![prev, v]);
                }
            }
        }
        Value::Object(obj)
    }
}

impl RgdValue {
    pub fn as_table(&self) -> Option<&RgdTable> {
        match self {
            RgdValue::Table(t) | RgdValue::List(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        match self {
            RgdValue::Float(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            RgdValue::Int(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            RgdValue::Bool(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            RgdValue::String(s) | RgdValue::WString(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn to_json(&self, dict: &KeyDictionary) -> Value {
        match self {
            RgdValue::Float(f) => Number::from_f64(f64::from(*f))
                .map(Value::Number)
                .unwrap_or(Value::Null),
            RgdValue::Int(i) => Value::Number((*i).into()),
            RgdValue::Bool(b) => Value::Bool(*b),
            RgdValue::String(s) | RgdValue::WString(s) => Value::String(s.clone()),
            RgdValue::Table(t) | RgdValue::List(t) => t.to_json(dict),
            RgdValue::Unknown {
                type_id,
                raw_offset,
            } => Value::String(format!("<unknown type={type_id} off={raw_offset:#x}>")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RgdFile {
    pub crc32: u32,
    pub root: RgdTable,
}

impl RgdFile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let chunky = ChunkyFile::parse(bytes)?;
        let aegd = chunky
            .chunks
            .iter()
            .find(|c| c.id_str() == "AEGD")
            .ok_or(RgdError::MissingAegd)?;

        if aegd.data.len() < 8 {
            return Err(RgdError::Invalid("AEGD chunk shorter than 8 bytes".into()));
        }

        let mut c = Cursor::new(&aegd.data[0..8]);
        let expected_crc = c.read_u32::<LittleEndian>()?;
        let payload_len = c.read_u32::<LittleEndian>()? as usize;
        if 8 + payload_len > aegd.data.len() {
            return Err(RgdError::Invalid(format!(
                "AEGD payload length {payload_len} exceeds chunk size {}",
                aegd.data.len()
            )));
        }

        let body = &aegd.data[8..8 + payload_len];
        let actual_crc = crc32fast::hash(body);
        if actual_crc != expected_crc {
            return Err(RgdError::CrcMismatch {
                expected: expected_crc,
                actual: actual_crc,
            });
        }

        let root = parse_table(body, 0, 0)?;
        Ok(Self {
            crc32: expected_crc,
            root,
        })
    }

    pub fn pbgid(&self) -> Option<i32> {
        self.root.get("pbgid").and_then(RgdValue::as_i32)
    }

    pub fn to_json(&self, dict: &KeyDictionary) -> Value {
        self.root.to_json(dict)
    }
}

fn parse_table(buf: &[u8], offset: usize, depth: usize) -> Result<RgdTable> {
    if depth > 64 {
        return Err(RgdError::Invalid("RGD table recursion limit exceeded".into()));
    }
    if offset + 4 > buf.len() {
        return Err(RgdError::Invalid(format!(
            "table header out of bounds at {offset:#x}"
        )));
    }

    let mut c = Cursor::new(&buf[offset..]);
    let count = c.read_u32::<LittleEndian>()? as usize;
    let entries_start = offset + 4;
    let data_start = entries_start
        .checked_add(count.saturating_mul(12))
        .ok_or_else(|| RgdError::Invalid("table entry count overflow".into()))?;
    if data_start > buf.len() {
        return Err(RgdError::Invalid(format!(
            "table entries out of bounds at {offset:#x} (count={count})"
        )));
    }

    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let eoff = entries_start + i * 12;
        let mut ec = Cursor::new(&buf[eoff..eoff + 12]);
        let key_hash = ec.read_u32::<LittleEndian>()?;
        let type_id = ec.read_u32::<LittleEndian>()?;
        let val_rel = ec.read_u32::<LittleEndian>()? as usize;
        let abs = data_start + val_rel;
        if abs > buf.len() {
            return Err(RgdError::Invalid(format!(
                "value offset {abs:#x} out of bounds for key {key_hash:#010x}"
            )));
        }

        let value = match type_id {
            0 => {
                if abs + 4 > buf.len() {
                    return Err(RgdError::Invalid("f32 out of bounds".into()));
                }
                RgdValue::Float(Cursor::new(&buf[abs..abs + 4]).read_f32::<LittleEndian>()?)
            }
            1 => {
                if abs + 4 > buf.len() {
                    return Err(RgdError::Invalid("i32 out of bounds".into()));
                }
                RgdValue::Int(Cursor::new(&buf[abs..abs + 4]).read_i32::<LittleEndian>()?)
            }
            2 => {
                if abs + 1 > buf.len() {
                    return Err(RgdError::Invalid("bool out of bounds".into()));
                }
                RgdValue::Bool(buf[abs] != 0)
            }
            3 => {
                let end = buf[abs..]
                    .iter()
                    .position(|&b| b == 0)
                    .map(|p| abs + p)
                    .unwrap_or(buf.len());
                RgdValue::String(String::from_utf8_lossy(&buf[abs..end]).into_owned())
            }
            4 => {
                let mut units = Vec::new();
                let mut p = abs;
                while p + 2 <= buf.len() {
                    let u = u16::from_le_bytes([buf[p], buf[p + 1]]);
                    if u == 0 {
                        break;
                    }
                    units.push(u);
                    p += 2;
                }
                RgdValue::WString(String::from_utf16_lossy(&units))
            }
            100 => RgdValue::Table(parse_table(buf, abs, depth + 1)?),
            101 => RgdValue::List(parse_table(buf, abs, depth + 1)?),
            other => RgdValue::Unknown {
                type_id: other,
                raw_offset: abs,
            },
        };

        entries.push(RgdEntry { key_hash, value });
    }

    Ok(RgdTable { entries })
}
