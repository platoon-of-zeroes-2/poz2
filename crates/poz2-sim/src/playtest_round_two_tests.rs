//! Regression tests for the second playtest round (one 2v2 and one 1v1).
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::*;
use std::f32::consts::PI;

fn secs(w: &mut SimWorld, s: f32) {
    for _ in 0..(s * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn field(l: &Live, army: Faction) -> SimWorld {
    let mut w = range_world(&l.db, army, 5);
    w.continue_after_victory = true;
    w
}

fn quiet(w: &mut SimWorld, id: SquadId) {
    w.squads.get_mut(&id).unwrap().hold_fire = true;
}

fn go(squad_id: SquadId, x: f32, z: f32) -> SimCommand {
    SimCommand::Move { squad_id, x, z, facing: None }
}

fn gap(w: &SimWorld, id: SquadId, x: f32, z: f32) -> f32 {
    let s = &w.squads[&id];
    dist_sq(s.x, s.z, x, z).sqrt()
}

// ---- movement --------------------------------------------------------------------------------

/// Retail `pin_down_activate_actions` switches movement off. Pinned men used to crawl on at 8 %
/// of their pace, out from under the machine gun.
#[test]
fn a_pinned_squad_does_not_move_until_it_recovers_or_retreats() {
    let Some(l) = live() else { return };
    for attack_move in [false, true] {
        let mut w = field(&l, Faction::Wehrmacht);
        let id = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
        let cmd = if attack_move {
            SimCommand::AttackMove { squad_id: id, x: 0.0, z: 40.0 }
        } else {
            go(id, 0.0, 40.0)
        };
        w.apply_commands(0, &[cmd]);
        secs(&mut w, 2.0);
        assert!(gap(&w, id, 0.0, 0.0) > 2.0, "under way");
        let pin = |w: &mut SimWorld| {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.suppression = 1.0;
            sq.last_suppression_hit_tick = Some(w.tick);
        };
        pin(&mut w);
        w.step();
        let (x, z) = (w.squads[&id].x, w.squads[&id].z);
        let men = |w: &SimWorld| -> Vec<(f32, f32)> {
            let s = &w.squads[&id];
            s.slot_offsets.iter().map(|o| (s.x + o.0, s.z + o.1)).collect()
        };
        let was = men(&w);
        for _ in 0..6 * SIM_TICK_HZ {
            pin(&mut w);
            w.step();
            assert_eq!(w.squads[&id].cur_speed, 0.0);
            assert_eq!((w.squads[&id].x, w.squads[&id].z), (x, z), "pinned men stay where they lie");
            assert!(!w.squads[&id].is_crawling());
        }
        for (a, b) in was.iter().zip(men(&w)) {
            assert!(dist_sq(a.0, a.1, b.0, b.1) < 0.05 * 0.05, "every one of them");
        }
        // A new order does not free them either.
        w.apply_commands(0, &[go(id, 0.0, -40.0)]);
        for _ in 0..2 * SIM_TICK_HZ {
            pin(&mut w);
            w.step();
        }
        assert_eq!((w.squads[&id].x, w.squads[&id].z), (x, z));
        // Up again, the squad carries out what it was told.
        w.squads.get_mut(&id).unwrap().suppression = 0.0;
        secs(&mut w, 3.0);
        assert!(w.squads[&id].z < z - 3.0, "goes on once it recovers");
        // And a retreat gets it away at once.
        pin(&mut w);
        w.step();
        let from = (w.squads[&id].x, w.squads[&id].z);
        w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
        secs(&mut w, 1.0);
        assert!(gap(&w, id, from.0, from.1) > 1.5);
    }
}

/// A gun told to back up is pulled by its trail with the shield toward the enemy.
#[test]
fn an_anti_tank_gun_backs_up_with_its_shield_to_the_front() {
    let Some(l) = live() else { return };
    for (army, stem) in [
        (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp"),
        (Faction::Okw, "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp"),
        (Faction::Soviet, "m1942_zis-3_76mm_at_gun_squad_mp"),
    ] {
        let mut w = field(&l, army);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        secs(&mut w, 4.0);
        assert!(w.squads[&id].is_deployed());
        w.apply_commands(0, &[SimCommand::ReverseMove { squad_id: id, x: 0.0, z: -15.0 }]);
        for _ in 0..12 * SIM_TICK_HZ {
            w.step();
            let s = &w.squads[&id];
            assert!(s.facing_yaw.abs() < 0.1, "{stem} turned its back: {}", s.facing_yaw);
        }
        let s = &w.squads[&id];
        assert!(s.z < -14.0, "{stem} at {}", s.z);
        assert!(s.is_deployed() && s.order == OrderKind::None, "{stem} is down again");
        // It works from the Shift queue and shows on its card.
        assert!(w
            .audit_command_card_slots(id)
            .iter()
            .flatten()
            .any(|a| a.kind == crate::abilities::command_card::CommandCardActionKind::ReverseMove && a.enabled));
    }
    let mut w = field(&l, Faction::Wehrmacht);
    let id = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    w.apply_commands(0, &[SimCommand::ReverseMove { squad_id: id, x: 0.0, z: -15.0 }]);
    secs(&mut w, 2.0);
    assert!(gap(&w, id, 0.0, 0.0) < 0.5, "infantry has no reverse");
}

/// No anti-tank gun fires while it rolls, packs up or goes down.
#[test]
fn an_anti_tank_gun_fires_only_once_it_stands() {
    let Some(l) = live() else { return };
    for (army, stem) in [
        (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp"),
        (Faction::Okw, "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp"),
    ] {
        for order in 0..3 {
            let mut w = field(&l, army);
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            let foe = spawn(&mut w, &l, 1, "t_34_76_squad_mp", 4.0, 36.0, PI).unwrap();
            quiet(&mut w, foe);
            let scout = spawn(&mut w, &l, 0, "grenadier_squad_mp", 12.0, 12.0, 0.0).unwrap();
            quiet(&mut w, scout);
            let cmd = match order {
                0 => go(id, 0.0, 9.0),
                1 => SimCommand::ReverseMove { squad_id: id, x: 0.0, z: -6.0 },
                _ => SimCommand::AttackMove { squad_id: id, x: 0.0, z: 20.0 },
            };
            secs(&mut w, 0.5);
            w.apply_commands(0, &[cmd]);
            let mut fired = 0;
            for _ in 0..20 * SIM_TICK_HZ {
                let was = w.squads[&id].clone();
                w.step();
                let s = &w.squads[&id];
                if w.last_shots.iter().any(|x| x.team == s.team && x.is_cannon) {
                    fired += 1;
                    assert!(
                        s.setup_progress >= 1.0 && was.packup_timer_secs <= 0.0 && s.cur_speed == 0.0 && s.packup_timer_secs <= 0.0,
                        "{stem}, order {order}: fired on the move: down {} at {} m/s, {} s to pack",
                        s.setup_progress, s.cur_speed, s.packup_timer_secs
                    );
                }
                if let Some(f) = w.squads.get_mut(&foe) {
                    f.current_model_hp = f.hp_per_model;
                    f.model_hps.iter_mut().for_each(|h| *h = f.hp_per_model);
                }
            }
            assert!(fired > 0, "{stem}, order {order}: it does fire");
        }
    }
}

/// A machine gun that is down, told to attack-move with the enemy in its arc already, opens
/// fire from where it is.
#[test]
fn a_deployed_machine_gun_on_attack_move_fires_from_where_it_is() {
    let Some(l) = live() else { return };
    for (army, stem, foe) in [
        (Faction::Wehrmacht, "mg42_heavy_machine_gun_squad_mp", "conscript_squad_mp"),
        (Faction::Soviet, "m1910_maxim_heavy_machine_gun_squad_mp", "grenadier_squad_mp"),
        (Faction::UsForces, "m2hb_50cal_hmg_squad_mp", "grenadier_squad_mp"),
    ] {
        for (x, z) in [(0.0, 60.0), (3.0, 28.0), (-60.0, 5.0)] {
            let mut w = field(&l, army);
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            while !w.squads[&id].is_deployed() {
                w.step();
            }
            let foe = spawn(&mut w, &l, 1, foe, 0.0, 26.0, PI).unwrap();
            quiet(&mut w, foe);
            w.update_team_intel();
            w.apply_commands(0, &[SimCommand::AttackMove { squad_id: id, x, z }]);
            let mut first = None;
            for t in 0..3 * SIM_TICK_HZ {
                w.step();
                assert!(w.squads[&id].is_deployed(), "{stem} to ({x}, {z}) packed up at {t}");
                if first.is_none() && w.last_shots.iter().any(|s| s.team == w.squads[&id].team) {
                    first = Some(t);
                }
            }
            assert!(first.is_some_and(|t| t <= 12), "{stem} to ({x}, {z}): {first:?}");
        }
    }
}

// ---- flamethrowers --------------------------------------------------------------------------

fn kit_upgrade(w: &mut SimWorld, id: SquadId, stem: &str) {
    let owner = w.squads[&id].owner;
    w.apply_commands(
        owner,
        &[SimCommand::PurchaseSquadKitUpgrade { squad_id: id, upgrade_stem: stem.into() }],
    );
    secs(w, 32.0);
}

const FLAMERS: [(Faction, &str, &str); 5] = [
    (Faction::Soviet, "combat_engineer_squad_mp", "engineer_flamethrower_mp"),
    (Faction::Wehrmacht, "pioneer_squad_mp", "pioneer_flamethrower_mp"),
    (Faction::Okw, "assault_pioneer_squad_mp", "volks_flamethrower_mp"),
    (Faction::UsForces, "assault_engineer_squad_mp", "assault_engineer_flamethrower"),
    (Faction::British, "sapper_squad_recovery_mp", "sapper_flamethrower"),
];

fn foe_squad(army: Faction) -> &'static str {
    if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        "conscript_squad_mp"
    } else {
        "grenadier_squad_mp"
    }
}

/// Told to attack from beyond its flamethrower's 20 m, a squad stood at rifle range and the
/// flamethrower never fired. Every army's engineers now close in and burn the enemy.
#[test]
fn a_flamethrower_squad_closes_in_and_burns_what_it_is_told_to_attack() {
    let Some(l) = live() else { return };
    for (army, stem, up) in FLAMERS {
        let mut worst = 0.0f32;
        // Idle in reach, attack orders from far and near, an attack-move, the ground.
        for (order, far) in [(0, 18.0), (1, 18.0), (1, 32.0), (2, 32.0), (3, 30.0)] {
            let mut w = field(&l, army);
            w.players[0].doctrine_unlocks.insert("pyro_volks".into());
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            kit_upgrade(&mut w, id, up);
            assert!(w.squads[&id].has_flamethrower, "{stem}");
            let foe = spawn(&mut w, &l, 1, foe_squad(army), 0.0, far, PI).unwrap();
            let own = if army == Faction::Wehrmacht { "grenadier_squad_mp" } else { stem };
            let scout = spawn(&mut w, &l, 0, own, 30.0, far, 0.0).unwrap();
            for q in [foe, scout] {
                quiet(&mut w, q);
            }
            let cmd = match order {
                1 => Some(SimCommand::AttackSquad { squad_id: id, target_id: foe }),
                2 => Some(SimCommand::AttackMove { squad_id: id, x: 0.0, z: 60.0 }),
                3 => Some(SimCommand::AttackGround { squad_id: id, x: 0.0, z: far }),
                _ => None,
            };
            w.apply_commands(0, cmd.as_slice());
            let mut bursts = 0;
            for _ in 0..20 * SIM_TICK_HZ {
                let was = w.squads.get(&foe).map(|f| f.model_hps.clone());
                w.step();
                bursts += w
                    .last_shots
                    .iter()
                    .filter(|s| crate::combat::flamethrowers::flame_named(s.weapon_stem.as_str()))
                    .count();
                let (Some(was), Some(f)) = (was, w.squads.get(&foe)) else { break };
                if f.model_hps.len() == was.len() {
                    let burnt = was.iter().zip(&f.model_hps).filter(|(a, b)| **a - **b > 15.0).count();
                    worst = worst.max(burnt as f32);
                }
            }
            assert!(bursts >= 3, "{stem}, order {order} at {far} m: {bursts} bursts of flame");
        }
        assert!(worst >= 2.0, "{stem}: a burst burns every man near its target");
    }
}

/// Told to burn the ground an empty house stands on, a flamethrower has it smoking after about
/// 20 s and alight within a minute (16 a burst, twice that on a house, 480 to light it).
#[test]
fn a_flamethrower_told_to_burn_the_ground_lights_the_house_on_it() {
    let Some(l) = live() else { return };
    for (army, stem, upgrade) in FLAMERS {
        let mut w = field(&l, army);
        w.players[0].doctrine_unlocks.insert("pyro_volks".into());
        w.world_buildings.push(WorldBuilding {
            id: 77,
            entity_id: 900_077,
            z: 12.0,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            half_w: 5.0,
            half_d: 5.0,
            num_slots: 6,
            num_squad_slots: 1,
            ..Default::default()
        });
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        kit_upgrade(&mut w, id, upgrade);
        w.apply_commands(0, &[SimCommand::AttackGround { squad_id: id, x: 0.0, z: 9.0 }]);
        let (mut smoked, mut lit) = (None, None);
        for t in 0..100 * SIM_TICK_HZ {
            w.step();
            let at = t as f32 * SIM_DT;
            match w.building_damage_state(77).expect("the house").fire_stage {
                BuildingFireStage::None => {}
                BuildingFireStage::Smoking => smoked = smoked.or(Some(at)),
                BuildingFireStage::Burning => {
                    lit = Some(at);
                    break;
                }
            }
        }
        let (smoked, lit) = (smoked.expect("it smokes"), lit.expect("it burns"));
        assert!((12.0..35.0).contains(&smoked), "{stem}: smokes after {smoked} s");
        assert!((40.0..75.0).contains(&lit), "{stem}: burns after {lit} s");
    }
}

/// Heavy cover is no shelter from a flamethrower: it burns men there a quarter harder.
#[test]
fn heavy_cover_does_not_help_against_a_flamethrower() {
    let Some(l) = live() else { return };
    let mut lost = [0.0; 2];
    for (i, sandbags) in [false, true].into_iter().enumerate() {
        let mut w = field(&l, Faction::Soviet);
        let id = spawn(&mut w, &l, 0, "combat_engineer_squad_mp", 0.0, 0.0, 0.0).unwrap();
        kit_upgrade(&mut w, id, "engineer_flamethrower_mp");
        w.squads.get_mut(&id).unwrap().weapon.damage = 0.0;
        if sandbags {
            w.stamp_heavy_cover(0.0, 15.0, 5.0);
        }
        let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 15.0, PI).unwrap();
        quiet(&mut w, foe);
        let hp = w.squads[&foe].total_hp();
        secs(&mut w, 10.0);
        lost[i] = hp - w.squads.get(&foe).map_or(0.0, |f| f.total_hp());
    }
    eprintln!("burnt in the open {:.0}, behind sandbags {:.0}", lost[0], lost[1]);
    assert!(lost[0] > 60.0 && lost[1] >= lost[0] * 0.95, "{lost:?}");
}

// ---- infantry small arms ---------------------------------------------------------------------

/// Shots squad `id` of `team` fires over `s` seconds, split by the gun: `[rifles, Brens]`.
fn shots_by_gun(w: &mut SimWorld, id: SquadId, foe: SquadId, s: f32) -> [usize; 2] {
    let mut n = [0; 2];
    for _ in 0..(s * SIM_TICK_HZ as f32) as u32 {
        w.step();
        for x in w.last_shots.iter().filter(|x| x.team == w.squads[&id].team) {
            n[usize::from(x.weapon_stem.as_str().contains("bren"))] += 1;
        }
        heal(w, foe);
    }
    n
}

fn heal(w: &mut SimWorld, id: SquadId) {
    if let Some(f) = w.squads.get_mut(&id) {
        f.models = f.max_models;
        f.model_hps = vec![f.hp_per_model; f.models as usize];
        f.current_model_hp = f.hp_per_model;
    }
}

/// Rifles fire on the run as far round as retail lets them track, ±90°; only the Brens wait for
/// a halt. A ±45° cone silenced a section that ran across the enemy's front.
#[test]
fn an_infantry_section_fires_its_rifles_on_the_move() {
    let Some(l) = live() else { return };
    for brens in [0, 1, 2] {
        for (x, z, foe_x, foe_z) in [(0.0, 60.0, 0.0, 26.0), (60.0, 0.0, 18.0, 16.0), (-60.0, 0.0, -18.0, 16.0)] {
            let mut w = field(&l, Faction::British);
            let id = spawn(&mut w, &l, 0, "tommy_squad_mp", 0.0, 0.0, 0.0).unwrap();
            for _ in 0..brens {
                equip_slot_weapon(w.squads.get_mut(&id).unwrap(), SquadUpgrade::Bren);
            }
            let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", foe_x, foe_z, PI).unwrap();
            quiet(&mut w, foe);
            w.apply_commands(0, &[go(id, x, z)]);
            secs(&mut w, 1.0);
            let [rifles, lmgs] = shots_by_gun(&mut w, id, foe, 4.0);
            assert!(w.squads[&id].cur_speed > 1.0, "still running");
            assert!(rifles >= 2, "{brens} Brens, to ({x}, {z}): {rifles} rifle shots");
            assert_eq!(lmgs, 0, "a Bren is fired from a halt");
        }
    }
}

/// The section's cover rule is applied once, to rifles and Brens alike (both sit on
/// `hardpoint_01`), and nothing else tells a section in cover from one in the open.
#[test]
fn an_infantry_section_fires_at_its_retail_rate_in_and_out_of_cover() {
    let Some(l) = live() else { return };
    let rate = |cover: bool, brens: u32| {
        let mut w = field(&l, Faction::British);
        if cover {
            w.stamp_heavy_cover(0.0, 0.0, 6.0);
        }
        let id = spawn(&mut w, &l, 0, "tommy_squad_mp", 0.0, 0.0, 0.0).unwrap();
        for _ in 0..brens {
            equip_slot_weapon(w.squads.get_mut(&id).unwrap(), SquadUpgrade::Bren);
        }
        let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 25.0, PI).unwrap();
        quiet(&mut w, foe);
        secs(&mut w, 3.0);
        let men = w.squads[&id].models - brens;
        let n = shots_by_gun(&mut w, id, foe, 120.0);
        [n[0] as f32 / men as f32 / 120.0, n[1] as f32 / brens.max(1) as f32 / 120.0]
    };
    // `aim 0.375 x 1.75 + wind-down 1.3 + cooldown 0.4875 x 0.875`, and 1.25 s of reload in
    // place of the cooldown every tenth round.
    let cycle = |cd: f32, rl: f32| 0.65625 + 1.3 + 0.9 * 0.42656 * cd + 0.1 * 1.25 * rl;
    let (open, covered) = (rate(false, 0)[0], rate(true, 0)[0]);
    for (got, want) in [(open, 1.0 / cycle(1.2, 1.4)), (covered, 1.0 / cycle(1.0, 1.0))] {
        assert!((got / want - 1.0).abs() < 0.08, "{got} shots a second, retail {want}");
    }
    let (open, covered) = (rate(false, 2)[1], rate(true, 2)[1]);
    assert!(covered > open * 1.03, "Brens: {open} a second in the open, {covered} in cover");
    let mut w = field(&l, Faction::British);
    let id = spawn(&mut w, &l, 0, "tommy_squad_mp", 0.0, 0.0, 0.0).unwrap();
    assert!((w.squads[&id].target_size - 0.85).abs() < 1e-4 && w.squads[&id].hp_per_model == 80.0);
}

