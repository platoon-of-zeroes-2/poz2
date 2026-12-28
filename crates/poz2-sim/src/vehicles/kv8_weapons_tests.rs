//! The KV-8 in live play: it fields its flamethrower, burns whole squads and the ground under
//! them whatever they hide behind, swaps to a 45 mm gun and back, and has no Hull Down.
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::vehicles::kv8_weapons::*;
use crate::*;

const FLAME: &str = "kv8_ato-41_flamethrower_mp";
const GUN: &str = "kv-8_45mm_mp";

struct Shots {
    flame: u32,
    gun: u32,
}

/// A KV-8 with Grenadiers (who hold their fire) 20 m ahead on ground of cover `cell`.
fn range(l: &Live, foe: &str, cell: u8) -> (SimWorld, SquadId, SquadId) {
    let mut w = range_world(&l.db, Faction::Soviet, 8);
    std::sync::Arc::make_mut(&mut w.map).cover.cells.fill(cell);
    let kv8 = spawn(&mut w, l, 0, "kv-8_mp", 0.0, 0.0, 0.0).unwrap();
    let foe = spawn(&mut w, l, 1, foe, 0.0, 20.0, 0.0).unwrap();
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    // The bow and coaxial guns stay out of it.
    w.squads.get_mut(&kv8).unwrap().coax_mg_cd = 1.0e6;
    (w, kv8, foe)
}

fn fire(w: &mut SimWorld, secs: f32) -> Shots {
    let mut n = Shots { flame: 0, gun: 0 };
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        for s in &w.last_shots {
            match s.weapon_stem.as_str() {
                FLAME => {
                    assert!(!s.is_cannon, "flame is no shell");
                    n.flame += 1;
                }
                GUN => {
                    assert!(s.is_cannon);
                    n.gun += 1;
                }
                _ => {}
            }
        }
    }
    n
}

fn hp(w: &SimWorld, id: SquadId) -> f32 {
    w.squads.get(&id).map_or(0.0, Squad::total_hp)
}

#[test]
fn a_kv8_fields_its_flamethrower_and_burns_the_whole_squad() {
    let Some(l) = live() else { return };
    let bp = l.db.retail_unit_blueprint("kv-8_mp").unwrap();
    assert!(!bp.weapon.is_cannon, "the unit card shows a flamethrower");
    let (mut w, _, foe) = range(&l, "grenadier_squad_mp", 0);
    let full = w.squads[&foe].model_hps.clone();
    // One burst: 5 rounds, a second apart, on everyone near.
    let shots = fire(&mut w, 5.5);
    assert!(shots.flame >= 4, "a jet, not one puff: {}", shots.flame);
    assert_eq!(shots.gun, 0);
    let sq = &w.squads[&foe];
    assert!(
        sq.model_hps.len() < full.len() || sq.model_hps.iter().zip(&full).all(|(a, b)| a < b),
        "every man burns: {:?}",
        sq.model_hps
    );
    assert!(!w.fire_zones.is_empty(), "the ground burns on");
    fire(&mut w, 12.0);
    assert!(hp(&w, foe) <= 0.0, "Grenadiers do not outlast it");
}

#[test]
fn no_cover_helps_against_a_kv8() {
    let Some(l) = live() else { return };
    let lost = |cell| {
        let (mut w, _, foe) = range(&l, "grenadier_squad_mp", cell);
        let before = hp(&w, foe);
        fire(&mut w, 6.0);
        before - hp(&w, foe)
    };
    let (open, green) = (lost(0), lost(2));
    assert!(open > 100.0, "{open}");
    assert!(green > open * 0.9, "open {open}, heavy cover {green}");
}

#[test]
fn a_kv8_garrison_burst_burns_every_man_inside() {
    let Some(l) = live() else { return };
    let (mut w, _, foe) = range(&l, "grenadier_squad_mp", 0);
    w.world_buildings.push(WorldBuilding {
        id: 9100,
        entity_id: 9100,
        x: 0.0,
        z: 20.0,
        radius: 7.0,
        hp: 5000.0,
        max_hp: 5000.0,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 5.0,
        half_d: 4.0,
        ..Default::default()
    });
    assert!(w.enter_garrison(foe, 9100));
    let full = w.squads[&foe].model_hps.clone();
    fire(&mut w, 4.0);
    let sq = &w.squads[&foe];
    assert!(sq.model_hps.iter().zip(&full).all(|(a, b)| a < b));
}

#[test]
fn a_kv8_swaps_to_the_45mm_and_back() {
    let Some(l) = live() else { return };
    let (mut w, kv8, foe) = range(&l, "panzer_iv_squad_mp", 0);
    let toggle = |w: &mut SimWorld| {
        w.activate_squad_ability(0, kv8, KV8_TOGGLE_STEM, (0.0, 0.0), None, None)
    };
    let full = hp(&w, foe);
    assert!(fire(&mut w, 2.0).flame > 0);
    assert_eq!(hp(&w, foe), full, "flame does nothing to a Panzer IV");

    assert!(toggle(&mut w));
    let gun = &w.squads[&kv8].weapon;
    // Its own 45 mm (80 damage, 140 / 80 / 60), not the KV-1's 76 mm.
    assert_eq!(gun.damage, 80.0);
    assert_eq!((gun.pen_near, gun.pen_far), (140.0, 60.0));
    let kv1 =
        l.db.retail_unit_blueprint("kv-1_mp")
            .map(|b| b.weapon.damage);
    assert!(kv1.is_none_or(|d| d > gun.damage));
    let shots = fire(&mut w, 25.0);
    assert_eq!(shots.flame, 0, "the jet stops with the switch");
    assert!(shots.gun >= 3, "{}", shots.gun);
    assert!(hp(&w, foe) < full);

    assert!(toggle(&mut w));
    let shots = fire(&mut w, 12.0);
    assert!(shots.flame > 0 && shots.gun == 0);
}

#[test]
fn a_kv8_has_no_hull_down_and_no_release() {
    let offline = crate::squad_kits::offline_squad_kits();
    let kits = live().map(|l| l.db.squad_kits.clone());
    for kit in [
        offline.get("kv-8_mp"),
        kits.as_deref().and_then(|k| k.get("kv-8_mp")),
    ]
    .into_iter()
    .flatten()
    {
        assert!(kit.abilities.iter().any(|a| a.stem == KV8_TOGGLE_STEM));
        for a in &kit.abilities {
            assert!(!a.stem.contains("hulldown"), "{}", a.stem);
        }
    }
    // Another tank's running stance does not bring up the release either.
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 8);
    let id = spawn(&mut w, &l, 0, "kv-2_mp", 0.0, 0.0, 0.0).unwrap();
    let released = |w: &SimWorld| {
        let sq = &w.squads[&id];
        w.squad_kit(sq)
            .unwrap()
            .abilities
            .iter()
            .any(|a| a.stem == "german_hulldown_disable" && w.ability_displayed(sq, a))
    };
    assert!(w.activate_squad_ability(0, id, "sov_vehicle_hold_fire_mp", (0.0, 0.0), None, None));
    assert!(!released(&w), "holding fire is not being dug in");
}
