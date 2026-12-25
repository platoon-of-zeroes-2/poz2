//! `poz2 pack-assets`: a compact local copy of the CoH2 files POZ2 reads.
//!
//! **Personal use only.** The packed folder is made of Relic's files, out of the copy of
//! Company of Heroes 2 on your own machine. It is for you, on your computers. Never upload,
//! share or commit it: POZ2 ships no game file, and neither may you. The command refuses to
//! write into a git work tree.
//!
//! The Steam folder holds the campaign movies, two campaigns, Theater of War, low-detail
//! twins of the art and sound, and a dozen numbered paint schemes for every vehicle, none of
//! which POZ2 opens. What is left is written as SGA v7 archives of the same names, every
//! file's compressed bytes copied as they are, with a `RelicCoH2.module` that mounts them
//! the way the retail one does. [`poz2_vfs::Vfs::mount`] reads the result like an install:
//! point `--coh2-dir`, `COH2_DIR` or `coh2_path.txt` at it.
//!
//! What is dropped is a list of things known not to be used ([`unneeded`]); a file the list
//! does not know is kept.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use poz2_vfs::{
    SgaArchive, SgaFileEntry, StorageType, Vfs, VfsSource, normalize_vfs_path, should_mount_section,
};

const MODULE_FILE: &str = "RelicCoH2.module";
/// Read for the names of the attribute keys ([`poz2_rgd::KeyDictionary::from_coh2_dir`]):
/// without them no squad has its abilities and upgrades.
const KEY_NAMES_FILE: &str = "RelicCoH2.exe";
/// First line of a packed folder's module: how [`pack`] knows one it may write over.
const PACK_MARK: &str = ";; Compact asset folder written by poz2 pack-assets";

/// The notice `--help` and every run print.
pub const LEGAL_NOTICE: &str = "\
PERSONAL LOCAL USE ONLY. This copies files out of the copy of Company of Heroes 2 that you \
legally own, for yourself, on your own machines. They stay the property of their owners. \
Never upload, share, sell or commit the packed folder. POZ2 itself contains no game files.";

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
    fn label(self) -> &'static str {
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
struct ArchivePlan {
    source: Arc<SgaArchive>,
    /// Its place under the install, and under the packed folder.
    rel: PathBuf,
    /// Indices into `source.files`, in the order they are written.
    keep: Vec<usize>,
}

/// What a pack writes and what it leaves behind.
struct Plan {
    archives: Vec<ArchivePlan>,
    /// Plain files, by their place under the install.
    files: Vec<(PathBuf, u64)>,
    module: String,
    dropped: BTreeMap<Unneeded, (u64, u64)>,
    install_bytes: u64,
}

