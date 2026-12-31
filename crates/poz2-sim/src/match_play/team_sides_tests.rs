//! BUG-292 (any army on either team) and BUG-293 (construction experience through the fog).
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::vehicles::bulletins_and_crush_tests::{clear_field, field, put};
use Faction as F;

const ARMIES: [Faction; 5] = [F::Soviet, F::Wehrmacht, F::UsForces, F::Okw, F::British];

fn seated(players: Vec<(TeamId, Faction)>) -> SimWorld {
    SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 292, players },
    )
}

/// Every pairing of armies, both ways round and against itself: each seat gets its own
/// army's base, squads and commanders on its own team's side of the map.
#[test]
fn bug292_every_army_starts_the_same_on_either_team() {
    let opening = |w: &SimWorld, pid: PlayerId| {
        let p = &w.players[pid as usize];
        let mut squads: Vec<String> = w
            .squads
            .values()
            .filter(|s| s.owner == pid)
            .map(|s| format!("{} {}", s.display_name, s.models))
            .collect();
        squads.sort();
        let mut buildings: Vec<String> = w
            .buildings
            .iter()
            .filter(|b| b.owner == pid)
            .map(|b| format!("{:?}", b.kind))
            .collect();
        buildings.sort();
        (
            p.resources.manpower,
            p.resources.fuel,
            p.resources.munitions,
            p.commander,
            p.loadout_commanders,
            squads,
            buildings,
        )
    };
    for a in ARMIES {
        for b in ARMIES {
            let w = seated(vec![(0, a), (1, b)]);
            let v = seated(vec![(0, b), (1, a)]);
            assert_eq!(
                opening(&w, 0),
                opening(&v, 1),
                "{a:?} on team 0 of {a:?}/{b:?}"
            );
            assert_eq!(
                opening(&w, 1),
                opening(&v, 0),
                "{b:?} on team 1 of {a:?}/{b:?}"
            );
            assert_eq!(
                w.players[0].commander, None,
                "nobody's commander is picked for them"
            );
            assert_eq!(
                (w.players[0].hq_x < 0.0, w.players[1].hq_x < 0.0),
                (true, false)
            );
            for s in w.squads.values() {
                assert_eq!(s.team, w.players[s.owner as usize].team);
            }
        }
    }
}

/// Each side shoots the other, whoever it is: Axis against Allies with the teams swapped, the
/// same army on both, and allies of two nations that share a team hold their fire.
#[test]
fn bug292_friend_and_foe_follow_the_team_not_the_army() {
    let hp = |w: &SimWorld, id: SquadId| {
        w.squads
            .get(&id)
            .map_or(0.0, |s| s.model_hps.iter().sum::<f32>())
    };
    for (t0, t1, sa, sb) in [
        (
            F::Wehrmacht,
            F::Soviet,
            "grenadier_squad_mp",
            "conscript_squad_mp",
        ),
        (
            F::Wehrmacht,
            F::Wehrmacht,
            "grenadier_squad_mp",
            "grenadier_squad_mp",
        ),
        (
            F::UsForces,
            F::British,
            "riflemen_squad_mp",
            "tommy_squad_mp",
        ),
    ] {
        let mut w = seated(vec![(0, t0), (1, t1)]);
        let a = field(&mut w, 0, sa, 40.0, 30.0);
        let b = field(&mut w, 1, sb, 40.0, 50.0);
        clear_field(&mut w, &[a, b]);
        let before = (hp(&w, a), hp(&w, b));
        for _ in 0..25 * SIM_TICK_HZ {
            w.step();
        }
        assert!(
            hp(&w, a) < before.0 && hp(&w, b) < before.1,
            "{t0:?} against {t1:?} trade fire"
        );
    }
    // A Wehrmacht and a Soviet player on one team against the other two.
    let mut w = seated(vec![
        (0, F::Wehrmacht),
        (0, F::Soviet),
        (1, F::Okw),
        (1, F::British),
    ]);
    let a = field(&mut w, 0, "grenadier_squad_mp", 40.0, 30.0);
    let b = field(&mut w, 1, "conscript_squad_mp", 40.0, 40.0);
    clear_field(&mut w, &[a, b]);
    let before = (hp(&w, a), hp(&w, b));
    for _ in 0..20 * SIM_TICK_HZ {
        w.step();
    }
    assert_eq!(
        (hp(&w, a), hp(&w, b)),
        before,
        "team-mates of two blocs hold fire"
    );
    assert!(w.is_squad_visible_to_team(b, 0) && w.squads[&a].team == w.squads[&b].team);
}

