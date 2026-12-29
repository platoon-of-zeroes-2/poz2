//! Regression tests for the unit and ability parity sweep of the second playtest round.
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::base::king_tiger_call_in::{KingTigerBlock, KING_TIGER, KING_TIGER_HEADQUARTERS, KING_TIGER_RECHARGE_SECS};
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::*;
use poz2_map::portable_math::PortableMath;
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

fn heal(w: &mut SimWorld, id: SquadId) {
    if let Some(f) = w.squads.get_mut(&id) {
        f.models = f.max_models;
        f.model_hps = vec![f.hp_per_model; f.models as usize];
        f.current_model_hp = f.hp_per_model;
    }
}

fn quiet(w: &mut SimWorld, id: SquadId) {
    w.squads.get_mut(&id).unwrap().hold_fire = true;
}

fn rich(w: &mut SimWorld, player: usize) {
    let p = &mut w.players[player];
    p.resources.manpower = 5000.0;
    p.resources.munitions = 2000.0;
    p.resources.fuel = 2000.0;
    p.popcap_max = 100;
}

fn stand(w: &mut SimWorld, owner: PlayerId, kind: BuildingKind, x: f32, z: f32) -> BuildingId {
    let id = w.next_building_id;
    w.next_building_id += 1;
    let team = w.players[owner as usize].team;
    w.buildings.push(PlacedBuilding {
        id,
        owner,
        team,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: building_max_hp(kind),
        max_hp: building_max_hp(kind),
        fire_cooldown: 0.0,
        build_progress: 1.0,
        build_time_secs: 1.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    id
}

fn enemy_of(army: Faction) -> &'static str {
    match army {
        Faction::Okw | Faction::Wehrmacht => "conscript_squad_mp",
        _ => "volksgrenadier_squad_mp",
    }
}

// ---- King Tiger ------------------------------------------------------------------------------

/// Every OKW player may call the King Tiger once the Battlegroup, Mechanized and Schwerer
/// Panzer headquarters stand. It was not on any card at all.
#[test]
fn three_headquarters_bring_the_king_tiger() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    rich(&mut w, 0);
    let call = [SimCommand::ProduceRetail { sbps: KING_TIGER.into() }];
    let tigers = |w: &SimWorld| -> Vec<SquadId> {
        w.squads.values().filter(|s| s.retail_squad == KING_TIGER).map(|s| s.id).collect()
    };
    if !w.has_building(0, BuildingKind::Hq) {
        stand(&mut w, 0, BuildingKind::Hq, -80.0, 0.0);
    }
    assert!(building_roster(Faction::Okw, BuildingKind::Hq).iter().any(|u| u.sbps == KING_TIGER));
    for (i, kind) in KING_TIGER_HEADQUARTERS.into_iter().enumerate() {
        assert_eq!(w.king_tiger_block(0), Some(KingTigerBlock::NeedsHeadquarters(kind)));
        w.apply_commands(0, &call);
        assert!(tigers(&w).is_empty(), "{kind:?} is missing");
        stand(&mut w, 0, kind, -60.0, 30.0 * i as f32);
    }
    assert_eq!(w.king_tiger_block(0), None);
    assert!(w.roster_unit_unlocked(0, roster_unit(KING_TIGER).unwrap()));
    // The other army has no such call-in, whatever it builds.
    assert_eq!(w.king_tiger_block(1), Some(KingTigerBlock::NotOffered));

    // Too poor, it costs nothing and brings nothing.
    w.players[0].resources.fuel = 200.0;
    w.apply_commands(0, &call);
    assert!(tigers(&w).is_empty());
    rich(&mut w, 0);
    let before = w.players[0].resources.clone();
    w.apply_commands(0, &call);
    let id = tigers(&w)[0];
    let after = &w.players[0].resources;
    assert_eq!((before.manpower - after.manpower, before.fuel - after.fuel), (720.0, 270.0));
    assert!(w.buildings.iter().all(|b| b.production_queue.is_empty()), "called, not trained");
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    secs(&mut w, 8.0);
    let sq = &w.squads[&id];
    assert!(dist_sq(x, z, sq.x, sq.z) > 25.0, "it drives on from the map edge");

    // One at a time; the recharge starts when it is gone.
    assert_eq!(w.king_tiger_block(0), Some(KingTigerBlock::SuperHeavyInField));
    w.apply_commands(0, &call);
    assert_eq!(tigers(&w).len(), 1);
    w.squads.remove(&id);
    w.step();
    let Some(KingTigerBlock::Recharging(left)) = w.king_tiger_block(0) else {
        panic!("{:?}", w.king_tiger_block(0))
    };
    assert!(left > KING_TIGER_RECHARGE_SECS - 1.0, "{left}");
    w.players[0].ability_cooldowns.clear();
    assert_eq!(w.king_tiger_block(0), None);
    // A headquarters lost closes the call-in again.
    w.buildings.retain(|b| b.kind != BuildingKind::SupportDepot);
    assert_eq!(
        w.king_tiger_block(0),
        Some(KingTigerBlock::NeedsHeadquarters(BuildingKind::SupportDepot))
    );
}

