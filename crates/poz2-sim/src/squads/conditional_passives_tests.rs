use std::collections::BTreeSet;

use poz2_rgd::{RgdTable, RgdValue};

use super::conditional_passives::*;
use crate::combat::situational_modifiers as m86;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::movement::infantry_gait_tests::{set_down, world};
use crate::squads::infantry_sections as sections;
use crate::stats::VetRankModifiers;
use crate::*;

/// Every squad a table of the simulation names, and one that none does.
fn squads() -> BTreeSet<&'static str> {
    let lists = [
        m86::OSTRUPPEN,
        m86::SAPPERS_STANDING,
        m86::SAPPERS_IN_COVER,
        m86::EXPOSED_GUN_CREWS,
        m86::HMG_HASTE,
        &sections::SECTION_OPEN_PENALTY,
        &sections::SECTION_COVER_ARMOUR,
        &[m86::PANZERGRENADIERS, PENAL_BATTALION, "grenadier_squad_mp"],
    ];
    let named = m86::TOUGH.iter().map(|t| t.0).chain(m86::SIGHT.iter().map(|t| t.0)).chain(m86::REGEN.iter().map(|t| t.0));
    lists.concat().into_iter().chain(named).collect()
}

/// The encyclopedia's sheet and a squad on the field, in every state a sheet can be set to.
#[test]
fn a_sheet_and_a_match_agree_on_every_passive() {
    let mut fielded = 0;
    for stem in squads() {
        let mut w = world(Faction::British, Faction::Wehrmacht);
        w.points.clear();
        let Some(bp) = w.stats.retail_unit_blueprint(stem).cloned() else { continue };
        let id = w.spawn_blueprint(0, bp).expect(stem);
        w.squads.get_mut(&id).unwrap().retail_squad = stem.into();
        // The demolition squad comes with other guns in the offline table.
        let guns = [w.squads[&id].weapon.weapon_stem.clone(), m86::SAPPER_STEN.into(), m86::OSTRUPPEN_KAR98K.into()];
        fielded += 1;
        for gun in guns {
            for (vet, in_cover) in [(0, false), (0, true), (1, false), (1, true), (5, false), (5, true)] {
                set_down(&mut w, id, (0.0, 0.0), 0.0);
                let sq = w.squads.get_mut(&id).unwrap();
                (sq.vet_level, sq.weapon.weapon_stem) = (vet, gun.clone());
                sq.cover = if in_cover { CoverLevel::Light } else { CoverLevel::Open };
                sq.m86.still_secs = m86::SIGHT_HALT_SECS;
                let standing = Standing { vet, members: sq.models as u8, in_cover, halted: true };
                w.step_m86();
                let sq = &w.squads[&id];
                let mut played = VetRankModifiers::default();
                sq.m86.fold_into(&mut played);
                let (cooldown, reload) = w.section_fire_mults(sq);
                played.cooldown_mult *= cooldown;
                played.reload_mult *= reload;
                played.received_accuracy_mult *= w.section_received_accuracy(sq);

                let list = passives_of(stem, &gun, |_| false);
                let said = sum_of(&list, &standing);
                for (what, a, b) in [
                    ("accuracy", said.accuracy_mult, played.accuracy_mult),
                    ("cooldown", said.cooldown_mult, played.cooldown_mult),
                    ("reload", said.reload_mult, played.reload_mult),
                    ("received accuracy", said.received_accuracy_mult, played.received_accuracy_mult),
                    ("received damage", said.received_damage_mult, played.received_damage_mult),
                    ("sight", said.sight_add, sq.m86.sight_add),
                ] {
                    assert!((a - b).abs() < 1e-5, "{stem} with {gun}, vet {vet}, cover {in_cover}: {what} {a}, a match {b}");
                }
            }
        }
    }
    assert!(fielded >= 25, "{fielded} squads");
}

#[test]
fn the_last_man_grows_with_every_soldier_lost() {
    let list = passives_of(PENAL_BATTALION, "", |_| false);
    let at = |vet, members| sum_of(&list, &Standing { vet, members, in_cover: false, halted: true });
    let nothing = |m: VetRankModifiers| (m.accuracy_mult, m.cooldown_mult, m.received_accuracy_mult) == (1.0, 1.0, 1.0);
    assert!(nothing(at(0, 1)), "not before veterancy 1");
    assert!(nothing(at(1, 6)), "not with everybody standing");
    for lost in 1..=5u8 {
        let (m, n) = (at(1, 6 - lost), i32::from(lost));
        assert!((m.accuracy_mult - LAST_MAN_STEP.0.powi(n)).abs() < 1e-5);
        assert!((m.cooldown_mult - LAST_MAN_STEP.1.powi(n)).abs() < 1e-5);
        assert!((m.received_accuracy_mult - LAST_MAN_STEP.2.powi(n)).abs() < 1e-5);
        assert_eq!(m.reload_mult, 1.0, "the game quickens the cooldown, not the reload");
    }
}

