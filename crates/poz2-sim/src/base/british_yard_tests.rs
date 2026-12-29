//! Milestone 83 lane B gates (BUG-470, BUG-471): the British base faces the enemy with its
//! racks and guns in front, and the racks hand out their weapons end to end.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::match_play::voice_triggers::{ResourceDeniedKind, VoiceTriggerEvent};

fn steps(w: &mut SimWorld, n: usize) {
    for _ in 0..n {
        w.step();
    }
}

fn rich(w: &mut SimWorld) {
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 5000.0;
        p.resources.fuel = 5000.0;
        p.popcap_max = 500;
    }
}

fn open_world() -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 83,
            players: vec![(0, Faction::British), (1, Faction::Wehrmacht)],
        },
    );
    rich(&mut w);
    w.players[0].unlocked_weapon_racks = true;
    w.step();
    w
}

fn squad(w: &mut SimWorld, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(0, role).expect("spawned");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.desired_facing = None;
    id
}

/// `pid`'s HQ: centre and forward unit vector.
fn hq_forward(w: &SimWorld, pid: PlayerId) -> (f32, f32, f32, f32) {
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == pid && b.kind == BuildingKind::Hq)
        .expect("an HQ");
    (hq.x, hq.z, hq.yaw.psin(), hq.yaw.pcos())
}

fn upgrade(w: &mut SimWorld, id: SquadId, up: SquadUpgrade) {
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquad {
            squad_id: id,
            upgrade: up,
        }],
    );
}

/// Steps until `done` holds or `secs` pass; whether it held.
fn run_until(w: &mut SimWorld, secs: u32, done: impl Fn(&SimWorld) -> bool) -> bool {
    for _ in 0..(secs * SIM_TICK_HZ) {
        w.step();
        if done(w) {
            return true;
        }
    }
    false
}

fn carried(w: &SimWorld, id: SquadId, up: SquadUpgrade) -> u32 {
    w.squads[&id]
        .slot_weapons
        .iter()
        .filter(|s| s.upgrade == Some(up))
        .map(|s| s.carriers)
        .sum()
}

// ---------------------------------------------------------------------------------------
// BUG-470: the base faces the enemy, racks and guns in front
// ---------------------------------------------------------------------------------------

/// The racks stand in the HQ's front yard (enemy side) and each 25-pounder on the enemy side
/// of its own command post, the racks between the two guns and clear of them.
#[test]
fn bug470_racks_and_guns_stand_in_front_toward_the_enemy() {
    let mut w = open_world();
    let (hx, hz, fx, fz) = hq_forward(&w, 0);
    let (rx, rz) = (fz, -fx);
    let frame = |x: f32, z: f32| {
        let (dx, dz) = (x - hx, z - hz);
        (dx * rx + dz * rz, dx * fx + dz * fz)
    };
    // The HQ faces the enemy HQ.
    let (ex, ez) = (w.players[1].hq_x, w.players[1].hq_z);
    assert!((ex - hx) * fx + (ez - hz) * fz > 0.0, "HQ faces the enemy");
    for r in w.british_weapon_racks(0) {
        let want = if r.weapon == SquadUpgrade::Bren {
            crate::base::british_base::BRITISH_BREN_RACK_PAD
        } else {
            crate::base::british_base::BRITISH_PIAT_RACK_PAD
        };
        let (s, f) = frame(r.x, r.z);
        assert!(
            (s - want.0).abs() < 0.05 && (f - want.1).abs() < 0.05,
            "{:?} rack at ({s:.1}, {f:.1})",
            r.weapon
        );
        assert!(f > 0.0, "{:?} rack on the enemy side", r.weapon);
    }
    // Raise both posts; each gun stands in front of its own post.
    for t in [
        TechUpgrade::BritishPlatoonPost,
        TechUpgrade::BritishCompanyPost,
    ] {
        w.apply_commands(0, &[SimCommand::ResearchUpgrade { upgrade: t }]);
        steps(&mut w, 120 * SIM_TICK_HZ as usize);
    }
    let guns = w.british_base_guns(0);
    assert_eq!(guns.len(), 2);
    for g in &guns {
        let post = w.buildings.iter().find(|b| b.id == g.building_id).unwrap();
        let (gs, gf) = frame(g.x, g.z);
        let (ps, pf) = frame(post.x, post.z);
        assert!(
            (gs - ps).abs() < 1.0 && gf - pf > 3.0,
            "{:?} gun at ({gs:.1}, {gf:.1}), post at ({ps:.1}, {pf:.1})",
            g.post
        );
        assert_eq!(g.yaw, w.base_front(0), "it looks where the base does");
        for r in w.british_weapon_racks(0) {
            let d = dist_sq(g.x, g.z, r.x, r.z).sqrt();
            assert!(
                d >= 1.8 + crate::base::british_base::BRITISH_RACK_RADIUS_M,
                "{:?} gun {d:.1} m from the {:?} rack",
                g.post,
                r.weapon
            );
        }
    }
    // The racks stand between the two guns (side), the HQ's door clear between them.
    let (bs, _) = frame(
        w.british_weapon_rack(0, SquadUpgrade::Bren).unwrap().x,
        w.british_weapon_rack(0, SquadUpgrade::Bren).unwrap().z,
    );
    let (ps, _) = frame(
        w.british_weapon_rack(0, SquadUpgrade::Piat).unwrap().x,
        w.british_weapon_rack(0, SquadUpgrade::Piat).unwrap().z,
    );
    let gun_sides: Vec<f32> = guns.iter().map(|g| frame(g.x, g.z).0).collect();
    let (lo, hi) = (
        gun_sides.iter().copied().fold(f32::MAX, f32::min),
        gun_sides.iter().copied().fold(f32::MIN, f32::max),
    );
    assert!(lo < bs && bs < 0.0 && 0.0 < ps && ps < hi);
}