/// No Panzergrenadier weapon authors any suppression.
#[test]
fn panzergrenadier_fire_does_not_suppress() {
    let Some(l) = live() else { return };
    for stem in ["panzer_grenadier_squad_mp", "urban_assault_panzer_grenadier_squad_mp", "panzerfusilier_squad_mp"] {
        let ups: Vec<_> = {
            let mut w = field(&l, Faction::Wehrmacht);
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            let kit = w.squad_kit(&w.squads[&id]).unwrap();
            std::iter::once(None).chain(kit.upgrades.iter().cloned().map(Some)).collect()
        };
        for up in ups {
            for vet in [0, 5] {
                let mut w = field(&l, Faction::Wehrmacht);
                let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
                w.squads.get_mut(&id).unwrap().vet_level = vet;
                if let Some(u) = &up {
                    w.install_kit_upgrade(id, u);
                }
                let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 16.0, PI).unwrap();
                quiet(&mut w, foe);
                let mut shots = 0;
                for _ in 0..10 * SIM_TICK_HZ {
                    w.step();
                    shots += w.last_shots.len();
                    heal(&mut w, foe);
                    assert_eq!(w.squads[&foe].suppression, 0.0, "{stem} {:?}", up.as_ref().map(|u| &u.stem));
                }
                assert!(shots > 5);
            }
        }
    }
}

