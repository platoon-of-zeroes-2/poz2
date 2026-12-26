pub mod asset_packer;
pub mod byte_cache;
pub mod mod_manifest;
pub mod mods;
pub mod module;
pub mod paths;
pub mod scenario_manifest;
pub mod sga;
pub mod steam;
pub mod vfs;

pub use byte_cache::ByteCache;
pub use mod_manifest::{
    AppliedMod, ModDependency, ModManifestError, ModOverrideFile, ModPackDiscovery, ModPackKind,
    ModPackManifest, ModVersion, NativeModPack, lobby_set_hash, mod_set_hash,
};
pub use mods::{
    ModKind, ModManifest, ModOrigin, ModRecord, ModRegistry, ModTuningPatch, UnitOverride,
    native_mods_dir,
};
pub use module::{ModuleFile, MountSection};
pub use sga::{SgaArchive, SgaFileEntry, StorageType};
pub use paths::{
    DATA_DIR_ENV, HostOs, legacy_data_dir, migrate_legacy_data, poz2_data_dir, poz2_data_file,
    poz2_data_file_for_read,
};
pub use scenario_manifest::{
    SCENARIO_DIR, SCENARIO_FORMAT, ScenarioAction, ScenarioFile, ScenarioManifest, ScenarioRule,
    ScenarioTrigger, SectorRef,
};
pub use steam::{
    COH2_STEAM_APP_ID, DiscoveredInstall, InstallSource, discover_coh2_install,
    discover_coh2_install_detailed, is_valid_coh2_dir, normalize_coh2_dir,
};
pub use vfs::{Vfs, VfsEntry, VfsSource, should_mount_section};

#[derive(Debug, thiserror::Error)]
pub enum VfsError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid SGA archive: {0}")]
    InvalidSga(String),
    #[error("CRC32 mismatch for {path}: expected {expected:#010x}, got {actual:#010x}")]
    CrcMismatch {
        path: String,
        expected: u32,
        actual: u32,
    },
    #[error("decompression size mismatch for {path}: expected {expected}, got {actual}")]
    DecompressSizeMismatch {
        path: String,
        expected: usize,
        actual: usize,
    },
    #[error("file not found in VFS: {0}")]
    NotFound(String),
    #[error("Company of Heroes 2 installation not found (set COH2_DIR or pass --coh2-dir)")]
    InstallNotFound,
}

pub type Result<T> = std::result::Result<T, VfsError>;

/// SHA-256 of a file's bytes as lower-case hex, what `sha256sum` prints. Read in pieces.
pub fn sha256_file_hex(path: &std::path::Path) -> std::io::Result<String> {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(sha256_hex(hasher))
}

/// SHA-256 of `parts` as lower-case hex, each led by its length, so no two different lists
/// of parts hash alike.
pub fn sha256_parts_hex<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    sha256_hex(hasher)
}

fn sha256_hex(hasher: sha2::Sha256) -> String {
    use sha2::Digest as _;
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Normalize any CoH2 / OS path into canonical lowercase forward-slash VFS form.
pub fn normalize_vfs_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut prev_slash = false;
    for ch in path.chars() {
        let c = if ch == '\\' { '/' } else { ch.to_ascii_lowercase() };
        if c == '/' {
            if out.is_empty() || prev_slash {
                continue;
            }
            prev_slash = true;
            out.push('/');
        } else {
            prev_slash = false;
            out.push(c);
        }
    }
    while out.ends_with('/') {
        out.pop();
    }
    out
}
