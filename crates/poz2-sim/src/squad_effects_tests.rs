//! Effects on squads from orders, stances and units near them: timed buffs with their time
//! left (BUG-683), command auras (BUG-682), Hull Down, how fast guns are pushed, and a
//! barrage right behind an aimed shot (BUG-685).
use super::abilities::ability_effects_tests::modifiers;
use super::commanders::commander_cards_tests::{cast, holding, num, own_ground, run, Files};
use super::abilities::execution_audit_tests::{army_of, foe_of, put, range_world, spawn};
use super::*;
use crate::command_auras::COMMAND_AURAS;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::BTreeSet;

fn secs(n: f32) -> u32 {
    (n * SIM_TICK_HZ as f32) as u32
}

/// `area_info/radius` of the `add_aura` action below `t` that hands out `aura`.
fn aura_radius(t: &RgdTable, aura: &str) -> Option<f32> {
    if t.get("aura").and_then(RgdValue::as_str) == Some(aura) {
        return Some(num(t, &["area_info", "radius"]));
    }
    t.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .find_map(|c| aura_radius(c, aura))
}

#[test]
fn live_command_auras_match_the_archive() {
    let Some(l) = live() else { return };
    let auras = Files::under(&l, "attrib/aura/");
    let items = Files::under(&l, "attrib/slot_item/");
    for a in COMMAND_AURAS {
        // The Command Panther's file changes with its veterancy; Radio Net's effect is in
        // the slot item it hands out.
        let last = if a.aura == "command_panther" {
            "command_panther_vet5"
        } else {
            a.aura
        };
        let path = if a.aura == "sherman_battle_group_vet" {
            items.get("sherman_battle_group_item_mp", "")
        } else {
            auras.get(last, "")
        };
        let mut found = Vec::new();
        modifiers(&l.rgd(path.expect(a.aura)).root, &mut found);
        for p in a.parts {
            for (name, add, value) in p.part.mods {
                if name.ends_with("celeration_multiplier") {
                    continue;
                }
                assert!(
                    found.iter().any(|(n, usage, v)| n == name
                        && match usage.as_str() {
                            "addition" => *add && (v - value).abs() < 0.001,
                            "multiply_add" => !add && (1.0 + v - value).abs() < 0.001,
                            _ => !add && (v - value).abs() < 0.001,
                        }),
                    "{} {name} {value}: {found:?}",
                    a.aura
                );
            }
        }
        for carrier in a.carriers {
            // The Commissar carries it on the man, the vehicles on the squad.
            let file = l.rgd(&l.sbps[*carrier]);
            let radius = aura_radius(&file.root, a.aura).or_else(|| {
                let man = carrier.replace("_squad", "");
                aura_radius(&l.rgd(l.ebps.get(&man)?).root, a.aura)
            });
            assert_eq!(radius, Some(a.radius_m), "{carrier}");
        }
    }
}