// ---- Prioritize Vehicles ---------------------------------------------------------------------

/// The Jagdpanzer IV's button says Prioritize Vehicles and is lit while it is on. It read Free
/// Fire and was lit the wrong way round from every other tank's.
#[test]
fn the_jagdpanzer_has_prioritize_vehicles_and_keeps_its_shells_for_them() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    let jp = spawn(&mut w, &l, 0, "jagdpanzer_tank_destroyer_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let button = |w: &SimWorld| {
        let a = w
            .squad_retail_abilities(jp)
            .into_iter()
            .find(|a| a.spec.archetype == AbilityArchetype::Prioritize)
            .expect("the toggle");
        let on = w.ability_is_on(&w.squads[&jp], &a.spec);
        (a.spec, on)
    };
    let (spec, on) = button(&w);
    assert_eq!((spec.display_name.as_str(), on), ("Prioritize Vehicles", false));
    let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 22.0, PI).unwrap();
    quiet(&mut w, foe);
    let shots = |w: &mut SimWorld| {
        let mut n = 0;
        for _ in 0..12 * SIM_TICK_HZ {
            w.step();
            heal(w, foe);
            n += w.last_shots.iter().filter(|s| s.team == 0 && s.is_cannon).count();
        }
        n
    };
    let press = [SimCommand::ActivateSquadAbility {
        squad_id: jp,
        ability_stem: spec.stem.clone(),
        target_x: 0.0,
        target_z: 0.0,
        target_squad: None,
        end_x: None,
        end_z: None,
    }];
    assert!(shots(&mut w) > 0, "switched off, it shoots at infantry");
    w.apply_commands(0, &press);
    assert!(w.squads[&jp].prioritize_vehicles && button(&w).1);
    secs(&mut w, 1.0);
    assert_eq!(shots(&mut w), 0, "no shell for infantry");
}

/// With the button on no main gun fires at infantry of its own accord: standing, on an
/// attack-move or shot at. The machine guns beside it still do.
#[test]
fn no_gun_that_prioritizes_vehicles_fires_at_infantry() {
    let Some(l) = live() else { return };
    let stems: Vec<(Faction, String)> = l
        .db
        .squad_kits
        .values()
        .filter(|k| {
            k.abilities.iter().any(|a| {
                a.archetype == AbilityArchetype::Prioritize
                    && (a.display_name == "Prioritize Vehicles" || a.stem.contains("free_fire"))
            })
        })
        .filter_map(|k| Some((squad_kits::faction_of_code(&k.faction)?, k.sbps.clone())))
        .collect();
    assert!(stems.len() > 30, "{}", stems.len());
    for (army, stem) in stems {
        for attack_move in [false, true] {
            let mut w = field(&l, army);
            let Some(id) = spawn(&mut w, &l, 0, &stem, 0.0, 0.0, 0.0) else { continue };
            let foe = spawn(&mut w, &l, 1, enemy_of(army), 0.0, 22.0, PI).unwrap();
            w.squads.get_mut(&id).unwrap().prioritize_vehicles = true;
            if attack_move {
                w.apply_commands(0, &[SimCommand::AttackMove { squad_id: id, x: 0.0, z: 12.0 }]);
            }
            for _ in 0..12 * SIM_TICK_HZ {
                w.step();
                heal(&mut w, foe);
                heal(&mut w, id);
                let gun = w.last_shots.iter().find(|s| s.team == 0 && s.is_cannon);
                assert!(
                    gun.is_none(),
                    "{stem} fires {gun:?} at infantry (attack-move {attack_move})"
                );
            }
        }
    }
}

// ---- white phosphorus ------------------------------------------------------------------------