/// Victory points drain the other team, and it loses, whichever armies sit where.
#[test]
fn bug292_victory_goes_to_the_team_that_holds_the_points() {
    for players in [
        vec![(0, F::Wehrmacht), (1, F::Soviet)],
        vec![(0, F::Okw), (1, F::Okw)],
        vec![
            (0, F::British),
            (0, F::Wehrmacht),
            (1, F::Okw),
            (1, F::UsForces),
        ],
    ] {
        for holder in [0u8, 1] {
            let mut w = seated(players.clone());
            w.squads.clear();
            for p in w.points.iter_mut().filter(|p| p.kind == PointKind::Victory) {
                p.owner_team = Some(holder);
            }
            w.team_vp = [2, 2];
            for _ in 0..60 * SIM_TICK_HZ {
                w.step();
            }
            assert_eq!(
                w.team_vp[holder as usize], 2,
                "{players:?}: the holder keeps its points"
            );
            assert_eq!(w.winner_team, Some(holder), "{players:?}");
        }
    }
}

/// The AI plays any army from either seat: it fields that army's units, builds on its own
/// side of the map, and the match replays bit for bit.
#[test]
fn bug292_the_ai_plays_every_seating() {
    for players in [
        vec![(0, F::Wehrmacht), (1, F::Soviet)],
        vec![(0, F::Okw), (1, F::UsForces)],
        vec![(0, F::British), (1, F::British)],
        vec![
            (0, F::Wehrmacht),
            (0, F::UsForces),
            (1, F::Okw),
            (1, F::Soviet),
        ],
    ] {
        let run = || {
            let mut w = seated(players.clone());
            let start = w
                .players
                .iter()
                .map(|p| p.squads_produced)
                .collect::<Vec<_>>();
            let mut ais: Vec<TacticalAiController> = (0..players.len())
                .map(|i| TacticalAiController::new(format!("p{i}"), 0.8))
                .collect();
            for _ in 0..150 * SIM_TICK_HZ {
                for (pid, ai) in ais.iter_mut().enumerate() {
                    let cmds = ai.decide(&w.observe(pid as PlayerId));
                    w.apply_commands(pid as PlayerId, &cmds);
                }
                w.step();
            }
            (w, start)
        };
        let (w, start) = run();
        for (pid, p) in w.players.iter().enumerate() {
            assert!(
                p.squads_produced > start[pid],
                "{players:?}: seat {pid} trains nobody"
            );
            for b in w.buildings.iter().filter(|b| b.owner as usize == pid) {
                assert_eq!(
                    b.x < 0.0,
                    p.team == 0,
                    "{players:?}: {:?} of seat {pid} stands on its own side",
                    b.kind
                );
            }
        }
        assert_eq!(w.state_hash(), run().0.state_hash(), "{players:?}");
    }
}

/// Base buildings face out of their base and the AI's rows run toward the middle, even when
/// team 0 starts in the east or the north.
#[test]
fn bug292_base_layout_follows_the_start_not_the_team_number() {
    for hq in [(-80.0, 0.0), (80.0, 5.0), (3.0, 90.0), (-10.0, -90.0f32)] {
        for team in [0u8, 1] {
            let sites = crate::ai::structure_site_candidates(hq, team, team);
            for &(x, z) in &sites[..4] {
                assert!(
                    x * x + z * z < hq.0 * hq.0 + hq.1 * hq.1,
                    "{hq:?}: row site ({x}, {z}) lies behind the HQ"
                );
            }
        }
    }
}

// ---- BUG-293 --------------------------------------------------------------------------

