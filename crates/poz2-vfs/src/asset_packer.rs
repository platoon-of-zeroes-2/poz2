//! A compact local copy of the CoH2 files POZ2 reads: the library behind `poz2 pack-assets`
//! and the game's own asset packer.
//!
//! **Personal use only.** The packed folder is made of Relic's files, out of the copy of
//! Company of Heroes 2 on your own machine. It is for you, on your computers. Never upload,
//! share or commit it: POZ2 ships no game file, and neither may you. [`pack`] refuses to
//! write into a git work tree, whoever calls it.
//!
//! The Steam folder holds the campaign movies, two campaigns, Theater of War, low-detail
//! twins of the art and sound, and a dozen numbered paint schemes for every vehicle, none of
//! which POZ2 opens. What is left is written as SGA v7 archives of the same names, every
//! file's compressed bytes copied as they are, with a `RelicCoH2.module` that mounts them
//! the way the retail one does. [`Vfs::mount`] reads the result like an install: point
//! `--coh2-dir`, `COH2_DIR` or `coh2_path.txt` at it ([`remember_pack`] does the last).
//!
//! What is dropped is a list of things known not to be used ([`unneeded`]); a file the list
//! does not know is kept.
//!
//! [`plan_pack`] decides, [`pack`] writes and reads everything back. Both stop within one
//! file once their `cancel` flag is set; a cancelled pack removes what it wrote.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::steam::{COH2_PATH_FILE_NAME, save_coh2_dir_to_profiles, saved_coh2_dir_from_profiles};
use crate::{
    SgaArchive, SgaFileEntry, StorageType, Vfs, VfsError, VfsSource, normalize_vfs_path, should_mount_section,
};

const MODULE_FILE: &str = "RelicCoH2.module";
/// Read for the names of the attribute keys (`poz2_rgd::KeyDictionary::from_coh2_dir`):
/// without them no squad has its abilities and upgrades.
const KEY_NAMES_FILE: &str = "RelicCoH2.exe";
/// First line of a packed folder's module: how [`pack`] knows one it may write over.
const PACK_MARK: &str = ";; Compact asset folder written by poz2 pack-assets";
/// In a packed folder until its last file is checked. A pack the power cut short can then
/// be written over instead of being somebody's unknown folder.
const UNFINISHED_FILE: &str = "poz2-pack-unfinished.txt";

/// The notice every front end shows before it packs.
pub const LEGAL_NOTICE: &str = "\
PERSONAL LOCAL USE ONLY. This copies files out of the copy of Company of Heroes 2 that you \
legally own, for yourself, on your own machines. They stay the property of their owners. \
Never upload, share, sell or commit the packed folder. POZ2 itself contains no game files.";

/// Why a pack was not made.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    /// The caller's `cancel` flag was set.
    #[error("packing was cancelled")]
    Cancelled,
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Vfs(#[from] VfsError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    TooLarge(#[from] std::num::TryFromIntError),
    #[error("{what}")]
    Context {
        what: String,
        #[source]
        source: Box<PackError>,
    },
}

pub type PackResult<T> = std::result::Result<T, PackError>;

fn refused<T>(why: impl Into<String>) -> PackResult<T> {
    Err(PackError::Refused(why.into()))
}

fn ensure(ok: bool, why: impl FnOnce() -> String) -> PackResult<()> {
    if ok { Ok(()) } else { refused(why()) }
}

impl PackError {
    fn context(self, what: impl Into<String>) -> Self {
        Self::Context { what: what.into(), source: Box::new(self) }
    }
}

fn check_cancel(cancel: &AtomicBool) -> PackResult<()> {
    if cancel.load(Ordering::Relaxed) { Err(PackError::Cancelled) } else { Ok(()) }
}

/// What [`pack`] is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackPhase {
    /// Writing the archive `current_archive`.
    Archives,
    /// Copying the plain file `current_archive`.
    PlainFiles,
    /// Reading everything back against the install.
    Verifying,
}

/// How far a running [`pack`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackProgress<'a> {
    pub phase: PackPhase,
    /// Files written, or checked once `phase` is [`PackPhase::Verifying`].
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_written: u64,
    /// Bytes read back and compared.
    pub bytes_checked: u64,
    /// Bytes to write.
    pub bytes_total: u64,
    /// The archive or plain file in work, by its place under the install.
    pub current_archive: &'a str,
}

impl PackProgress<'_> {
    /// Share of the whole job that is done, `0.0` to `1.0`: half is writing, half checking.
    pub fn fraction(&self) -> f32 {
        let all = (self.bytes_total * 2).max(1);
        ((self.bytes_written + self.bytes_checked) as f64 / all as f64).clamp(0.0, 1.0) as f32
    }
}

/// What a finished [`pack`] made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackReport {
    /// Files read back and compared with the install.
    pub files_checked: usize,
    pub install_bytes: u64,
    pub packed_bytes: u64,
}

impl PackReport {
    pub fn saved_bytes(&self) -> u64 {
        self.install_bytes.saturating_sub(self.packed_bytes)
    }
}

/// Why a file of the install is not packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unneeded {
    Movies,
    LowDetail,
    VehicleSkins,
    SoloMissions,
    SoloSpeech,
    Duplicates,
    Programs,
}

impl Unneeded {
    pub fn label(self) -> &'static str {
        match self {
            Self::Movies => "campaign movies",
            Self::LowDetail => "archives POZ2 never mounts (low detail, other languages)",
            Self::VehicleSkins => "numbered vehicle paint schemes",
            Self::SoloMissions => "campaign, Ardennes Assault, Theater of War and tutorial maps",
            Self::SoloSpeech => "campaign, Ardennes Assault, Theater of War and tutorial speech",
            Self::Duplicates => "second copies of a file another archive already gives",
            Self::Programs => "programs, tools and other files",
        }
    }
}

/// Why POZ2 has no use for the file at VFS path `path`; `None` when it is packed.
pub fn unneeded(path: &str) -> Option<Unneeded> {
    if let Some(rest) = path.strip_prefix("data/scenarios/") {
        let solo = ["sp/", "tow/", "metamap/", "tutorial/"];
        return solo
            .iter()
            .any(|d| rest.starts_with(d))
            .then_some(Unneeded::SoloMissions);
    }
    if let Some(rest) = path.strip_prefix("data/sound/wav/speech/") {
        let solo = ["campaign/", "dlc", "tutorials/", "trailers/"];
        let assault = rest.starts_with("xp1/") && !rest.starts_with("xp1/gameplay");
        return (assault || solo.iter().any(|d| rest.starts_with(d)))
            .then_some(Unneeded::SoloSpeech);
    }
    if path.starts_with("data/art/armies/")
        && path.contains("/vehicles/")
        && skin_pack(path).is_some_and(is_paint_scheme)
    {
        return Some(Unneeded::VehicleSkins);
    }
    None
}