/// White phosphorus wears soldiers down to a sliver of health and slows them to a crawl, and
/// kills nobody.
#[test]
fn white_phosphorus_drains_and_slows_but_does_not_kill() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::UsForces);
    let foe = spawn(&mut w, &l, 1, "volksgrenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let source = DamageSource::labeled(0, "Pack Howitzer", SquadRole::Mortar, true);
    for at in [-1.0, 1.0] {
        w.m50_light_phosphorus(0.0, at, 0, 3.75, &source);
    }
    let men = w.squads[&foe].models;
    let full = w.squads[&foe].hp_per_model;
    secs(&mut w, 3.0);
    let mean = |w: &SimWorld| w.squads[&foe].model_hps.iter().sum::<f32>() / men as f32;
    assert!(mean(&w) < full - 15.0, "it drains fast: {}", mean(&w));
    secs(&mut w, 13.0);
    let sq = &w.squads[&foe];
    assert_eq!(sq.models, men, "nobody dies of it");
    assert!(sq.model_hps.iter().all(|&h| h > 0.0 && h <= full * 0.06), "{:?}", sq.model_hps);
    // Out through the cloud at a fraction of the usual pace.
    let pace = |w: &mut SimWorld, id: SquadId, s: f32| {
        let was = (w.squads[&id].x, w.squads[&id].z);
        w.apply_commands(1, &[SimCommand::Move { squad_id: id, x: 0.0, z: 40.0, facing: None }]);
        secs(w, 1.0);
        let from = (w.squads[&id].x, w.squads[&id].z);
        secs(w, s);
        let _ = was;
        dist_sq(from.0, from.1, w.squads[&id].x, w.squads[&id].z).sqrt() / s
    };
    let slow = pace(&mut w, foe, 1.5);
    let mut clear = field(&l, Faction::UsForces);
    let free = spawn(&mut clear, &l, 1, "volksgrenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let usual = pace(&mut clear, free, 1.5);
    assert!(slow < 0.45 * usual, "{slow} of {usual} m/s");
}

// ---- salvage ---------------------------------------------------------------------------------

fn lie(w: &mut SimWorld, id: u32, role: SquadRole, x: f32, z: f32) {
    w.dropped_weapons.push(DroppedWeapon {
        id,
        role,
        faction: Faction::Soviet,
        x,
        z,
        hp: 80.0,
        max_hp: 80.0,
        yaw: 0.0,
        display_name: "ZiS-3".into(),
        weapon: None,
        retail_squad: "m1942_zis-3_76mm_at_gun_squad_mp".into(),
    });
}

/// The OKW Salvage button is aimed at the ground and takes the wreck or the uncrewed gun
/// there: 5 fuel for either. It asked for a friendly unit, and guns could not be taken.
#[test]
fn salvage_takes_wrecks_and_weapons_without_a_crew() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    let sturm = spawn(&mut w, &l, 0, "assault_pioneer_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let mate = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 3.0, 0.0, 0.0).unwrap();
    let spec = w
        .squad_retail_abilities(sturm)
        .into_iter()
        .map(|a| a.spec)
        .find(|a| a.stem == "pioneer_volks_salvage")
        .unwrap();
    assert_eq!(spec.target_mode, squad_kits::AbilityTargetMode::GroundPoint);
    let press = |x: f32, z: f32| {
        [SimCommand::ActivateSquadAbility {
            squad_id: sturm,
            ability_stem: spec.stem.clone(),
            target_x: x,
            target_z: z,
            target_squad: Some(mate),
            end_x: None,
            end_z: None,
        }]
    };
    // Nothing there but a friendly squad.
    w.apply_commands(0, &press(3.0, 0.0));
    assert!(w.salvage_progress(sturm).is_none());
    for role in [SquadRole::AtGun, SquadRole::Mortar, SquadRole::MachineGun] {
        let id = 9000 + role as u32;
        lie(&mut w, id, role, 0.0, 14.0);
        let fuel = |w: &SimWorld| w.players[0].resources.fuel;
        w.apply_commands(0, &press(1.0, 14.0));
        assert_eq!(w.salvage_progress(sturm).map(|p| p.0), Some(id), "{role:?}");
        let mut paid = 0.0f32;
        for _ in 0..25 * SIM_TICK_HZ {
            let was = fuel(&w);
            w.step();
            paid = paid.max(fuel(&w) - was);
        }
        assert!(w.dropped_weapons.is_empty(), "{role:?} is taken apart");
        assert!((5.0..5.5).contains(&paid), "{role:?} pays {paid}");
    }
    // Wehrmacht Pioneers take hulls only (`wrecked_vehicle`).
    let mut w = field(&l, Faction::Wehrmacht);
    let pio = spawn(&mut w, &l, 0, "pioneer_squad_mp", 0.0, 0.0, 0.0).unwrap();
    lie(&mut w, 9001, SquadRole::AtGun, 0.0, 5.0);
    w.apply_commands(0, &[SimCommand::SalvageWreck { squad_id: pio, wreck_id: 9001 }]);
    assert!(w.salvage_progress(pio).is_none());
}

// ---- Forward Retreat --------------------------------------------------------------------------

/// A forward retreat point costs its owner's infantry x1.75 on every replacement, wherever it
/// stands, and only while the point is on.
#[test]
fn a_forward_retreat_point_slows_reinforcement_while_it_is_on() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    rich(&mut w, 0);
    for p in &mut w.points {
        p.owner_team = Some(0);
    }
    stand(&mut w, 0, BuildingKind::Barracks, 0.0, 0.0);
    let volks = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 12.0, 0.0, 0.0).unwrap();
    w.players[0].building_techs.insert(BuildingTech::OkwRetreatPoint);
    let wait = |w: &mut SimWorld, on: bool| -> Vec<u32> {
        w.apply_commands(0, &[SimCommand::SetForwardRetreat { enabled: on }]);
        let sq = w.squads.get_mut(&volks).unwrap();
        sq.models = sq.max_models - 2;
        sq.model_hps.truncate(sq.models as usize);
        let order = SimCommand::Reinforce { squad_id: volks };
        w.apply_commands(0, &[order.clone(), order]);
        let mut arrivals = Vec::new();
        let mut had = w.squads[&volks].models;
        for t in 1..60 * SIM_TICK_HZ {
            w.step();
            if w.squads[&volks].models > had {
                had = w.squads[&volks].models;
                arrivals.push(t - arrivals.iter().sum::<u32>());
            }
        }
        arrivals
    };
    let usual = wait(&mut w, false);
    let slow = wait(&mut w, true);
    assert_eq!((usual.len(), slow.len()), (2, 2));
    for (u, s) in usual.iter().zip(&slow) {
        let ratio = *s as f32 / *u as f32;
        assert!((ratio - 1.75).abs() < 0.08, "{u} and {s} ticks: x{ratio}");
    }
}

