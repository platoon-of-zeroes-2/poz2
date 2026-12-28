//! Units playtests called wrong, held against `AttribArchive.sga`: the Churchill and its
//! crew's grenade, snipers, and Infantry Sections.
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::*;

const NADE: &str = "churchill_crew_grenade_targeted";

/// Health (`entity_health`), front and rear armor and target size of the three Churchills.
#[test]
fn churchills_have_retail_hulls() {
    let Some(l) = live() else { return };
    for (stem, hp, front, rear) in [
        ("churchill_default_squad_mp", 1400.0, 240.0, 150.0),
        ("churchill_avre_squad_mp", 1080.0, 270.0, 180.0),
        ("churchill_crocodile_mp", 1080.0, 290.0, 180.0),
    ] {
        let b = l.try_blueprint(stem).expect(stem);
        assert_eq!(b.hp_per_model, hp, "{stem}");
        assert_eq!((b.armor_front, b.armor_rear), (front, rear), "{stem}");
        assert_eq!(b.target_size, 26.0, "{stem}");
    }
}

/// A shell that goes in does the same damage front and rear: the thin plate behind lets more
/// shells in, and that is all it does.
#[test]
fn a_hit_in_the_rear_does_no_extra_damage() {
    let Some(l) = live() else { return };
    let mut most = Vec::new();
    for yaw in [std::f32::consts::PI, 0.0] {
        let mut w = range_world(&l.db, Faction::Wehrmacht, 5);
        w.map_mut().cover.objects.clear();
        spawn(&mut w, &l, 0, "pak40_75mm_at_gun_squad_mp", 0.0, 0.0, 0.0).unwrap();
        let tank = spawn(&mut w, &l, 1, "churchill_default_squad_mp", 0.0, 25.0, yaw).unwrap();
        let mut hits = Vec::new();
        for _ in 0..90 * SIM_TICK_HZ {
            let s = w.squads.get_mut(&tank).unwrap();
            s.hold_fire = true;
            s.facing_yaw = yaw;
            s.hp_per_model = 1.0e5;
            s.current_model_hp = 1.0e5;
            s.model_hps = vec![1.0e5];
            for s in w.squads.values_mut() {
                (s.vet_xp, s.vet_level) = (0.0, 0);
            }
            w.step();
            let lost = 1.0e5 - w.squads[&tank].total_hp();
            if lost > 1.0 {
                hits.push(lost.round());
            }
        }
        assert!(hits.len() > 5, "{hits:?}");
        most.push(hits.into_iter().fold(0.0, f32::max));
    }
    assert_eq!(most, [160.0, 160.0]);
}

/// The crew's grenade costs, recharges, flies and bursts as retail's: 20 munitions, 22 s,
/// 15 m, 80 damage in 1.25 m, x0.35 at 2.5 m, x0.25 from 3.75 to 4.5 m, 1.5 s on the ground,
/// and next to nothing to the crew's own side or the tank.
#[test]
fn the_churchill_crews_grenade_is_retails() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::British, 1);
    w.map_mut().cover.objects.clear();
    let tank = spawn(&mut w, &l, 0, "churchill_default_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let spec = w
        .squad_retail_abilities(tank)
        .iter()
        .find(|v| v.spec.stem == NADE)
        .map(|v| v.spec.clone())
        .expect("on the card");
    assert_eq!(spec.range_max, 15.0);
    let s = w.squads.get_mut(&tank).unwrap();
    s.vet_level = 1;
    s.hold_fire = true;
    let men = [0.5_f32, 2.0, 3.2, 4.1];
    let friend = spawn(&mut w, &l, 0, "tommy_squad_mp", 0.0, 12.0, 0.0).unwrap();
    let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 12.0, 0.0).unwrap();
    let before = w.players[0].resources.munitions;
    assert!(w.activate_squad_ability(0, tank, NADE, (0.0, 12.0), None, None));
    assert_eq!(before - w.players[0].resources.munitions, 20.0);
    let cooldown = w
        .squad_retail_abilities(tank)
        .iter()
        .find(|v| v.spec.stem == NADE)
        .map(|v| v.cooldown_remaining_secs);
    assert_eq!(cooldown, Some(22.0));

    let mut lay = 0;
    for _ in 0..6 * SIM_TICK_HZ {
        for (id, side) in [(friend, 1.0), (foe, -1.0)] {
            let s = w.squads.get_mut(&id).unwrap();
            s.hold_fire = true;
            (s.x, s.z) = (0.0, 12.0);
            s.hp_per_model = 1000.0;
            s.current_model_hp = 1000.0;
            s.model_hps = vec![1000.0; 4];
            s.slot_offsets = men.iter().map(|d| (d * side, 0.0)).collect();
            s.slot_goal_offsets = s.slot_offsets.clone();
        }
        if let Some(g) = w.grenades.first() {
            assert_eq!(g.ground_fuse_secs(), 1.5);
            lay += u32::from(g.flight_remaining_secs() <= 0.0);
        }
        w.step();
        if !w.explosions.is_empty() {
            break;
        }
    }
    assert_eq!(w.explosions.last().map(|e| e.radius), Some(4.5));
    assert!((11..=13).contains(&lay), "{lay} ticks on the ground");
    // Where each man stood when it burst, and what retail's bands do there.
    let e = w.explosions.last().unwrap();
    let mut seen = [0; 3];
    for (id, near_far) in [(foe, [80.0_f32, 28.0, 20.0]), (friend, [40.0, 2.1, 0.5])] {
        let s = &w.squads[&id];
        for i in 0..4 {
            let (x, z) = combat::model_reach::blast_model_pos(s, i);
            let d = dist_sq(x, z, e.x, e.z).sqrt();
            let lost = 1000.0 - s.model_hps[i];
            let [near, mid, far] = near_far;
            let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let want = if d <= 1.25 {
                seen[0] += 1;
                near
            } else if d <= 2.5 {
                lerp(near, mid, (d - 1.25) / 1.25)
            } else if d <= 3.75 {
                seen[1] += 1;
                lerp(mid, far, (d - 2.5) / 1.25)
            } else if d <= 4.5 {
                seen[2] += 1;
                far
            } else {
                0.0
            };
            if id == foe {
                assert!((lost - want).abs() < 3.0, "{d} m: {lost} for {want}");
            } else {
                // The share of his own side goes by the band the squad's nearest man is in.
                assert!(lost <= 40.5, "{d} m: {lost} for {want}");
            }
        }
    }
    assert!(
        seen.iter().all(|n| *n > 0),
        "every band was tried: {seen:?}"
    );
    assert_eq!(w.squads[&tank].total_hp(), 1400.0, "its own tank");
}