/// Every HQ of the starts on the ranked maps looks where the map's author turned that
/// start (BUG-521, M85): into the battlefield, on all but a few team seats within 90 degrees
/// of the enemy team's starts, and never back at its own map edge. (It looked at the middle of
/// the map, which is behind or beside many a base.)
#[test]
fn live_bug470_every_hq_faces_the_enemy_on_all_ranked_maps() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let (mut seats, mut sideways, mut bad) = (0, 0, Vec::new());
    for m in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let starts = map.team_starting_positions();
        let n = starts[0].len().min(starts[1].len());
        let players: Vec<(u8, Faction)> = (0..n * 2)
            .map(|i| ((i % 2) as u8, Faction::British))
            .collect();
        let w = SimWorld::from_map_with_setup(
            map,
            ArmyStatsDb::defaults(),
            &MatchSetup { seed: 83, players },
        );
        for p in &w.players {
            seats += 1;
            let (hx, hz, fx, fz) = hq_forward(&w, p.id);
            let authored = w.map.start_front(hx, hz).expect("an authored start");
            assert!(
                (authored.psin() - fx).abs() + (authored.pcos() - fz).abs() < 1e-4,
                "{name}"
            );
            let enemies: Vec<(f32, f32)> = w
                .players
                .iter()
                .filter(|o| o.team != p.team)
                .map(|o| (o.hq_x, o.hq_z))
                .collect();
            let k = enemies.len().max(1) as f32;
            let (ex, ez) = enemies
                .iter()
                .fold((0.0, 0.0), |a, e| (a.0 + e.0 / k, a.1 + e.1 / k));
            let to = |x: f32, z: f32| {
                let (dx, dz) = (x - hx, z - hz);
                let l = dx.phypot(dz).max(1e-3);
                (dx * fx + dz * fz) / l
            };
            let (centre, enemy) = (to(0.0, 0.0), to(ex, ez));
            sideways += usize::from(enemy < 0.0);
            // Its author turned the last seat of Road to Arnhem along the river.
            let along = name == "roadtoarnhem.sgb" && p.id == 7;
            if (centre < -0.3 || enemy < -0.35) && !along {
                bad.push(format!(
                    "{name} p{}: cos to centre {centre:.2}, to enemy {enemy:.2}",
                    p.id
                ));
            }
        }
    }
    assert_eq!(seats, 250);
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(sideways <= 6, "{sideways} bases look past the enemy");
}

// ---------------------------------------------------------------------------------------
// BUG-471: rack pickups end to end
// ---------------------------------------------------------------------------------------

/// A section takes a Bren, then a second Bren at the same rack (two slots, as retail);
/// with both slots full it is offered nothing more and an order walks nobody.
#[test]
fn bug471_a_section_takes_a_second_bren_while_a_slot_is_free() {
    let mut w = open_world();
    let bren = w.british_weapon_rack(0, SquadUpgrade::Bren).unwrap();
    let a = squad(&mut w, SquadRole::LineInfantry, bren.x, bren.z);
    assert!(w.squad_available_upgrades(a).contains(&SquadUpgrade::Bren));
    let mun = w.players[0].resources.munitions;
    upgrade(&mut w, a, SquadUpgrade::Bren);
    assert_eq!(w.rack_walk_of(a), None, "at the rack: no walk");
    assert!(w.players[0].resources.munitions < mun, "paid at once");
    assert!(run_until(&mut w, 30, |w| w.squads[&a]
        .pending_upgrade
        .is_none()));
    assert_eq!(carried(&w, a, SquadUpgrade::Bren), 1);
    assert!(w.squads[&a].has_free_weapon_slot(), "one slot left");
    assert!(
        w.squad_available_upgrades(a).contains(&SquadUpgrade::Bren),
        "a second Bren is offered"
    );
    upgrade(&mut w, a, SquadUpgrade::Bren);
    assert!(run_until(&mut w, 30, |w| w.squads[&a]
        .pending_upgrade
        .is_none()));
    assert_eq!(carried(&w, a, SquadUpgrade::Bren), 2, "two Bren gunners");
    let sq = &w.squads[&a];
    assert!(!sq.has_free_weapon_slot(), "both slots full");
    assert_eq!(sq.weapon_slots_used, 2);
    assert!(w.squad_available_upgrades(a).is_empty());
    // Full: a PIAT order walks nobody and fits nothing.
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    gameplay_tests::place(&mut w, a, hx + 25.0, hz);
    let mun = w.players[0].resources.munitions;
    upgrade(&mut w, a, SquadUpgrade::Piat);
    assert_eq!(w.rack_walk_of(a), None);
    assert_eq!(w.players[0].resources.munitions, mun);
}