// ---- slot weapons ----------------------------------------------------------------------------

/// The Grenadiers' one LMG 42 goes from hand to hand until the last man falls.
#[test]
fn a_squads_only_light_machine_gun_is_handed_on_until_the_squad_is_gone() {
    let Some(l) = live() else { return };
    let mut fell = 0;
    for x in 0..24 {
        let mut w = field(&l, Faction::Wehrmacht);
        w.players[0].faction_techs.insert(FactionTech::BattlePhase1);
        w.players[0].resources.munitions = 60.0;
        let id = spawn(&mut w, &l, 0, "grenadier_squad_mp", x as f32, 0.0, 0.0).unwrap();
        kit_upgrade(&mut w, id, "grenadier_mg42_lmg_mp");
        secs(&mut w, x as f32 / 8.0);
        assert!(w.players[0].resources.munitions < 20.0, "paid in full");
        assert!(
            !w.squad_available_upgrades(id).contains(&SquadUpgrade::Mg42Lmg),
            "it has one, however it was bought"
        );
        while w.squads[&id].models > 1 {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.models -= 1;
            sq.model_hps.pop();
            w.step();
            assert_eq!(w.squads[&id].slot_weapons.len(), 1, "{} men left", w.squads[&id].models);
            assert!(w.dropped_slot_items.is_empty());
        }
        w.apply_aoe_blast(x as f32, 0.0, 5.0, 900.0, 0.0, None, 900.0);
        secs(&mut w, 0.5);
        assert!(!w.squads.contains_key(&id));
        fell += w.dropped_slot_items.len();
    }
    assert!((2..=16).contains(&fell), "it falls with the squad one time in three: {fell} of 24");
}

