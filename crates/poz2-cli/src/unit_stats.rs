//! `poz2 stats --markdown` and `poz2 stats --unit <text>`: every playable squad of the five
//! factions as this install states it.
//!
//! The numbers come from the player's own game at runtime and go to stdout only. Nothing
//! here writes a file, and no output of it belongs in the repository.

use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};

use anyhow::{Result, bail};
use poz2_sim::doctrine::DoctrineAbility;
use poz2_sim::stats_hash::{OFFICIAL_VANILLA_STATS_HASH, is_official};
use poz2_sim::{
    ArmyStatsDb, Faction, RETAIL_COMMANDERS, SquadRole, UnitBlueprintStats, VetRankModifiers,
    WeaponStats,
};

/// One squad of the listing.
struct Unit {
    faction: Faction,
    /// Retail `attrib/sbps/**` stem.
    stem: String,
    bp: UnitBlueprintStats,
}

impl Unit {
    fn name(&self) -> &str {
        if self.bp.display_name.is_empty() {
            &self.stem
        } else {
            &self.bp.display_name
        }
    }

    /// Whether the name or the blueprint stem contains `needle` (already lower case).
    fn matches(&self, needle: &str) -> bool {
        self.name().to_lowercase().contains(needle) || self.stem.to_lowercase().contains(needle)
    }

    /// `(who holds it, the weapon)`: the squad's own weapon, the ones some of its men are
    /// fielded with, and a vehicle's further mounts.
    fn weapons(&self) -> Vec<(String, &WeaponStats)> {
        let mut out = vec![("Primary".to_string(), &self.bp.weapon)];
        for s in &self.bp.spawn_weapons {
            let men = if s.carriers == 1 { "man" } else { "men" };
            out.push((format!("{} {men}", s.carriers), &s.weapon));
        }
        for s in &self.bp.secondary_weapons {
            let mount = format!("{:?}", s.mount);
            let held = match &s.required_upgrade {
                Some(upgrade) => format!("{mount} (`{upgrade}`)"),
                None => mount,
            };
            out.push((held, &s.weapon));
        }
        out.retain(|(_, w)| !w.name.is_empty() || w.damage > 0.0);
        out
    }
}

/// The playable squads, infantry first, then team weapons, then vehicles, by name.
fn units(db: &ArmyStatsDb) -> Vec<Unit> {
    let mut out: Vec<Unit> = crate::squad_kit_audit::playable_blueprints(db)
        .into_iter()
        .map(|(faction, stem, bp)| Unit { faction, stem, bp })
        .collect();
    let class = |r: SquadRole| match (r.is_vehicle(), r.is_team_weapon()) {
        (true, _) => 2,
        (_, true) => 1,
        _ => 0,
    };
    out.sort_by(|a, b| {
        (class(a.bp.role), a.name(), &a.stem).cmp(&(class(b.bp.role), b.name(), &b.stem))
    });
    out
}

