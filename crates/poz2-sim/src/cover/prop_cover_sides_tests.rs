//! [`RETAIL_PROP_COVER`] and [`RETAIL_PROP_COVER_SIDES`] against the installed game, and the
//! tests that print them.
use crate::cover::tank_trap_cover::TANK_TRAP_HALF_EXTENT_M;
use poz2_map::{RETAIL_PROP_COVER, RETAIL_PROP_COVER_SIDES, retail_cover_level};
use poz2_rgd::{RgdFile, RgdValue};
use std::collections::BTreeMap;

/// `(is_cover_directional, is_shoot_through)` of every environment prop with light or heavy
/// cover, by stem.
fn archive_sides() -> Option<BTreeMap<String, (bool, bool)>> {
    let live = crate::combat::veterancy_and_ballistics_tests::live()?;
    let mut sides = BTreeMap::new();
    for entry in live.vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !path.starts_with("attrib/ebps/environment/")
            || !path.ends_with(".rgd")
            || path.contains("/buildings/")
        {
            continue;
        }
        let Some(rgd) = live
            .vfs
            .read(path)
            .ok()
            .and_then(|b| RgdFile::parse(&b).ok())
        else {
            continue;
        };
        let Some(cover) = rgd.root.get("obj_cover_ext").and_then(RgdValue::as_table) else {
            continue;
        };
        let kind = cover.get("cover_type").and_then(RgdValue::as_str);
        if !matches!(kind, Some("tp_light" | "tp_heavy" | "tp_defcover")) {
            continue;
        }
        let flag = |name| cover.get(name).and_then(RgdValue::as_bool).unwrap_or(false);
        sides.insert(
            poz2_map::walls::prop_stem(path),
            (flag("is_cover_directional"), flag("is_shoot_through")),
        );
    }
    assert!(sides.len() > 800, "{} cover props", sides.len());
    Some(sides)
}

/// The rows the table lists: every prop that is not `(true, false)`.
fn unusual(sides: BTreeMap<String, (bool, bool)>) -> BTreeMap<String, (bool, bool)> {
    sides
        .into_iter()
        .filter(|(_, flags)| *flags != (true, false))
        .collect()
}

/// Prints the rows of [`RETAIL_PROP_COVER_SIDES`].
#[test]
#[ignore = "generator: prints RETAIL_PROP_COVER_SIDES from the installed game"]
fn print_retail_prop_cover_sides() {
    for (stem, (directional, shoot_through)) in unusual(archive_sides().expect("the game")) {
        println!("    (\"{stem}\", {directional}, {shoot_through}),");
    }
}

/// Both ways: a row the archive does not have fails, and so does a prop without its row.
#[test]
fn live_prop_cover_sides_match_the_archive() {
    let Some(sides) = archive_sides() else { return };
    for stem in sides.keys() {
        assert!(
            retail_cover_level(stem).is_some(),
            "{stem} has no cover level"
        );
    }
    let table: BTreeMap<String, (bool, bool)> = RETAIL_PROP_COVER_SIDES
        .iter()
        .map(|&(stem, directional, through)| (stem.to_string(), (directional, through)))
        .collect();
    assert_eq!(table, unusual(sides));
}

/// The level of every prop of [`archive_sides`]: `cover_level` of its `cover_type` in
/// `tuning.rgd`, whose -1 (`tp_open`, `tp_negative`) the table leaves out.
fn archive_levels() -> Option<BTreeMap<String, u8>> {
    let live = crate::combat::veterancy_and_ballistics_tests::live()?;
    let tuning = live.rgd("attrib/tuning/tuning.rgd");
    let mut levels = BTreeMap::new();
    for entry in live.vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !path.starts_with("attrib/ebps/environment/")
            || !path.ends_with(".rgd")
            || path.contains("/buildings/")
        {
            continue;
        }
        let rgd = live.rgd(path);
        let kind = rgd.root.get_path(&["obj_cover_ext", "cover_type"]).and_then(RgdValue::as_str);
        let Some(kind @ ("tp_light" | "tp_heavy" | "tp_defcover")) = kind else { continue };
        let level = tuning
            .root
            .get_path(&["cover_table", kind, "cover_level"])
            .and_then(RgdValue::as_i32)
            .unwrap_or_else(|| panic!("{kind} has no level"));
        levels.insert(poz2_map::walls::prop_stem(path), level as u8);
    }
    Some(levels)
}

/// Prints the rows of [`RETAIL_PROP_COVER`].
#[test]
#[ignore = "generator: prints RETAIL_PROP_COVER from the installed game"]
fn print_retail_prop_cover_levels() {
    for (stem, level) in archive_levels().expect("the game") {
        println!("    (\"{stem}\", {level}),");
    }
}

/// Both ways again: the levels are the archive's own, `tp_defcover`'s 0 included.
#[test]
fn live_prop_cover_levels_match_the_archive() {
    let Some(levels) = archive_levels() else { return };
    let table: BTreeMap<String, u8> =
        RETAIL_PROP_COVER.iter().map(|&(stem, level)| (stem.to_string(), level)).collect();
    let wrong: Vec<_> = (levels.iter())
        .filter(|(stem, level)| table.get(*stem) != Some(*level))
        .map(|(stem, level)| (stem, level, table.get(stem)))
        .chain(table.iter().filter(|(stem, _)| !levels.contains_key(*stem)).map(|(s, l)| (s, l, None)))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
    assert_eq!(table.values().filter(|l| **l == 0).count(), 17, "props that shelter nobody");
}

/// What the sim knows of built cover by its kind: tank traps and sandbags have a side and stop
/// shots, trenches and fighting positions shelter all round.
#[test]
fn live_built_cover_has_the_sides_the_sim_gives_it() {
    let Some(live) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (stem, directional) in [
        ("tank_trap", true),
        ("aef_tank_trap_mp", true),
        ("tanktrap", true),
        ("aef_sandbagwall", true),
        ("slit_trench_sapper_mp", false),
        ("fighting_position_mp", false),
    ] {
        let rgd = live.rgd(&live.ebps[stem]);
        let flag = |name| {
            rgd.root
                .get_path(&["obj_cover_ext", name])
                .and_then(RgdValue::as_bool)
        };
        assert_eq!(flag("is_cover_directional"), Some(directional), "{stem}");
        assert_eq!(flag("is_shoot_through"), Some(false), "{stem}");
        if stem != "tanktrap" && stem.contains("tank_trap") {
            for axis in ["x", "z"] {
                let half = rgd
                    .root
                    .get_path(&["entity_blueprint_ext", "simbox", "scale", axis])
                    .and_then(RgdValue::as_f32);
                assert_eq!(half, Some(TANK_TRAP_HALF_EXTENT_M), "{stem} {axis}");
            }
        }
    }
}