/// The skin folder a file lies in: `.../skins/<pack>/<file>`.
fn skin_pack(path: &str) -> Option<&str> {
    path.split_once("/skins/")?.1.split_once('/').map(|p| p.0)
}

/// A paint scheme of the player's inventory (`soviet_0004_winter`, `us_mwnl_summer`,
/// `british_0021_summer_ugc`). The plain `winter` coats and the skins that make another
/// unit of a model (`tiger_ace_summer`) are none.
fn is_paint_scheme(pack: &str) -> bool {
    let mut parts = pack.split('_');
    let army = matches!(
        parts.next(),
        Some("soviet" | "german" | "us" | "okw" | "british")
    );
    let number = parts
        .next()
        .is_some_and(|n| n == "mwnl" || (n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit())));
    army && number && matches!(parts.next(), Some("summer" | "winter"))
}

/// One archive of the packed folder.
#[derive(Debug)]
struct ArchivePlan {
    source: Arc<SgaArchive>,
    /// Its place under the install, and under the packed folder.
    rel: PathBuf,
    /// Indices into `source.files`, in the order they are written.
    keep: Vec<usize>,
}

/// One archive of a [`PackPlan`], for a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSummary {
    pub name: String,
    pub install_bytes: u64,
    pub packed_bytes: u64,
    pub files: usize,
}

/// What a pack writes and what it leaves behind.
#[derive(Debug)]
pub struct PackPlan {
    archives: Vec<ArchivePlan>,
    /// Plain files, by their place under the install.
    files: Vec<(PathBuf, u64)>,
    module: String,
    dropped: BTreeMap<Unneeded, (u64, u64)>,
    install_bytes: u64,
}

impl PackPlan {
    /// Size of the whole install.
    pub fn install_bytes(&self) -> u64 {
        self.install_bytes
    }

    /// The archives in the order they are written.
    pub fn archives(&self) -> Vec<ArchiveSummary> {
        let row = |a: &ArchivePlan| ArchiveSummary {
            name: a.rel.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            install_bytes: file_len(&a.source.path),
            packed_bytes: a.keep.iter().map(|&i| u64::from(a.source.files[i].compressed_len)).sum(),
            files: a.keep.len(),
        };
        self.archives.iter().map(row).collect()
    }

    /// Why files stay behind, with their bytes and (where counted) their number.
    pub fn left_behind(&self) -> &BTreeMap<Unneeded, (u64, u64)> {
        &self.dropped
    }

    fn files_total(&self) -> u64 {
        self.archives.iter().map(|a| a.keep.len() as u64).sum::<u64>() + self.files.len() as u64
    }

    /// Bytes of the packed folder, but for the archive tables of contents.
    pub fn payload_bytes(&self) -> u64 {
        let packed = |a: &ArchivePlan| -> u64 {
            let len = |&i: &usize| u64::from(a.source.files[i].compressed_len);
            a.keep.iter().map(len).sum()
        };
        self.archives.iter().map(packed).sum::<u64>()
            + self.files.iter().map(|f| f.1).sum::<u64>()
            + self.module.len() as u64
    }
}

/// The VFS path of an archive's file, as [`Vfs`] builds it.
fn vfs_path(file: &SgaFileEntry) -> String {
    let (alias, path) = (normalize_vfs_path(&file.alias), &file.path);
    if alias.is_empty() || *path == alias || path.starts_with(&format!("{alias}/")) {
        path.clone()
    } else {
        format!("{alias}/{path}")
    }
}

/// Every `skins\...` texture a packed model names itself, as `<pack>/<file>` in lower case.
fn skins_named_by_models(vfs: &Vfs, cancel: &AtomicBool) -> PackResult<BTreeSet<String>> {
    let mut named = BTreeSet::new();
    for e in vfs.iter() {
        let model = e.vfs_path.starts_with("data/art/") && e.vfs_path.ends_with(".rgm");
        if !model || unneeded(&e.vfs_path).is_some() {
            continue;
        }
        check_cancel(cancel)?;
        let Ok(mut bytes) = vfs.read_entry(e) else {
            continue;
        };
        bytes.make_ascii_lowercase();
        named.extend(skin_names_in(&bytes));
    }
    Ok(named)
}

