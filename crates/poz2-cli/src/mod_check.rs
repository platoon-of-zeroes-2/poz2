//! `poz2 mod-check`: is this native mod pack good to play and to share?
//!
//! Every pack is applied the way the game applies it: with the packs it depends on, in load
//! order, on a copy of the stats. That happens twice when the game is installed: on the
//! built-in stats, and on the stats read from the archives.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use poz2_sim::ArmyStatsDb;
use poz2_sim::mod_overrides::{ModApplyReport, ModOverrideError};
use poz2_vfs::mod_manifest::{MANIFEST_JSON, MANIFEST_TOML};
use poz2_vfs::{ModManifestError, ModPackDiscovery, NativeModPack, ScenarioFile, Vfs, native_mods_dir};

/// Check the pack in `path`, or every pack in the folder `path`, and print what is known of
/// it. A broken pack is an error. `game` is the mounted install, when there is one.
pub fn run(path: &Path, game: Option<&Vfs>) -> Result<()> {
    let stats = Stats { offline: ArmyStatsDb::defaults(), live: game.map(ArmyStatsDb::load_from_vfs) };
    let checks = check(path, &stats, &native_mods_dir())?;
    print!("{}", report(&checks));
    println!(
        "\nChecked against: the built-in stats{}",
        if stats.live.is_some() { " and the stats of your CoH2 install" } else { "; no CoH2 install found" }
    );
    let broken = checks.iter().filter(|c| !c.errors.is_empty()).count();
    if broken > 0 {
        bail!("{}: {broken} of {} mod(s) broken", path.display(), checks.len());
    }
    Ok(())
}

struct Stats {
    offline: ArmyStatsDb,
    live: Option<ArmyStatsDb>,
}

/// What is known of one pack. It is good when `errors` is empty.
#[derive(Default)]
struct PackCheck {
    id: String,
    version: String,
    root: PathBuf,
    sha256: String,
    applied: ModApplyReport,
    scenarios: Vec<ScenarioFile>,
    warnings: Vec<String>,
    errors: Vec<String>,
}

fn is_pack(dir: &Path) -> bool {
    dir.join(MANIFEST_TOML).is_file() || dir.join(MANIFEST_JSON).is_file()
}

/// `installed` is the player's own mods folder: a dependency may be there.
fn check(path: &Path, stats: &Stats, installed: &Path) -> Result<Vec<PackCheck>> {
    let manifest = path.file_name().is_some_and(|name| name == MANIFEST_TOML || name == MANIFEST_JSON);
    let dir = match path.parent() {
        Some(parent) if manifest && path.is_file() => {
            if parent.as_os_str().is_empty() { Path::new(".") } else { parent }
        }
        _ => path,
    };
    if !dir.is_dir() {
        bail!("{}: not a mod folder, a {MANIFEST_TOML} or a {MANIFEST_JSON}", path.display());
    }
    let found = if is_pack(dir) {
        let mut one = ModPackDiscovery::default();
        match NativeModPack::load(dir) {
            Ok(pack) => one.packs.push(pack),
            Err(e) => one.errors.push(e),
        }
        one
    } else {
        ModPackDiscovery::scan([dir])
    };
    if found.packs.is_empty() && found.errors.is_empty() {
        bail!("{}: no mod found: no folder in it has a {MANIFEST_TOML} or a {MANIFEST_JSON}", path.display());
    }

    // Everything a dependency may name. The packs under test go before others with their id.
    let mut pool = found.clone();
    if found.packs.iter().any(|pack| !pack.manifest.dependencies.is_empty()) {
        let beside = dir.canonicalize().ok().and_then(|dir| dir.parent().map(Path::to_path_buf));
        let beside = beside.filter(|_| is_pack(dir));
        let others = ModPackDiscovery::scan(beside.iter().map(PathBuf::as_path).chain([installed]));
        for pack in others.packs {
            if pool.get(&pack.manifest.id).is_none() {
                pool.packs.push(pack);
            }
        }
        pool.errors.extend(others.errors);
    }

    let mut checks: Vec<PackCheck> = found.errors.iter().map(broken_pack).collect();
    checks.extend(found.packs.iter().map(|pack| check_pack(pack, &pool, stats)));
    Ok(checks)
}