/// Print the listing asked for. An error when `filter` names no unit.
pub fn print(db: &ArmyStatsDb, filter: Option<&str>, markdown: bool) -> Result<()> {
    let text = render(db, filter, markdown)?;
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        // `poz2 stats --markdown | head` closes the pipe early.
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

/// `poz2 stats --hash`.
pub fn print_hash(db: &ArmyStatsDb) -> Result<()> {
    match std::io::stdout().lock().write_all(hash_report(db).as_bytes()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

/// The hash of the loaded stats and what it says about this install.
fn hash_report(db: &ArmyStatsDb) -> String {
    let hash = db.content_hash();
    if is_official(&hash) {
        return format!("{hash}\nOfficial: these are the unmodified retail stats.\n");
    }
    let why = if db.ucs_loaded == 0 {
        // Squads get their buttons from the English names.
        "The game's English text (CoH2/Locale/English/RelicCoH2.English.ucs) is missing."
    } else {
        "An enabled mod, a tuning file, another CoH2 patch or a damaged AttribArchive.sga changes them."
    };
    format!("{hash}\nNot official. The unmodified retail stats are\n{OFFICIAL_VANILLA_STATS_HASH}\n{why}\n")
}

fn render(db: &ArmyStatsDb, filter: Option<&str>, markdown: bool) -> Result<String> {
    let needle = filter.map(|f| f.trim().to_lowercase());
    if needle.as_deref() == Some("") {
        bail!("--unit needs some text to look for");
    }
    let mut units = units(db);
    if let Some(n) = &needle {
        units.retain(|u| u.matches(n));
        if units.is_empty() {
            bail!("no unit's name or blueprint contains {n:?}");
        }
    }
    Ok(if markdown {
        markdown_listing(db, &units, needle.is_some())
    } else {
        plain_listing(&units)
    })
}

// ---------------------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------------------

/// `v` with up to two decimals and no trailing zeros.
fn num(v: f32) -> String {
    if !v.is_finite() {
        return "-".into();
    }
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Near / mid / far, or one value when all three are the same.
fn bands(near: f32, mid: f32, far: f32) -> String {
    let [n, m, f] = [near, mid, far].map(num);
    if n == m && m == f { n } else { format!("{n} / {m} / {f}") }
}

fn role(r: SquadRole) -> String {
    // `LineInfantry` -> `Line Infantry`.
    let mut out = String::new();
    for ch in format!("{r:?}").chars() {
        if ch.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// What veterancy rank `r` gives, in the words of the game's own tooltip.
fn vet_bonuses(u: &UnitBlueprintStats, r: &VetRankModifiers) -> String {
    let one_rank = UnitBlueprintStats {
        vet_ranks: vec![r.clone()],
        ..u.clone()
    };
    let line = one_rank.better_info_vet_line();
    line.split_once("XP): ")
        .map_or(line.clone(), |(_, bonuses)| bonuses.to_string())
}

// ---------------------------------------------------------------------------------------
// Markdown
// ---------------------------------------------------------------------------------------

/// Text that stays inside its table cell.
fn cell(s: &str) -> String {
    let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    one_line.replace('\\', "\\\\").replace('|', "\\|")
}

/// A GitHub table. Columns named with a leading `>` are numbers, aligned right.
fn table(out: &mut String, title: &str, columns: &[&str], rows: &[Vec<String>]) {
    if rows.is_empty() {
        return;
    }
    let names: Vec<&str> = columns.iter().map(|c| c.trim_start_matches('>')).collect();
    let rule: Vec<&str> = columns
        .iter()
        .map(|c| if c.starts_with('>') { "---:" } else { "---" })
        .collect();
    let _ = writeln!(out, "\n### {title}\n");
    let _ = writeln!(out, "| {} |", names.join(" | "));
    let _ = writeln!(out, "| {} |", rule.join(" | "));
    for row in rows {
        debug_assert_eq!(row.len(), columns.len());
        let cells: Vec<String> = row.iter().map(|c| cell(c)).collect();
        let _ = writeln!(out, "| {} |", cells.join(" | "));
    }
}

fn markdown_listing(db: &ArmyStatsDb, units: &[Unit], filtered: bool) -> String {
    let mut out = String::from("# Unit stats\n\n");
    if db.rgds_loaded > 0 {
        let _ = writeln!(
            out,
            "Read live from this install: {} blueprints, {} names. Times in seconds, distances \
             in metres; three values are near / mid / far.",
            db.rgds_loaded, db.ucs_loaded
        );
    } else {
        let _ = writeln!(
            out,
            "No game data was read: these are the built-in offline fallback numbers."
        );
    }
    for faction in Faction::all() {
        let army: Vec<&Unit> = units.iter().filter(|u| u.faction == faction).collect();
        let commanders = commander_rows(db, faction, filtered.then_some(&army));
        if army.is_empty() && commanders.is_empty() {
            continue;
        }
        let _ = writeln!(out, "\n## {}", faction.display_name());
        faction_tables(&mut out, db, &army);
        table(
            &mut out,
            "Commanders",
            &["Commander", ">CP", "Ability", ">MP", ">Mun", ">Fuel", ">Recharge"],
            &commanders,
        );
    }
    out
}

fn faction_tables(out: &mut String, db: &ArmyStatsDb, army: &[&Unit]) {
    let rows = |row: &dyn Fn(&Unit) -> Vec<String>| army.iter().map(|u| row(u)).collect::<Vec<_>>();
    let squads = rows(&|u| {
        let b = &u.bp;
        let fallback = db.rgds_loaded > 0 && !db.live_squads.contains(&u.stem);
        vec![
            u.name().to_string(),
            format!("`{}`{}", u.stem, if fallback { " (offline fallback)" } else { "" }),
            role(b.role),
            b.models.to_string(),
            num(b.cost_mp),
            num(b.cost_mun),
            num(b.cost_fuel),
            b.popcap.to_string(),
            num(b.build_time_secs),
            num(b.reinforce_cost_mp),
            num(b.reinforce_time_per_model_secs),
        ]
    });
    table(
        out,
        "Squads",
        &[
            "Unit", "Blueprint", "Sim role", ">Models", ">MP", ">Mun", ">Fuel", ">Pop", ">Build",
            ">Reinforce MP", ">Reinforce time",
        ],
        &squads,
    );
    let bodies = rows(&|u| {
        let b = &u.bp;
        vec![
            u.name().to_string(),
            num(b.hp_per_model),
            num(b.hp_per_model * b.models as f32),
            num(b.armor_front),
            num(b.armor_rear),
            num(b.target_size),
            num(b.speed),
            num(b.vision_radius),
            num(b.weapon.range_far),
        ]
    });
    table(
        out,
        "HP, armor and ranges",
        &[
            "Unit", ">HP per model", ">Squad HP", ">Front armor", ">Rear armor", ">Target size",
            ">Speed", ">Sight", ">Weapon range",
        ],
        &bodies,
    );
    let weapons: Vec<Vec<String>> = army
        .iter()
        .flat_map(|u| u.weapons().into_iter().map(|(held, w)| weapon_row(u, held, w)))
        .collect();
    table(
        out,
        "Weapons",
        &[
            "Unit", "Weapon", "Held by", ">Damage", ">Range", ">Accuracy", ">Penetration",
            ">Cooldown", ">Reload", ">Moving accuracy", ">Suppression", ">Blast radius",
        ],
        &weapons,
    );
    let vet: Vec<Vec<String>> = army
        .iter()
        .flat_map(|u| {
            u.bp.vet_ranks.iter().map(|r| {
                vec![
                    u.name().to_string(),
                    r.rank.to_string(),
                    num(r.xp_required),
                    vet_bonuses(&u.bp, r),
                ]
            })
        })
        .collect();
    table(out, "Veterancy", &["Unit", ">Rank", ">XP", "Bonuses"], &vet);
}

fn weapon_row(u: &Unit, held: String, w: &WeaponStats) -> Vec<String> {
    vec![
        u.name().to_string(),
        w.name.clone(),
        held,
        num(w.damage),
        bands(w.range_near, w.range_mid, w.range_far),
        bands(w.acc_near, w.acc_mid, w.acc_far),
        bands(w.pen_near, w.pen_mid, w.pen_far),
        num(w.cooldown_secs),
        num(w.reload_secs),
        num(w.moving_acc_mult),
        num(w.suppression_per_shot),
        num(w.aoe_radius),
    ]
}

/// The five abilities of each of `faction`'s commanders; with `only`, those that call in
/// one of these units.
fn commander_rows(db: &ArmyStatsDb, faction: Faction, only: Option<&Vec<&Unit>>) -> Vec<Vec<String>> {
    let calls_in = |path: &str| {
        only.is_none_or(|units| {
            DoctrineAbility::by_path(path).is_some_and(|a| {
                a.squads.iter().any(|squad| {
                    let file = squad.rsplit('/').next().unwrap_or(squad);
                    let stem = file.trim_end_matches(".rgd");
                    units.iter().any(|u| u.stem == stem)
                })
            })
        })
    };
    let mut rows = Vec::new();
    for c in RETAIL_COMMANDERS.iter().filter(|c| c.faction == faction) {
        for slot in c.abilities.iter().filter(|s| calls_in(s.rgd_path)) {
            let mut row = vec![c.name.to_string()];
            match db.doctrine_ability(slot.rgd_path) {
                Some(a) => row.extend([
                    a.cp_required.to_string(),
                    a.display_name.clone(),
                    num(a.cost_mp),
                    num(a.cost_mun),
                    num(a.cost_fuel),
                    num(a.recharge_secs),
                ]),
                None => {
                    row.extend(["-", slot.name, "-", "-", "-", "-"].map(String::from));
                }
            }
            rows.push(row);
        }
    }
    rows
}

// ---------------------------------------------------------------------------------------
// Plain text
// ---------------------------------------------------------------------------------------

/// A few lines a unit, for `--unit` in a terminal.
fn plain_listing(units: &[Unit]) -> String {
    let mut out = String::new();
    for u in units {
        let b = &u.bp;
        let _ = writeln!(out, "{} [{}] {}", u.name(), u.faction.display_name(), u.stem);
        let _ = writeln!(
            out,
            "  Squad   {} x {} HP, {} MP / {} mun / {} fuel, {} pop, {} s to build",
            b.models,
            num(b.hp_per_model),
            num(b.cost_mp),
            num(b.cost_mun),
            num(b.cost_fuel),
            b.popcap,
            num(b.build_time_secs)
        );
        let _ = writeln!(
            out,
            "  Body    armor {} front / {} rear, target size {}, speed {}, sight {}",
            num(b.armor_front),
            num(b.armor_rear),
            num(b.target_size),
            num(b.speed),
            num(b.vision_radius)
        );
        for (held, w) in u.weapons() {
            let _ = writeln!(
                out,
                "  Weapon  {} ({held}): damage {}, range {}, accuracy {}, penetration {}, reload {}",
                w.name,
                num(w.damage),
                bands(w.range_near, w.range_mid, w.range_far),
                bands(w.acc_near, w.acc_mid, w.acc_far),
                bands(w.pen_near, w.pen_mid, w.pen_far),
                num(w.reload_secs)
            );
        }
        for r in &b.vet_ranks {
            let _ = writeln!(
                out,
                "  Vet {}   {} XP: {}",
                r.rank,
                num(r.xp_required),
                vet_bonuses(b, r)
            );
        }
        out.push('\n');
    }
    let _ = writeln!(out, "({} units)", units.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offline() -> ArmyStatsDb {
        ArmyStatsDb::default()
    }

    /// The cells of a table row, minding escaped bars.
    fn columns(line: &str) -> usize {
        line.replace("\\|", "").matches('|').count() - 1
    }

    /// Every row of a table is as wide as its head, and a rule follows each head. The
    /// number of tables.
    fn well_formed_tables(text: &str) -> usize {
        let (mut width, mut tables) = (None, 0);
        for line in text.lines() {
            if !line.starts_with('|') {
                width = None;
                continue;
            }
            match width {
                None => {
                    width = Some(columns(line));
                    tables += 1;
                }
                Some(w) => assert_eq!(columns(line), w, "{line}"),
            }
        }
        let rules = text.lines().filter(|l| l.starts_with("| ---")).count();
        assert_eq!(rules, tables);
        tables
    }

    fn faction_section(text: &str, f: Faction) -> &str {
        let head = format!("\n## {}\n", f.display_name());
        let army = text.split_once(&head).expect("faction heading").1;
        army.split("\n## ").next().unwrap()
    }

    #[test]
    fn markdown_lists_every_faction_in_well_formed_tables() {
        let text = render(&offline(), None, true).unwrap();
        assert!(text.contains("offline fallback"));
        // The offline numbers hold no veterancy for some armies.
        assert!(well_formed_tables(&text) >= 20);
        for f in Faction::all() {
            let army = faction_section(&text, f);
            for t in ["Squads", "HP, armor and ranges", "Weapons", "Commanders"] {
                assert!(army.contains(&format!("\n### {t}\n")), "{f:?} has no {t} table");
            }
        }
    }

    /// With the game installed every army fills all five tables, veterancy included.
    #[test]
    fn live_markdown_fills_all_five_tables_of_every_faction() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|dir| poz2_vfs::Vfs::mount(&dir, "english").ok())
        else {
            return;
        };
        let db = ArmyStatsDb::load_from_vfs(&vfs);
        let text = render(&db, None, true).unwrap();
        assert_eq!(well_formed_tables(&text), 25);
        for f in Faction::all() {
            assert!(faction_section(&text, f).contains("\n### Veterancy\n"), "{f:?}");
        }
        let squads = units(&db).len();
        assert!(squads > 150, "{squads} squads");
    }

    #[test]
    fn the_hash_report_says_whether_the_stats_are_official() {
        let text = hash_report(&offline());
        assert_eq!(text.lines().next(), Some(offline().content_hash().as_str()));
        assert!(text.contains("Not official") && text.contains(OFFICIAL_VANILLA_STATS_HASH), "{text}");
        assert!(text.contains("English text"), "{text}");
        let edited = ArmyStatsDb { ucs_loaded: 9, ..offline() };
        assert!(hash_report(&edited).contains("AttribArchive.sga"));
    }

    #[test]
    fn unit_filter_ignores_case_and_reads_names_and_blueprints() {
        let db = offline();
        for query in ["CONSCRIPT_SQUAD", "conscript_squad"] {
            let text = render(&db, Some(query), true).unwrap();
            assert!(text.contains("`conscript_squad_mp`"), "{text}");
            assert!(text.contains("## Soviet") && !text.contains("## British"), "{text}");
        }
        let name = db.german_grenadier.display_name.to_uppercase();
        let text = render(&db, Some(&name), false).unwrap();
        assert!(text.contains(&db.german_grenadier.display_name), "{text}");
        assert!(!text.contains("conscript"), "{text}");
        assert!(render(&db, Some("no such unit"), true).is_err());
        assert!(render(&db, Some("  "), false).is_err());
    }

    #[test]
    fn a_filtered_listing_keeps_only_the_commanders_that_call_the_unit_in() {
        let text = render(&offline(), Some("m26_pershing"), true).unwrap();
        let commanders = text.split_once("### Commanders").expect("commander table").1;
        assert!(commanders.contains("Pershing"), "{commanders}");
        assert!(!commanders.contains("Paratroopers"), "{commanders}");
    }

    #[test]
    fn cells_and_numbers_stay_clean() {
        assert_eq!(cell("a|b\nc"), "a\\|b c");
        assert_eq!([1.0, 0.5, 0.126, 260.0, -0.001].map(num), ["1", "0.5", "0.13", "260", "0"]);
        assert_eq!(bands(1.0, 1.0, 1.0), "1");
        assert_eq!(bands(3.0, 2.0, 1.5), "3 / 2 / 1.5");
        assert_eq!(role(SquadRole::LineInfantry), "Line Infantry");
    }
}