// ---- For the Fatherland -------------------------------------------------------------------------

/// For the Fatherland protects only on supplied ground of its own side, and asks again all the
/// time: a point lost takes it away, walking home brings it back.
#[test]
fn for_the_fatherland_follows_the_ground() {
    let Some(l) = live() else { return };
    let mut w = crate::movement::infantry_gait_tests::live_world(&l, "langres", 7, |i| {
        if i % 2 == 0 { Faction::Okw } else { Faction::Soviet }
    });
    w.continue_after_victory = true;
    for p in &mut w.points {
        p.owner_team = Some(0);
    }
    // An ordinary point well away from the base.
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let far = w
        .points
        .iter()
        .filter(|p| p.kind != PointKind::Victory)
        .max_by(|a, b| dist_sq(a.x, a.z, hx, hz).total_cmp(&dist_sq(b.x, b.z, hx, hz)))
        .map(|p| (p.id, p.x, p.z))
        .unwrap();
    let man = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", far.1 + 3.0, far.2, 0.0).unwrap();
    let base = w.squads[&man].vet_mods().received_accuracy_mult;
    w.m72_start_card(0, "for_the_father_land", 45.0);
    let own = |w: &mut SimWorld, team: Option<TeamId>| {
        w.points.iter_mut().find(|p| p.id == far.0).unwrap().owner_team = team;
        secs(w, 0.5);
        w.squads[&man].vet_mods().received_accuracy_mult / base
    };
    for (team, kept) in [(Some(0), 0.65), (None, 1.0), (Some(0), 0.65), (Some(1), 1.0)] {
        let got = own(&mut w, team);
        assert!((got - kept).abs() < 0.001, "held by {team:?}: x{got}");
    }
    crate::abilities::execution_audit_tests::put(&mut w, man, hx + 12.0, hz, 0.0);
    secs(&mut w, 0.5);
    let got = w.squads[&man].vet_mods().received_accuracy_mult / base;
    assert!((got - 0.65).abs() < 0.001, "at home: x{got}");
}

// ---- leFH 18 ------------------------------------------------------------------------------------

/// Both leFH 18s have their barrage and the Airburst Barrage and no Direct Fire. A gun fresh off
/// its emplacement may fire at once, and recharges afterwards.
#[test]
fn a_lefh_18_is_ready_when_it_is_fielded() {
    let Some(l) = live() else { return };
    for (army, stem) in [
        (Faction::Wehrmacht, "howitzer_105mm_le_fh18_artillery_mp"),
        (Faction::Okw, "okw_howitzer_105mm_le_fh18_artillery_mp"),
    ] {
        let mut w = field(&l, army);
        let gun = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        let locks = |w: &SimWorld| -> Vec<(String, Option<AbilityLockReason>)> {
            w.squad_retail_abilities(gun).into_iter().map(|a| (a.spec.stem, a.locked_reason)).collect()
        };
        let (he, burst) = ("howitzer_105mm_barrage_ability_mp", "howitzer_105mm_airburst_barrage_ability_mp");
        assert_eq!(locks(&w), [(he.into(), None), (burst.into(), Some(AbilityLockReason::Vet(1)))]);
        // The answering stance of a built gun leaves its button alone.
        w.m23.counter_battery.insert(
            gun,
            crate::construction::engineer_constructions::EMPLACEMENT_COUNTER_BATTERY_STEM.into(),
        );
        assert_eq!(locks(&w)[0].1, None, "{stem}");
        w.apply_commands(
            0,
            &[SimCommand::ActivateSquadAbility {
                squad_id: gun,
                ability_stem: he.into(),
                target_x: 0.0,
                target_z: 90.0,
                target_squad: None,
                end_x: None,
                end_z: None,
            }],
        );
        secs(&mut w, 1.0);
        assert_eq!(locks(&w)[0].1, Some(AbilityLockReason::Cooldown), "{stem}");
    }
}