/// The folder of the pack `error` is about, or the path it names when that is in none.
fn error_folder(error: &ModManifestError) -> Option<&Path> {
    let (ModManifestError::Read { path, .. }
    | ModManifestError::Parse { path, .. }
    | ModManifestError::Invalid { path, .. }
    | ModManifestError::DuplicateId { path, .. }) = error
    else {
        return None;
    };
    Some(path.ancestors().find(|dir| is_pack(dir)).unwrap_or(path))
}

/// The row of a pack that could not even be read.
fn broken_pack(error: &ModManifestError) -> PackCheck {
    let root = error_folder(error).unwrap_or(Path::new(""));
    PackCheck {
        id: root.file_name().map_or_else(|| "?".into(), |name| name.to_string_lossy().into_owned()),
        version: "-".into(),
        root: root.to_path_buf(),
        errors: vec![error.to_string()],
        ..Default::default()
    }
}

fn check_pack(pack: &NativeModPack, pool: &ModPackDiscovery, stats: &Stats) -> PackCheck {
    let (scenarios, script_errors) = ScenarioFile::load_pack(&pack.root);
    let mut check = PackCheck {
        id: pack.manifest.id.clone(),
        version: pack.manifest.version.to_string(),
        root: pack.root.clone(),
        sha256: pack.content_hash.clone(),
        scenarios,
        errors: script_errors.iter().map(ToString::to_string).collect(),
        ..Default::default()
    };
    let mut ids = Vec::new();
    with_dependencies(pool, &pack.manifest.id, &mut Vec::new(), &mut ids);
    let order = match pool.load_order(&ids) {
        Ok(order) => order,
        Err(e) => {
            check.errors.push(format!("{}: dependencies: {e}", manifest_path(pack).display()));
            // The pack it needs may be there and broken.
            let broken = pool.errors.iter().filter(|e| error_folder(e).is_some_and(is_pack));
            check.warnings.extend(broken.map(|e| format!("not usable as a dependency: {e}")));
            return check;
        }
    };

    let offline = apply(&stats.offline, &order, &check.scenarios);
    let live = stats.live.as_ref().map(|live| apply(live, &order, &check.scenarios));
    match live {
        None => {
            check.applied = offline.applied;
            if offline.errors.iter().any(|e| ["unknown squad", "unknown weapon"].iter().any(|u| e.contains(u))) {
                let note = "the built-in stats know fewer weapons and squads than the game: if a name below is \
                            right, check again on a computer with CoH2 installed";
                check.warnings.push(note.into());
            }
            check.errors.extend(offline.errors);
        }
        // The game plays on the live stats, so they decide.
        Some(live) => {
            check.applied = live.applied;
            if live.errors != offline.errors {
                check.warnings.extend(offline.errors.iter().map(|e| format!("without a CoH2 install: {e}")));
            }
            check.errors.extend(live.errors);
        }
    }
    check.warnings.append(&mut check.applied.warnings.clone());
    check
}

/// `id` after everything it needs. A dependency that is not there is left out, and
/// [`ModPackDiscovery::load_order`] then names it.
fn with_dependencies(pool: &ModPackDiscovery, id: &str, open: &mut Vec<String>, order: &mut Vec<String>) {
    let Some(pack) = pool.get(id) else {
        return;
    };
    if order.iter().any(|seen| seen == id) || open.iter().any(|seen| seen == id) {
        return;
    }
    open.push(id.to_string());
    for dependency in &pack.manifest.dependencies {
        with_dependencies(pool, &dependency.id, open, order);
    }
    order.push(id.to_string());
}

#[derive(Default)]
struct Applied {
    applied: ModApplyReport,
    errors: Vec<String>,
}

