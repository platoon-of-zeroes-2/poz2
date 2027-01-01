use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{ModuleFile, Result, SgaArchive, SgaFileEntry, VfsError, normalize_vfs_path};

#[derive(Debug, Clone)]
pub enum VfsSource {
    LooseFile(PathBuf),
    ArchiveEntry {
        archive: Arc<SgaArchive>,
        entry_index: usize,
    },
}

#[derive(Debug, Clone)]
pub struct VfsEntry {
    /// Canonical lowercase forward-slash path (e.g. `"attrib/abilities/blank_ability_slot.rgd"` or `"data/scenarios/mp/..."`).
    pub vfs_path: String,
    pub uncompressed_len: u64,
    pub source: VfsSource,
}

#[derive(Debug)]
pub struct Vfs {
    pub root_dir: PathBuf,
    pub module: ModuleFile,
    pub archives: Vec<Arc<SgaArchive>>,
    entries: BTreeMap<String, VfsEntry>,
    /// A mod's files lie over the game's own.
    overlaid: bool,
}

impl Vfs {
    /// Mount a Company of Heroes 2 installation using its `RelicCoH2.module`.
    ///
    /// `locale` selects which speech/locale archives to mount (default `"english"`).
    /// High-quality art/sound/UI archives are mounted by default.
    pub fn mount(coh2_dir: &Path, locale: &str) -> Result<Self> {
        let module_path = coh2_dir.join("RelicCoH2.module");
        let module = ModuleFile::from_file(&module_path)?;
        let locale_lc = locale.to_ascii_lowercase();

        let mut archives = Vec::new();
        let mut entries: BTreeMap<String, VfsEntry> = BTreeMap::new();

        // Mount high-resolution art, UI, and sound sections BEFORE `common` so ArtHigh.sga /
        // UIHigh.sga / SoundHigh.sga always win over lower-res base stubs in common archives!
        let mut ordered_sections: Vec<_> = module
            .sections
            .iter()
            .filter(|sec| should_mount_section(&sec.namespace, &sec.qualifier, &locale_lc))
            .collect();
        ordered_sections.sort_by_key(|sec| section_priority(&sec.namespace, &sec.qualifier));

        for sec in ordered_sections {
            // 1. Loose files in the section's folder take highest priority (if present)
            if let Some(ref rel_folder) = sec.folder {
                let folder_path = resolve_rel_path(coh2_dir, rel_folder);
                if folder_path.is_dir() {
                    let prefix = section_prefix(&sec.namespace);
                    index_loose_dir(&folder_path, &folder_path, prefix, &mut entries)?;
                }
            }

            // 2. Archives in module order (earlier entries win if duplicate)
            for rel_archive in &sec.archives {
                let mut archive_path = resolve_rel_path(coh2_dir, rel_archive);
                if archive_path.extension().is_none() {
                    archive_path.set_extension("sga");
                }
                if !archive_path.is_file() {
                    continue;
                }
                let arc = Arc::new(SgaArchive::open(&archive_path)?);
                for (idx, file) in arc.files.iter().enumerate() {
                    let vfs_path = build_vfs_path(&file.alias, &file.path);
                    entries.entry(vfs_path.clone()).or_insert_with(|| VfsEntry {
                        vfs_path,
                        uncompressed_len: u64::from(file.uncompressed_len),
                        source: VfsSource::ArchiveEntry {
                            archive: Arc::clone(&arc),
                            entry_index: idx,
                        },
                    });
                }
                archives.push(arc);
            }
        }

        Ok(Self {
            root_dir: coh2_dir.to_path_buf(),
            module,
            archives,
            entries,
            overlaid: false,
        })
    }

    /// Whether a mod replaced or added any file. What was read from the plain archives of
    /// [`Self::root_dir`] says nothing about these then.
    pub fn is_overlaid(&self) -> bool {
        self.overlaid
    }

    pub fn file_count(&self) -> usize {
        self.entries.len()
    }