// ---- booby traps --------------------------------------------------------------------------------

/// A trap under a capture point takes 15 s. Called off before that, its price comes back and it
/// may be started again at once; finished, it stays paid for.
#[test]
fn an_interrupted_booby_trap_is_paid_back() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    rich(&mut w, 0);
    for p in &mut w.points {
        p.owner_team = Some(0);
    }
    let (px, pz) = (w.points[0].x, w.points[0].z);
    let storm = spawn(&mut w, &l, 0, "stormtrooper_squad_mp", px + 1.0, pz, 0.0).unwrap();
    let stem = "stormtrooper_booby_trap";
    let price = w.squad_kit(&w.squads[&storm]).unwrap().ability(stem).unwrap().cost_mun;
    assert_eq!(price, 40.0);
    let press = SimCommand::ActivateSquadAbility {
        squad_id: storm,
        ability_stem: stem.into(),
        target_x: px,
        target_z: pz,
        target_squad: None,
        end_x: None,
        end_z: None,
    };
    let ready = |w: &SimWorld| {
        w.squad_retail_abilities(storm).iter().any(|a| a.spec.stem == stem && a.locked_reason.is_none())
    };
    for order in [
        SimCommand::Stop { squad_id: storm },
        SimCommand::Move { squad_id: storm, x: px + 2.0, z: pz, facing: None },
        SimCommand::Retreat { squad_id: storm },
    ] {
        crate::abilities::execution_audit_tests::put(&mut w, storm, px + 1.0, pz, 0.0);
        w.squads.get_mut(&storm).unwrap().retreating = false;
        let had = w.players[0].resources.munitions;
        w.apply_commands(0, std::slice::from_ref(&press));
        assert_eq!(w.players[0].resources.munitions, had - price);
        assert!(!ready(&w));
        for _ in 0..10 * SIM_TICK_HZ {
            w.players[0].resources.munitions = had - price;
            w.step();
        }
        // A second press changes nothing.
        w.apply_commands(0, std::slice::from_ref(&press));
        let done = w.trap_being_laid(storm).expect("still at it").2;
        assert!((0.6..0.75).contains(&done), "{done}");
        w.apply_commands(0, std::slice::from_ref(&order));
        let back = w.players[0].resources.munitions - had;
        assert!((0.0..1.0).contains(&back), "{order:?} leaves {back}");
        assert!(ready(&w) && w.trap_being_laid(storm).is_none(), "{order:?}");
        assert_eq!(w.point_traps_of(0).count(), 0);
    }
    crate::abilities::execution_audit_tests::put(&mut w, storm, px + 1.0, pz, 0.0);
    w.squads.get_mut(&storm).unwrap().retreating = false;
    w.apply_commands(0, &[press]);
    secs(&mut w, 14.5);
    assert_eq!(w.point_traps_of(0).count(), 0, "not yet");
    secs(&mut w, 1.0);
    assert_eq!(w.point_traps_of(0).count(), 1);
    assert!(!ready(&w));
}

// ---- turrets ----------------------------------------------------------------------------

/// The bearing of `id`'s turret off its hull (rad).
fn turret_off(w: &SimWorld, id: SquadId) -> f32 {
    let sq = &w.squads[&id];
    crate::wrap_angle(sq.turret_yaw - sq.facing_yaw)
}

/// The turret comes round to the enemy while the gun is loading, and the gun stays silent.
#[test]
fn a_turret_turns_while_the_gun_loads() {
    let Some(l) = live() else { return };
    for (army, stem, enemy) in [
        (Faction::Soviet, "t_34_76_squad_mp", "panzer_iv_squad_mp"),
        (Faction::Wehrmacht, "panzer_iv_squad_mp", "t_34_76_squad_mp"),
    ] {
        let mut w = field(&l, army);
        let tank = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        let foe = spawn(&mut w, &l, 1, enemy, 25.0, 0.0, 0.0).unwrap();
        quiet(&mut w, foe);
        w.squads.get_mut(&tank).unwrap().shot_cooldown = 5.0;
        let mut on_target = None;
        let mut first_shot = None;
        for n in 1..=8 * SIM_TICK_HZ {
            w.step();
            let fired = w.last_shots.iter().any(|s| s.team == 0 && s.is_cannon);
            if fired {
                first_shot.get_or_insert(n);
            }
            if (turret_off(&w, tank) - PI / 2.0).abs() < 0.05 {
                on_target.get_or_insert(n);
            }
        }
        let (on, shot) = (on_target.expect("laid"), first_shot.expect("fired"));
        assert!(on < 5 * SIM_TICK_HZ, "{stem}: laid after {on} ticks");
        assert!((38..=44).contains(&shot), "{stem}: the first shot after {shot} ticks");
    }
}