/// A building finished deep in the fog shows both teams "+210 XP"; everything else there
/// stays hidden from the enemy.
#[test]
fn bug293_a_finished_base_building_shows_its_experience_through_the_fog() {
    for (players, xp) in [
        (vec![(0, F::Soviet), (1, F::Wehrmacht)], 210),
        (vec![(0, F::Wehrmacht), (1, F::Soviet)], 130),
    ] {
        let mut w = seated(players);
        w.players[0].resources.manpower = 2000.0;
        w.players[0].resources.fuel = 500.0;
        let eng = w
            .squads
            .values()
            .find(|s| s.owner == 0 && s.role == SquadRole::Pioneer)
            .map(|s| s.id)
            .expect("engineers");
        let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
        let (x, z) = crate::ai::structure_site_candidates((hx, hz), 0, 0)
            .into_iter()
            .find(|&(x, z)| {
                w.can_place_building(x, z, BuildingKind::Barracks)
                    && w.base_building_territory_block(0, x, z).is_none()
            })
            .expect("a site");
        gameplay_tests::place(&mut w, eng, x - 4.0, z);
        w.apply_commands(
            0,
            &[SimCommand::BuildStructure {
                kind: BuildingKind::Barracks,
                x,
                z,
            }],
        );
        let site = w.buildings.last().unwrap().id;
        w.squads.get_mut(&eng).unwrap().order = OrderKind::ConstructBuilding(site);
        let mut seen = 0;
        let mut last_id = None;
        for _ in 0..240 * SIM_TICK_HZ {
            w.step();
            for t in w.tickers.iter().filter(|t| t.always_visible_through_fow) {
                assert_eq!(
                    (t.text.clone(), t.kind),
                    (format!("+{xp} XP"), TickerKind::Xp)
                );
                assert!(
                    !w.is_point_visible_to_team(1, t.x, t.z),
                    "the enemy cannot see the site"
                );
                assert!(w.ticker_visible_to_team(t, 0) && w.ticker_visible_to_team(t, 1));
                seen += 1;
                last_id.get_or_insert(t.id);
                assert_eq!(last_id, Some(t.id), "one kicker a building");
            }
            for t in w.tickers.iter().filter(|t| t.text.contains("COMPLETE!")) {
                assert!(
                    !w.ticker_visible_to_team(t, 1),
                    "the name of the building stays hidden"
                );
            }
            if seen > 0 && !w.tickers.iter().any(|t| t.always_visible_through_fow) {
                break;
            }
        }
        let secs = seen as f32 * SIM_DT;
        assert!(
            (secs - CONSTRUCTION_XP_TICKER_SECS).abs() <= 2.0 * SIM_DT,
            "shown {secs} s"
        );
    }
}

#[test]
fn live_bug293_construction_experience_matches_the_archive() {
    let Some(l) = live() else { return };
    let tuning = l.rgd("attrib/tuning/tuning.rgd").root;
    let f = |t: &poz2_rgd::RgdTable, p: &[&str]| {
        t.get_path(p)
            .and_then(poz2_rgd::RgdValue::as_f32)
            .unwrap_or(-1.0)
    };
    assert_eq!(
        f(&tuning, &["reward", "action_point_build_multiplier"]),
        1.0
    );
    assert_eq!(
        f(&tuning, &["reward", "resource_multiplier", "manpower"]),
        1.0
    );
    assert_eq!(
        f(&tuning, &["reward", "resource_multiplier", "munition"]),
        0.0
    );
    assert_eq!(
        f(&tuning, &["reward", "resource_multiplier", "fuel"]),
        l.db.tuning.xp_per_fuel
    );
    assert_eq!(
        f(
            &tuning,
            &["kicker_messages", "action_point_gain", "message_seconds"]
        ),
        CONSTRUCTION_XP_TICKER_SECS
    );
    use BuildingKind as B;
    for (faction, kind, stem) in [
        (F::Soviet, B::Barracks, "barracks_mp"),
        (F::Soviet, B::SupportDepot, "weapon_support_center_mp"),
        (F::Soviet, B::MotorPool, "motorpool_mp"),
        (F::Soviet, B::TankDepot, "tank_depot_mp"),
        (F::Wehrmacht, B::Barracks, "bereich_festung_mp"),
        (F::Wehrmacht, B::SupportDepot, "dolch_aktionen_mp"),
        (F::Wehrmacht, B::MotorPool, "hintere_panzerwerk_mp"),
        (F::Wehrmacht, B::TankDepot, "schweres_kriegswerk_mp"),
        (F::UsForces, B::SupportDepot, "company_weapons_pool_mp"),
        (F::UsForces, B::Barracks, "armored_rifle_command_mp"),
        (F::UsForces, B::MotorPool, "armor_command_mp"),
        (F::Okw, B::Barracks, "heavy_armor_support_mp"),
        (F::Okw, B::SupportDepot, "light_armor_support_mp"),
        (F::Okw, B::MotorPool, "infantry_support_mp"),
    ] {
        let root = l.rgd(&l.ebps[stem]).root;
        let cost = |r: &str| f(&root, &["cost_ext", "time_cost", "cost", r]);
        let want = cost("manpower") + l.db.tuning.xp_per_fuel * cost("fuel");
        println!("{stem}: +{want} XP");
        assert_eq!(
            building_construction_xp(&l.db.tuning, faction, kind) as f32,
            want,
            "{stem}"
        );
    }
}

// ---- Found by the M70 soak (Nordwind, seed 42) ---------------------------------------------