/// A package whose weapons are gone is for sale again, at its full price.
#[test]
fn a_lost_weapon_is_bought_again_at_its_full_price() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    w.players[0].faction_techs.insert(FactionTech::BattlePhase1);
    let id = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    for _ in 0..3 {
        w.players[0].resources.munitions = 100.0;
        w.apply_commands(
            0,
            &[SimCommand::PurchaseSquadKitUpgrade { squad_id: id, upgrade_stem: "grenadier_mg42_lmg_mp".into() }],
        );
        assert_eq!(w.players[0].resources.munitions, 40.0, "60 munitions each time");
        secs(&mut w, 31.0);
        assert_eq!(w.squads[&id].slot_weapons.len(), 1);
        w.squads.get_mut(&id).unwrap().slot_weapons.clear();
        w.weapon_package_for_sale_again(id);
        w.squads.get_mut(&id).unwrap().refresh_weapon_slots();
    }
}

// ---- command points --------------------------------------------------------------------------

/// Command experience `player` has gathered in the match.
fn command_xp(w: &SimWorld, player: usize) -> f32 {
    w.players[player].command_points as f32 * w.stats.tuning.command_point_cost(0) + w.players[player].command_xp
}

/// Kills and losses pay a man's price to both sides, buildings theirs; a capture pays nothing.
#[test]
fn command_points_come_from_time_kills_losses_and_buildings() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    let gren = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 20.0, PI).unwrap();
    quiet(&mut w, foe);
    w.step();
    let price = {
        let f = &w.squads[&foe];
        f.cost_mp / f.max_models as f32
    };
    let (mut fallen, start, from) = (0, [command_xp(&w, 0), command_xp(&w, 1)], w.tick);
    while fallen < 2 {
        let was = w.squads[&foe].models;
        w.step();
        fallen += was - w.squads[&foe].models;
        w.squads.get_mut(&gren).unwrap().vet_xp = 0.0;
    }
    let idle = (w.tick - from) as f32 * CP_XP_PASSIVE_PER_TICK;
    for (p, start) in start.into_iter().enumerate() {
        let got = command_xp(&w, p) - start - idle;
        assert!((got - fallen as f32 * price).abs() < 0.5, "player {p}: {got} for {fallen} men at {price}");
    }
    // A T-34/76 costs 300 manpower and 90 fuel: 750.
    let mut w = field(&l, Faction::Wehrmacht);
    let tank = spawn(&mut w, &l, 1, "t_34_76_squad_mp", 0.0, 20.0, PI).unwrap();
    let pak = spawn(&mut w, &l, 0, "pak40_75mm_at_gun_squad_mp", 0.0, 0.0, 0.0).unwrap();
    quiet(&mut w, tank);
    let sq = w.squads.get_mut(&tank).unwrap();
    (sq.cost_mp, sq.cost_fuel) = (300.0, 90.0);
    w.step();
    let (start, from) = (command_xp(&w, 0), w.tick);
    while w.squads.get(&tank).is_some_and(|t| !t.abandoned_vehicle) && w.tick < from + 60 * u64::from(SIM_TICK_HZ) {
        w.step();
    }
    let got = command_xp(&w, 0) - start - (w.tick - from) as f32 * CP_XP_PASSIVE_PER_TICK;
    assert!(w.squads.contains_key(&pak) && (got - 750.0).abs() < 1.0, "a T-34/76 pays {got}");
}