#[test]
fn the_command_tank_shields_the_allies_round_it() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Wehrmacht, 1);
    let command = spawn(&mut w, &l, 0, "panzer_iv_command_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let men = spawn(&mut w, &l, 0, "grenadier_squad_mp", 30.0, 0.0, 0.0).unwrap();
    let tank = spawn(&mut w, &l, 0, "panther_squad_mp", 0.0, 40.0, 0.0).unwrap();
    let far = spawn(&mut w, &l, 0, "stug_iii_squad_mp", 0.0, 55.0, 0.0).unwrap();
    let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", -35.0, 0.0, 0.0).unwrap();
    for s in w.squads.values_mut() {
        s.hold_fire = true;
    }
    let taken = |w: &SimWorld, id: SquadId| w.squads[&id].vet_mods().received_damage_mult;
    let before = [men, tank, far, foe, command].map(|id| taken(&w, id));
    run(&mut w, 1.0);
    for (i, (id, share)) in [
        (men, 0.9),
        (tank, 0.9),
        (far, 1.0),
        (foe, 1.0),
        (command, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        let got = taken(&w, id) / before[i];
        assert!((got - share).abs() < 0.001, "{i}: {got}, not {share}");
    }
    let buff = w.squads[&men].active_buff("command_tank_defensive_mp");
    assert_eq!(buff.map(|b| b.remaining_secs), Some(None));
    // It ends with the tank, and with the distance.
    put(&mut w, tank, 0.0, 60.0, 0.0);
    run(&mut w, 0.5);
    assert_eq!(taken(&w, tank), before[1]);
    w.squads.remove(&command);
    run(&mut w, 0.5);
    assert_eq!(taken(&w, men), before[0]);
    assert!(w.squads[&men].active_buffs.is_empty());
}

#[test]
fn the_command_panther_adds_more_with_each_rank() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Okw, 1);
    let lead = spawn(&mut w, &l, 0, "panther_commander_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let tank = spawn(
        &mut w,
        &l,
        0,
        "panzer_iv_ausf_j_battle_group_mp",
        60.0,
        0.0,
        0.0,
    )
    .unwrap();
    let men = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 0.0, 30.0, 0.0).unwrap();
    let (speed, sight) = (w.squads[&tank].speed, w.squads[&tank].vision_radius);
    run(&mut w, 0.5);
    assert!((w.squads[&tank].speed / speed - 1.1).abs() < 0.001);
    assert!((w.squads[&tank].vision_radius - sight - 15.0).abs() < 0.01);
    let acc = |w: &SimWorld, id: SquadId| w.squads[&id].vet_mods().accuracy_mult;
    let (tank0, men0) = (acc(&w, tank), acc(&w, men));
    w.squads.get_mut(&lead).unwrap().vet_level = 2;
    run(&mut w, 0.5);
    assert!((acc(&w, tank) / tank0 - 1.2).abs() < 0.001);
    assert_eq!(acc(&w, men), men0);
    w.squads.get_mut(&lead).unwrap().vet_level = 5;
    run(&mut w, 0.5);
    assert!((acc(&w, men) / men0 - 1.2).abs() < 0.001);
    w.squads.remove(&lead);
    run(&mut w, 0.5);
    assert!((w.squads[&tank].speed / speed - 1.0).abs() < 0.001);
}

#[test]
fn veteran_shermans_share_a_radio_net() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::UsForces, 1);
    let tanks: Vec<SquadId> = (0..5)
        .map(|i| {
            let x = i as f32 * 7.0;
            spawn(&mut w, &l, 0, "m4a3_sherman_squad_mp", x, 0.0, 0.0).unwrap()
        })
        .collect();
    let sight = w.squads[&tanks[0]].vision_radius;
    let gain = |w: &SimWorld| w.squads[&tanks[0]].vision_radius / sight;
    run(&mut w, 0.5);
    assert!((gain(&w) - 1.0).abs() < 0.001, "green crews have none");
    for (veterans, share) in [(1, 1.05f32), (2, 1.05f32.powi(2)), (4, 1.05f32.powi(3))] {
        for id in &tanks[1..=veterans] {
            w.squads.get_mut(id).unwrap().vet_level = 1;
        }
        run(&mut w, 0.5);
        assert!((gain(&w) - share).abs() < 0.002, "{veterans}: {}", gain(&w));
    }
}