/// A T-34 that saves its shells for vehicles still turns its coaxial gun on infantry beside it.
#[test]
fn a_tank_saving_its_shells_turns_its_coaxial_gun_on_infantry() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Soviet);
    let tank = spawn(&mut w, &l, 0, "t_34_76_squad_mp", 0.0, 0.0, PI / 2.0).unwrap();
    let men = spawn(&mut w, &l, 1, "volksgrenadier_squad_mp", 0.0, 18.0, PI).unwrap();
    w.squads.get_mut(&tank).unwrap().prioritize_vehicles = true;
    quiet(&mut w, men);
    let (mut coax, mut shells) = (0, 0);
    for _ in 0..15 * SIM_TICK_HZ {
        w.step();
        // One row a tick for as long as a burst lasts (issue #98): its first is the burst.
        coax += w
            .last_shots
            .iter()
            .enumerate()
            .filter(|(i, s)| {
                s.weapon_stem.as_str().contains("coaxial_vehicle_turret")
                    && !w.last_burst_rounds.iter().any(|r| r.shot_index == *i && r.follow_up)
            })
            .count();
        shells += w.last_shots.iter().filter(|s| s.team == 0 && s.is_cannon).count();
        heal(&mut w, men);
    }
    assert!(coax >= 2, "{coax} bursts");
    assert_eq!(shells, 0);
}

/// With nobody left to shoot the turret waits a few seconds and goes back to the front, slowly.
#[test]
fn an_idle_turret_returns_to_the_front() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    let tank = spawn(&mut w, &l, 0, "panzer_iv_squad_mp", 0.0, 0.0, 0.0).unwrap();
    w.squads.get_mut(&tank).unwrap().turret_yaw = PI / 2.0;
    secs(&mut w, 3.5);
    assert!((turret_off(&w, tank) - PI / 2.0).abs() < 1e-4, "too early");
    let full = w.squads[&tank].turret_traverse_rad_per_sec() * SIM_DT;
    let mut steps = 0;
    while turret_off(&w, tank).abs() > 1e-4 {
        let before = turret_off(&w, tank);
        w.step();
        assert!((before - turret_off(&w, tank)).abs() <= full * 0.51);
        steps += 1;
        assert!(steps < 30 * SIM_TICK_HZ, "never");
    }
    // It stays there when the hull turns.
    w.apply_commands(0, &[SimCommand::Move { squad_id: tank, x: 30.0, z: 0.0, facing: None }]);
    secs(&mut w, 12.0);
    assert!(turret_off(&w, tank).abs() < 0.1, "{}", turret_off(&w, tank));
}

/// Told to shoot another squad, a tank turns on it at once and an anti-tank gun's crew takes
/// the gun up at once, however lately it turned for the one before.
#[test]
fn an_attack_order_switches_the_target_at_once() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Wehrmacht);
    let tank = spawn(&mut w, &l, 0, "panzer_iv_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let gun = spawn(&mut w, &l, 0, "pak40_75mm_at_gun_squad_mp", 0.0, -12.0, 0.0).unwrap();
    let foes: Vec<SquadId> = [(32.0, -6.0), (-32.0, -6.0)]
        .into_iter()
        .map(|(x, z)| {
            let id = spawn(&mut w, &l, 1, "t_34_76_squad_mp", x, z, 0.0).unwrap();
            quiet(&mut w, id);
            id
        })
        .collect();
    secs(&mut w, 6.0);
    for &target_id in &[foes[0], foes[1], foes[0]] {
        for squad_id in [tank, gun] {
            w.apply_commands(0, &[SimCommand::AttackSquad { squad_id, target_id }]);
        }
        let side = if target_id == foes[0] { 1.0 } else { -1.0 };
        let was = w.squads[&tank].turret_yaw;
        for n in 0..5 * SIM_TICK_HZ {
            w.step();
            for &f in &foes {
                heal(&mut w, f);
            }
            if n == 2 {
                let turned = crate::wrap_angle(w.squads[&tank].turret_yaw - was).abs();
                let there = (w.squads[&tank].turret_yaw.psin() - side).abs() < 0.1;
                assert!(turned > 0.05 || there, "the turret waits ({turned})");
                let g = &w.squads[&gun];
                let bears = (g.facing_yaw.psin() - side).abs() < 0.2;
                assert!(bears || g.setup_progress < 1.0, "the gun waits");
            }
        }
        assert_eq!(w.squads[&tank].focus_target, Some(target_id));
        let g = &w.squads[&gun];
        assert!((g.facing_yaw.psin() - side).abs() < 0.2, "the gun looks at it: {}", g.facing_yaw);
    }
}