// ---- snipers and mortars ---------------------------------------------------------------------

/// Tick of the first shot squad `id`'s side fires within `s` seconds.
fn first_shot(w: &mut SimWorld, id: SquadId, s: f32) -> Option<f32> {
    let from = w.tick;
    for _ in 0..(s * SIM_TICK_HZ as f32) as u32 {
        w.step();
        let team = w.squads[&id].team;
        if w.last_shots.iter().any(|x| x.team == team) || w.grenades.iter().any(|g| g.source_squad == Some(id)) {
            return Some((w.tick - from) as f32 * SIM_DT);
        }
    }
    None
}

/// A sniper raises and aims his rifle first, and walks at three quarters of his pace for 2.5 s
/// after the shot.
#[test]
fn a_sniper_aims_before_he_fires_and_is_slowed_after() {
    let Some(l) = live() else { return };
    for (army, stem, aim) in [
        (Faction::Wehrmacht, "sniper_squad_mp", 2.5),
        (Faction::Soviet, "sniper_team_mp", 2.5),
        (Faction::British, "sniper_british_squad_mp", 2.5),
    ] {
        let mut w = field(&l, army);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        quiet(&mut w, id);
        let foe = spawn(&mut w, &l, 1, foe_squad(army), 0.0, 30.0, PI).unwrap();
        quiet(&mut w, foe);
        secs(&mut w, 2.0);
        w.squads.get_mut(&id).unwrap().hold_fire = false;
        let t = first_shot(&mut w, id, 8.0).unwrap_or_else(|| panic!("{stem} {:?}", w.squads[&id]));
        assert!((aim - 0.2..aim + 0.8).contains(&t), "{stem}: first shot after {t} s");
        // Away with him: slow for 2.5 s, then at his own pace.
        w.apply_commands(0, &[go(id, 0.0, -60.0)]);
        secs(&mut w, 1.75);
        let slow = w.squads[&id].cur_speed;
        secs(&mut w, 3.0);
        let full = w.squads[&id].cur_speed;
        assert!((slow / full - 0.75).abs() < 0.03, "{stem}: {slow} then {full} m/s");
        // Halted again he has to aim again, however long ago he fired.
        w.apply_commands(0, &[go(id, 0.0, 2.0)]);
        while w.squads[&id].target_pos.is_some() {
            w.step();
        }
        let t = first_shot(&mut w, id, 10.0).unwrap();
        assert!(t >= aim - 0.4, "{stem}: again after {t} s");
    }
}