#[test]
fn for_the_fatherland_shows_on_the_squad_with_its_seconds() {
    let Some(l) = live() else { return };
    let (mut s, slot) = holding(&l, "for_the_father_land");
    let (hx, hz) = own_ground(&s);
    put(&mut s.w, s.friend, hx, hz, 0.0);
    let base = s.w.squads[&s.friend].vet_mods().received_accuracy_mult;
    cast(&mut s, slot, 0.0, 0.0);
    run(&mut s.w, 5.0);
    let sq = &s.w.squads[&s.friend];
    assert!((sq.vet_mods().received_accuracy_mult / base - 0.65).abs() < 0.001);
    let buff = sq.active_buff("for_the_father_land").expect("shown");
    let left = buff.remaining_secs.expect("timed");
    assert!((left - 40.0).abs() < 0.6, "{left}");
    assert!(
        !buff.name.is_empty() && !buff.name.contains('_'),
        "{}",
        buff.name
    );
    let away = &s.w.squads[&s.caster];
    assert!(away.active_buff("for_the_father_land").is_none());
    run(&mut s.w, 41.0);
    let sq = &s.w.squads[&s.friend];
    assert!(sq.active_buff("for_the_father_land").is_none(), "over");
    assert!((sq.vet_mods().received_accuracy_mult / base - 1.0).abs() < 0.001);
}

/// Every timed or standing part of a kit that runs on a squad is listed on it.
#[test]
fn every_running_ability_part_is_listed_on_its_squad() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 1);
    let id = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 0.0, 0.0).unwrap();
    for (stems, parts) in crate::abilities::ability_effects::EFFECTS {
        let stem = stems[0];
        w.m72_start_parts(id, stem, parts);
        let running: BTreeSet<String> = w.m23.squads[&id]
            .active_buffs
            .keys()
            .map(|k| k.split('#').next().unwrap_or(k).to_string())
            .collect();
        w.publish_active_buffs();
        let shown: BTreeSet<String> = w.squads[&id]
            .active_buffs
            .iter()
            .map(|b| b.key.clone())
            .collect();
        assert_eq!(shown, running, "{stem}");
        let keys: Vec<String> = w.m23.squads[&id].active_buffs.keys().cloned().collect();
        for k in keys {
            w.end_kit_buff(id, &k);
        }
    }
}

fn hull_down(w: &mut SimWorld, id: SquadId) {
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: "german_hulldown_tanks_mp".into(),
            target_x: 0.0,
            target_z: 0.0,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
}

fn with_hull_down(l: &Live, stem: &str) -> (SimWorld, SquadId) {
    let mut w = range_world(&l.db, Faction::Wehrmacht, 1);
    let id = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).unwrap();
    let card = DoctrineAbility::by_key("hull_down").unwrap();
    w.players[0].doctrine_unlocks.insert(card.rgd_path.into());
    // `german_hulldown_tanks_mp` asks for five beside the card.
    w.players[0].command_points = 5;
    (w, id)
}

#[test]
fn hull_down_gives_range_and_a_thicker_skin_until_the_tank_moves() {
    let Some(l) = live() else { return };
    for stem in [
        "elefant_tank_destroyer_squad_mp",
        "panther_squad_mp",
        "tiger_squad_mp",
        "stug_iii_squad_mp",
    ] {
        let (mut w, id) = with_hull_down(&l, stem);
        let range = w.squads[&id].vet_weapon_range_far();
        let state = |w: &SimWorld| {
            let sq = &w.squads[&id];
            let gain = sq.vet_weapon_range_far() / range;
            (gain, sq.vet_mods().received_damage_mult)
        };
        hull_down(&mut w, id);
        run(&mut w, 9.0);
        assert_eq!(state(&w), (1.0, 1.0), "{stem} still digs");
        run(&mut w, 2.0);
        assert_eq!(state(&w), (1.25, 0.75), "{stem}");
        let shown = w.squads[&id].active_buff("german_hulldown_tanks_mp");
        assert_eq!(shown.map(|b| b.starts_in_secs), Some(0.0));
        // An order to drive ends it.
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: 0.0,
                z: 20.0,
                facing: None,
            }],
        );
        run(&mut w, 8.0);
        assert_eq!(state(&w), (1.0, 1.0), "{stem}");
        assert!(w.squads[&id].z > 10.0, "{stem} drives off");
        assert!(w.squads[&id].active_buffs.is_empty());
        // And so does a second press.
        run(&mut w, 8.0);
        hull_down(&mut w, id);
        run(&mut w, 11.0);
        assert_eq!(state(&w), (1.25, 0.75), "{stem} again");
        run(&mut w, 1.0);
        hull_down(&mut w, id);
        run(&mut w, 1.0);
        assert_eq!(state(&w), (1.0, 1.0), "{stem} off");
    }
}