/// In a match every soldier a veteran Penal Battalion loses makes the rest shoot better and
/// faster and harder to hit, at once; a green one gets nothing.
#[test]
fn a_match_plays_the_last_man() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let bp = w.stats.retail_unit_blueprint(PENAL_BATTALION).cloned().expect("penals");
    let id = w.spawn_blueprint(0, bp).unwrap();
    let full = w.squads[&id].models;
    assert_eq!(full, 6);
    for vet in [0u8, 1] {
        for left in (1..=full).rev() {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.vet_level = vet;
            sq.models = left;
            let hp = sq.hp_per_model;
            sq.model_hps = vec![hp; left as usize];
            w.step_m86();
            let steps = if vet >= LAST_MAN_VET { (full - left) as i32 } else { 0 };
            let m = w.squads[&id].m86;
            for (what, got, step) in [
                ("accuracy", m.accuracy, LAST_MAN_STEP.0),
                ("cooldown", m.cooldown, LAST_MAN_STEP.1),
                ("received accuracy", m.received_accuracy, LAST_MAN_STEP.2),
            ] {
                assert!((got - step.powi(steps)).abs() < 1e-5, "vet {vet}, {left} left: {what} {got}");
            }
            assert_eq!(m.reload, 1.0);
        }
    }
}

#[test]
fn the_assault_package_ends_the_sections_cover_rule() {
    let rule = |has: bool| passives_of("tommy_squad_mp", "", |stem| has && stem == sections::SECTION_ASSAULT_PACKAGE);
    assert_eq!(rule(false).len(), 2);
    assert!(rule(true).is_empty());
}

/// One step of an ability: the most members it asks for, and its modifiers.
type Step = (Option<f32>, Vec<(String, f32)>);

/// The steps of `t`, each a `requirement_action` inside the one before it.
fn steps(t: &RgdTable, asked: Option<f32>, out: &mut Vec<Step>) {
    let asked = t.get_path(&["requirement_table"]).and_then(RgdValue::as_table).map_or(asked, most_members);
    let mut mods = Vec::new();
    for e in &t.entries {
        let (RgdValue::Table(c) | RgdValue::List(c)) = &e.value else { continue };
        let name = c.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
        if let Some(name) = name.strip_prefix("modifiers\\") {
            let value = c.get("value").and_then(RgdValue::as_f32).unwrap_or(0.0);
            mods.push((name.trim_end_matches(".lua").to_string(), value));
        } else {
            steps(c, asked, out);
        }
    }
    if !mods.is_empty() {
        mods.sort_by(|a, b| a.0.cmp(&b.0));
        out.push((asked, mods));
    }
}

/// `number_of_members` of the requirement `t`, wherever it hangs.
fn most_members(t: &RgdTable) -> Option<f32> {
    let own = t.get("number_of_members").and_then(RgdValue::as_f32);
    own.or_else(|| {
        t.entries.iter().find_map(|e| match &e.value {
            RgdValue::Table(c) | RgdValue::List(c) => most_members(c),
            _ => None,
        })
    })
}

#[test]
fn live_the_last_man_is_the_games() {
    let Some(l) = live() else { return };
    let path = l.vfs.iter().map(|e| e.vfs_path.clone()).find(|p| p.ends_with("/to_the_last_man_mp.rgd")).expect("the ability");
    let ability = l.rgd(&path);
    let vet = ability.root.get_path(&["ability_bag", "requirements", "required_squad_veterancy", "veterancy_rank"]);
    assert_eq!(vet.and_then(RgdValue::as_f32), Some(f32::from(LAST_MAN_VET)));
    let start = ability.root.get_path(&["ability_bag", "action_list", "start_self_actions"]).and_then(RgdValue::as_table).unwrap();
    let mut found = Vec::new();
    steps(start, None, &mut found);
    found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let want: Vec<f32> = LAST_MAN_MEMBERS.map(f32::from).to_vec();
    assert_eq!(found.iter().filter_map(|s| s.0).collect::<Vec<_>>(), want);
    for (_, mods) in &found {
        let names: Vec<&str> = mods.iter().map(|m| m.0.as_str()).collect();
        assert_eq!(names, ["accuracy_weapon_modifier", "cooldown_weapon_modifier", "received_accuracy_modifier"]);
        for (got, want) in mods.iter().zip([LAST_MAN_STEP.0, LAST_MAN_STEP.1, LAST_MAN_STEP.2]) {
            assert!((got.1 - want).abs() < 1e-5, "{got:?}, here {want}");
        }
    }
    // It hangs on the one squad.
    let holders: Vec<&String> = l
        .sbps
        .iter()
        .filter(|(stem, path)| {
            let holds = |t: &RgdTable| says(t, "to_the_last_man_mp");
            stem.ends_with("_mp") && path.contains("/races/") && holds(&l.rgd(path).root)
        })
        .map(|(stem, _)| stem)
        .collect();
    assert_eq!(holders, [PENAL_BATTALION]);
}

/// Whether a string anywhere in `t` ends with `word`.
fn says(t: &RgdTable, word: &str) -> bool {
    t.entries.iter().any(|e| match &e.value {
        RgdValue::String(s) | RgdValue::WString(s) => s.trim_end_matches(".lua").ends_with(word),
        RgdValue::Table(c) | RgdValue::List(c) => says(c, word),
        _ => false,
    })
}