/// Emergency War Speed belongs to Specialization: Hammer. A Churchill, which Anvil brings, has
/// no such button; a Cromwell has it once its army chose Hammer.
#[test]
fn war_speed_comes_with_hammer_only() {
    let Some(l) = live() else { return };
    for (tech, has_it) in [
        (None, false),
        (Some(BuildingTech::BritishAnvilSpec), false),
        (Some(BuildingTech::BritishHammerSpec), true),
    ] {
        let mut w = field(&l, Faction::British);
        if let Some(t) = tech {
            w.players[0].building_techs.insert(t);
        }
        for stem in ["churchill_default_squad_mp", "churchill_crocodile_mp", "cromwell_mk4_75mm_squad_mp"] {
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            let views = w.squad_retail_abilities(id);
            let speed = views.iter().find(|a| a.spec.stem == "tune_up_bonus_mp").expect("in its kit");
            assert_eq!(w.ability_displayed(&w.squads[&id], &speed.spec), has_it, "{stem} with {tech:?}");
            assert_eq!(speed.locked_reason.is_none(), has_it, "{stem} with {tech:?}");
            w.squads.remove(&id);
        }
    }
}

/// Hammer swaps the Royal Engineers' Repair for the one that tunes a tank up: always one
/// button, and it works.
#[test]
fn hammer_leaves_the_engineers_one_repair_button() {
    let Some(l) = live() else { return };
    for stem in ["sapper_squad_mp", "sapper_squad_recovery_mp"] {
        for hammer in [false, true] {
            let mut w = field(&l, Faction::British);
            if hammer {
                w.players[0].building_techs.insert(BuildingTech::BritishHammerSpec);
            }
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            let shown: Vec<_> = w
                .squad_retail_abilities(id)
                .into_iter()
                .filter(|v| v.spec.stem.starts_with("brit_repair") && w.ability_displayed(&w.squads[&id], &v.spec))
                .collect();
            assert_eq!(shown.len(), 1, "{stem}, Hammer {hammer}");
            assert_eq!(shown[0].spec.stem.contains("_ews_"), hammer, "{stem}");
            assert_eq!(shown[0].locked_reason, None, "{stem}, Hammer {hammer}");
        }
    }
}

/// Told to stand on the target of a Walking Stuka, the AI's men learn of it when the first
/// rocket leaves the rails, not while it turns and raises them.
#[test]
fn nobody_dodges_a_barrage_before_the_first_rocket() {
    let Some(l) = live() else { return };
    let mut w = field(&l, Faction::Okw);
    rich(&mut w, 0);
    let stuka = spawn(&mut w, &l, 0, "sdkfz_251_wurfrahmen_40_halftrack_squad_mp", 0.0, -60.0, 0.0).unwrap();
    let men = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 30.0, PI).unwrap();
    quiet(&mut w, men);
    let team = w.players[1].team;
    let ab = w
        .squad_retail_abilities(stuka)
        .into_iter()
        .find(|a| a.spec.archetype == AbilityArchetype::BarrageCreeping)
        .expect("its barrage");
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: stuka,
            ability_stem: ab.spec.stem.clone(),
            target_x: 0.0,
            target_z: 20.0,
            target_squad: None,
            end_x: Some(0.0),
            end_z: Some(40.0),
        }],
    );
    let (mut aiming, mut warned_at, mut fired_at) = (0, None, None);
    for n in 0..20 * SIM_TICK_HZ {
        w.step();
        let left = w.last_shots.iter().any(|s| s.team == 0)
            || w.m23.barrages.iter().any(|b| b.shells_remaining < b.shells_total);
        if left {
            fired_at.get_or_insert(n);
        }
        if !w.seen_artillery_zones(team).is_empty() {
            warned_at.get_or_insert(n);
        }
        aiming += u32::from(fired_at.is_none());
    }
    let (warned, fired) = (warned_at.expect("they hear it"), fired_at.expect("it fires"));
    assert!(aiming > SIM_TICK_HZ, "it aims first: {aiming} ticks");
    assert!(warned >= fired && warned <= fired + 1, "warned at {warned}, fired at {fired}");
}