/// Put `order` on a copy of `stats` and look up the squads of `scenarios`, which belong to the
/// last pack.
fn apply(stats: &ArmyStatsDb, order: &[NativeModPack], scenarios: &[ScenarioFile]) -> Applied {
    let mut stats = stats.clone();
    match stats.apply_mod_packs(order) {
        Err(e) => Applied { errors: vec![override_error(order, &e)], ..Default::default() },
        Ok(mut reports) => Applied {
            applied: reports.pop().unwrap_or_default(),
            errors: scenarios
                .iter()
                .filter_map(|s| Some(format!("{}: {}", s.path.display(), stats.resolve_scenario(&s.manifest).err()?)))
                .collect(),
        },
    }
}

/// The error with the whole path of its file.
fn override_error(order: &[NativeModPack], error: &ModOverrideError) -> String {
    let Some(pack) = order.iter().find(|pack| pack.manifest.id == error.mod_id) else {
        return error.to_string();
    };
    let path = error.file.as_ref().map_or_else(|| manifest_path(pack), |file| pack.root.join(file));
    let at = if error.at.is_empty() { String::new() } else { format!("{}: ", error.at) };
    format!("{}: {at}{}", path.display(), error.message)
}

fn manifest_path(pack: &NativeModPack) -> PathBuf {
    let toml = pack.root.join(MANIFEST_TOML);
    if toml.is_file() { toml } else { pack.root.join(MANIFEST_JSON) }
}

