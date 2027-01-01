//! The requirement trees of abilities and upgrades: read as the files say, and what they lock
//! in a match.

use std::collections::{BTreeMap, BTreeSet};

use poz2_rgd::{RgdFile, RgdTable, RgdValue};

use crate::abilities::squad_kit_tests::{buy, duel, grant, kit_squad, live_vfs, steps};
use crate::base::forward_assembly::ForwardAssemblyUpgrade;
use crate::requirements::Requirement;
use crate::*;

fn ability_lock(w: &SimWorld, id: SquadId, stem: &str) -> Option<AbilityLockReason> {
    let sq = &w.squads[&id];
    let a = w.squad_kit(sq).and_then(|k| k.ability(stem)).unwrap_or_else(|| panic!("{stem}"));
    w.ability_lock(sq, a)
}

fn upgrade_lock(w: &SimWorld, id: SquadId, stem: &str) -> Option<UpgradeLockReason> {
    let sq = &w.squads[&id];
    let kit = w.squad_kit(sq).unwrap();
    w.upgrade_lock(sq, kit, kit.upgrade(stem).unwrap_or_else(|| panic!("{stem}")))
}

/// Hold Fire comes with the ambush package: any one way of its list is enough, and a squad
/// without the package has none of them.
#[test]
fn the_ambush_package_brings_hold_fire() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let gren = kit_squad(&mut w, 0, SquadRole::LineInfantry, "grenadier_squad_mp", 0.0, 0.0);
    assert!(ability_lock(&w, gren, "ambush_camo_hold_fire_mp").is_some(), "no package yet");
    grant(&mut w, 0, "ambush_camouflage");
    assert_eq!(upgrade_lock(&w, gren, "ambush_camou_package"), Some(UpgradeLockReason::Commander), "no command point");
    w.players[0].command_points = 1;
    buy(&mut w, 0, gren, "ambush_camou_package");
    steps(&mut w, 30.0);
    assert_eq!(ability_lock(&w, gren, "ambush_camo_hold_fire_mp"), None);
    // `hull_down` shuts the package's way, and no other is open.
    grant(&mut w, 0, "hull_down");
    assert_eq!(ability_lock(&w, gren, "ambush_camo_hold_fire_mp"), Some(AbilityLockReason::Tech));
}

/// The Panzergrenadiers' smoke grenade: one of two ways, and two command points either way.
#[test]
fn the_support_package_brings_panzergrenadier_smoke() {
    const SMOKE: &str = "model_24_smoke_grenade_panzergrenadiers_mp";
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let pg = kit_squad(&mut w, 0, SquadRole::LineInfantry, "panzer_grenadier_squad_mp", 0.0, 0.0);
    w.players[0].command_points = 2;
    assert!(ability_lock(&w, pg, SMOKE).is_some());
    grant(&mut w, 0, "infantry_veteran_squad");
    buy(&mut w, 0, pg, "panzer_grenadier_support_package_mp");
    steps(&mut w, 60.0);
    assert_eq!(ability_lock(&w, pg, SMOKE), None, "the package alone is enough");
    w.players[0].command_points = 1;
    assert_eq!(ability_lock(&w, pg, SMOKE), Some(AbilityLockReason::Commander));
}

/// Everything in a list is asked for, not one of it: the FG 42s want a headquarters truck set
/// up and a free weapon slot.
#[test]
fn a_list_asks_for_all_of_it() {
    const FG42: &str = "fallschirmjager_gewhr_42";
    let mut w = duel(Faction::Okw, Faction::Soviet);
    let fj = kit_squad(&mut w, 0, SquadRole::LineInfantry, "fallschirmjager_squad_mp", 0.0, 0.0);
    w.squads.get_mut(&fj).unwrap().weapon_slots_used = 0;
    assert_eq!(upgrade_lock(&w, fj, FG42), Some(UpgradeLockReason::Tech), "no truck");
    grant(&mut w, 0, "building_2");
    assert_eq!(upgrade_lock(&w, fj, FG42), None);
    w.squads.get_mut(&fj).unwrap().weapon_slots_used = 99;
    assert_eq!(upgrade_lock(&w, fj, FG42), Some(UpgradeLockReason::Slots));
}

/// The minesweeper asks for a free slot or for one of two things, one of which every army has:
/// a squad with both hands full may still buy it.
#[test]
fn a_minesweeper_needs_no_weapon_slot() {
    let mut w = duel(Faction::UsForces, Faction::Okw);
    let re = kit_squad(&mut w, 0, SquadRole::Pioneer, "rear_echelon_squad_mp", 0.0, 0.0);
    w.squads.get_mut(&re).unwrap().weapon_slots_used = 99;
    assert_eq!(upgrade_lock(&w, re, "re_minesweeper_upgrade_mp"), None);
    buy(&mut w, 0, re, "re_minesweeper_upgrade_mp");
    steps(&mut w, 40.0);
    assert!(w.squads[&re].has_minesweeper);
    assert!(upgrade_lock(&w, re, "re_minesweeper_upgrade_mp").is_some(), "once");
}