/// A mortar turns its tube, aims and drops the round before its first shell.
#[test]
fn a_mortar_lays_its_tube_before_the_first_shell() {
    let Some(l) = live() else { return };
    for (army, stem, aim) in [
        (Faction::Wehrmacht, "mortar_team_81mm_mp", 2.8),
        (Faction::Soviet, "pm-82_41_mortar_squad_mp", 2.9),
        (Faction::Soviet, "hm-120_38_mortar_squad_mp", 3.2),
    ] {
        for behind in [false, true] {
            let mut w = field(&l, army);
            let Some(id) = spawn(&mut w, &l, 0, stem, 0.0, 0.0, if behind { PI } else { 0.0 }) else {
                panic!("{stem}");
            };
            quiet(&mut w, id);
            secs(&mut w, 6.0);
            let foe = spawn(&mut w, &l, 1, foe_squad(army), 0.0, 45.0, PI).unwrap();
            let scout = spawn(&mut w, &l, 0, if army == Faction::Soviet { "conscript_squad_mp" } else { "grenadier_squad_mp" }, 12.0, 25.0, 0.0).unwrap();
            for q in [foe, scout] {
                quiet(&mut w, q);
            }
            secs(&mut w, 1.0);
            w.squads.get_mut(&id).unwrap().hold_fire = false;
            let t = first_shot(&mut w, id, 25.0).unwrap();
            assert!(t >= aim - 0.2, "{stem}, enemy behind {behind}: first shell after {t} s");
            eprintln!("{stem}, enemy behind {behind}: first shell after {t} s");
        }
    }
}