/// A squad whose centre stopped just past the old 5 m reach (shoved round the rack) still
/// takes its weapon: reach is 6.5 m, by the centre or any soldier.
#[test]
fn bug471_a_squad_just_out_past_the_old_reach_still_takes_its_weapon() {
    let mut w = open_world();
    let piat = w.british_weapon_rack(0, SquadUpgrade::Piat).unwrap();
    let (fx, fz) = (piat.yaw.psin(), piat.yaw.pcos());
    let a = squad(
        &mut w,
        SquadRole::LineInfantry,
        piat.x + fx * 6.0,
        piat.z + fz * 6.0,
    );
    assert!(w.british_rack_in_reach_of(&w.squads[&a], SquadUpgrade::Piat));
    upgrade(&mut w, a, SquadUpgrade::Piat);
    assert_eq!(
        w.rack_walk_of(a),
        None,
        "close enough: taken where it stands"
    );
    assert_eq!(w.squads[&a].pending_upgrade, Some(SquadUpgrade::Piat));
}

/// Without the munitions a rack order walks nobody: the player hears the "not enough
/// munitions" call at once instead of a walk that ends in nothing.
#[test]
fn bug471_a_rack_order_without_munitions_is_refused_with_the_call() {
    let mut w = open_world();
    w.players[0].resources.munitions = 10.0;
    let (hx, hz, fx, fz) = hq_forward(&w, 0);
    let a = squad(
        &mut w,
        SquadRole::LineInfantry,
        hx + fx * 30.0,
        hz + fz * 30.0,
    );
    upgrade(&mut w, a, SquadUpgrade::Bren);
    assert_eq!(w.rack_walk_of(a), None, "no walk it cannot pay for");
    assert_eq!(w.players[0].resources.munitions, 10.0, "nothing charged");
    w.step();
    assert!(
        w.last_voice_events.iter().any(|e| matches!(
            e,
            VoiceTriggerEvent::ResourceDenied {
                owner: 0,
                kind: ResourceDeniedKind::Munitions
            }
        )),
        "the player is told: {:?}",
        w.last_voice_events
    );
    assert!(w.squads[&a].pending_upgrade.is_none());
}

/// On a live ranked map with the retail command cards loaded: the Weapon Racks research
/// stands both racks; an Infantry Section sent from the field walks to the Bren rack, pays
/// there and carries a Bren; it takes a second Bren standing at the rack; another section
/// standing at the PIAT rack takes a PIAT at once; Royal Engineers take a Bren too.
#[test]
fn live_bug471_rack_pickups_work_with_retail_kits() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    let map = ScenarioMap::load_from_vfs(&lv.vfs, &pool[0].scenario_path).expect("load map");
    let mut w = SimWorld::from_map_with_setup(
        map,
        lv.db.clone(),
        &MatchSetup {
            seed: 83,
            players: vec![(0, Faction::British), (1, Faction::Wehrmacht)],
        },
    );
    rich(&mut w);
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishWeaponRacks,
        }],
    );
    assert!(run_until(&mut w, 60, |w| w
        .british_weapon_racks(0)
        .iter()
        .all(|r| r.built)));
    // From the field, 30 m out in front.
    let (hx, hz, fx, fz) = hq_forward(&w, 0);
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, a, hx + fx * 30.0, hz + fz * 30.0);
    assert!(
        w.squad_kit(&w.squads[&a]).is_some(),
        "a retail command card"
    );
    let mun = w.players[0].resources.munitions;
    upgrade(&mut w, a, SquadUpgrade::Bren);
    assert_eq!(
        w.rack_walk_of(a),
        Some(SquadUpgrade::Bren),
        "walks to the rack"
    );
    assert!(
        run_until(&mut w, 60, |w| carried(w, a, SquadUpgrade::Bren) == 1),
        "Bren carried; walk {:?}",
        w.rack_walk_of(a)
    );
    assert!(w.players[0].resources.munitions < mun, "paid");
    // A second Bren, standing at the rack.
    upgrade(&mut w, a, SquadUpgrade::Bren);
    assert!(
        run_until(&mut w, 30, |w| carried(w, a, SquadUpgrade::Bren) == 2),
        "second Bren"
    );
    // Another section at the PIAT rack takes one where it stands.
    let piat = w.british_weapon_rack(0, SquadUpgrade::Piat).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, b, piat.x, piat.z);
    upgrade(&mut w, b, SquadUpgrade::Piat);
    assert_eq!(w.squads[&b].pending_upgrade, Some(SquadUpgrade::Piat));
    assert!(run_until(&mut w, 30, |w| carried(w, b, SquadUpgrade::Piat) == 1));
    // Royal Engineers (once the Platoon Post stands) take a Bren from the field.
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    steps(&mut w, 60 * SIM_TICK_HZ as usize);
    let re = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    gameplay_tests::place(&mut w, re, hx + fx * 25.0, hz + fz * 25.0);
    assert!(w.squad_kit(&w.squads[&re]).is_some());
    upgrade(&mut w, re, SquadUpgrade::Bren);
    assert!(
        run_until(&mut w, 60, |w| carried(w, re, SquadUpgrade::Bren) == 1),
        "Royal Engineers Bren; walk {:?}",
        w.rack_walk_of(re)
    );
}

