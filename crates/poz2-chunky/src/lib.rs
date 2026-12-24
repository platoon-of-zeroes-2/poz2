use std::io::Cursor;

use byteorder::{LittleEndian, ReadBytesExt};

const CHUNKY_MAGIC: &[u8; 16] = b"Relic Chunky\r\n\x1a\0";

#[derive(Debug, thiserror::Error)]
pub enum ChunkyError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid Relic Chunky header: {0}")]
    InvalidHeader(String),
    #[error("chunk out of bounds at offset {offset:#x} (needed {needed}, available {available})")]
    OutOfBounds {
        offset: usize,
        needed: usize,
        available: usize,
    },
}

pub type Result<T> = std::result::Result<T, ChunkyError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkKind {
    Fold,
    Data,
}

#[derive(Debug, Clone)]
pub struct ChunkyHeader {
    pub version: u32,
    pub platform: u32,
    pub header_size: u32,
    pub chunk_header_size: u32,
    pub min_version: u32,
}

#[derive(Debug, Clone)]
pub struct Chunk<'a> {
    pub kind: ChunkKind,
    pub id: [u8; 4],
    pub version: u32,
    pub name: String,
    pub data: &'a [u8],
    pub children: Vec<Chunk<'a>>,
}

impl<'a> Chunk<'a> {
    pub fn id_str(&self) -> &str {
        std::str::from_utf8(&self.id).unwrap_or("????")
    }

    pub fn find_child(&self, id: &str) -> Option<&Chunk<'a>> {
        self.children.iter().find(|c| c.id_str() == id)
    }

    /// Find a nested chunk by a slice of 4-character chunk IDs, e.g. `&["SCEN", "GEWD", "TERR", "INFO"]`.
    pub fn find_path(&self, path: &[&str]) -> Option<&Chunk<'a>> {
        let mut cur = self;
        for &seg in path {
            cur = cur.find_child(seg)?;
        }
        Some(cur)
    }
}

#[derive(Debug, Clone)]
pub struct ChunkyFile<'a> {
    pub header: ChunkyHeader,
    pub chunks: Vec<Chunk<'a>>,
}

impl<'a> ChunkyFile<'a> {
    pub fn parse(buf: &'a [u8]) -> Result<Self> {
        if buf.len() < 36 || &buf[0..16] != CHUNKY_MAGIC {
            return Err(ChunkyError::InvalidHeader(
                "missing Relic Chunky magic".into(),
            ));
        }

        let mut c = Cursor::new(&buf[16..36]);
        let version = c.read_u32::<LittleEndian>()?;
        let platform = c.read_u32::<LittleEndian>()?;
        let header_size = c.read_u32::<LittleEndian>()?;
        let chunk_header_size = c.read_u32::<LittleEndian>()?;
        let min_version = c.read_u32::<LittleEndian>()?;

        if version != 3 {
            return Err(ChunkyError::InvalidHeader(format!(
                "unsupported Relic Chunky version {version} (expected 3)"
            )));
        }

        let start = header_size as usize;
        if start > buf.len() {
            return Err(ChunkyError::OutOfBounds {
                offset: 0,
                needed: start,
                available: buf.len(),
            });
        }

        let header = ChunkyHeader {
            version,
            platform,
            header_size,
            chunk_header_size,
            min_version,
        };
        let chunks = parse_chunks(buf, start, buf.len(), chunk_header_size as usize)?;
        Ok(Self { header, chunks })
    }

    pub fn find_path(&self, path: &[&str]) -> Option<&Chunk<'a>> {
        let (&first, rest) = path.split_first()?;
        let root = self.chunks.iter().find(|c| c.id_str() == first)?;
        root.find_path(rest)
    }
}

fn parse_chunks<'a>(
    buf: &'a [u8],
    mut pos: usize,
    end: usize,
    chunk_header_size: usize,
) -> Result<Vec<Chunk<'a>>> {
    let mut out = Vec::new();
    while pos + chunk_header_size <= end {
        let kind_bytes = &buf[pos..pos + 4];
        let kind = match kind_bytes {
            b"FOLD" => ChunkKind::Fold,
            b"DATA" => ChunkKind::Data,
            other => {
                return Err(ChunkyError::InvalidHeader(format!(
                    "unexpected chunk kind {:?} at {pos:#x}",
                    other
                )));
            }
        };
        let mut id = [0u8; 4];
        id.copy_from_slice(&buf[pos + 4..pos + 8]);

        let mut c = Cursor::new(&buf[pos + 8..pos + 28]);
        let version = c.read_u32::<LittleEndian>()?;
        let data_size = c.read_u32::<LittleEndian>()? as usize;
        let name_len = c.read_u32::<LittleEndian>()? as usize;
        let _unk1 = c.read_i32::<LittleEndian>()?;
        let _unk2 = c.read_u32::<LittleEndian>()?;

        let name_start = pos + chunk_header_size;
        let data_start = name_start.checked_add(name_len).ok_or(ChunkyError::OutOfBounds {
            offset: pos,
            needed: name_len,
            available: end.saturating_sub(name_start),
        })?;
        let data_end = data_start.checked_add(data_size).ok_or(ChunkyError::OutOfBounds {
            offset: data_start,
            needed: data_size,
            available: end.saturating_sub(data_start),
        })?;
        if data_end > end {
            return Err(ChunkyError::OutOfBounds {
                offset: data_start,
                needed: data_size,
                available: end.saturating_sub(data_start),
            });
        }

        let raw_name = &buf[name_start..data_start];
        let trimmed = raw_name
            .iter()
            .position(|&b| b == 0)
            .map(|i| &raw_name[..i])
            .unwrap_or(raw_name);
        let name = String::from_utf8_lossy(trimmed).into_owned();
        let data = &buf[data_start..data_end];

        let children = if kind == ChunkKind::Fold {
            parse_chunks(buf, data_start, data_end, chunk_header_size)?
        } else {
            Vec::new()
        };

        out.push(Chunk {
            kind,
            id,
            version,
            name,
            data,
            children,
        });
        pos = data_end;
    }
    Ok(out)
}
