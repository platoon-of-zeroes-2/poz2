//! BUG-680: which weapons a dying soldier leaves on the ground.
use super::abilities::execution_audit_tests::{army_of, range_world, spawn};
use super::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::slot_item_drops::{RETAIL_DROP_RATES, retail_drop_rate};
use poz2_rgd::{RgdFile, RgdValue};
use std::collections::BTreeMap;

/// Every multiplayer `slot_item` of the archive against the table: its weapon falls at one
/// of the rates its items have, or never.
#[test]
fn live_slot_items_fall_at_their_retail_rate() {
    let Some(l) = live() else { return };
    let mut rates: BTreeMap<String, Vec<f32>> = BTreeMap::new();
    let mut items = 0;
    for e in l.vfs.iter() {
        let path = e.vfs_path.as_str();
        // Items with no `_mp` belong to the campaign, but for the two the armies share.
        if !path.starts_with("attrib/slot_item/") || path.contains("/pm/") {
            continue;
        }
        let stem = path.rsplit('/').next().unwrap_or("");
        if !stem.ends_with("_mp.rgd")
            && !matches!(
                stem,
                "tommy_flamethrower.rgd" | "assault_engineer_flamethrower.rgd"
            )
        {
            continue;
        }
        let file = RgdFile::parse(&l.vfs.read(path).unwrap()).unwrap();
        let bag = |keys: &[&str]| file.root.get_path(keys);
        let Some(weapon) = bag(&["slot_item_bag", "weapon", "weapon"])
            .and_then(RgdValue::as_str)
            .filter(|w| !w.is_empty())
        else {
            continue;
        };
        let rate = bag(&["slot_item_bag", "drop_rate"])
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0);
        items += 1;
        let weapon = weapon.rsplit(['/', '\\']).next().unwrap_or(weapon);
        rates.entry(weapon.to_string()).or_default().push(rate);
    }
    assert!(items > 150, "{items} slot items");
    let mut wrong = Vec::new();
    for (weapon, rates) in &rates {
        let ours = retail_drop_rate(weapon);
        if !rates.iter().any(|r| (r - ours).abs() < 0.005) {
            wrong.push(format!("{weapon}: {ours}, retail {rates:?}"));
        }
        if ours == 0.0 && rates.iter().any(|r| *r > 0.0) {
            wrong.push(format!("{weapon} never falls, retail {rates:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for (stem, _) in RETAIL_DROP_RATES {
        assert!(l.weapons.contains_key(*stem), "{stem} is no weapon file");
    }
}

#[test]
fn squad_weapons_that_belong_to_the_soldier_never_fall() {
    for stem in RETAIL_DROP_RATES.iter().map(|(s, _)| *s) {
        for kept in [
            "stg44", "stg_44", "thompson", "ppsh", "g43", "fg42", "svt", "mine", "medkit",
        ] {
            assert!(!stem.contains(kept), "{stem}");
        }
    }
}

/// What a squad is given before it dies.
#[derive(Debug, Clone, Copy)]
enum Handed {
    Package(SquadUpgrade),
    Weapon(&'static str),
}

/// Kill the soldiers of a squad one by one, `n` times over: how many weapons lay on the
/// ground, and how many the squads carried.
fn left_behind(l: &Live, stem: &str, weapon: Option<Handed>, n: u64) -> (usize, usize) {
    let (mut fell, mut carried) = (0, 0);
    for seed in 0..n {
        let mut w = range_world(&l.db, army_of(&l.db, stem), seed);
        // The rolls go by tick and squad, not by seed.
        w.tick += seed * 37;
        let id = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        let sq = w.squads.get_mut(&id).unwrap();
        match weapon {
            Some(Handed::Package(up)) => {
                crate::equip_slot_weapon(sq, up);
            }
            Some(Handed::Weapon(gun)) => {
                crate::slot_item_drops::equip_dropped_stem(sq, gun);
                assert!(!sq.slot_weapons.is_empty(), "{gun}");
            }
            None => {}
        }
        carried += sq
            .slot_weapons
            .iter()
            .map(|s| s.carriers as usize)
            .sum::<usize>();
        w.step();
        for _ in 0..12 {
            let Some(sq) = w.squads.get_mut(&id) else {
                break;
            };
            sq.model_hps.pop();
            sq.models = sq.model_hps.len() as u32;
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
            if sq.models == 0 {
                w.cleanup_dead_squads(vec![id]);
            }
            w.step();
        }
        fell += w.dropped_slot_items.len();
    }
    (fell, carried)
}

/// JD saw StG 44s lying about. A squad whose automatic rifles are its own leaves none.
#[test]
fn assault_rifles_and_submachine_guns_die_with_their_squad() {
    let Some(l) = live() else { return };
    for stem in [
        "panzer_grenadier_squad_mp",
        "obersoldaten_squad_mp",
        "volksgrenadier_squad_mp",
        "shock_troops_mp",
        "conscript_squad_mp",
        "assault_engineer_squad_mp",
        "penal_battalion_mp",
    ] {
        if l.db.squad_kits.contains_key(stem) && l.try_blueprint(stem).is_some() {
            assert_eq!(left_behind(&l, stem, None, 12).0, 0, "{stem}");
        }
    }
    for (stem, up) in [
        (
            "volksgrenadier_squad_mp",
            Handed::Package(SquadUpgrade::Stg44),
        ),
        (
            "conscript_squad_mp",
            Handed::Weapon("conscript_ppsh-41_sub_machine_gun_mp"),
        ),
        ("grenadier_squad_mp", Handed::Weapon("jaeger_g43_rifle_mp")),
    ] {
        assert_eq!(left_behind(&l, stem, Some(up), 12).0, 0, "{stem} {up:?}");
    }
}

#[test]
fn a_bar_or_a_panzerschreck_falls_now_and_then() {
    let Some(l) = live() else { return };
    for (stem, up) in [
        ("riflemen_squad_mp", SquadUpgrade::Bar),
        ("panzer_grenadier_squad_mp", SquadUpgrade::Panzerschreck),
        ("tommy_squad_mp", SquadUpgrade::Bren),
        ("grenadier_squad_mp", SquadUpgrade::Mg42Lmg),
    ] {
        let (fell, carried) = left_behind(&l, stem, Some(Handed::Package(up)), 40);
        let share = fell as f32 / carried as f32;
        assert!(
            (0.1..0.8).contains(&share),
            "{stem} {up:?}: {fell} of {carried}"
        );
    }
}