// ---- Against the files ---------------------------------------------------------------------

fn text(t: &RgdTable, key: &str) -> String {
    let path = t.get(key).and_then(RgdValue::as_str).unwrap_or("").to_ascii_lowercase();
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    name.trim_end_matches(".rgd").trim_end_matches(".lua").to_string()
}

fn kind(t: &RgdTable) -> String {
    let r = t.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
    if r.starts_with("requirements") { text(t, "$REF") } else { String::new() }
}

/// The requirements right under `t`.
fn under(t: &RgdTable) -> Vec<&RgdTable> {
    let mut out = Vec::new();
    for sub in t.entries.iter().filter_map(|e| e.value.as_table()) {
        if kind(sub).is_empty() { out.extend(under(sub)) } else { out.push(sub) }
    }
    out
}

/// What a file's tree says when exactly the `facts` hold: `None` for what the sim does not read.
fn says(t: &RgdTable, negated: bool, granted: &[String], facts: &mut dyn FnMut(Requirement) -> bool) -> Option<bool> {
    let number = |k: &str| t.get(k).and_then(RgdValue::as_f32).unwrap_or(0.0);
    let present = || t.get("is_present").and_then(RgdValue::as_bool).unwrap_or(true);
    match kind(t).as_str() {
        "required_all_in_list" => every(under(t), negated, granted, facts),
        "required_any_in_list" => {
            let all: Vec<_> = under(t).into_iter().map(|c| says(c, negated, granted, facts)).collect();
            if all.contains(&Some(true)) { Some(true) } else if all.contains(&None) { None } else { Some(false) }
        }
        // None of them may hold.
        "required_not" => {
            let all: Vec<_> = under(t).into_iter().map(|c| says(c, !negated, granted, facts)).collect();
            if all.contains(&Some(true)) { Some(false) } else if all.contains(&None) { None } else { Some(true) }
        }
        "required_player_upgrade" => Some(facts(Requirement::Player(text(t, "upgrade_name"))) == present()),
        "required_squad_upgrade" | "required_entity_upgrade" => {
            Some(facts(Requirement::Squad(text(t, "upgrade_name"))) == present())
        }
        "required_slot_item" => {
            let item = text(t, "slot_item");
            let none = number("max_owned") < 1.0;
            if !none && number("min_owned") < 1.0 {
                return None;
            }
            // An item the upgrade hands out itself is not asked for first.
            if none == negated && granted.contains(&item) {
                return Some(!negated);
            }
            Some(facts(Requirement::Item(item)) != none)
        }
        "required_slot_item_size" if !negated => {
            Some(facts(Requirement::FreeSlots(number("required_free_slot_size") as u8)))
        }
        "required_structure" | "required_entity" if !negated => {
            let name = text(t, if kind(t) == "required_entity" { "entity_blueprint_name" } else { "structure_name" });
            (!name.is_empty()).then(|| facts(Requirement::Structure(name)))
        }
        "required_resource" if !negated => {
            let points = t.get_path(&["resource", "command"]).and_then(RgdValue::as_f32).unwrap_or(0.0);
            (points > 0.0).then(|| facts(Requirement::CommandPoints(points as u8)))
        }
        _ => None,
    }
}

fn every(
    list: Vec<&RgdTable>,
    negated: bool,
    granted: &[String],
    facts: &mut dyn FnMut(Requirement) -> bool,
) -> Option<bool> {
    let all: Vec<_> = list.into_iter().map(|c| says(c, negated, granted, facts)).collect();
    if all.contains(&Some(false)) { Some(false) } else if all.contains(&None) { None } else { Some(true) }
}

fn holds(r: &Requirement, facts: &mut dyn FnMut(Requirement) -> bool) -> bool {
    match r {
        Requirement::All(list) => list.iter().all(|r| holds(r, facts)),
        Requirement::Any(list) => list.iter().any(|r| holds(r, facts)),
        Requirement::Not(r) => !holds(r, facts),
        leaf => facts(leaf.clone()),
    }
}

