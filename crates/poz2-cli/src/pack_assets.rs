//! `poz2 pack-assets`: the command line of [`poz2_vfs::asset_packer`].
//!
//! **Personal use only**; see the packer's own notes. The packer refuses to write into a git
//! work tree. This file only prints what it plans and does.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use poz2_vfs::Vfs;
use poz2_vfs::asset_packer::{self, PackPhase};

pub use poz2_vfs::asset_packer::LEGAL_NOTICE;

fn gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

/// `poz2 pack-assets`: copy what POZ2 reads of the install mounted as `vfs` (retail files
/// only, no mod overlay) to `out`.
pub fn pack(vfs: &Vfs, locale: &str, out: &Path, dry_run: bool) -> Result<()> {
    // Ctrl+C ends the program; there is no other way to cancel here.
    let cancel = AtomicBool::new(false);
    println!("{LEGAL_NOTICE}\n");
    asset_packer::check_out_dir(out, &vfs.root_dir)?;
    let plan = asset_packer::plan_pack(vfs, locale, &cancel)?;

    println!("From : {}", vfs.root_dir.display());
    println!("To   : {}\n", out.display());
    println!("{:<34} {:>10} {:>10} {:>8}", "Archive", "install", "packed", "files");
    for a in plan.archives() {
        println!(
            "{:<34} {:>7.1} MB {:>7.1} MB {:>8}",
            a.name,
            a.install_bytes as f64 / 1e6,
            a.packed_bytes as f64 / 1e6,
            a.files
        );
    }
    println!("\nLeft behind:");
    for (why, (bytes, files)) in plan.left_behind() {
        let files = if *files > 0 { format!(" ({files} files)") } else { String::new() };
        println!("  {:>9}  {}{files}", gb(*bytes), why.label());
    }
    let install = plan.install_bytes();
    let sizes = |packed: u64, about: &str| {
        let less = 100.0 * (1.0 - packed as f64 / install.max(1) as f64);
        println!(
            "\nInstall {} -> packed {about}{} : {} saved ({less:.0}% smaller)",
            gb(install),
            gb(packed),
            gb(install.saturating_sub(packed)),
        );
    };
    if dry_run {
        sizes(plan.payload_bytes(), "about ");
        println!("Dry run: nothing was written.");
        return Ok(());
    }

    println!();
    let mut shown = (PackPhase::Archives, String::new());
    let report = asset_packer::pack(vfs, &plan, locale, out, &cancel, &mut |p| {
        let new_file = p.current_archive != shown.1;
        match p.phase {
            PackPhase::Archives if new_file => println!("writing {}", p.current_archive),
            PackPhase::PlainFiles if new_file => println!("copying {}", p.current_archive),
            PackPhase::Verifying if shown.0 != PackPhase::Verifying => println!("verifying..."),
            _ => {}
        }
        if new_file || shown.0 != p.phase {
            shown = (p.phase, p.current_archive.to_string());
        }
    })?;
    println!("{} files read back and checked against the install.", report.files_checked);
    sizes(report.packed_bytes, "");
    println!("\nPoint POZ2 at it with --coh2-dir, COH2_DIR, or coh2_path.txt beside the program.");
    println!("Try it before you uninstall anything: poz2 --coh2-dir <folder> info");
    Ok(())
}
