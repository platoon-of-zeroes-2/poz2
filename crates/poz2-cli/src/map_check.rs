//! `poz2 map-check`: is this map file good to play and to share?

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Result, bail};
use poz2_map::{CommunityMap, EbpFolderIndex, IssueLevel, check_map_file};
use poz2_vfs::Vfs;

/// Check the `.sga` or `.sgb` at `file` and print what is known of it. A broken map is an
/// error. `game` is the mounted install, when there is one: only it can tell what some props
/// are, so without it the cover numbers may be low.
pub fn run(file: &Path, game: Option<&Vfs>) -> Result<()> {
    let folders = game.map(EbpFolderIndex::build);
    let maps = match check_map_file(file, folders.as_ref()) {
        Ok(maps) => maps,
        Err(why) => bail!("{}: {why}", file.display()),
    };
    for map in &maps {
        print!("{}", report(map));
        if game.is_none() {
            println!("Note      : no CoH2 install found; cover from some props is not counted");
        }
    }
    let broken = maps.iter().filter(|m| !m.is_playable()).count();
    if broken > 0 {
        bail!("{}: {broken} of {} map(s) broken", file.display(), maps.len());
    }
    Ok(())
}

fn report(map: &CommunityMap) -> String {
    let mut out = String::new();
    let e = &map.entry;
    let mut line = |name: &str, text: String| {
        let _ = writeln!(out, "{name:<10}: {text}");
    };
    line("Map", e.display_name.clone());
    line("Scenario", e.scenario_path.clone());
    line("SHA-256", map.sha256.clone());
    line("Players", e.max_players.to_string());
    let (w, h) = (map.width_m, map.height_m);
    let (x, z) = (w * 0.5, h * 0.5);
    line("Bounds", format!("{w:.0} x {h:.0} m, x {:.0}..{x:.0}, z {:.0}..{z:.0}", -x, -z));
    for (i, s) in map.spawns.iter().enumerate() {
        line(&format!("Start {}", i + 1), format!("x {:.1}, z {:.1}", s.x, s.z));
    }
    line(
        "Points",
        format!(
            "{} to capture: {} victory, {} fuel, {} munitions",
            map.capture_points, e.vp_count, e.fuel_count, e.mun_count
        ),
    );
    line("Minimap", e.minimap_path.clone().unwrap_or_else(|| "none".into()));
    if let Some(t) = &map.terrain {
        line("Sectors", t.sectors.to_string());
        line(
            "Terrain",
            format!(
                "{} x {} height samples, {:.1} to {:.1} m",
                t.height_samples.0, t.height_samples.1, t.height_range_m.0, t.height_range_m.1
            ),
        );
        if let Some(share) = t.passable {
            line("Passable", format!("{:.1} %", share * 100.0));
        }
        let share = |cells: usize| 100.0 * cells as f64 / t.cover_cells.max(1) as f64;
        line(
            "Cover",
            format!(
                "{:.1} % light, {:.1} % heavy, {:.1} % negative; {} cover objects",
                share(t.light_cells),
                share(t.heavy_cells),
                share(t.negative_cells),
                t.cover_objects
            ),
        );
        line("Entities", t.placed_entities.to_string());
    }
    for issue in &map.issues {
        let name = match issue.level {
            IssueLevel::Error => "ERROR",
            IssueLevel::Warning => "WARNING",
        };
        line(name, issue.text.clone());
    }
    line("Result", if map.is_playable() { "playable".into() } else { "BROKEN".into() });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_no_map_is_an_error_and_a_broken_one_too() {
        let dir = std::env::temp_dir().join(format!("poz2-map-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("junk.sga");
        std::fs::write(&junk, b"_ARCHIVE and then nothing").unwrap();
        assert!(run(&junk, None).unwrap_err().to_string().contains("too short"));
        assert!(run(&dir.join("gone.sga"), None).is_err());
        assert!(run(&dir.join("map.txt"), None).is_err());
        // Readable, but without its .info and with no terrain in it.
        let loose = dir.join("2p_x.sgb");
        std::fs::write(&loose, b"nothing").unwrap();
        assert!(run(&loose, None).unwrap_err().to_string().contains("1 of 1 map(s) broken"));
        let map = check_map_file(&loose, None).unwrap().remove(0);
        let text = report(&map);
        for part in ["SHA-256", "Players", "Bounds", "ERROR", "BROKEN", &map.sha256] {
            assert!(text.contains(part), "{part} missing in:\n{text}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