/// Every ability and upgrade of every card answers as its file does, for every combination of
/// what the file asks about (a fixed sample of them for the longest lists).
#[test]
fn live_every_requirement_tree_answers_as_its_file() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mut files: BTreeMap<(&str, String), Vec<String>> = BTreeMap::new();
    for e in vfs.iter() {
        for dir in ["abilities", "upgrade"] {
            if e.vfs_path.starts_with(&format!("attrib/{dir}/")) && e.vfs_path.ends_with(".rgd") {
                let stem = e.vfs_path.rsplit('/').next().unwrap().trim_end_matches(".rgd").to_string();
                files.entry((dir, stem)).or_default().push(e.vfs_path.clone());
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut trees = 0;
    for kit in db.squad_kits.values() {
        let abilities = kit.abilities.iter().map(|a| ("abilities", "ability_bag", &a.stem, &a.requires, &[][..]));
        let upgrades =
            kit.upgrades.iter().map(|u| ("upgrade", "upgrade_bag", &u.stem, &u.requires, &u.grants_slot_items[..]));
        for (dir, bag, stem, read, granted) in abilities.chain(upgrades) {
            // Two files of one name are told apart by the army: the loader's business.
            let Some([path]) = files.get(&(dir, stem.clone())).map(Vec::as_slice) else { continue };
            if !seen.insert(path.clone()) || stem == "firefly_tulip_rocket_mp" {
                continue;
            }
            let root = RgdFile::parse(&vfs.read(path).unwrap()).unwrap().root;
            let list = root
                .get_path(&[bag, "requirements"])
                .and_then(RgdValue::as_table)
                .map(under)
                .unwrap_or_default();
            // What is asked about, found by asking once.
            let mut facts: Vec<Requirement> = Vec::new();
            every(list.clone(), false, granted, &mut |f| {
                if !facts.contains(&f) {
                    facts.push(f);
                }
                true
            });
            let n = facts.len();
            let all = 1u64 << n.min(12);
            for case in 0..all {
                let bits = if n <= 12 { case } else { case.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 7 };
                let mut known = |f: Requirement| {
                    let i = facts.iter().position(|x| *x == f).unwrap_or_else(|| panic!("{stem}: {f:?} is not asked"));
                    bits >> i & 1 == 1
                };
                let want = every(list.clone(), false, granted, &mut known) != Some(false);
                assert_eq!(holds(read, &mut known), want, "{stem} {bits:b} of {facts:?}: {read:?}");
            }
            trees += usize::from(n > 0);
        }
    }
    assert!(trees > 200, "{trees} trees");
}

#[test]
fn live_the_forward_assembly_upgrades_ask_for_what_their_files_say() {
    let Some(vfs) = live_vfs() else { return };
    for u in [ForwardAssemblyUpgrade::RetreatPoint, ForwardAssemblyUpgrade::MedicStation] {
        let name = format!("/{}.rgd", u.retail_stem());
        let path = vfs.iter().map(|e| e.vfs_path.clone()).find(|p| p.ends_with(&name)).expect("the file");
        let root = RgdFile::parse(&vfs.read(&path).unwrap()).unwrap().root;
        let bag = |p: &[&str]| root.get_path(p).and_then(RgdValue::as_f32).unwrap_or(0.0);
        let cost = |k: &str| bag(&["upgrade_bag", "time_cost", "cost", k]);
        let secs = bag(&["upgrade_bag", "time_cost", "time_seconds"]);
        assert_eq!(u.terms(), (cost("manpower"), cost("munition"), secs), "{u:?}");
        let mut asked = Vec::new();
        let list = root.get_path(&["upgrade_bag", "requirements"]).and_then(RgdValue::as_table).map(under);
        every(list.unwrap_or_default(), false, &[], &mut |f| {
            asked.push(f);
            true
        });
        // Its exclusive partners are [`ForwardAssemblyStatus`]'s.
        asked.retain(|f| matches!(f, Requirement::Structure(_) | Requirement::Player(_) | Requirement::CommandPoints(_)));
        let mut mine = Vec::new();
        holds(&u.requires(), &mut |f| {
            mine.push(f);
            true
        });
        assert_eq!(mine, asked, "{u:?}");
    }
}

/// `smoke_assault` `duration_time` 60: the Smoke Raid Operation adds its upgrade for a minute,
/// and with it the Tommies' Hold Fire.
#[test]
fn a_smoke_raid_lets_the_tommies_hold_fire_while_it_runs() {
    const HOLD: &str = "ambush_camo_hold_fire_mp";
    let raid = DoctrineAbility::by_key("smoke_assault").unwrap();
    let (commander, slot) = crate::commanders::commander_cards_tests::carrier_of(raid).unwrap();
    let mut w = duel(Faction::British, Faction::Okw);
    let tommies = kit_squad(&mut w, 0, SquadRole::LineInfantry, "tommy_squad_mp", 0.0, 0.0);
    let p = &mut w.players[0];
    p.active_retail_commander = Some(commander.server_id);
    (p.command_points, p.resources.munitions) = (20, 500.0);
    let shown = |w: &SimWorld| {
        let sq = &w.squads[&tommies];
        w.ability_displayed(sq, w.squad_kit(sq).unwrap().ability(HOLD).unwrap())
    };
    assert!(!shown(&w), "command points alone start no raid");
    w.apply_commands(0, &[SimCommand::UseRetailCommanderAbility { slot, x: 20.0, z: 0.0 }]);
    assert!(shown(&w));
    assert_eq!(ability_lock(&w, tommies, HOLD), None);
    w.apply_commands(0, &[SimCommand::ToggleHoldFire { squad_id: tommies }]);
    let mut smoke = false;
    for _ in 0..58 {
        steps(&mut w, 1.0);
        smoke |= !w.smoke_clouds.is_empty();
    }
    assert!(smoke, "and its smoke falls");
    assert!(shown(&w) && w.squads[&tommies].hold_fire);
    steps(&mut w, 3.0);
    assert!(!shown(&w) && !w.squads[&tommies].hold_fire, "over, and nobody is left holding fire");
}