    pub fn archive_count(&self) -> usize {
        self.archives.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &VfsEntry> {
        self.entries.values()
    }

    pub fn find(&self, query: &str) -> Vec<&VfsEntry> {
        let q = normalize_vfs_path(query);
        self.entries
            .values()
            .filter(|e| e.vfs_path.contains(&q))
            .collect()
    }

    pub fn get(&self, path: &str) -> Option<&VfsEntry> {
        let norm = normalize_vfs_path(path);
        if let Some(e) = self.entries.get(&norm) {
            return Some(e);
        }
        // Convenience: allow omitting leading "data/" or "attrib/"
        if let Some(e) = self.entries.get(&format!("data/{norm}")) {
            return Some(e);
        }
        if let Some(e) = self.entries.get(&format!("attrib/{norm}")) {
            return Some(e);
        }
        None
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let entry = self
            .get(path)
            .ok_or_else(|| VfsError::NotFound(path.to_string()))?;
        self.read_entry(entry)
    }

    pub fn read_entry(&self, entry: &VfsEntry) -> Result<Vec<u8>> {
        match &entry.source {
            VfsSource::LooseFile(p) => Ok(std::fs::read(p)?),
            VfsSource::ArchiveEntry {
                archive,
                entry_index,
            } => {
                let sga_entry: &SgaFileEntry = &archive.files[*entry_index];
                archive.read_file(sga_entry, true)
            }
        }
    }

    /// Replace any existing entry at this path. Mod overlays use this so a
    /// higher-priority file wins without rewriting base `.sga` archives on disk.
    /// Returns false when the path normalizes to empty.
    pub(crate) fn insert_override(&mut self, mut entry: VfsEntry) -> bool {
        entry.vfs_path = normalize_vfs_path(&entry.vfs_path);
        if entry.vfs_path.is_empty() {
            return false;
        }
        let key = entry.vfs_path.clone();
        self.entries.insert(key, entry);
        self.overlaid = true;
        true
    }
}

fn section_priority(namespace: &str, qualifier: &str) -> u8 {
    if namespace == "data" {
        if qualifier.starts_with("art_high")
            || qualifier.starts_with("ui_high")
            || qualifier.starts_with("sound_high")
        {
            return 0;
        }
        if qualifier.starts_with("common") {
            return 1;
        }
    }
    2
}

/// Whether [`Vfs::mount`] mounts a module section for the locale `locale_lc` (lower case).
pub fn should_mount_section(namespace: &str, qualifier: &str, locale_lc: &str) -> bool {
    match namespace {
        "attrib" => true,
        "data" => {
            qualifier.starts_with("common")
                || qualifier.starts_with("art_high")
                || qualifier.starts_with("sound_high")
                || qualifier.starts_with("ui_high")
                || qualifier.starts_with(locale_lc)
        }
        _ => false,
    }
}

fn section_prefix(namespace: &str) -> &'static str {
    match namespace {
        "attrib" => "attrib",
        _ => "data",
    }
}

fn build_vfs_path(alias: &str, rel_path: &str) -> String {
    let a = normalize_vfs_path(alias);
    let p = normalize_vfs_path(rel_path);
    if a.is_empty() || p == a || p.starts_with(&format!("{a}/")) {
        p
    } else {
        format!("{a}/{p}")
    }
}

fn resolve_rel_path(root: &Path, win_rel: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for part in win_rel.split(['\\', '/']) {
        if !part.is_empty() {
            out.push(part);
        }
    }
    out
}

fn index_loose_dir(
    base: &Path,
    dir: &Path,
    prefix: &str,
    entries: &mut BTreeMap<String, VfsEntry>,
) -> Result<()> {
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        if path.is_dir() {
            index_loose_dir(base, &path, prefix, entries)?;
        } else if path.is_file() {
            let rel = path.strip_prefix(base).unwrap_or(&path);
            let rel_str = rel.to_string_lossy();
            let vfs_path = build_vfs_path(prefix, &rel_str);
            let len = item.metadata().map(|m| m.len()).unwrap_or(0);
            entries.entry(vfs_path.clone()).or_insert_with(|| VfsEntry {
                vfs_path,
                uncompressed_len: len,
                source: VfsSource::LooseFile(path),
            });
        }
    }
    Ok(())
}
