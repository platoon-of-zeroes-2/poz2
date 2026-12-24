use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use byteorder::{LittleEndian, ReadBytesExt};
use flate2::read::ZlibDecoder;

use crate::{Result, VfsError, normalize_vfs_path};

const SGA_MAGIC: &[u8; 8] = b"_ARCHIVE";
const SGA_V7: u32 = 7;
const HEADER_SIZE: usize = 0x98;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageType {
    Stored = 0,
    StreamCompressed = 1,
    BufferCompressed = 2,
}

impl StorageType {
    fn from_u8(v: u8) -> Result<Self> {
        match v {
            0 => Ok(Self::Stored),
            1 => Ok(Self::StreamCompressed),
            2 => Ok(Self::BufferCompressed),
            other => Err(VfsError::InvalidSga(format!(
                "unsupported SGA storage type {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SgaTocRoot {
    pub alias: String,
    pub name: String,
    pub folder_start: u32,
    pub folder_end: u32,
    pub file_start: u32,
    pub file_end: u32,
    pub root_folder: u32,
}

#[derive(Debug, Clone)]
pub struct SgaFileEntry {
    /// Normalized VFS path (lowercase, forward slashes, without TOC alias prefix).
    pub path: String,
    /// TOC alias (e.g. `"attrib"`, `"data"`).
    pub alias: String,
    /// Offset relative to the archive's `data_offset`.
    pub data_rel_offset: u32,
    pub compressed_len: u32,
    pub uncompressed_len: u32,
    pub mtime: u32,
    pub verification_type: u8,
    pub storage_type: StorageType,
    pub crc32: u32,
}

#[derive(Debug)]
pub struct SgaArchive {
    pub path: PathBuf,
    pub name: String,
    pub version: u32,
    pub data_offset: u64,
    pub block_size: u32,
    pub tocs: Vec<SgaTocRoot>,
    pub files: Vec<SgaFileEntry>,
}

impl SgaArchive {
    pub fn open(path: &Path) -> Result<Self> {
        let mut f = File::open(path)?;
        let mut hdr = [0u8; HEADER_SIZE];
        f.read_exact(&mut hdr)?;

        if &hdr[0..8] != SGA_MAGIC {
            return Err(VfsError::InvalidSga(format!(
                "{}: bad magic {:?}",
                path.display(),
                &hdr[0..8]
            )));
        }

        let mut hc = Cursor::new(&hdr[8..]);
        let version = hc.read_u32::<LittleEndian>()?;
        if version != SGA_V7 {
            return Err(VfsError::InvalidSga(format!(
                "{}: unsupported SGA version {version} (expected 7)",
                path.display()
            )));
        }

        let mut name_units = Vec::with_capacity(64);
        for _ in 0..64 {
            name_units.push(hc.read_u16::<LittleEndian>()?);
        }
        let end_nul = name_units
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(name_units.len());
        let name = String::from_utf16_lossy(&name_units[..end_nul]);

        let toc_size = hc.read_u32::<LittleEndian>()? as usize;
        let data_offset = u64::from(hc.read_u32::<LittleEndian>()?);
        let _reserved = hc.read_u32::<LittleEndian>()?;

        let mut toc = vec![0u8; toc_size];
        f.read_exact(&mut toc)?;

        if toc.len() < 40 {
            return Err(VfsError::InvalidSga("TOC smaller than 40 bytes".into()));
        }

        let mut tc = Cursor::new(&toc[0..40]);
        let toc_off = tc.read_u32::<LittleEndian>()? as usize;
        let toc_cnt = tc.read_u32::<LittleEndian>()? as usize;
        let fld_off = tc.read_u32::<LittleEndian>()? as usize;
        let fld_cnt = tc.read_u32::<LittleEndian>()? as usize;
        let fil_off = tc.read_u32::<LittleEndian>()? as usize;
        let fil_cnt = tc.read_u32::<LittleEndian>()? as usize;
        let str_off = tc.read_u32::<LittleEndian>()? as usize;
        let _str_cnt = tc.read_u32::<LittleEndian>()? as usize;
        let _hash_off = tc.read_u32::<LittleEndian>()? as usize;
        let block_size = tc.read_u32::<LittleEndian>()?;

        // Parse TOC roots (148 bytes each)
        let mut tocs = Vec::with_capacity(toc_cnt);
        for i in 0..toc_cnt {
            let base = toc_off + i * 148;
            if base + 148 > toc.len() {
                return Err(VfsError::InvalidSga("TOC entry out of bounds".into()));
            }
            let alias = read_cstr(&toc[base..base + 64]);
            let tname = read_cstr(&toc[base + 64..base + 128]);
            let mut rc = Cursor::new(&toc[base + 128..base + 148]);
            let folder_start = rc.read_u32::<LittleEndian>()?;
            let folder_end = rc.read_u32::<LittleEndian>()?;
            let file_start = rc.read_u32::<LittleEndian>()?;
            let file_end = rc.read_u32::<LittleEndian>()?;
            let root_folder = rc.read_u32::<LittleEndian>()?;
            tocs.push(SgaTocRoot {
                alias,
                name: tname,
                folder_start,
                folder_end,
                file_start,
                file_end,
                root_folder,
            });
        }

        // Map file index -> (alias, folder_path)
        let mut file_owners: Vec<(String, String)> = vec![(String::new(), String::new()); fil_cnt];
        for root in &tocs {
            let f_start = root.folder_start as usize;
            let f_end = (root.folder_end as usize).min(fld_cnt);
            for fi in f_start..f_end {
                let base = fld_off + fi * 20;
                if base + 20 > toc.len() {
                    return Err(VfsError::InvalidSga("folder entry out of bounds".into()));
                }
                let mut fc = Cursor::new(&toc[base..base + 20]);
                let name_off = fc.read_u32::<LittleEndian>()? as usize;
                let _sub_start = fc.read_u32::<LittleEndian>()?;
                let _sub_end = fc.read_u32::<LittleEndian>()?;
                let file_start = fc.read_u32::<LittleEndian>()? as usize;
                let file_end = fc.read_u32::<LittleEndian>()? as usize;
                let folder_name = read_cstr_at(&toc, str_off + name_off)?;
                let end = file_end.min(fil_cnt);
                for owner in file_owners.iter_mut().take(end).skip(file_start) {
                    *owner = (root.alias.to_ascii_lowercase(), folder_name.clone());
                }
            }
        }

        // Parse File entries (30 bytes each)
        let mut files = Vec::with_capacity(fil_cnt);
        for (i, (alias, folder)) in file_owners.iter().enumerate() {
            let base = fil_off + i * 30;
            if base + 30 > toc.len() {
                return Err(VfsError::InvalidSga("file entry out of bounds".into()));
            }
            let mut fc = Cursor::new(&toc[base..base + 30]);
            let name_off = fc.read_u32::<LittleEndian>()? as usize;
            let data_rel_offset = fc.read_u32::<LittleEndian>()?;
            let compressed_len = fc.read_u32::<LittleEndian>()?;
            let uncompressed_len = fc.read_u32::<LittleEndian>()?;
            let mtime = fc.read_u32::<LittleEndian>()?;
            let verification_type = fc.read_u8()?;
            let storage_type = StorageType::from_u8(fc.read_u8()?)?;
            let crc32 = fc.read_u32::<LittleEndian>()?;
            let _hash_offset = fc.read_u32::<LittleEndian>()?;

            let fname = read_cstr_at(&toc, str_off + name_off)?;
            let joined = if folder.is_empty() {
                fname
            } else {
                format!("{folder}/{fname}")
            };
            files.push(SgaFileEntry {
                path: normalize_vfs_path(&joined),
                alias: alias.clone(),
                data_rel_offset,
                compressed_len,
                uncompressed_len,
                mtime,
                verification_type,
                storage_type,
                crc32,
            });
        }

        Ok(Self {
            path: path.to_path_buf(),
            name,
            version,
            data_offset,
            block_size,
            tocs,
            files,
        })
    }

    pub fn read_file(&self, entry: &SgaFileEntry, verify_crc: bool) -> Result<Vec<u8>> {
        let mut f = File::open(&self.path)?;
        let abs_offset = self.data_offset + u64::from(entry.data_rel_offset);
        f.seek(SeekFrom::Start(abs_offset))?;

        let mut raw = vec![0u8; entry.compressed_len as usize];
        f.read_exact(&mut raw)?;

        if verify_crc && entry.crc32 != 0 {
            let actual = crc32fast::hash(&raw);
            if actual != entry.crc32 {
                return Err(VfsError::CrcMismatch {
                    path: entry.path.clone(),
                    expected: entry.crc32,
                    actual,
                });
            }
        }

        match entry.storage_type {
            StorageType::Stored => Ok(raw),
            StorageType::StreamCompressed | StorageType::BufferCompressed => {
                let mut decoder = ZlibDecoder::new(Cursor::new(&raw));
                let mut out = Vec::with_capacity(entry.uncompressed_len as usize);
                decoder.read_to_end(&mut out)?;
                if out.len() != entry.uncompressed_len as usize {
                    return Err(VfsError::DecompressSizeMismatch {
                        path: entry.path.clone(),
                        expected: entry.uncompressed_len as usize,
                        actual: out.len(),
                    });
                }
                Ok(out)
            }
        }
    }
}

fn read_cstr(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

fn read_cstr_at(buf: &[u8], offset: usize) -> Result<String> {
    if offset >= buf.len() {
        return Err(VfsError::InvalidSga(format!(
            "string table offset {offset:#x} out of bounds ({:#x})",
            buf.len()
        )));
    }
    Ok(read_cstr(&buf[offset..]))
}