fn report(checks: &[PackCheck]) -> String {
    let mut rows = vec![
        ["MOD", "VERSION", "SHA-256", "OVERRIDES", "NEW SQUADS", "NEW FACTIONS", "SCENARIOS", "RESULT"]
            .map(String::from),
    ];
    rows.extend(checks.iter().map(|c| {
        let a = &c.applied;
        let changed = a.weapons_changed.len() + a.squads_changed.len() + a.abilities_changed.len();
        [
            c.id.clone(),
            c.version.clone(),
            c.sha256.get(..12).unwrap_or("-").to_string(),
            changed.to_string(),
            a.squads_added.len().to_string(),
            a.factions_added.len().to_string(),
            c.scenarios.len().to_string(),
            if c.errors.is_empty() { "ok" } else { "BROKEN" }.to_string(),
        ]
    }));
    let width = |column: usize| rows.iter().map(|row| row[column].chars().count()).max().unwrap_or(0);
    let widths: [usize; 8] = std::array::from_fn(width);
    let mut out = String::new();
    for row in &rows {
        let cells: Vec<String> = row.iter().zip(widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        let _ = writeln!(out, "{}", cells.join("  ").trim_end());
    }
    for c in checks {
        let _ = writeln!(out, "\n{} {}", c.id, c.version);
        let mut line = |name: &str, text: &str| {
            let _ = writeln!(out, "  {name:<9}: {text}");
        };
        line("Folder", &c.root.display().to_string());
        if !c.sha256.is_empty() {
            line("SHA-256", &c.sha256);
        }
        let a = &c.applied;
        for (name, ids) in [
            ("Weapons", &a.weapons_changed),
            ("Squads", &a.squads_changed),
            ("Abilities", &a.abilities_changed),
            ("New squad", &a.squads_added),
            ("Faction", &a.factions_added),
        ] {
            if !ids.is_empty() {
                line(name, &ids.join(", "));
            }
        }
        for s in &c.scenarios {
            let m = &s.manifest;
            line("Scenario", &format!("{} ({} rules), SHA-256 {}", m.id, m.rules.len(), s.sha256));
        }
        for warning in &c.warnings {
            line("WARNING", warning);
        }
        for error in &c.errors {
            line("ERROR", error);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "format = 1\nid = \"m\"\nname = \"M\"\nversion = \"1.2.3\"\nkind = \"tuning\"\n\
                            overrides = [\"a.toml\"]\n";
    const OVERRIDES: &str = "[squads.riflemen]\ncost_mp = \"-10%\"\n[squads.my_guard]\nbase = \"conscripts\"\n";
    const SCRIPT: &str = "format = 1\nid = \"s\"\nname = \"S\"\n[[rules]]\nid = \"r\"\n\
                          when = { on_tick = { tick = 8 } }\n\
                          then = [{ spawn_squad = { player = 0, blueprint = \"my_guard\", x = 0, z = 0 } }]\n";

    /// A folder of its own that goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("poz2-mod-check-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, file: &str, text: &str) -> &Self {
            let path = self.0.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            self
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn offline() -> Stats {
        Stats { offline: ArmyStatsDb::defaults(), live: None }
    }

    fn check_at(path: &Path) -> Vec<PackCheck> {
        check(path, &offline(), Path::new("/nonexistent")).unwrap()
    }

    fn example(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/examples").join(name)
    }

    #[test]
    fn the_examples_pass_alone_and_together() {
        for (name, overrides, squads, scripts) in
            [("sample-balance-mod", true, true, 0), ("fast-frontline", true, true, 0), ("tournament-skirmish", false, true, 1)]
        {
            run(&example(name), None).unwrap();
            run(&example(name).join(MANIFEST_TOML), None).unwrap();
            let one = check_at(&example(name)).remove(0);
            assert_eq!((one.id.as_str(), one.errors.len(), one.warnings.len()), (name, 0, 0), "{:?}", one.warnings);
            let a = &one.applied;
            let changed = a.weapons_changed.len() + a.squads_changed.len() + a.abilities_changed.len();
            assert_eq!((changed > 0, !a.squads_added.is_empty(), one.scenarios.len()), (overrides, squads, scripts), "{name}");
        }
        let all = check_at(&example(""));
        assert_eq!(all.len(), 3);
        let text = report(&all);
        assert!(text.starts_with("MOD ") && text.contains("tournament-skirmish  1.0.0"), "{text}");
        assert!(all.iter().all(|c| text.contains(&c.sha256)) && !text.contains("BROKEN"), "{text}");
    }

    #[test]
    fn a_mistake_names_its_file_and_field() {
        for (i, (file, from, to, want)) in [
            ("poz2-mod.toml", "format = 1", "format = 9", "poz2-mod.toml: format: "),
            ("poz2-mod.toml", "1.2.3", "one", "version 'one'"),
            ("poz2-mod.toml", "id = \"m\"", "id = ", "poz2-mod.toml: "),
            ("poz2-mod.toml", "a.toml", "b.toml", "overrides[0]: cannot open 'b.toml'"),
            ("poz2-mod.toml", "kind", "dependencies = [\"gone\"]\nkind", "dependencies: mod load order: mod 'm' needs mod 'gone'"),
            ("a.toml", "cost_mp", "cost_xp", "a.toml: "),
            ("a.toml", "-10%", "-10", "cost_mp = \"-10\""),
            ("a.toml", "squads.riflemen", "squads.riflemenn", "a.toml: squads.riflemenn: "),
            ("a.toml", "conscripts", "conscriptz", "a.toml: squads.my_guard.base: "),
            ("scenarios/s.toml", "my_guard", "my_gard", "s.toml: rules[0] 'r'.then[0].spawn_squad.blueprint: unknown squad"),
            ("scenarios/s.toml", "tick = 8", "tick = 0", "s.toml: rules[0] 'r'.when.on_tick.tick: "),
            ("scenarios/s.toml", "on_tick", "exec", "unknown variant `exec`"),
        ]
        .into_iter()
        .enumerate()
        {
            let dir = Folder::new(&format!("bad{i}"));
            for (name, text) in [(MANIFEST_TOML, MANIFEST), ("a.toml", OVERRIDES), ("scenarios/s.toml", SCRIPT)] {
                assert!(name != file || text.contains(from), "{from}");
                dir.write(name, &if name == file { text.replacen(from, to, 1) } else { text.to_string() });
            }
            let one = check_at(&dir.0).remove(0);
            assert!(one.errors.len() == 1 && one.errors[0].contains(want), "{to}: {:?}", one.errors);
            assert!(one.errors[0].contains(&dir.0.join(file).display().to_string()), "{:?}", one.errors);
            assert!(report(std::slice::from_ref(&one)).contains("BROKEN"));
            assert!(run(&dir.0, None).unwrap_err().to_string().contains("1 of 1 mod(s) broken"));
        }
    }

    #[test]
    fn a_folder_reports_each_pack_and_fails_for_one_bad_pack() {
        let dir = Folder::new("folder");
        dir.write("good/poz2-mod.toml", MANIFEST).write("good/a.toml", OVERRIDES);
        dir.write("bad/poz2-mod.toml", "format = 1").write("twin/poz2-mod.toml", MANIFEST).write("twin/a.toml", OVERRIDES);
        let checks = check_at(&dir.0);
        let bad: Vec<&str> = checks.iter().filter(|c| !c.errors.is_empty()).map(|c| c.id.as_str()).collect();
        assert_eq!((checks.len(), bad), (3, vec!["bad", "twin"]));
        assert!(run(&dir.0, None).unwrap_err().to_string().contains("2 of 3"));
        // Nothing to check is not a pass.
        assert!(run(&dir.0.join("good/gone"), None).is_err());
        assert!(run(&dir.0.join("good/a.toml"), None).is_err());
        let empty = Folder::new("empty");
        assert!(run(&empty.0, None).unwrap_err().to_string().contains("no mod found"));
    }

    #[test]
    fn a_dependency_is_found_beside_the_pack_and_among_the_installed_mods() {
        let dir = Folder::new("deps");
        let needs = |id: &str, needs: &str| {
            MANIFEST.replace("id = \"m\"", &format!("id = \"{id}\"")).replace("kind", &format!("dependencies = [{needs}]\nkind"))
        };
        dir.write("mods/base/poz2-mod.toml", &MANIFEST.replace("\"m\"", "\"base\"")).write("mods/base/a.toml", OVERRIDES);
        // It changes the squad its base adds.
        let top = "[squads.my_guard]\ncost_mp = 200\n";
        dir.write("mods/top/poz2-mod.toml", &needs("top", "\"base\"")).write("mods/top/a.toml", top);
        dir.write("other/far/poz2-mod.toml", &needs("far", "\"base\"")).write("other/far/a.toml", top);
        dir.write("other/loop/poz2-mod.toml", &needs("loop", "\"far\", \"loop2\"")).write("other/loop/a.toml", top);
        dir.write("other/loop2/poz2-mod.toml", &needs("loop2", "\"loop\"")).write("other/loop2/a.toml", top);
        let errors = |path: &str, installed: &str| {
            check(&dir.0.join(path), &offline(), &dir.0.join(installed)).unwrap().remove(0).errors
        };
        assert_eq!(errors("mods/top", "none"), Vec::<String>::new());
        assert_eq!(errors("other/far", "mods"), Vec::<String>::new());
        assert!(errors("other/far", "none")[0].contains("needs mod 'base'"));
        assert!(errors("other/loop", "mods")[0].contains("needs mod"));
    }

    #[test]
    fn the_stats_of_the_install_decide_over_the_built_in_ones() {
        let dir = Folder::new("live");
        dir.write(MANIFEST_TOML, MANIFEST).write("a.toml", "[squads.only_live_mp]\ncost_mp = 200\n");
        let mut live = ArmyStatsDb::defaults();
        let base = Folder::new("live-base");
        base.write(MANIFEST_TOML, &MANIFEST.replace("\"m\"", "\"game\"")).write("a.toml", "[squads.only_live_mp]\nbase = \"conscripts\"\n");
        live.apply_mod_pack(&NativeModPack::load(&base.0).unwrap()).unwrap();
        let stats = Stats { offline: ArmyStatsDb::defaults(), live: Some(live) };
        let one = check(&dir.0, &stats, Path::new("/nonexistent")).unwrap().remove(0);
        assert_eq!((one.errors.len(), one.applied.squads_changed.len()), (0, 1), "{:?}", one.errors);
        assert!(one.warnings[0].contains("without a CoH2 install") && one.warnings[0].contains("only_live_mp"));
        assert_eq!(check_at(&dir.0)[0].errors.len(), 1);
    }
}