/// The `<pack>/<file>` after each `skins\` in `bytes` (lower case).
fn skin_names_in(bytes: &[u8]) -> Vec<String> {
    let at = |w: &[u8]| w == b"skins\\" || w == b"skins/";
    let starts = bytes.windows(6).enumerate().filter(|(_, w)| at(w));
    starts
        .filter_map(|(i, _)| {
            let rest = &bytes[i + 6..];
            let end = rest
                .iter()
                .position(|b| !(b.is_ascii_graphic() || *b == b' '))
                .unwrap_or(rest.len());
            let name = String::from_utf8_lossy(&rest[..end]).replace('\\', "/");
            let stem = name.rsplit_once('.').map_or(name.as_str(), |n| n.0);
            stem.contains('/').then(|| stem.to_string())
        })
        .collect()
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(read) = std::fs::read_dir(dir) else {
        return 0;
    };
    read.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_bytes(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// Decide what of the install mounted as `vfs` (retail files only, no mod overlay) a compact
/// copy holds. Reads every model once; writes nothing.
pub fn plan_pack(vfs: &Vfs, locale: &str, cancel: &AtomicBool) -> PackResult<PackPlan> {
    let root = &vfs.root_dir;
    let rel_of = |p: &Path| -> PackResult<PathBuf> {
        let rel = p.strip_prefix(root).ok();
        let plain = rel.filter(|r| r.components().all(|c| matches!(c, Component::Normal(_))));
        match plain {
            Some(rel) => Ok(rel.to_path_buf()),
            None => refused(format!("a mounted file outside the install: {}", p.display())),
        }
    };
    let mut dropped: BTreeMap<Unneeded, (u64, u64)> = BTreeMap::new();
    let mut drop_file = |why: Unneeded, bytes: u64| {
        let d = dropped.entry(why).or_default();
        d.0 += bytes;
        d.1 += 1;
    };
    let named = skins_named_by_models(vfs, cancel)?;
    let wanted = |path: &str| match unneeded(path) {
        Some(Unneeded::VehicleSkins) => {
            let tail = path.split_once("/skins/").map_or("", |p| p.1);
            let stem = tail.rsplit_once('.').map_or(tail, |n| n.0);
            if named.contains(stem) {
                None
            } else {
                Some(Unneeded::VehicleSkins)
            }
        }
        why => why,
    };

    // Which archive's copy of each path the VFS serves.
    let mut served: BTreeSet<(PathBuf, usize)> = BTreeSet::new();
    let mut files = Vec::new();
    for e in vfs.iter() {
        match &e.source {
            VfsSource::ArchiveEntry {
                archive,
                entry_index,
            } => {
                served.insert((archive.path.clone(), *entry_index));
            }
            VfsSource::LooseFile(p) if wanted(&e.vfs_path).is_none() => {
                files.push((rel_of(p)?, e.uncompressed_len));
            }
            VfsSource::LooseFile(_) => {}
        }
    }
    let mut archives: Vec<ArchivePlan> = Vec::new();
    for source in &vfs.archives {
        let mut keep = Vec::new();
        for (i, f) in source.files.iter().enumerate() {
            let bytes = u64::from(f.compressed_len);
            if let Some(why) = wanted(&vfs_path(f)) {
                drop_file(why, bytes);
            } else if !served.contains(&(source.path.clone(), i)) {
                drop_file(Unneeded::Duplicates, bytes);
            } else {
                keep.push(i);
            }
        }
        if !keep.is_empty() {
            archives.push(ArchivePlan {
                source: source.clone(),
                rel: rel_of(&source.path)?,
                keep,
            });
        }
    }

    // The strings, and the program that knows the attribute keys by name.
    for name in ["english", locale] {
        let cap = capitalized(name);
        let ucs = PathBuf::from("CoH2").join("Locale").join(&cap);
        let ucs = ucs.join(format!("RelicCoH2.{cap}.ucs"));
        if !files.iter().any(|f| f.0 == ucs)
            && let Ok(m) = std::fs::metadata(root.join(&ucs))
        {
            files.push((ucs, m.len()));
        }
    }
    let program = std::fs::metadata(root.join(KEY_NAMES_FILE)).map_err(|e| {
        PackError::from(e).context(format!(
            "{KEY_NAMES_FILE} is missing from {}: units need the names in it",
            root.display()
        ))
    })?;
    files.push((KEY_NAMES_FILE.into(), program.len()));

    // What the install holds besides.
    let install_bytes = dir_bytes(root);
    let coh2 = root.join("CoH2");
    let movies = dir_bytes(&coh2.join("Movies"));
    let mounted: u64 = vfs.archives.iter().map(|a| file_len(&a.path)).sum();
    let unmounted = dir_bytes(&coh2.join("Archives")).saturating_sub(mounted);
    let plain: u64 = files.iter().map(|f| f.1).sum();
    let other = install_bytes.saturating_sub(movies + unmounted + mounted + plain);
    for (why, bytes) in [
        (Unneeded::Movies, movies),
        (Unneeded::LowDetail, unmounted),
        (Unneeded::Programs, other),
    ] {
        dropped.insert(why, (bytes, 0));
    }
    let module = module_text(vfs, locale, &archives, &files);
    ensure(!archives.is_empty(), || format!("no archive of {} is mounted", root.display()))?;
    Ok(PackPlan {
        archives,
        files,
        module,
        dropped,
        install_bytes,
    })
}

fn file_len(p: &Path) -> u64 {
    std::fs::metadata(p).map_or(0, |m| m.len())
}

fn capitalized(name: &str) -> String {
    let mut c = name.chars();
    c.next().map_or(String::new(), |f| {
        f.to_uppercase()
            .chain(c.flat_map(char::to_lowercase))
            .collect()
    })
}

/// A module that mounts the packed archives in the sections, and so in the order of
/// precedence, the retail one mounts them in.
fn module_text(
    vfs: &Vfs,
    locale: &str,
    archives: &[ArchivePlan],
    files: &[(PathBuf, u64)],
) -> String {
    use std::fmt::Write as _;
    let win = |p: &Path| {
        let parts: Vec<_> = p.iter().map(|c| c.to_string_lossy().into_owned()).collect();
        parts.join("\\")
    };
    let key = |p: &str| normalize_vfs_path(p.trim_end_matches(".sga"));
    let packed: BTreeMap<String, String> = archives
        .iter()
        .map(|a| win(&a.rel.with_extension("")))
        .map(|p| (key(&p), p))
        .collect();
    let mut out = format!(
        "{PACK_MARK}\r\n;; Made from your own copy of the game, for your own use: never share \
         or publish it.\r\n\r\n[global]\r\n"
    );
    for sec in &vfs.module.sections {
        let mounts: Vec<&String> = sec
            .archives
            .iter()
            .filter_map(|a| packed.get(&key(a)))
            .collect();
        let folder = sec.folder.as_ref().filter(|f| {
            let at = format!("{}/", normalize_vfs_path(f));
            files
                .iter()
                .any(|p| normalize_vfs_path(&win(&p.0)).starts_with(&at))
        });
        // What the VFS mounts; the strings are read by path.
        let mounted = should_mount_section(&sec.namespace, &sec.qualifier, &locale.to_lowercase());
        if !mounted || (mounts.is_empty() && folder.is_none()) {
            continue;
        }
        let _ = write!(out, "\r\n[{}]\r\n", sec.name);
        if let Some(f) = folder {
            let _ = write!(out, "folder = {f}\r\n");
        }
        for (i, a) in mounts.iter().enumerate() {
            let _ = write!(out, "archive.{:02} = {a}\r\n", i + 1);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// SGA v7
// ---------------------------------------------------------------------------------------

const HEADER_LEN: u64 = 0x98;
const TOC_HEADER_LEN: usize = 40;
const ROOT_LEN: usize = 148;
const FOLDER_LEN: usize = 20;
const FILE_LEN: usize = 30;

#[derive(Default)]
struct Folder {
    dirs: BTreeMap<String, Folder>,
    files: Vec<(String, usize)>,
}

/// A table of contents for the files `keep` of `source`, and the order their data follows
/// in.
fn table_of_contents(source: &SgaArchive, keep: &[usize]) -> PackResult<(Vec<u8>, Vec<usize>)> {
    // One tree a root: SGA keeps each folder's subfolders, and its files, side by side.
    let mut roots: BTreeMap<String, Folder> = BTreeMap::new();
    for &i in keep {
        let f = &source.files[i];
        let mut dir = roots.entry(f.alias.clone()).or_default();
        let (folders, name) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
        for part in folders.split('/').filter(|p| !p.is_empty()) {
            dir = dir.dirs.entry(part.to_string()).or_default();
        }
        dir.files.push((name.to_string(), i));
    }

    struct Row {
        name: u32,
        dirs: (u32, u32),
        files: (u32, u32),
    }
    let mut strings: Vec<u8> = Vec::new();
    let mut intern = |s: &str| -> PackResult<u32> {
        let at = u32::try_from(strings.len())?;
        strings.extend_from_slice(s.as_bytes());
        strings.push(0);
        Ok(at)
    };
    let mut rows: Vec<Row> = Vec::new();
    let mut order: Vec<usize> = Vec::new();
    let mut names: Vec<u32> = Vec::new();
    let mut spans = Vec::new();
    for (alias, tree) in &roots {
        let (first_row, first_file) = (rows.len(), order.len());
        // Breadth first: when a folder is reached its row exists, and its children go to
        // the end one after the other.
        let mut queue = std::collections::VecDeque::from([(String::new(), tree)]);
        rows.push(Row {
            name: intern("")?,
            dirs: (0, 0),
            files: (0, 0),
        });
        let mut row = first_row;
        while let Some((path, dir)) = queue.pop_front() {
            let dirs = rows.len() as u32;
            for (name, child) in &dir.dirs {
                let full = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}\\{name}")
                };
                rows.push(Row {
                    name: intern(&full)?,
                    dirs: (0, 0),
                    files: (0, 0),
                });
                queue.push_back((full, child));
            }
            let files = order.len() as u32;
            for (name, i) in &dir.files {
                names.push(intern(name)?);
                order.push(*i);
            }
            rows[row].dirs = (dirs, rows.len() as u32);
            rows[row].files = (files, order.len() as u32);
            row += 1;
        }
        spans.push((
            alias.clone(),
            first_row,
            rows.len(),
            first_file,
            order.len(),
        ));
    }

    let root_at = TOC_HEADER_LEN;
    let folder_at = root_at + spans.len() * ROOT_LEN;
    let file_at = folder_at + rows.len() * FOLDER_LEN;
    let string_at = file_at + order.len() * FILE_LEN;
    let end = string_at + strings.len();
    let mut toc = Vec::with_capacity(end);
    let put = |toc: &mut Vec<u8>, v: usize| -> PackResult<()> {
        toc.extend_from_slice(&u32::try_from(v)?.to_le_bytes());
        Ok(())
    };
    for v in [
        root_at,
        spans.len(),
        folder_at,
        rows.len(),
        file_at,
        order.len(),
        string_at,
        rows.len() + order.len(),
        end,
        source.block_size as usize,
    ] {
        put(&mut toc, v)?;
    }
    for (alias, row0, row1, file0, file1) in &spans {
        for text in [alias, &source.name] {
            let mut field = [0u8; 64];
            let n = text.len().min(63);
            field[..n].copy_from_slice(&text.as_bytes()[..n]);
            toc.extend_from_slice(&field);
        }
        for v in [row0, row1, file0, file1, row0] {
            put(&mut toc, *v)?;
        }
    }
    for r in &rows {
        for v in [r.name, r.dirs.0, r.dirs.1, r.files.0, r.files.1] {
            toc.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut data = 0usize;
    for (&i, name) in order.iter().zip(&names) {
        let f = &source.files[i];
        toc.extend_from_slice(&name.to_le_bytes());
        put(&mut toc, data)?;
        for v in [f.compressed_len, f.uncompressed_len, f.mtime] {
            toc.extend_from_slice(&v.to_le_bytes());
        }
        // No block hashes: the CRC below is what POZ2 checks.
        let storage = match f.storage_type {
            StorageType::Stored => 0u8,
            StorageType::StreamCompressed => 1,
            StorageType::BufferCompressed => 2,
        };
        toc.extend_from_slice(&[0, storage]);
        toc.extend_from_slice(&f.crc32.to_le_bytes());
        put(&mut toc, 0)?;
        data += f.compressed_len as usize;
    }
    toc.extend_from_slice(&strings);
    ensure(toc.len() == end, || {
        format!("archive table of contents: {} of {end} bytes", toc.len())
    })?;
    Ok((toc, order))
}

/// Write the files `keep` (indices into `source.files`) to a new SGA v7 archive at `to`,
/// compressed as they are. `wrote` hears the size of each file once it is written, and stops
/// the work with an error.
pub fn write_archive(
    source: &SgaArchive,
    keep: &[usize],
    to: &Path,
    wrote: &mut dyn FnMut(u64) -> PackResult<()>,
) -> PackResult<()> {
    let (toc, order) = table_of_contents(source, keep)?;
    let mut out = BufWriter::with_capacity(1 << 20, File::create(to)?);
    out.write_all(b"_ARCHIVE")?;
    out.write_all(&source.version.to_le_bytes())?;
    let mut name = [0u8; 128];
    for (slot, unit) in name
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(source.name.encode_utf16().take(63))
    {
        slot.copy_from_slice(&unit.to_le_bytes());
    }
    out.write_all(&name)?;
    out.write_all(&u32::try_from(toc.len())?.to_le_bytes())?;
    out.write_all(&u32::try_from(HEADER_LEN + toc.len() as u64)?.to_le_bytes())?;
    out.write_all(&1u32.to_le_bytes())?;
    out.write_all(&toc)?;
    let mut from = File::open(&source.path)?;
    let mut buf = Vec::new();
    for i in order {
        let f = &source.files[i];
        buf.resize(f.compressed_len as usize, 0);
        from.seek(SeekFrom::Start(
            source.data_offset + u64::from(f.data_rel_offset),
        ))?;
        from.read_exact(&mut buf).map_err(|e| {
            PackError::from(e).context(format!("reading {} of {}", f.path, source.path.display()))
        })?;
        out.write_all(&buf)?;
        wrote(u64::from(f.compressed_len))?;
    }
    out.into_inner()
        .map_err(std::io::IntoInnerError::into_error)?
        .sync_all()?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// packing
// ---------------------------------------------------------------------------------------

/// The git work tree holding `dir` (or its nearest existing ancestor), if any.
fn enclosing_git_tree(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|a| a.join(".git").exists()).map(Path::to_path_buf)
}

/// Whether `dir` is a finished compact folder.
pub fn is_packed_folder(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(MODULE_FILE)).is_ok_and(|t| t.starts_with(PACK_MARK))
}

/// Refuse a folder the pack must not be written to: inside a repository or the game's own
/// folder, or one with something else in it. [`pack`] asks this itself.
pub fn check_out_dir(out: &Path, install: &Path) -> PackResult<()> {
    let real = |p: &Path| -> PathBuf {
        let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
        // The part that exists, links followed, and the rest behind it.
        let there = abs
            .ancestors()
            .find_map(|a| Some((a, a.canonicalize().ok()?)));
        there.map_or(abs.clone(), |(a, c)| match abs.strip_prefix(a) {
            Ok(rest) if rest.as_os_str().is_empty() => c,
            Ok(rest) => c.join(rest),
            Err(_) => abs.clone(),
        })
    };
    let (out_real, install_real) = (real(out), real(install));
    // As it is spelled, and where its links lead.
    let spelled = std::path::absolute(out).unwrap_or_else(|_| out.to_path_buf());
    if let Some(tree) = enclosing_git_tree(&spelled).or_else(|| enclosing_git_tree(&out_real)) {
        return refused(format!(
            "refusing to copy game files into the git work tree {}; pick a folder outside any repository",
            tree.display()
        ));
    }
    ensure(!out_real.starts_with(&install_real) && !install_real.starts_with(&out_real), || {
        format!(
            "{} and the game's own folder {} lie in each other; pick another folder",
            out.display(),
            install.display()
        )
    })?;
    if out.exists() {
        ensure(out.is_dir(), || format!("{} is not a folder", out.display()))?;
        let ours = is_packed_folder(out) || out.join(UNFINISHED_FILE).is_file();
        ensure(ours || std::fs::read_dir(out)?.next().is_none(), || {
            format!("{} is not empty; pick a new folder", out.display())
        })?;
    }
    Ok(())
}

/// A file as it lies in its archive, its CRC checked. Compared packed: two
/// empty placeholders of the retail archives do not unpack.
fn raw_bytes(archive: &SgaArchive, file: &SgaFileEntry) -> PackResult<Vec<u8>> {
    let mut stored = file.clone();
    stored.storage_type = StorageType::Stored;
    Ok(archive.read_file(&stored, true)?)
}

/// Counts for a caller's progress callback, and its cancel flag.
struct Job<'a> {
    cancel: &'a AtomicBool,
    report: &'a mut dyn FnMut(&PackProgress<'_>),
    phase: PackPhase,
    current: String,
    files_done: u64,
    files_total: u64,
    bytes_written: u64,
    bytes_checked: u64,
    bytes_total: u64,
}

impl Job<'_> {
    /// Begin the archive or plain file `rel`.
    fn begin(&mut self, phase: PackPhase, rel: &Path) -> PackResult<()> {
        self.phase = phase;
        self.current = rel.display().to_string();
        self.tell()
    }

    /// One more file is done.
    fn done(&mut self, bytes: u64) -> PackResult<()> {
        self.files_done += 1;
        if self.phase == PackPhase::Verifying {
            self.bytes_checked += bytes;
        } else {
            self.bytes_written += bytes;
        }
        self.tell()
    }

    fn tell(&mut self) -> PackResult<()> {
        (self.report)(&PackProgress {
            phase: self.phase,
            files_done: self.files_done,
            files_total: self.files_total,
            bytes_written: self.bytes_written,
            bytes_checked: self.bytes_checked,
            bytes_total: self.bytes_total,
            current_archive: &self.current,
        });
        check_cancel(self.cancel)
    }
}

/// Read every packed file back and compare it with the install's.
fn verify(source: &Vfs, plan: &PackPlan, out: &Path, locale: &str, job: &mut Job<'_>) -> PackResult<usize> {
    job.files_done = 0;
    let first = plan.archives.first().map_or(Path::new(""), |a| &a.rel);
    job.begin(PackPhase::Verifying, first)?;
    let packed = Vfs::mount(out, locale)?;
    let mut expected = 0;
    for a in &plan.archives {
        job.begin(PackPhase::Verifying, &a.rel)?;
        for &i in &a.keep {
            let f = &a.source.files[i];
            let path = vfs_path(f);
            let Some(e) = packed.get(&path) else {
                return refused(format!("{path} is missing"));
            };
            let VfsSource::ArchiveEntry {
                archive,
                entry_index,
            } = &e.source
            else {
                return refused(format!("{path} is not in its archive"));
            };
            let got = &archive.files[*entry_index];
            let same_entry = archive.path == out.join(&a.rel)
                && (got.crc32, got.uncompressed_len, got.storage_type)
                    == (f.crc32, f.uncompressed_len, f.storage_type);
            let same = same_entry && raw_bytes(archive, got)? == raw_bytes(&a.source, f)?;
            ensure(same, || format!("{path} differs from the install"))?;
            expected += 1;
            job.done(u64::from(f.compressed_len))?;
        }
    }
    for e in source
        .iter()
        .filter(|e| matches!(e.source, VfsSource::LooseFile(_)))
    {
        ensure(
            packed.get(&e.vfs_path).is_some() || unneeded(&e.vfs_path).is_some(),
            || format!("{} is missing", e.vfs_path),
        )?;
    }
    Ok(expected)
}

/// `out/rel`, its folder made.
fn place(out: &Path, rel: &Path) -> PackResult<PathBuf> {
    let to = out.join(rel);
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    Ok(to)
}

/// Write the archives, the plain files and the module of `plan` to `out`.
fn write_pack(vfs: &Vfs, plan: &PackPlan, out: &Path, job: &mut Job<'_>) -> PackResult<()> {
    std::fs::create_dir_all(out)?;
    // The module comes last: a pack that was cut short is no install.
    std::fs::write(
        out.join(UNFINISHED_FILE),
        "This folder is an unfinished POZ2 asset pack. Pack again into it, or delete it.\n",
    )?;
    let module = out.join(MODULE_FILE);
    if module.exists() {
        std::fs::remove_file(&module)?;
    }
    for a in &plan.archives {
        let to = place(out, &a.rel)?;
        job.begin(PackPhase::Archives, &a.rel)?;
        write_archive(&a.source, &a.keep, &to, &mut |bytes| job.done(bytes))?;
    }
    for (rel, _) in &plan.files {
        let to = place(out, rel)?;
        job.begin(PackPhase::PlainFiles, rel)?;
        // The bytes alone: the copy need be neither executable nor read-only.
        let bytes = std::io::copy(
            &mut File::open(vfs.root_dir.join(rel))?,
            &mut File::create(&to)?,
        )?;
        job.done(bytes)?;
    }
    std::fs::write(&module, &plan.module)?;
    Ok(())
}

/// Copy what `plan` names out of the install mounted as `vfs` to `out`, then read every file
/// back and compare it. `plan` is [`plan_pack`]'s, for the same `vfs` and `locale`.
///
/// `progress` hears about every file. Once `cancel` is set the pack stops, removes what it
/// wrote and returns [`PackError::Cancelled`]. After any other error the unfinished files
/// stay; they are no install, and a later pack may write over them
/// ([`discard_pack`] removes them).
pub fn pack(
    vfs: &Vfs,
    plan: &PackPlan,
    locale: &str,
    out: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&PackProgress<'_>),
) -> PackResult<PackReport> {
    check_out_dir(out, &vfs.root_dir)?;
    check_cancel(cancel)?;
    let mut job = Job {
        cancel,
        report: progress,
        phase: PackPhase::Archives,
        current: String::new(),
        files_done: 0,
        files_total: plan.files_total(),
        bytes_written: 0,
        bytes_checked: 0,
        bytes_total: plan.payload_bytes(),
    };
    let checked = write_pack(vfs, plan, out, &mut job).and_then(|()| verify(vfs, plan, out, locale, &mut job));
    match checked {
        Ok(files_checked) => {
            std::fs::remove_file(out.join(UNFINISHED_FILE))?;
            Ok(PackReport {
                files_checked,
                install_bytes: plan.install_bytes,
                packed_bytes: dir_bytes(out),
            })
        }
        Err(PackError::Cancelled) => {
            discard_pack(plan, out);
            Err(PackError::Cancelled)
        }
        Err(e) => {
            let _ = std::fs::remove_file(out.join(MODULE_FILE));
            Err(e.context(format!(
                "{} is not complete; delete it and pack again",
                out.display()
            )))
        }
    }
}

/// Remove an unfinished pack of `plan` from `out`: the files it writes and the folders that
/// leaves empty, nothing else. Does nothing to a finished pack or a folder that is no pack.
pub fn discard_pack(plan: &PackPlan, out: &Path) {
    if !out.join(UNFINISHED_FILE).is_file() {
        return;
    }
    let _ = std::fs::remove_file(out.join(MODULE_FILE));
    let written = plan.archives.iter().map(|a| &a.rel).chain(plan.files.iter().map(|f| &f.0));
    for rel in written {
        let _ = std::fs::remove_file(out.join(rel));
        // Fails, as it should, on the first folder that still holds something.
        let dirs = rel.ancestors().skip(1).filter(|d| !d.as_os_str().is_empty());
        for dir in dirs {
            if std::fs::remove_dir(out.join(dir)).is_err() {
                break;
            }
        }
    }
    // Something of an older pack is left: keep the mark, so the folder can be packed into.
    let left = std::fs::read_dir(out).map_or(0, Iterator::count);
    if left <= 1 {
        let _ = std::fs::remove_file(out.join(UNFINISHED_FILE));
    }
}

/// Make the next start of the program in `exe_dir` play from the packed folder `out`: write
/// it to `coh2_path.txt` there. A folder saved in `profiles` is looked at before that file,
/// so it is changed too; it is also what is written when `exe_dir` is read-only or unknown.
/// Returns the files that now name `out`.
pub fn remember_pack(out: &Path, exe_dir: Option<&Path>, profiles: Option<&Path>) -> std::io::Result<Vec<PathBuf>> {
    let out = std::path::absolute(out)?;
    let mut named = Vec::new();
    let mut failed = None;
    if let Some(dir) = exe_dir {
        let file = dir.join(COH2_PATH_FILE_NAME);
        let tmp = dir.join(format!("{COH2_PATH_FILE_NAME}.tmp"));
        let text = format!("# The game files POZ2 plays with (written by its asset packer).\n{}\n", out.display());
        match std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &file)) {
            Ok(()) => named.push(file),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                failed = Some(e);
            }
        }
    }
    if let Some(profiles) = profiles
        && (named.is_empty() || saved_coh2_dir_from_profiles(profiles).is_some())
    {
        save_coh2_dir_to_profiles(profiles, &out)?;
        named.push(profiles.to_path_buf());
    }
    match failed {
        Some(e) if named.is_empty() => Err(e),
        _ => Ok(named),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_match_needs_is_kept_and_the_rest_named() {
        use Unneeded as U;
        let v = "data/art/armies/soviet/vehicles/t34_76";
        for (path, why) in [
            ("attrib/ebps/races/soviet/soldiers/conscript_mp.rgd", None),
            ("data/scenarios/mp/2p_semois/2p_semois.sgb", None),
            (
                "data/scenarios/sp/coh2_campaign/m01/m01.sgb",
                Some(U::SoloMissions),
            ),
            (
                "data/scenarios/tow/scenarios/brody/brody.sgb",
                Some(U::SoloMissions),
            ),
            (
                "data/scenarios/metamap/battles/x.sgb",
                Some(U::SoloMissions),
            ),
            ("data/sound/wav/speech/gameplay/soviet/a.wav", None),
            ("data/sound/wav/speech/xp1/gameplay/aef/a.wav", None),
            (
                "data/sound/wav/speech/xp2/gameplay_session_2/intel/a.wav",
                None,
            ),
            (
                "data/sound/wav/speech/xp1/botb/reports/a.wav",
                Some(U::SoloSpeech),
            ),
            (
                "data/sound/wav/speech/campaign/nis/a.wav",
                Some(U::SoloSpeech),
            ),
            ("data/sound/wav/speech/dlc1/nis/a.wav", Some(U::SoloSpeech)),
            (&format!("{v}/t34_76.rgm"), None),
            (&format!("{v}/skins/winter/t34_76_dif.rgt"), None),
            (
                &format!("{v}/skins/soviet_0004_winter/t34_76_dif.rgt"),
                Some(U::VehicleSkins),
            ),
            (
                &format!("{v}/skins/us_mwnl_summer/t34_76_dif.rgt"),
                Some(U::VehicleSkins),
            ),
            (
                &format!("{v}/skins/british_0021_summer_ugc/a.rgt"),
                Some(U::VehicleSkins),
            ),
            (&format!("{v}/skins/tiger_ace_summer/a.rgt"), None),
            (
                "data/art/armies/german/soldiers/sniper/skins/jeagar_summer/sniper_dif.rgt",
                None,
            ),
            ("data/art/something_new.rgt", None),
        ] {
            assert_eq!(unneeded(path), why, "{path}");
        }
    }

    #[test]
    fn a_skin_a_model_names_itself_is_found() {
        let bytes = b"\x07\x00art\\armies\\x\\skins\\us_0001_summer\\m10_dif.tga\0\xffskins\\\0";
        assert_eq!(skin_names_in(bytes), ["us_0001_summer/m10_dif"]);
    }

    /// A small install: two archives, one of which holds a file the other already gives.
    fn tiny_install(root: &Path) {
        let file = |path: &str, alias: &str, off: u32, data: &[u8]| SgaFileEntry {
            path: path.into(),
            alias: alias.into(),
            data_rel_offset: off,
            compressed_len: data.len() as u32,
            uncompressed_len: data.len() as u32,
            mtime: 7,
            verification_type: 0,
            storage_type: StorageType::Stored,
            crc32: crc(data),
        };
        let archives = root.join("CoH2").join("Archives");
        std::fs::create_dir_all(&archives).unwrap();
        let build = |name: &str, alias: &str, entries: &[(&str, &[u8])]| {
            let raw = root.join("raw.bin");
            let mut data = Vec::new();
            let mut files = Vec::new();
            for (path, bytes) in entries {
                files.push(file(path, alias, data.len() as u32, bytes));
                data.extend_from_slice(bytes);
            }
            std::fs::write(&raw, &data).unwrap();
            let src = SgaArchive {
                path: raw.clone(),
                name: name.into(),
                version: 7,
                data_offset: 0,
                block_size: 262_144,
                tocs: Vec::new(),
                files,
            };
            let all: Vec<usize> = (0..entries.len()).collect();
            write_archive(&src, &all, &archives.join(format!("{name}.sga")), &mut |_| Ok(())).unwrap();
            std::fs::remove_file(raw).unwrap();
        };
        build(
            "AttribArchive",
            "attrib",
            &[("sbps/a.rgd", b"attributes"), ("top.rgd", b"t")],
        );
        build(
            "Data",
            "data",
            &[
                ("scenarios/mp/2p_x/2p_x.sgb", b"map"),
                ("scenarios/sp/m01/m01.sgb", b"mission"),
                ("art/armies/us/vehicles/m10/m10_dif.rgt", b"plain"),
                (
                    "art/armies/us/vehicles/m10/skins/us_0001_winter/m10_dif.rgt",
                    b"paint",
                ),
                (
                    "art/armies/us/vehicles/m10/skins/us_0002_winter/m10_dif.rgt",
                    b"paint two",
                ),
                (
                    "art/armies/us/vehicles/m10/m10.rgm",
                    b"\0Skins\\us_0002_winter\\m10_dif.tga\0",
                ),
                ("empty.txt", b""),
            ],
        );
        build(
            "More",
            "data",
            &[("empty.txt", b"again"), ("art/more.rgt", b"more")],
        );
        build("ArtLow", "data", &[("art/more.rgt", b"low")]);
        std::fs::create_dir_all(root.join("CoH2/Movies")).unwrap();
        std::fs::write(root.join("CoH2/Movies/intro.usm"), vec![0u8; 5000]).unwrap();
        std::fs::create_dir_all(root.join("CoH2/Locale/English")).unwrap();
        std::fs::write(
            root.join("CoH2/Locale/English/RelicCoH2.English.ucs"),
            b"1\tx",
        )
        .unwrap();
        std::fs::write(root.join(KEY_NAMES_FILE), b"key_names").unwrap();
        std::fs::write(
            root.join(MODULE_FILE),
            "[global]\r\nX = y\r\n[locale:English]\r\nfolder = CoH2\\Locale\\English\r\n\
             [attrib:common]\r\narchive.01 = CoH2\\Archives\\AttribArchive\r\n\
             [data:common:01]\r\nfolder = CoH2\\Data\r\narchive.01 = CoH2\\Archives\\Data\r\n\
             archive.02 = CoH2\\Archives\\Missing\r\narchive.03 = CoH2\\Archives\\More\r\n\
             [data:art_low:01]\r\narchive.01 = CoH2\\Archives\\ArtLow\r\n",
        )
        .unwrap();
    }

    /// CRC-32 (IEEE), as the archives carry it.
    fn crc(data: &[u8]) -> u32 {
        !data.iter().fold(!0u32, |c, &b| {
            (0..8).fold(c ^ u32::from(b), |c, _| (c >> 1) ^ (0xedb8_8320 * (c & 1)))
        })
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-pack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_packed_install_mounts_alone_with_what_a_match_needs() {
        let base = temp("round");
        let (install, out) = (base.join("game"), base.join("packed"));
        std::fs::create_dir_all(&install).unwrap();
        tiny_install(&install);
        let vfs = Vfs::mount(&install, "english").unwrap();
        assert_eq!(vfs.file_count(), 10, "the archives read back");
        let go = AtomicBool::new(false);
        let plan = plan_pack(&vfs, "english", &go).unwrap();
        assert!(!out.exists(), "a plan writes nothing");
        let mut seen: Vec<(PackPhase, u64, String)> = Vec::new();
        let mut last = 0.0;
        let report = pack(&vfs, &plan, "english", &out, &go, &mut |p| {
            assert!(p.files_done <= p.files_total && p.bytes_written <= p.bytes_total);
            assert!(p.fraction() >= last, "the bar never runs back");
            last = p.fraction();
            seen.push((p.phase, p.files_done, p.current_archive.to_string()));
        })
        .unwrap();
        assert_eq!(report.files_checked, 8);
        assert!(report.saved_bytes() > 4000 && report.packed_bytes == dir_bytes(&out), "{report:?}");
        // 8 files in archives, the strings and the program.
        assert!(seen.contains(&(PackPhase::PlainFiles, 10, KEY_NAMES_FILE.into())), "{seen:?}");
        assert!(seen.iter().any(|s| s.0 == PackPhase::Archives && s.2.ends_with("Data.sga")));
        assert_eq!(seen.last().map(|s| (s.0, s.1)), Some((PackPhase::Verifying, 8)));
        assert!(is_packed_folder(&out) && !is_packed_folder(&install));
        assert!(!out.join(UNFINISHED_FILE).exists());
        // Written over, not refused: it is a pack of ours.
        pack(&vfs, &plan, "english", &out, &go, &mut |_| {}).unwrap();

        std::fs::remove_dir_all(&install).unwrap();
        assert!(crate::is_valid_coh2_dir(&out));
        let got = Vfs::mount(&out, "english").unwrap();
        let paths: Vec<_> = got.iter().map(|e| e.vfs_path.as_str()).collect();
        let m10 = "data/art/armies/us/vehicles/m10";
        assert_eq!(
            paths,
            [
                "attrib/sbps/a.rgd",
                "attrib/top.rgd",
                &format!("{m10}/m10.rgm"),
                &format!("{m10}/m10_dif.rgt"),
                // Its model names this one.
                &format!("{m10}/skins/us_0002_winter/m10_dif.rgt"),
                "data/art/more.rgt",
                "data/empty.txt",
                "data/scenarios/mp/2p_x/2p_x.sgb",
            ]
        );
        assert_eq!(got.read("attrib/sbps/a.rgd").unwrap(), b"attributes");
        assert_eq!(got.read("data/empty.txt").unwrap(), b"");
        assert_eq!(got.read("data/art/more.rgt").unwrap(), b"more");
        assert!(
            out.join("CoH2/Locale/English/RelicCoH2.English.ucs")
                .is_file()
        );
        assert!(out.join(KEY_NAMES_FILE).is_file());
        assert!(
            !out.join("CoH2/Movies").exists() && !out.join("CoH2/Archives/ArtLow.sga").exists()
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_pack_never_lands_in_a_repository_the_game_or_a_full_folder() {
        let base = temp("where");
        let install = base.join("game");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(base.join("repo/.git")).unwrap();
        std::fs::create_dir_all(base.join("full")).unwrap();
        std::fs::write(base.join("full/letter.txt"), b"mine").unwrap();
        let refused = |out: &str| {
            check_out_dir(&base.join(out), &install)
                .unwrap_err()
                .to_string()
        };
        assert!(refused("repo/sub/pack").contains("git work tree"));
        assert!(refused("game/pack").contains("lie in each other"));
        assert!(refused("game").contains("lie in each other"));
        assert!(refused("").contains("lie in each other"));
        assert!(refused("full").contains("not empty"));
        assert!(check_out_dir(&base.join("new/pack"), &install).is_ok());
        #[cfg(unix)]
        {
            std::fs::create_dir_all(base.join("repo/sub")).unwrap();
            std::os::unix::fs::symlink(base.join("repo/sub"), base.join("link")).unwrap();
            assert!(refused("link/pack").contains("git work tree"), "a link into a repository");
        }
        // The library refuses by itself, not only when a front end asks first.
        tiny_install(&install);
        let vfs = Vfs::mount(&install, "english").unwrap();
        let go = AtomicBool::new(false);
        let plan = plan_pack(&vfs, "english", &go).unwrap();
        let into_repo = base.join("repo/sub/pack");
        assert!(pack(&vfs, &plan, "english", &into_repo, &go, &mut |_| {}).is_err());
        assert!(!into_repo.exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_cancelled_pack_leaves_nothing_behind() {
        let base = temp("cancel");
        let (install, out) = (base.join("game"), base.join("packed"));
        std::fs::create_dir_all(&install).unwrap();
        tiny_install(&install);
        let vfs = Vfs::mount(&install, "english").unwrap();
        let idle = AtomicBool::new(false);
        let plan = plan_pack(&vfs, "english", &idle).unwrap();
        // At every step of the job, written or verifying.
        let mut steps = 0;
        pack(&vfs, &plan, "english", &out, &idle, &mut |_| steps += 1).unwrap();
        std::fs::remove_dir_all(&out).unwrap();
        for stop_at in 1..=steps {
            let cancel = AtomicBool::new(false);
            let mut at = 0;
            let result = pack(&vfs, &plan, "english", &out, &cancel, &mut |_| {
                at += 1;
                cancel.store(at >= stop_at, Ordering::Relaxed);
            });
            assert!(matches!(result, Err(PackError::Cancelled)), "step {stop_at}: {result:?}");
            assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "step {stop_at}");
        }
        assert!(matches!(plan_pack(&vfs, "english", &AtomicBool::new(true)), Err(PackError::Cancelled)));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_pack_cut_short_is_no_install_and_can_be_packed_into() {
        let base = temp("cut");
        let (install, out) = (base.join("game"), base.join("packed"));
        std::fs::create_dir_all(&install).unwrap();
        tiny_install(&install);
        let vfs = Vfs::mount(&install, "english").unwrap();
        let go = AtomicBool::new(false);
        let plan = plan_pack(&vfs, "english", &go).unwrap();
        // The last archive disappears under the packer.
        let more = install.join("CoH2/Archives/More.sga");
        let kept = std::fs::read(&more).unwrap();
        std::fs::remove_file(&more).unwrap();
        let err = pack(&vfs, &plan, "english", &out, &go, &mut |_| {}).unwrap_err();
        assert!(err.to_string().ends_with("is not complete; delete it and pack again"), "{err}");
        assert!(std::error::Error::source(&err).is_some());
        assert!(!crate::is_valid_coh2_dir(&out) && out.join(UNFINISHED_FILE).is_file());
        std::fs::write(&more, kept).unwrap();
        pack(&vfs, &plan, "english", &out, &go, &mut |_| {}).unwrap();
        // A finished pack is never discarded.
        discard_pack(&plan, &out);
        assert!(crate::is_valid_coh2_dir(&out));
        // Nor are files that are not the pack's.
        std::fs::write(out.join(UNFINISHED_FILE), "").unwrap();
        std::fs::write(out.join("CoH2/mine.txt"), "mine").unwrap();
        discard_pack(&plan, &out);
        assert!(out.join("CoH2/mine.txt").is_file() && !out.join("CoH2/Archives").exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn the_next_start_finds_the_packed_folder() {
        let base = temp("remember");
        let (exe, pack) = (base.join("bin"), base.join("packed"));
        std::fs::create_dir_all(&exe).unwrap();
        let profiles = base.join("data/profiles.json");
        let file = exe.join(COH2_PATH_FILE_NAME);
        let read = || crate::steam::parse_coh2_path_file(&std::fs::read_to_string(&file).unwrap());

        assert_eq!(remember_pack(&pack, Some(&exe), Some(&profiles)).unwrap(), std::slice::from_ref(&file));
        assert_eq!(read(), Some(pack.clone()));
        assert!(!profiles.exists(), "nothing saved there, nothing to correct");

        // A folder saved on the setup screen wins over the file, so it has to change too.
        save_coh2_dir_to_profiles(&profiles, Path::new("/old/game")).unwrap();
        assert_eq!(remember_pack(&pack, Some(&exe), Some(&profiles)).unwrap().len(), 2);
        assert_eq!(saved_coh2_dir_from_profiles(&profiles), Some(pack.clone()));

        // No place beside the program: the profile alone.
        std::fs::remove_file(&profiles).unwrap();
        let gone = base.join("nowhere");
        assert_eq!(remember_pack(&pack, Some(&gone), Some(&profiles)).unwrap(), std::slice::from_ref(&profiles));
        assert_eq!(saved_coh2_dir_from_profiles(&profiles), Some(pack.clone()));
        assert!(remember_pack(&pack, Some(&gone), None).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }
}