/// Snipers are one man of 82 health, and their size and damage are retail's.
#[test]
fn snipers_have_retail_bodies() {
    let Some(l) = live() else { return };
    for stem in [
        "sniper_squad_mp",
        "soviet_sniper_squad_mp",
        "british_sniper_squad_mp",
    ] {
        let Some(b) = l.try_blueprint(stem) else {
            continue;
        };
        assert_eq!((b.models, b.hp_per_model), (1, 82.0), "{stem}");
        assert_eq!(b.target_size, 1.15, "{stem}");
        assert_eq!(b.weapon.damage, 80.0, "{stem}");
    }
}

/// A lone soldier takes a burst as a squad's man in the same place does: at the edge of a
/// shell whose far band is 0.05 a sniper used to take 0.15 of it.
#[test]
fn splash_hurts_a_sniper_as_it_hurts_any_man() {
    let Some(l) = live() else { return };
    let shape = stats::AoeProfile {
        near_frac: 0.2,
        mid_frac: 0.4,
        far_frac: 0.6,
        near_mult: 1.0,
        mid_mult: 0.15,
        far_mult: 0.05,
        max_members: -1,
    };
    for (off, share) in [(0.0_f32, 1.0_f32), (2.0, 0.15), (4.5, 0.05)] {
        let mut lost = Vec::new();
        for stem in ["sniper_squad_mp", "grenadier_squad_mp"] {
            let mut w = range_world(&l.db, Faction::Soviet, 3);
            w.map_mut().cover.objects.clear();
            let id = spawn(&mut w, &l, 1, stem, 0.0, 0.0, 0.0).unwrap();
            let s = w.squads.get_mut(&id).unwrap();
            let n = s.max_models as usize;
            s.hp_per_model = 1000.0;
            s.current_model_hp = 1000.0;
            s.model_hps = vec![1000.0; n];
            // The first man at the spot, the rest far off.
            s.slot_offsets = (0..n).map(|i| (40.0 * i as f32, 0.0)).collect();
            w.apply_aoe_blast_with(0.0, off, 5.0, 100.0, 0.0, None, 0.0, shape);
            lost.push(1000.0 - w.squads[&id].model_hps[0]);
        }
        assert!((lost[0] - 100.0 * share).abs() < 0.6, "{off} m: {lost:?}");
        assert!((lost[0] - lost[1]).abs() < 0.6, "{off} m: {lost:?}");
    }
}

/// An Infantry Section is four men of 80 health and size 0.85 with 14-damage Lee-Enfields.
#[test]
fn infantry_sections_have_retail_bodies_and_rifles() {
    let Some(l) = live() else { return };
    let b = l.try_blueprint("tommy_squad_mp").unwrap();
    assert_eq!((b.models, b.hp_per_model), (4, 80.0));
    assert_eq!(b.target_size, 0.85);
    assert_eq!(b.weapon.damage, 14.0);
}