/// A dug-in Elefant hits a Firefly that cannot reach it.
#[test]
fn a_dug_in_elefant_outranges_a_seventeen_pounder() {
    let Some(l) = live() else { return };
    let (mut w, id) = with_hull_down(&l, "elefant_tank_destroyer_squad_mp");
    let foe = spawn(&mut w, &l, 1, "sherman_firefly_squad_mp", 0.0, 80.0, 0.0).unwrap();
    let eyes = spawn(&mut w, &l, 0, "grenadier_squad_mp", 40.0, 60.0, 0.0).unwrap();
    let still = |w: &mut SimWorld| {
        for (sid, z) in [(id, 0.0), (foe, 80.0)] {
            let sq = w.squads.get_mut(&sid).unwrap();
            (sq.x, sq.z, sq.target_pos) = (0.0, z, None);
            sq.facing_yaw = if sid == foe {
                std::f32::consts::PI
            } else {
                0.0
            };
            sq.waypoints.clear();
            sq.model_hps.fill(1.0e6);
            sq.hp_per_model = 1.0e6;
        }
        let sq = w.squads.get_mut(&eyes).unwrap();
        sq.hold_fire = true;
        sq.model_hps.fill(1.0e6);
        sq.vision_radius = 90.0;
        w.step();
    };
    let shots = |w: &mut SimWorld, n: f32| {
        let mut out = [0, 0];
        for _ in 0..secs(n) {
            still(w);
            for s in w.last_shots.iter().filter(|s| s.is_cannon) {
                out[usize::from(s.team)] += 1;
            }
        }
        out
    };
    assert_eq!(shots(&mut w, 12.0), [0, 0], "80 m is out of reach of both");
    hull_down(&mut w, id);
    let [ours, theirs] = shots(&mut w, 30.0);
    assert!(ours >= 2, "{ours} shots");
    assert_eq!(theirs, 0);
}

/// Every wheeled gun is pushed at its carriage's `speed_max` and turns before it rolls.
#[test]
fn live_guns_are_pushed_at_their_retail_pace() {
    let Some(l) = live() else { return };
    for (stem, body) in [
        (
            "le_ig_18_inf_support_gun_squad_mp",
            "le_ig_18_inf_support_gun_mp",
        ),
        ("m1_75mm_pack_howitzer_squad_mp", "m1_75mm_pack_howitzer_mp"),
        ("hm-120_38_mortar_squad_mp", "hm-120_38_mortar_mp"),
        ("pak40_75mm_at_gun_squad_mp", "pak40_75mm_at_gun_mp"),
        (
            "m1942_zis-3_76mm_at_gun_squad_mp",
            "m1942_76mm_divisional_gun_zis-3_mp",
        ),
        (
            "m1937_53-k_45mm_at_gun_squad_mp",
            "m1937_53-k_45mm_at_gun_mp",
        ),
        (
            "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
            "raketenwerfer43_88mm_puppchen_antitank_gun_mp",
        ),
        ("brit_6_pounder_at_gun_squad_mp", "brit_6_pounder_at_gun_mp"),
    ] {
        let pace = num(&l.rgd(&l.ebps[body]).root, &["moving_ext", "speed_max"]);
        assert!(pace > 3.0, "{body}");
        let mut w = range_world(&l.db, army_of(&l.db, stem), 1);
        let id = spawn(&mut w, &l, 0, stem, -60.0, 0.0, 0.0).expect(stem);
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: 60.0,
                z: 0.0,
                facing: None,
            }],
        );
        let mut before = -60.0;
        let mut rolled = false;
        for t in 0..secs(25.0) {
            w.step();
            let sq = &w.squads[&id];
            let v = (sq.x - before) / SIM_DT;
            before = sq.x;
            assert!(v <= pace + 0.05, "{stem} rolls at {v}, retail {pace}");
            let off = wrap_angle(std::f32::consts::FRAC_PI_2 - sq.facing_yaw).abs();
            assert!(v < 0.05 || off < 0.6, "{stem} slides sideways at tick {t}");
            rolled |= (v - pace).abs() < 0.05;
        }
        assert!(rolled, "{stem} never reaches {pace}");
    }
}