/// Two OKW allies who pick sites on top of each other: the second order is refused while the
/// first truck is still on the road, unpaid, and both headquarters stand in the end.
#[test]
fn bug292_allied_trucks_never_head_for_one_site() {
    let mut w = seated(vec![
        (0, F::Okw),
        (0, F::Okw),
        (1, F::Soviet),
        (1, F::Soviet),
    ]);
    for p in &mut w.players {
        p.resources = Resources {
            manpower: 2000.0,
            munitions: 0.0,
            fuel: 500.0,
        };
    }
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let order = |x: f32, z: f32| {
        [SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x,
            z,
        }]
    };
    w.apply_commands(0, &order(hx + 30.0, hz + 20.0));
    w.apply_commands(1, &order(hx + 31.5, hz + 18.5));
    assert!(w.sws_dispatch_pending(0, BuildingKind::Barracks));
    assert!(
        !w.sws_dispatch_pending(1, BuildingKind::Barracks),
        "the site is taken"
    );
    assert_eq!(
        w.players[1].resources.manpower, 2000.0,
        "and nothing was paid"
    );
    w.apply_commands(1, &order(hx + 30.0, hz + 36.0));
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
    }
    for pid in [0, 1] {
        assert!(
            w.buildings
                .iter()
                .any(|b| b.owner == pid && b.kind == BuildingKind::Barracks),
            "P{pid} unpacked"
        );
    }
}

/// A tank wreck on the site: the truck, a light hull, unpacks beside it.
#[test]
fn bug291_a_truck_whose_site_is_wrecked_unpacks_beside_it() {
    let mut w = seated(vec![(0, F::Okw), (1, F::Soviet)]);
    w.players[0].resources = Resources {
        manpower: 2000.0,
        munitions: 0.0,
        fuel: 500.0,
    };
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let site = (hx + 34.0, hz + 20.0);
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: site.0,
            z: site.1,
        }],
    );
    w.step();
    let tank = field(&mut w, 1, "t_34_76_squad_mp", site.0, site.1);
    let src = DamageSource::labeled(0, "test", SquadRole::AtGun, false);
    for _ in 0..40 {
        if !w.squads.contains_key(&tank) {
            break;
        }
        if w.hurt_and_record(tank, 400.0, &src) {
            w.cleanup_dead_squads(vec![tank]);
        }
    }
    assert!(
        !w.squads.contains_key(&tank) && !w.wrecks.is_empty(),
        "a wreck on the site"
    );
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
    }
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .expect("unpacked");
    let d = dist_sq(hq.x, hq.z, site.0, site.1).sqrt();
    assert!((1.0..=20.5).contains(&d), "{d:.1} m from the wreck");
}

/// A bare squad in front of its own headquarters with a tank closing in: it walks off to one
/// clear spot and is not sent round and round inside the building.
#[test]
fn bug292_a_squad_backing_off_a_tank_at_its_base_does_not_run_on_the_spot() {
    let mut w = seated(vec![(0, F::Soviet), (1, F::Wehrmacht)]);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let cons = field(&mut w, 0, "conscript_squad_mp", hx + 7.0, hz);
    let tank = field(&mut w, 1, "panzer_iv_squad_mp", hx + 36.0, hz);
    clear_field(&mut w, &[cons, tank]);
    w.squads
        .get_mut(&cons)
        .unwrap()
        .model_hps
        .iter_mut()
        .for_each(|h| *h = 1.0e6);
    w.players[0].resources = Resources {
        manpower: 0.0,
        munitions: 0.0,
        fuel: 0.0,
    };
    let mut ai = crate::ai::TacticalAiController::new_with_level(0, 18);
    let mut goals: Vec<(f32, f32)> = Vec::new();
    for k in 0..(20 * SIM_TICK_HZ) {
        // The tank drives across the front of the base.
        put(&mut w, tank, hx + 34.0, hz - 10.0 + k as f32 * 0.12);
        if ai.thinks_at(w.tick) {
            let obs = w.observe(0);
            let cmds = ai.decide(&obs);
            for c in &cmds {
                if let SimCommand::Move { squad_id, x, z, .. } = c
                    && *squad_id == cons
                {
                    assert!(
                        dist_sq(*x, *z, hx, hz) > 7.0 * 7.0,
                        "sent into its own headquarters"
                    );
                    goals.push((*x, *z));
                }
            }
            w.apply_commands(0, &cmds);
        }
        w.step();
    }
    assert!(!goals.is_empty(), "it backs off");
    assert!(goals.len() <= 12, "{} moves in 20 s", goals.len());
}