impl Plan {
    /// Bytes of the packed folder, but for the archive tables of contents.
    fn payload_bytes(&self) -> u64 {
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
fn skins_named_by_models(vfs: &Vfs) -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    for e in vfs.iter() {
        let model = e.vfs_path.starts_with("data/art/") && e.vfs_path.ends_with(".rgm");
        if !model || unneeded(&e.vfs_path).is_some() {
            continue;
        }
        let Ok(mut bytes) = vfs.read_entry(e) else {
            continue;
        };
        bytes.make_ascii_lowercase();
        named.extend(skin_names_in(&bytes));
    }
    named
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

fn plan(vfs: &Vfs, locale: &str) -> Result<Plan> {
    let root = &vfs.root_dir;
    let rel_of = |p: &Path| -> Result<PathBuf> {
        let rel = p
            .strip_prefix(root)
            .context("a mounted file outside the install")?;
        let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
        ensure!(plain, "a mounted file outside the install: {}", p.display());
        Ok(rel.to_path_buf())
    };
    let mut dropped: BTreeMap<Unneeded, (u64, u64)> = BTreeMap::new();
    let mut drop_file = |why: Unneeded, bytes: u64| {
        let d = dropped.entry(why).or_default();
        d.0 += bytes;
        d.1 += 1;
    };
    let named = skins_named_by_models(vfs);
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
    let program = std::fs::metadata(root.join(KEY_NAMES_FILE)).with_context(|| {
        format!(
            "{KEY_NAMES_FILE} is missing from {}: units need the names in it",
            root.display()
        )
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
    Ok(Plan {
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
fn table_of_contents(source: &SgaArchive, keep: &[usize]) -> Result<(Vec<u8>, Vec<usize>)> {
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
    let mut intern = |s: &str| -> Result<u32> {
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
    let put = |toc: &mut Vec<u8>, v: usize| -> Result<()> {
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
    ensure!(
        toc.len() == end,
        "archive table of contents: {} of {end} bytes",
        toc.len()
    );
    Ok((toc, order))
}

/// Write the files `keep` of `source` to a new archive at `to`, compressed as they are.
fn write_archive(source: &SgaArchive, keep: &[usize], to: &Path) -> Result<()> {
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
        from.read_exact(&mut buf)
            .with_context(|| format!("reading {} of {}", f.path, source.path.display()))?;
        out.write_all(&buf)?;
    }
    out.into_inner()
        .map_err(std::io::IntoInnerError::into_error)?
        .sync_all()?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// the command
// ---------------------------------------------------------------------------------------

/// Refuse a folder the pack must not be written to: inside a repository or the game's own
/// folder, or one with something else in it.
fn check_out_dir(out: &Path, install: &Path) -> Result<()> {
    if let Some(tree) = crate::release_cmd::enclosing_git_tree(out) {
        bail!(
            "refusing to copy game files into the git work tree {}; pick a folder outside any repository",
            tree.display()
        );
    }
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
    ensure!(
        !out_real.starts_with(&install_real) && !install_real.starts_with(&out_real),
        "{} and the game's own folder {} lie in each other; pick another folder",
        out.display(),
        install.display()
    );
    if out.exists() {
        ensure!(out.is_dir(), "{} is not a folder", out.display());
        let ours =
            std::fs::read_to_string(out.join(MODULE_FILE)).is_ok_and(|t| t.starts_with(PACK_MARK));
        ensure!(
            ours || std::fs::read_dir(out)?.next().is_none(),
            "{} is not empty; pick a new folder",
            out.display()
        );
    }
    Ok(())
}

/// A file as it lies in its archive, its CRC checked. Compared packed: two
/// empty placeholders of the retail archives do not unpack.
fn raw_bytes(archive: &SgaArchive, file: &SgaFileEntry) -> Result<Vec<u8>> {
    let mut stored = file.clone();
    stored.storage_type = StorageType::Stored;
    Ok(archive.read_file(&stored, true)?)
}

/// Read every packed file back and compare it with the install's.
fn verify(source: &Vfs, plan: &Plan, out: &Path, locale: &str) -> Result<usize> {
    let packed = Vfs::mount(out, locale)?;
    let mut expected = 0;
    for a in &plan.archives {
        for &i in &a.keep {
            let f = &a.source.files[i];
            let path = vfs_path(f);
            let e = packed
                .get(&path)
                .with_context(|| format!("{path} is missing"))?;
            let VfsSource::ArchiveEntry {
                archive,
                entry_index,
            } = &e.source
            else {
                bail!("{path} is not in its archive");
            };
            let got = &archive.files[*entry_index];
            let same_entry = archive.path == out.join(&a.rel)
                && (got.crc32, got.uncompressed_len, got.storage_type)
                    == (f.crc32, f.uncompressed_len, f.storage_type);
            ensure!(
                same_entry && raw_bytes(archive, got)? == raw_bytes(&a.source, f)?,
                "{path} differs from the install"
            );
            expected += 1;
        }
    }
    for e in source
        .iter()
        .filter(|e| matches!(e.source, VfsSource::LooseFile(_)))
    {
        ensure!(
            packed.get(&e.vfs_path).is_some() || unneeded(&e.vfs_path).is_some(),
            "{} is missing",
            e.vfs_path
        );
    }
    Ok(expected)
}

fn gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

/// Write the archives, the plain files and the module of `plan` to `out`.
fn write_pack(vfs: &Vfs, plan: &Plan, out: &Path) -> Result<()> {
    // The module comes last: a pack that was cut short is no install.
    let module = out.join(MODULE_FILE);
    if module.exists() {
        std::fs::remove_file(&module)?;
    }
    std::fs::create_dir_all(out)?;
    for a in &plan.archives {
        let to = out.join(&a.rel);
        std::fs::create_dir_all(to.parent().context("archive path")?)?;
        println!("writing {}", a.rel.display());
        write_archive(&a.source, &a.keep, &to)?;
    }
    for (rel, _) in &plan.files {
        let to = out.join(rel);
        std::fs::create_dir_all(to.parent().context("file path")?)?;
        println!("copying {}", rel.display());
        // The bytes alone: the copy need be neither executable nor read-only.
        std::io::copy(
            &mut File::open(vfs.root_dir.join(rel))?,
            &mut File::create(&to)?,
        )?;
    }
    std::fs::write(&module, &plan.module)?;
    Ok(())
}

/// `poz2 pack-assets`: copy what POZ2 reads of the install mounted as `vfs` (retail files
/// only, no mod overlay) to `out`.
pub fn pack(vfs: &Vfs, locale: &str, out: &Path, dry_run: bool) -> Result<()> {
    println!("{LEGAL_NOTICE}\n");
    check_out_dir(out, &vfs.root_dir)?;
    let plan = plan(vfs, locale)?;
    ensure!(
        !plan.archives.is_empty(),
        "no archive of {} is mounted",
        vfs.root_dir.display()
    );

    println!("From : {}", vfs.root_dir.display());
    println!("To   : {}\n", out.display());
    println!(
        "{:<34} {:>10} {:>10} {:>8}",
        "Archive", "install", "packed", "files"
    );
    for a in &plan.archives {
        let kept: u64 = a
            .keep
            .iter()
            .map(|&i| u64::from(a.source.files[i].compressed_len))
            .sum();
        println!(
            "{:<34} {:>7.1} MB {:>7.1} MB {:>8}",
            a.rel.file_name().unwrap_or_default().to_string_lossy(),
            file_len(&a.source.path) as f64 / 1e6,
            kept as f64 / 1e6,
            a.keep.len()
        );
    }
    println!("\nLeft behind:");
    for (why, (bytes, files)) in &plan.dropped {
        let files = if *files > 0 {
            format!(" ({files} files)")
        } else {
            String::new()
        };
        println!("  {:>9}  {}{files}", gb(*bytes), why.label());
    }
    let sizes = |packed: u64, about: &str| {
        let less = 100.0 * (1.0 - packed as f64 / plan.install_bytes.max(1) as f64);
        println!(
            "\nInstall {} -> packed {about}{} : {} saved ({less:.0}% smaller)",
            gb(plan.install_bytes),
            gb(packed),
            gb(plan.install_bytes.saturating_sub(packed)),
        );
    };
    if dry_run {
        sizes(plan.payload_bytes(), "about ");
        println!("Dry run: nothing was written.");
        return Ok(());
    }

    println!();
    let checked = write_pack(vfs, &plan, out).and_then(|()| {
        println!("verifying...");
        verify(vfs, &plan, out, locale)
    });
    match checked {
        Ok(n) => println!("{n} files read back and checked against the install."),
        Err(e) => {
            let _ = std::fs::remove_file(out.join(MODULE_FILE));
            return Err(e.context(format!(
                "{} is not complete; delete it and pack again",
                out.display()
            )));
        }
    }
    sizes(dir_bytes(out), "");
    println!("\nPoint POZ2 at it with --coh2-dir, COH2_DIR, or coh2_path.txt beside the program.");
    println!("Try it before you uninstall anything: poz2 --coh2-dir <folder> info");
    Ok(())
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
            write_archive(&src, &all, &archives.join(format!("{name}.sga"))).unwrap();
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
        pack(&vfs, "english", &out, true).unwrap();
        assert!(!out.exists(), "a dry run writes nothing");
        pack(&vfs, "english", &out, false).unwrap();
        // Written over, not refused: it is a pack of ours.
        pack(&vfs, "english", &out, false).unwrap();

        std::fs::remove_dir_all(&install).unwrap();
        assert!(poz2_vfs::is_valid_coh2_dir(&out));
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
        std::fs::remove_dir_all(base).unwrap();
    }
}