/// One order is enough for an OKW headquarters truck: it drives there round whatever is in its
/// way, turns to the ordered bearing and sets up. Sent elsewhere on the way it is paid back.
#[test]
fn a_supply_truck_drives_turns_and_sets_up_on_one_order() {
    let Some(l) = live() else { return };
    for change_of_mind in [false, true] {
        let mut w = crate::movement::infantry_gait_tests::live_world(&l, "langres", 5, |i| {
            if i == 0 { Faction::Okw } else { Faction::Soviet }
        });
        w.continue_after_victory = true;
        rich(&mut w, 0);
        for p in &mut w.points {
            p.owner_team = Some(0);
        }
        let (hx, hz) = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).expect("a headquarters");
        let truck = spawn(&mut w, &l, 0, "sws_halftrack_squad_mp", hx, hz, 0.0).unwrap();
        secs(&mut w, 1.0);
        let kind = BuildingKind::Barracks;
        let (mp, fuel) = (w.players[0].resources.manpower, w.players[0].resources.fuel);
        // The farthest clear spot within 70 m, behind the truck as likely as not.
        let mut site = None;
        for i in 0..64 {
            let (a, r) = (i as f32 * PI / 8.0, 70.0 - (i / 16) as f32 * 9.0);
            let (x, z) = (hx + r * a.psin(), hz + r * a.pcos());
            w.apply_commands(0, &[SimCommand::SendSwsTruck { squad_id: truck, kind, x, z, yaw: 1.0 }]);
            if !w.sws_dispatches().is_empty() {
                site = Some((x, z));
                break;
            }
        }
        let (x, z) = site.expect("somewhere to set up");
        assert!(w.players[0].resources.fuel < fuel || w.players[0].resources.manpower < mp, "paid");
        if change_of_mind {
            secs(&mut w, 2.0);
            w.apply_commands(0, &[SimCommand::Move { squad_id: truck, x: hx, z: hz, facing: None }]);
            assert!(w.sws_dispatches().is_empty());
            let r = &w.players[0].resources;
            assert!(r.manpower >= mp && r.fuel >= fuel, "paid back");
            continue;
        }
        let up = |w: &SimWorld| w.buildings.iter().find(|b| b.owner == 0 && b.kind == kind).map(|b| (b.x, b.z, b.yaw));
        for _ in 0..90 * SIM_TICK_HZ {
            w.step();
            if up(&w).is_some() {
                break;
            }
        }
        let (bx, bz, yaw) = up(&w).expect("it set up on one order");
        assert!(dist_sq(bx, bz, x, z) < 4.0 * 4.0, "at {bx} {bz}, not {x} {z}");
        assert!(crate::wrap_angle(yaw - 1.0).abs() < 0.1, "looks {yaw}");
    }
}

/// Jäger Light Infantry and the Goliath are camouflaged in cover alone; snipers and Commandos
/// keep it for a moment on the way to the next piece of cover.
#[test]
fn cover_camouflage_goes_with_the_cover_or_a_moment_later() {
    let Some(l) = live() else { return };
    for (army, stem, grace) in [
        (Faction::Okw, "jaeger_light_infantry_recon_squad_mp", 0.0),
        (Faction::Okw, "goliath_mp", 0.0),
        (Faction::Soviet, "sniper_team_mp", 2.0),
        (Faction::British, "commando_squad_mp", 3.0),
    ] {
        let mut w = field(&l, army);
        let at = |w: &mut SimWorld, id, x| crate::abilities::execution_audit_tests::put(w, id, x, 0.0, 0.0);
        w.add_crater(0.0, 0.0, 3.0, 0.5, false);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        secs(&mut w, 1.0);
        assert!(w.squads[&id].stealthed, "{stem} in a crater");
        at(&mut w, id, 20.0);
        let mut kept = 0;
        for _ in 0..6 * SIM_TICK_HZ {
            w.step();
            if !w.squads[&id].stealthed {
                break;
            }
            kept += 1;
        }
        let kept = kept as f32 * SIM_DT;
        assert!((kept - grace).abs() <= 0.26, "{stem} keeps it {kept} s, not {grace}");
    }
}

/// A Goliath in cover is found from 10 m, by a minesweeper from 25 m.
#[test]
fn a_minesweeper_finds_a_goliath_from_afar() {
    let Some(l) = live() else { return };
    for (gap, sweeper, seen) in [(18.0, false, false), (18.0, true, true), (8.0, false, true), (30.0, true, false)] {
        let mut w = field(&l, Faction::Okw);
        w.add_crater(0.0, 0.0, 3.0, 0.5, false);
        let goliath = spawn(&mut w, &l, 0, "goliath_mp", 0.0, 0.0, 0.0).unwrap();
        let men = spawn(&mut w, &l, 1, "combat_engineer_squad_mp", gap, 0.0, -PI / 2.0).unwrap();
        quiet(&mut w, men);
        w.squads.get_mut(&men).unwrap().has_minesweeper = sweeper;
        secs(&mut w, 1.0);
        let team = w.players[1].team;
        assert_eq!(w.is_squad_visible_to_team(goliath, team), seen, "{gap} m, sweeper {sweeper}");
    }
}