/// A barrage ordered in any instant after the gun's own aimed shot fires every one of its
/// shells, the first as soon as one from a gun that was silent, and no aimed shell between.
#[test]
fn a_barrage_right_behind_an_aimed_shot_loses_no_shell() {
    let Some(l) = live() else { return };
    for (stem, ability) in [
        ("mortar_team_81mm_mp", "mortar_team_mortar_barrage_mp"),
        ("pm-82_41_mortar_squad_mp", "sync_mortar_barrage_mp"),
        (
            "m1_81mm_mortar_squad_mp",
            "m1_81mm_mortar_team_mortar_barrage_mp",
        ),
        (
            "le_ig_18_inf_support_gun_squad_mp",
            "le_ig_18_barrage_wg_mp",
        ),
        (
            "m1_75mm_pack_howitzer_squad_mp",
            "pack_howitzer_75mm_barrage_ability_mp",
        ),
        (
            "brit_3_inch_mortar_team_mp",
            "brit_3_inch_mortar_emplacement_barrage_single_mp",
        ),
    ] {
        let mut first_shell = None;
        for wait in [None, Some(0), Some(1), Some(3), Some(10), Some(30)] {
            let army = army_of(&l.db, stem);
            let mut w = range_world(&l.db, army, 1);
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
            let eyes = spawn(&mut w, &l, 0, stem, 0.0, 25.0, 0.0).unwrap();
            if wait.is_some() {
                let foe = if foe_of(army) == Faction::Soviet {
                    "conscript_squad_mp"
                } else {
                    "grenadier_squad_mp"
                };
                spawn(&mut w, &l, 1, foe, 0.0, 45.0, 0.0).unwrap();
            }
            for s in w.squads.values_mut() {
                s.model_hps.fill(1.0e7);
                s.hp_per_model = 1.0e7;
                s.hold_fire = s.id != id;
            }
            assert!(w.squads.contains_key(&eyes));
            let mut seen = BTreeSet::new();
            let mut fired = |w: &SimWorld| {
                let of = w.grenades.iter().filter(|g| g.source_squad == Some(id));
                of.filter(|g| seen.insert(g.id)).count()
            };
            match wait {
                Some(ticks) => {
                    let shot = (0..secs(30.0)).any(|_| {
                        w.step();
                        fired(&w) > 0
                    });
                    assert!(shot, "{stem} aims at what it sees");
                    for _ in 0..ticks {
                        w.step();
                        fired(&w);
                    }
                }
                None => run(&mut w, 5.0),
            }
            w.apply_commands(
                0,
                &[SimCommand::ActivateSquadAbility {
                    squad_id: id,
                    ability_stem: ability.into(),
                    target_x: 0.0,
                    target_z: 45.0,
                    target_squad: None,
                    end_x: None,
                    end_z: None,
                }],
            );
            let (mut total, mut out, mut first) = (0, 0, None);
            for t in 0..secs(60.0) {
                w.step();
                let n = fired(&w);
                if n > 0 {
                    first = first.or(Some(t));
                }
                out += n;
                match w.m85.plans.get(&id) {
                    Some(p) => total = p.total(),
                    None if total > 0 => break,
                    None => {}
                }
            }
            assert!(total >= 3, "{stem}: no barrage");
            assert_eq!(out, total as usize, "{stem} after {wait:?}");
            assert_eq!(*first_shell.get_or_insert(first), first, "{stem} {wait:?}");
        }
    }
}