/// On every British base of the ranked maps, a section that left the HQ and marched
/// 30 m out into the field, ordered to take a Bren, walks back to the Bren rack and carries
/// a Bren within a minute.
#[test]
fn live_bug471_every_base_hands_out_a_bren_on_all_ranked_maps() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let (mut bases, mut walked, mut bad) = (0, 0, Vec::new());
    for m in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let starts = map.team_starting_positions();
        let n = starts[0].len().min(starts[1].len());
        let players: Vec<(u8, Faction)> = (0..n * 2)
            .map(|i| ((i % 2) as u8, Faction::British))
            .collect();
        let mut w = SimWorld::from_map_with_setup(
            map,
            ArmyStatsDb::defaults(),
            &MatchSetup { seed: 83, players },
        );
        rich(&mut w);
        for p in &mut w.players {
            p.unlocked_weapon_racks = true;
        }
        w.step();
        // Out of the HQ door and 30 m into the field.
        let mut sent = Vec::new();
        for pid in 0..w.players.len() as PlayerId {
            let Some(id) = w.spawn_squad(pid, SquadRole::LineInfantry) else {
                continue;
            };
            let (hx, hz, fx, fz) = hq_forward(&w, pid);
            w.apply_commands(
                pid,
                &[SimCommand::Move {
                    squad_id: id,
                    x: hx + fx * 30.0,
                    z: hz + fz * 30.0,
                    facing: None,
                }],
            );
            sent.push((pid, id));
        }
        // Nobody shoots: keep the teams' squads from fighting while they walk.
        for sq in w.squads.values_mut() {
            sq.hold_fire = true;
        }
        steps(&mut w, 20 * SIM_TICK_HZ as usize);
        for &(pid, id) in &sent {
            if !w.british_rack_in_reach_of(&w.squads[&id], SquadUpgrade::Bren) {
                walked += 1;
            }
            w.apply_commands(
                pid,
                &[SimCommand::UpgradeSquad {
                    squad_id: id,
                    upgrade: SquadUpgrade::Bren,
                }],
            );
        }
        let ids: Vec<SquadId> = sent.iter().map(|s| s.1).collect();
        run_until(&mut w, 60, |w| {
            ids.iter().all(|id| {
                w.squads
                    .get(id)
                    .is_none_or(|s| s.has_upgrade(SquadUpgrade::Bren))
            })
        });
        for (pid, id) in sent {
            bases += 1;
            let Some(sq) = w.squads.get(&id) else {
                bad.push(format!("{name} p{pid}: squad lost"));
                continue;
            };
            if !sq.has_upgrade(SquadUpgrade::Bren) {
                let r = w.british_weapon_rack(pid, SquadUpgrade::Bren).unwrap();
                bad.push(format!(
                    "{name} p{pid}: no Bren, {:.1} m from the rack, walk {:?}",
                    dist_sq(sq.x, sq.z, r.x, r.z).sqrt(),
                    w.rack_walk_of(id)
                ));
            }
        }
    }
    assert_eq!(bases, 250);
    assert!(bad.is_empty(), "{bad:#?}");
    // Nearly every squad had to walk back to the rack (a few stopped short of the field).
    assert!(walked >= 200, "{walked} of {bases} walked to the rack");
}