// ---- anti-tank snares ------------------------------------------------------------------------

/// The card's button and the quick order are one grenade: its `recharge_time`
/// between two, however ordered.
#[test]
fn a_snare_is_thrown_once_in_its_recharge_time() {
    let Some(l) = live() else { return };
    for (army, stem, ability, recharge) in [
        (Faction::Soviet, "conscript_squad_mp", "anti_tank_grenade_mp", 30),
        (Faction::Wehrmacht, "grenadier_squad_mp", "grenadier_panzerfaust_mp", 20),
        (Faction::Okw, "volksgrenadier_squad_mp", "volksgrenadier_panzerfaust_mp", 20),
    ] {
        let mut w = field(&l, army);
        w.players[0].unlocked_at_grenade = true;
        for t in FactionTech::ALL {
            w.players[0].faction_techs.insert(t);
        }
        // Any OKW headquarters upgrade opens the Panzerfaust.
        w.players[0].building_techs.insert(BuildingTech::OkwPanzerAuthorization);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        let foe = if army == Faction::Soviet { "panzer_iv_squad_mp" } else { "t_34_76_squad_mp" };
        let foe = spawn(&mut w, &l, 1, foe, 0.0, 10.0, PI).unwrap();
        quiet(&mut w, foe);
        w.step();
        let mut thrown = Vec::new();
        for t in 0..70 * SIM_TICK_HZ {
            w.players[0].resources.munitions = 100.0;
            w.players[0].resources.manpower = 100.0;
            let card = SimCommand::ActivateSquadAbility {
                squad_id: id,
                ability_stem: ability.into(),
                target_x: 0.0,
                target_z: 10.0,
                target_squad: Some(foe),
                end_x: None,
                end_z: None,
            };
            let quick = SimCommand::ThrowAtGrenade { squad_id: id, x: 0.0, z: 10.0 };
            w.apply_commands(0, &if t % 2 == 0 { [card, quick] } else { [quick, card] });
            w.step();
            if w.players[0].resources.munitions < 90.0 {
                thrown.push(w.tick);
            }
            heal(&mut w, foe);
        }
        assert!((2..=4).contains(&thrown.len()), "{stem}: {thrown:?}");
        for two in thrown.windows(2) {
            assert!(two[1] - two[0] >= recharge * u64::from(SIM_TICK_HZ), "{stem}: {thrown:?}");
        }
    }
}

/// A snare lames whatever it leaves at three quarters of its health or less.
#[test]
fn a_snare_damages_the_engine_of_a_vehicle_it_leaves_at_three_quarters() {
    use crate::abilities::at_snares::snares_engine;
    assert!(snares_engine(300.0 / 400.0) && snares_engine(440.0 / 640.0));
    assert!(!snares_engine(540.0 / 640.0));
}
