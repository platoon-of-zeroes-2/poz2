//! `poz2 export-encyclopedia-stats`: the installed game's numbers for a website without a game.
//!
//! What goes into the file is up to [`poz2_sim::stats_export`]. It is somebody's own copy of the
//! game in numbers, so it goes anywhere but into the repository.

use std::path::Path;

use anyhow::{Context, Result, bail};
use poz2_sim::{ArmyStatsDb, stats_export, stats_hash};
use poz2_vfs::Vfs;

/// Write the stats of the game in `vfs` to `out`.
pub fn export(vfs: &Vfs, out: &Path) -> Result<()> {
    crate::truth_extract::ensure_output_outside_repo(out)?;
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let hash = stats.content_hash();
    if !stats_hash::is_official(&hash) {
        bail!("these are not the stats of the unmodified game ({hash}); nothing written");
    }
    let json = stats_export::to_json(&stats).map_err(anyhow::Error::msg)?;
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(out, &json).with_context(|| format!("writing {}", out.display()))?;
    println!("{}: {} bytes, stats {hash}", out.display(), json.len());
    Ok(())
}
