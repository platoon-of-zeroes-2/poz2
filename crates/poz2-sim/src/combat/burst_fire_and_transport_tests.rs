//! Milestone 53: JD's playtest fixes (BUG-083..093), the simulation side.
//!
//! Live tests read the installed game (`/mnt/games/.../Company of Heroes 2`, patch
//! 4.0.24336.0) and return early when it is not mounted; the offline tests always run.
use crate::*;
use crate::ai::TacticalAiController;
use crate::match_play::voice_triggers::VoiceTriggerEvent;
use crate::abilities::squad_kit_actions::toggled_recharge;
use crate::combat::burst_fire::{burst_share, burst_ticks, BurstStream, M53State, SquadWipe};
use crate::indirect::shell_arcs::{
    arc_apex_m, arc_solution, LOW_ARC_76MM_HE, LOW_ARC_GUN_BARRAGES, ShellArc,
};
use crate::match_play::ai_takeover::AI_TAKEOVER_COMMANDER_DELAY_TICKS;
use crate::vehicles::quad_halftrack::{
    is_m5_quad_stem, m5_quad_stem_for, M5_QUAD_DISPLAY_NAME, M5_QUAD_ICON, M5_QUAD_STEM_BRITISH,
    M5_QUAD_STEM_SOVIET, M5_QUAD_STEM_USF, M5_QUAD_UI_POSITION,
};
use crate::vehicles::transports::M5_SQUAD_SLOTS;
use crate::protocol::PlayerController;
use poz2_rgd::RgdValue;

type K = FieldDefenseKind;
type Live = crate::combat::veterancy_and_ballistics_tests::Live;

fn rich(mut w: SimWorld) -> SimWorld {
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn offline_world(f0: Faction, f1: Faction) -> SimWorld {
    rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5353,
            players: vec![(0, f0), (1, f1)],
        },
    ))
}

fn live_pair(f0: Faction, f1: Faction) -> Option<(Live, SimWorld)> {
    let l = crate::combat::veterancy_and_ballistics_tests::live()?;
    let w = rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        l.db.clone(),
        &MatchSetup {
            seed: 5353,
            players: vec![(0, f0), (1, f1)],
        },
    ));
    Some((l, w))
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
}

fn steps(w: &mut SimWorld, n: u32) {
    for _ in 0..n {
        w.step();
    }
}

fn rgd_f32(l: &Live, path: &str, keys: &[&str]) -> f32 {
    l.rgd(path)
        .root
        .get_path(keys)
        .and_then(RgdValue::as_f32)
        .unwrap_or_else(|| panic!("{path}: no {keys:?}"))
}

/// `weapon_bag/target_type_table` infantry row multiplier `leaf` of a live weapon file.
fn infantry_row(l: &Live, path: &str, leaf: &str) -> Option<f32> {
    let f = l.rgd(path);
    let ttt = f
        .root
        .get_path(&["weapon_bag", "target_type_table"])?
        .as_table()?;
    ttt.entries.iter().find_map(|e| {
        let row = e.value.as_table()?;
        let ut = row.get("unit_type").and_then(RgdValue::as_str)?;
        if ut.eq_ignore_ascii_case("infantry") {
            row.get_path(&["weapon_multipliers", leaf])
                .and_then(RgdValue::as_f32)
        } else {
            None
        }
    })
}

fn picks_commander(cmds: &[SimCommand]) -> bool {
    cmds.iter().any(|c| {
        matches!(
            c,
            SimCommand::SelectCommander { .. } | SimCommand::SelectRetailCommander { .. }
        )
    })
}

// ---- BUG-083: AI takeover waits 300 s before it picks a commander ---------------------------

#[test]
fn bug083_ai_takeover_holds_the_commander_pick_for_300_s() {
    assert_eq!(AI_TAKEOVER_COMMANDER_DELAY_TICKS, 2400, "300 s at 8 Hz");
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    w.set_player_retail_commanders(0, [Some(7546), None, None]);
    w.set_player_retail_commanders(1, [None, None, None]); // any Wehrmacht commander
    w.players[1].commander = None; // the legacy 1v1 world pre-seats seat 1's commander
    // A human (or CPU) seat picks at once.
    assert!(!w.m53_commander_pick_locked(0));
    assert!(!w.observe(0).commander_pick_locked);
    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: 7546 }]);
    assert_eq!(
        w.players[0].active_retail_commander,
        Some(7546),
        "a human picks at once"
    );

    // Player 1 goes AFK: the AI takes over and the pick is held back.
    w.apply_commands(1, &[SimCommand::SetAiTakeover { enabled: true }]);
    let t0 = w.tick;
    assert_eq!(w.m53.ai_takeover_since.get(&1), Some(&t0));
    assert!(w.m53_commander_pick_locked(1));
    assert!(w.observe(1).commander_pick_locked);
    assert_eq!(w.ai_takeover_secs(1), Some(0.0));
    assert_eq!(w.ai_takeover_secs(0), None);
    w.apply_commands(1, &[SimCommand::SelectRetailCommander { server_id: 7541 }]);
    assert_eq!(
        w.players[1].active_retail_commander, None,
        "refused while locked"
    );
    w.apply_commands(
        1,
        &[SimCommand::SelectCommander {
            commander: CommanderId::FestungArmor,
        }],
    );
    assert_eq!(w.players[1].commander, None, "legacy pick refused too");

    // The takeover AI thinks for 60 s and never picks.
    let mut ai = TacticalAiController::new("AI-1", 0.8);
    for _ in 0..(60 * SIM_TICK_HZ) {
        let cmds = ai.decide(&w.observe(1));
        assert!(!picks_commander(&cmds), "tick {}: {cmds:?}", w.tick);
        w.apply_commands(1, &cmds);
        w.step();
    }
    assert_eq!(w.players[1].active_retail_commander, None);
    assert!((w.ai_takeover_secs(1).unwrap() - 60.0).abs() < 1e-3);

    // Toggling off and on restarts the clock.
    w.set_ai_takeover(1, false);
    assert!(!w.m53_commander_pick_locked(1));
    assert!(!w.m53.ai_takeover_since.contains_key(&1));
    w.set_ai_takeover(1, true);
    let t1 = w.tick;
    assert_eq!(w.m53.ai_takeover_since.get(&1), Some(&t1));

    // Locked through exactly 300 s, free one tick later.
    while w.tick - t1 < AI_TAKEOVER_COMMANDER_DELAY_TICKS {
        w.step();
    }
    assert!(
        w.m53_commander_pick_locked(1),
        "still locked at exactly 300 s"
    );
    w.step();
    assert!(!w.m53_commander_pick_locked(1));
    assert!(!w.observe(1).commander_pick_locked);
    assert!(w.ai_takeover_secs(1).unwrap() > 300.0);
    let mut picked = false;
    for _ in 0..(30 * SIM_TICK_HZ) {
        let cmds = ai.decide(&w.observe(1));
        picked |= picks_commander(&cmds);
        w.apply_commands(1, &cmds);
        w.step();
        if w.players[1].active_retail_commander.is_some() {
            break;
        }
    }
    assert!(picked, "the AI picks once the 300 s ran");
    assert!(w.players[1].active_retail_commander.is_some());
}

#[test]
fn bug083_takeover_clock_is_lockstep_state() {
    let mut a = offline_world(Faction::Soviet, Faction::Wehrmacht);
    steps(&mut a, 4);
    let b = a.clone();
    a.set_ai_takeover(1, true);
    let mut c = b.clone();
    c.players[1].ai_takeover = true; // the flag alone, no clock
    assert_ne!(a.state_hash(), c.state_hash(), "the clock is in the hash");
    let bytes = a.snapshot_bytes().unwrap();
    let back = SimWorld::from_snapshot_bytes(&bytes).unwrap();
    assert_eq!(back.m53, a.m53);
    assert_eq!(back.state_hash(), a.state_hash());
    // An old snapshot without the field loads with an empty clock.
    let old: M53State = serde_json::from_str("{}").unwrap();
    assert_eq!(old, M53State::default());
}

// ---- BUG-084: "enemy killed" only for a wipe --------------------------------------------------

#[test]
fn bug084_enemy_killed_speaks_once_per_wipe_not_per_soldier() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, a, 0.0, 0.0);
    put(&mut w, b, 0.0, 18.0);
    w.squads.get_mut(&b).unwrap().hold_fire = true;
    w.squads
        .get_mut(&a)
        .unwrap()
        .model_hps
        .iter_mut()
        .for_each(|h| *h = 1.0e6);
    let mut lost = 0usize;
    let mut wiped = 0usize;
    let mut killed = Vec::new();
    for _ in 0..(180 * SIM_TICK_HZ) {
        w.step();
        for e in &w.last_voice_events {
            match e {
                VoiceTriggerEvent::ModelLost { squad_id, .. } if *squad_id == b => lost += 1,
                VoiceTriggerEvent::SquadWiped { team: 1, .. } => wiped += 1,
                VoiceTriggerEvent::EnemyKilled {
                    killer_id,
                    killer_team,
                    victim_role,
                    victim_is_vehicle,
                    ..
                } => killed.push((
                    w.tick,
                    *killer_id,
                    *killer_team,
                    *victim_role,
                    *victim_is_vehicle,
                )),
                _ => {}
            }
        }
        if !w.squads.contains_key(&b) {
            w.step();
            break;
        }
    }
    assert!(!w.squads.contains_key(&b), "the enemy squad was wiped");
    assert!(lost >= 2, "several soldiers fell first ({lost})");
    assert_eq!(wiped, 1);
    assert_eq!(
        killed.len(),
        1,
        "one 'enemy killed' for the wipe, none per soldier: {killed:?}"
    );
    let (_, killer, team, role, vehicle) = killed[0];
    assert_eq!(
        (killer, team, role, vehicle),
        (a, 0, SquadRole::LineInfantry, false)
    );
}

#[test]
fn bug084_squad_wipe_records_the_victim() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let b = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let sw = SquadWipe::of(77, &w.squads[&b]);
    assert_eq!(
        (
            sw.killer_id,
            sw.victim_id,
            sw.victim_team,
            sw.victim_is_vehicle
        ),
        (77, b, 1, false)
    );
    assert_eq!(sw.victim_role, SquadRole::LineInfantry);
}

// ---- BUG-085: flamethrower and minesweeper are not tech ---------------------------------------

#[test]
fn bug085_engineer_flamethrower_and_sweeper_need_no_tech() {
    for (f, foe, builder) in [
        (
            Faction::Soviet,
            Faction::Wehrmacht,
            "combat_engineer_squad_mp",
        ),
        (Faction::Wehrmacht, Faction::Soviet, "pioneer_squad_mp"),
        (
            Faction::UsForces,
            Faction::Wehrmacht,
            "rear_echelon_squad_mp",
        ),
        (Faction::British, Faction::Wehrmacht, "sapper_squad_mp"),
    ] {
        let Some((l, mut w)) = live_pair(f, foe) else {
            return;
        };
        let e = w.spawn_blueprint(0, l.blueprint(builder)).unwrap();
        put(&mut w, e, 0.0, -40.0);
        let ups = w.squad_retail_upgrades(e);
        let items: Vec<_> = ups
            .iter()
            .filter(|u| u.spec.stem.contains("flame") || u.spec.stem.contains("sweeper"))
            .collect();
        assert!(
            !items.is_empty(),
            "{builder}: no flamethrower or sweeper button"
        );
        for u in &items {
            // A commander unlock (`player:` gate, the USF Riflemen flamethrower) is retail.
            let commander_row = u.spec.gates.iter().any(|g| g.starts_with("player:"));
            assert!(
                u.locked_reason != Some(UpgradeLockReason::Tech)
                    && (commander_row || u.locked_reason != Some(UpgradeLockReason::Commander)),
                "{builder} {}: {:?} gates {:?}",
                u.spec.stem,
                u.locked_reason,
                u.spec.gates
            );
            assert!(
                !u.spec.gates.iter().any(|g| g.starts_with("slot:")),
                "{builder} {}: a carries-none row read as a gate: {:?}",
                u.spec.stem,
                u.spec.gates
            );
        }
    }
}

#[test]
fn bug085_soviet_engineer_kit_prices_and_exclusion_are_retail() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let flame_rgd = "attrib/upgrade/soviet/items/engineer_flamethrower_mp.rgd";
    let sweep_rgd = "attrib/upgrade/soviet/items/engineer_minesweeper_mp.rgd";
    assert_eq!(
        rgd_f32(
            &l,
            flame_rgd,
            &["upgrade_bag", "time_cost", "cost", "munition"]
        ),
        60.0
    );
    assert_eq!(
        rgd_f32(&l, flame_rgd, &["upgrade_bag", "time_cost", "time_seconds"]),
        20.0
    );
    assert_eq!(
        rgd_f32(
            &l,
            sweep_rgd,
            &["upgrade_bag", "time_cost", "cost", "munition"]
        ),
        30.0
    );
    assert_eq!(
        rgd_f32(&l, sweep_rgd, &["upgrade_bag", "time_cost", "time_seconds"]),
        10.0
    );
    for (p, mun) in [
        (
            "attrib/upgrade/german/items/pioneer_flamethrower_mp.rgd",
            60.0,
        ),
        (
            "attrib/upgrade/german/items/pioneer_minesweeper_mp.rgd",
            30.0,
        ),
    ] {
        assert_eq!(
            rgd_f32(&l, p, &["upgrade_bag", "time_cost", "cost", "munition"]),
            mun,
            "{p}"
        );
    }

    let e = w
        .spawn_blueprint(0, l.blueprint("combat_engineer_squad_mp"))
        .unwrap();
    put(&mut w, e, 0.0, -40.0);
    let view = |w: &SimWorld, s: &str| {
        w.squad_retail_upgrades(e)
            .into_iter()
            .find(|u| u.spec.stem == s)
            .unwrap()
    };
    let flame = view(&w, "engineer_flamethrower_mp");
    let sweep = view(&w, "engineer_minesweeper_mp");
    assert_eq!((flame.spec.cost_mun, flame.spec.time_secs), (60.0, 20.0));
    assert_eq!((sweep.spec.cost_mun, sweep.spec.time_secs), (30.0, 10.0));
    assert_eq!(
        flame.locked_reason, None,
        "flamethrower buyable from the start"
    );
    assert_eq!(
        sweep.locked_reason, None,
        "minesweeper buyable from the start"
    );
    assert!(
        flame.spec.forbidden.iter().any(|t| t.starts_with("slot:")),
        "{:?}",
        flame.spec.forbidden
    );

    let mun = w.players[0].resources.munitions;
    assert!(w.purchase_squad_kit_upgrade(0, e, "engineer_flamethrower_mp"));
    assert_eq!(w.players[0].resources.munitions, mun - 60.0);
    steps(&mut w, 21 * SIM_TICK_HZ);
    assert!(view(&w, "engineer_flamethrower_mp").installed);
    // Retail: an engineer carrying the flamethrower cannot also take the sweeper.
    let sweep = view(&w, "engineer_minesweeper_mp");
    assert!(sweep.locked_reason.is_some(), "{sweep:?}");
    assert!(!w.purchase_squad_kit_upgrade(0, e, "engineer_minesweeper_mp"));
}

// ---- BUG-086: the M5 half-track ---------------------------------------------------------------

fn board(w: &mut SimWorld, s: SquadId, t: SquadId) -> bool {
    w.apply_commands(
        0,
        &[SimCommand::BoardTransport {
            squad_id: s,
            transport_id: t,
        }],
    );
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
        if w.squads[&s].boarded_in == Some(t) {
            return true;
        }
    }
    false
}

#[test]
fn bug086_m5_hold_and_quad_price_match_retail() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let hull = "attrib/ebps/races/soviet/vehicles/m5_halftrack/m5_halftrack_mp.rgd";
    assert_eq!(
        rgd_f32(&l, hull, &["hold_ext", "num_squad_slots"]) as usize,
        M5_SQUAD_SLOTS
    );
    assert_eq!(rgd_f32(&l, hull, &["hold_ext", "num_slots"]), 14.0);
    for p in [
        "attrib/upgrade/soviet/items/m5_halftrack_72k_aa_gun_package_mp.rgd",
        "attrib/upgrade/aef/items/usf_m5_halftrack_72k_aa_gun_package_mp.rgd",
    ] {
        assert_eq!(
            rgd_f32(&l, p, &["upgrade_bag", "time_cost", "cost", "munition"]),
            stats::QUAD_FIFTY_COST_MUN
        );
        assert_eq!(
            rgd_f32(&l, p, &["upgrade_bag", "time_cost", "time_seconds"]),
            stats::QUAD_FIFTY_INSTALL_SECS
        );
    }
    assert_eq!(
        m5_quad_stem_for("m5_halftrack_squad_mp"),
        M5_QUAD_STEM_SOVIET
    );
    assert_eq!(m5_quad_stem_for("aef_halftrack_squad_mp"), M5_QUAD_STEM_USF);
    assert_eq!(
        m5_quad_stem_for("m5_halftrack_squad_brits_mp"),
        M5_QUAD_STEM_BRITISH
    );
    assert!(is_m5_quad_stem(M5_QUAD_STEM_BRITISH) && !is_m5_quad_stem("engineer_flamethrower_mp"));
}

#[test]
fn bug086_m5_carries_two_squads_including_team_weapons() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let m5 = w
        .spawn_blueprint(0, l.blueprint("m5_halftrack_squad_mp"))
        .unwrap();
    put(&mut w, m5, 0.0, -40.0);
    assert!(w.squads[&m5].is_m5_halftrack() && w.squads[&m5].is_transport_capable());
    assert_eq!(SimWorld::transport_capacity(&w.squads[&m5]), 2);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    let hmg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, mortar, 3.0, -40.0);
    put(&mut w, hmg, -3.0, -40.0);
    put(&mut w, inf, 0.0, -36.0);
    assert!(board(&mut w, mortar, m5), "a mortar team boards the M5");
    assert!(
        board(&mut w, hmg, m5),
        "a machine-gun team boards the M5 as the second squad"
    );
    assert_eq!(w.transport_passengers(m5), vec![mortar, hmg]);
    assert!(!board(&mut w, inf, m5), "a third squad finds no seat");
    assert_eq!(w.transport_passengers(m5).len(), 2);

    // Team weapons do not fire from the hold.
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -15.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        let shooters: Vec<_> = w.last_shot_shooters.iter().map(|s| s.squad_id).collect();
        assert!(
            !shooters.contains(&mortar) && !shooters.contains(&hmg),
            "{shooters:?}"
        );
        if let Some(f) = w.squads.get_mut(&foe) {
            f.model_hps.iter_mut().for_each(|h| *h = 1.0e4);
        }
    }
    w.squads.remove(&foe);

    // A move order on one passenger takes only that squad out.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: hmg,
            x: -10.0,
            z: -50.0,
            facing: None,
        }],
    );
    w.step();
    assert_eq!(w.squads[&hmg].boarded_in, None);
    assert_eq!(w.transport_passengers(m5), vec![mortar]);
    assert_eq!(w.squads[&mortar].boarded_in, Some(m5));
    // Unload empties the hold.
    put(&mut w, hmg, -3.0, -40.0);
    assert!(board(&mut w, hmg, m5));
    w.apply_commands(0, &[SimCommand::UnloadTransport { transport_id: m5 }]);
    w.step();
    assert!(w.transport_passengers(m5).is_empty());
    assert_eq!(
        (w.squads[&mortar].boarded_in, w.squads[&hmg].boarded_in),
        (None, None)
    );
    let (a, b) = (&w.squads[&mortar], &w.squads[&hmg]);
    assert!(
        dist_sq(a.x, a.z, b.x, b.z) > 1.0,
        "they climb out side by side"
    );
}

/// BUG-148 (M58) corrected this test: it pinned "a 251 holds one squad and no mortar",
/// which the archive contradicts (`halftrack_sdkfz_251_mp` `hold_ext`: 12 slots, 2 squads,
/// infantry, sniper, HMG and mortar). The one-squad, infantry-only hold is the Kübelwagen
/// class: here the M3A1 scout car (7 slots, 1 squad, `hold_infantry` only).
#[test]
fn bug086_team_weapons_board_only_the_m5() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let car = w
        .spawn_blueprint(0, l.blueprint("m3a1_scout_car_squad_mp"))
        .unwrap();
    put(&mut w, car, 0.0, -40.0);
    assert!(w.squads[&car].is_transport_capable() && !w.squads[&car].is_m5_halftrack());
    assert_eq!(SimWorld::transport_capacity(&w.squads[&car]), 1);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    put(&mut w, mortar, 3.0, -40.0);
    assert!(!w.m53_can_board(&w.squads[&mortar], car));
    assert!(
        !board(&mut w, mortar, car),
        "a scout car takes no mortar team"
    );
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let inf2 = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, -3.0, -40.0);
    put(&mut w, inf2, 0.0, -36.0);
    assert!(board(&mut w, inf, car));
    assert!(!board(&mut w, inf2, car), "a scout car holds one squad");
}

#[test]
fn bug086_m5_quad_is_a_kit_button_and_ends_the_transport() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let m5 = w
        .spawn_blueprint(0, l.blueprint("m5_halftrack_squad_mp"))
        .unwrap();
    put(&mut w, m5, 0.0, -40.0);
    assert_eq!(crate::base::reinforcement_points::transport_reinforce_radius(&w.squads[&m5]), 20.0);
    let views = w.squad_entity_upgrades(m5);
    assert_eq!(views.len(), 1, "{views:?}");
    let v = &views[0];
    assert_eq!(v.spec.stem, M5_QUAD_STEM_SOVIET);
    assert_eq!(v.spec.display_name, M5_QUAD_DISPLAY_NAME);
    assert_eq!(v.spec.icon_name, M5_QUAD_ICON);
    assert_eq!(v.spec.ui_pos_raw, M5_QUAD_UI_POSITION);
    assert_eq!((v.spec.cost_mun, v.spec.time_secs), (90.0, 30.0));
    assert_eq!(
        (v.installed, v.in_progress, v.locked_reason),
        (false, false, None)
    );
    assert!(
        w.squad_retail_upgrades(m5)
            .iter()
            .all(|u| u.spec.stem != M5_QUAD_STEM_SOVIET),
        "not on the sbps card"
    );
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert!(
        w.squad_entity_upgrades(inf).is_empty(),
        "other squads have none"
    );

    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    put(&mut w, a, 3.0, -40.0);
    put(&mut w, b, -3.0, -40.0);
    assert!(board(&mut w, a, m5) && board(&mut w, b, m5));
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::PurchaseSquadKitUpgrade {
            squad_id: m5,
            upgrade_stem: M5_QUAD_STEM_SOVIET.to_string(),
        }],
    );
    assert_eq!(w.players[0].resources.munitions, mun - 90.0);
    w.step();
    assert!(
        w.transport_passengers(m5).is_empty(),
        "both passengers climb out"
    );
    assert_eq!(
        (w.squads[&a].boarded_in, w.squads[&b].boarded_in),
        (None, None)
    );
    assert!(w.squad_entity_upgrades(m5)[0].in_progress);
    steps(&mut w, 31 * SIM_TICK_HZ);
    let sq = &w.squads[&m5];
    assert!(sq.has_quad_fifty);
    assert!(!sq.is_transport_capable(), "the Quad switches the hold off");
    assert_eq!(crate::base::reinforcement_points::transport_reinforce_radius(sq), 0.0);
    assert!(w.squad_entity_upgrades(m5)[0].installed);
    assert!(!board(&mut w, a, m5));
}

// ---- BUG-087: bursts sound like bursts --------------------------------------------------------

#[test]
fn bug087_burst_helpers_share_every_round() {
    for (rounds, ticks) in [(16u32, 16u32), (17, 14), (3, 4), (12, 6), (1, 5), (9, 9)] {
        let total: u32 = (0..ticks).map(|k| burst_share(rounds, ticks, k)).sum();
        assert_eq!(total, rounds, "{rounds} over {ticks}");
        assert!(burst_share(rounds, ticks, 0) >= 1);
    }
    assert_eq!(burst_ticks(2.0), 16);
    assert_eq!(burst_ticks(0.0), 1);
    let (first, rest) = BurstStream::open(1, 0, None, 2, 0, WeaponStem::default(), 1, 2.0, Some(1));
    assert_eq!((first, rest), (1, None), "a single shot opens no stream");
    let (first, rest) = BurstStream::open(1, 0, None, 2, 0, WeaponStem::default(), 16, 2.0, Some(1));
    assert_eq!(first, 1);
    assert_eq!(rest.unwrap().ticks, 16);
}

#[test]
fn bug087_pioneer_mp40_streams_its_burst_one_event_per_tick() {
    let Some((l, mut w)) = live_pair(Faction::Wehrmacht, Faction::Soviet) else {
        return;
    };
    let a = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, a, 0.0, -60.0);
    let b = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, b, 0.0, -50.0);
    w.squads.get_mut(&b).unwrap().hold_fire = true;
    let wp = w.squads[&a].weapon.clone();
    let mp40 =
        "attrib/weapon/axis/small_arms/machine_gun/sub_machine_gun/eg_pioneer_mp40_smg_mp.rgd";
    assert_eq!(
        rgd_f32(&l, mp40, &["weapon_bag", "burst", "rate_of_fire", "max"]),
        8.0
    );
    assert_eq!(wp.burst_rate_of_fire, 8.0);
    assert!(wp.burst_duration_secs > 1.0, "{}", wp.burst_duration_secs);

    let (mut openers, mut events, mut complete, mut late_hits) = (0usize, 0usize, 0usize, 0u32);
    // Running burst per soldier: (rounds so far, rounds in burst).
    let mut running: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        for r in w.last_burst_rounds.iter().filter(|r| r.squad_id == a) {
            events += 1;
            let shot = &w.last_shots[r.shot_index];
            let shooter = w
                .last_shot_shooters
                .iter()
                .find(|s| s.shot_index == r.shot_index)
                .unwrap();
            assert_eq!((shooter.squad_id, shooter.model_index), (a, r.model_index));
            if r.follow_up {
                late_hits += u32::from(shot.hit);
                let e = running
                    .get_mut(&r.model_index)
                    .expect("follow-up without an opener");
                e.0 += r.rounds;
                assert!(e.0 <= e.1, "{e:?}");
            } else {
                openers += 1;
                if let Some((done, of)) =
                    running.insert(r.model_index, (r.rounds, r.rounds_in_burst))
                {
                    assert_eq!(done, of, "a finished burst fires every round");
                    complete += 1;
                }
            }
        }
        let Some(t) = w.squads.get_mut(&b) else { break };
        t.model_hps.iter_mut().for_each(|h| *h = h.max(40.0));
    }
    assert!((20..=50).contains(&openers), "bursts in 30 s: {openers}");
    assert!(
        events >= openers * 6,
        "each burst streams over its duration: {events} events, {openers} bursts"
    );
    assert!(complete >= 10, "{complete}");
    assert!(late_hits > 0, "rounds land as the burst fires them, not all with the first");
}

/// Pioneers in the middle of their first bursts at Conscripts ten metres off who do not
/// shoot back.
fn mid_burst() -> Option<(SimWorld, SquadId, SquadId)> {
    let (_, mut w) = live_pair(Faction::Wehrmacht, Faction::Soviet)?;
    let a = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, a, 0.0, -60.0);
    let b = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, b, 0.0, -50.0);
    w.squads.get_mut(&b).unwrap().hold_fire = true;
    Some((w, a, b))
}

fn rounds_after_the_first(w: &mut SimWorld, a: SquadId, b: SquadId, secs: u32) -> u32 {
    let mut late = 0;
    for _ in 0..secs * SIM_TICK_HZ {
        w.step();
        let of_a = w.last_burst_rounds.iter().filter(|r| r.squad_id == a && r.follow_up);
        late += of_a.map(|r| r.rounds).sum::<u32>();
        w.squads.get_mut(&b).unwrap().model_hps.iter_mut().for_each(|h| *h = 80.0);
    }
    late
}

/// Hold Fire with an attack order: the bursts at the ordered target are fired to their end.
#[test]
fn live_hold_fire_lets_an_ordered_burst_finish() {
    let Some((mut w, a, b)) = mid_burst() else { return };
    let free = rounds_after_the_first(&mut w.clone(), a, b, 12);
    w.squads.get_mut(&a).unwrap().hold_fire = true;
    assert_eq!(rounds_after_the_first(&mut w.clone(), a, b, 12), 0, "nothing without an order");
    w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: a, target_id: b }]);
    let ordered = rounds_after_the_first(&mut w, a, b, 12);
    assert!(ordered * 2 > free && free > 20, "{ordered} rounds of {free}");
}

/// A man who falls takes his burst with him; the bursts of the men behind him go on, under
/// their new places.
#[test]
fn live_a_burst_follows_its_soldier() {
    let Some((mut w, a, _)) = mid_burst() else { return };
    let running = |w: &SimWorld| -> BTreeMap<u32, u32> {
        w.m53.bursts.iter().filter(|b| b.squad_id == a).map(|b| (b.model_index, b.next_tick)).collect()
    };
    while !(running(&w).contains_key(&0) && running(&w).keys().any(|m| *m > 0)) {
        w.step();
        assert!(w.tick < 60 * u64::from(SIM_TICK_HZ), "never two at once");
    }
    let before = running(&w);
    let h = w.state_hash();
    kill_model_at(w.squads.get_mut(&a).unwrap(), 0);
    assert_ne!(w.state_hash(), h);
    let (mut shots, mut shooters, mut rows) = Default::default();
    w.m53_step_bursts(&mut shots, &mut shooters, &mut rows);
    let want: BTreeMap<u32, u32> = before
        .iter()
        .filter(|(m, _)| **m > 0)
        .map(|(m, t)| (m - 1, t + 1))
        .filter(|(m, t)| w.m53.bursts.iter().any(|b| b.model_index == *m && b.ticks > *t) || *t < 8)
        .collect();
    assert_eq!(running(&w), want, "from {before:?}");
    assert!(w.squads[&a].fallen.is_empty());
}

/// A burst that reached only the nearest man keeps to him; the next bursts of its squad, fired
/// from closer up, do not take over where it was fired from.
#[test]
fn live_a_stragglers_burst_does_not_bind_the_next() {
    let Some((mut w, a, b)) = mid_burst() else { return };
    let mut taken = 0.0;
    for _ in 0..20 * SIM_TICK_HZ {
        // Every burst already in the air was fired at a man who is long gone.
        for s in &mut w.m53.bursts {
            s.load.straggler = Some((500.0, 500.0, 1.0));
        }
        w.step();
        for s in w.m53.bursts.iter().filter(|s| s.next_tick == 1) {
            assert_eq!(s.load.straggler, None);
        }
        let t = w.squads.get_mut(&b).unwrap();
        taken += t.max_models as f32 * t.hp_per_model - t.total_hp();
        t.model_hps = vec![t.hp_per_model; t.max_models as usize];
        t.models = t.max_models;
    }
    let _ = a;
    assert!(taken > 0.0, "the opening rounds still land");
}

/// A machine gun that packs up stops in the middle of its burst, and a crew that bails out
/// ends its gun's burst and the ones flying at its hull.
#[test]
fn live_a_burst_ends_with_its_gun() {
    let Some((mut w, _, b)) = mid_burst() else { return };
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    put(&mut w, mg, 0.0, -75.0);
    let of = |w: &SimWorld, id: SquadId| w.m53.bursts.iter().filter(|s| s.squad_id == id).count();
    while of(&w, mg) == 0 {
        w.step();
        assert!(w.tick < 60 * u64::from(SIM_TICK_HZ), "the gun never fired");
    }
    let mut packed = w.clone();
    packed.squads.get_mut(&mg).unwrap().setup_progress = 0.0;
    let (mut shots, mut shooters, mut rows) = Default::default();
    let slices = packed.m53_step_bursts(&mut shots, &mut shooters, &mut rows);
    assert!(slices.iter().all(|s| s.squad_id != mg) && of(&packed, mg) == 0);
    w.after_vehicle_abandoned(b, 0.0, -50.0);
    assert!(w.m53.bursts.iter().all(|s| s.target_id != b));
}

/// Pinned soldiers shoot at nothing: not at the squad before them, not at a building they
/// were told to break, not at the ground.
#[test]
fn live_pinned_men_shoot_at_nothing_at_all() {
    let Some((_, mut w)) = live_pair(Faction::Wehrmacht, Faction::Soviet) else { return };
    let a = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    // Panzergrenadiers with their Panzerschrecks, the ones who may attack the ground.
    equip_slot_weapon(w.squads.get_mut(&a).unwrap(), SquadUpgrade::Panzerschreck);
    let hq = w.buildings.iter().find(|b| b.owner == 1).map(|b| (b.id, b.x, b.z)).unwrap();
    put(&mut w, a, hq.1, hq.2 - 14.0);
    // The base guns would have the last word.
    w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
    let shots = |pinned: bool, w: &SimWorld| {
        let mut w = w.clone();
        let mut n = 0;
        for _ in 0..12 * SIM_TICK_HZ {
            if pinned {
                let sq = w.squads.get_mut(&a).unwrap();
                sq.suppression = 1.0;
            }
            w.step();
            n += w.last_shots.iter().filter(|s| s.shooter_id == Some(a)).count();
        }
        n
    };
    for order in [
        SimCommand::AttackBuilding { squad_id: a, building_id: hq.0 },
        SimCommand::AttackGround { squad_id: a, x: hq.1, z: hq.2 - 4.0 },
    ] {
        let mut told = w.clone();
        told.apply_commands(0, std::slice::from_ref(&order));
        assert_eq!(shots(true, &told), 0, "{order:?}");
        assert!(shots(false, &told) > 0, "{order:?}: and unpinned they do");
    }
}

/// The clocks of a squad's soldiers go with them too: a man behind the one who fell neither
/// waits nor hurries, so he does not break off the burst he is firing.
#[test]
fn live_a_clock_follows_its_soldier() {
    let Some((mut w, a, _)) = mid_burst() else { return };
    let key = crate::combat::soldier_fire_cycles::fire_key(a, None);
    while w.m52.fire.get(&key).is_none_or(|c| c.cooldowns.iter().filter(|c| **c > 0.5).count() < 3) {
        w.step();
        assert!(w.tick < 60 * u64::from(SIM_TICK_HZ));
    }
    let before = w.m52.fire[&key].clone();
    kill_model_at(w.squads.get_mut(&a).unwrap(), 1);
    w.settle_fallen(a, &mut Vec::new(), &mut BTreeMap::new());
    let after = &w.m52.fire[&key];
    let without = |v: &[f32]| [&v[..1], &v[2..]].concat();
    assert_eq!(after.cooldowns, without(&before.cooldowns));
    assert_eq!(after.mags.len(), before.mags.len() - 1);

    // A dropped launcher leaves the rifles' clocks alone; one taken up costs the first of them.
    for (carriers, gone) in [(2, 2), (1, 1)] {
        let mut m52 = w.m52.clone();
        let mut sq = w.squads[&a].clone();
        equip_slot_weapon(&mut sq, SquadUpgrade::Panzerschreck);
        sq.slot_weapons[0].carriers = carriers;
        sq.models = 5;
        m52.fire.get_mut(&key).unwrap().cooldowns = vec![1.0, 2.0, 3.0, 4.0];
        m52.fire.get_mut(&key).unwrap().mags = vec![1; 4];
        m52.drop_soldier(&sq, None, 0);
        assert_eq!(m52.fire[&key].cooldowns.len(), 5 - gone, "{carriers} left");
    }
}

/// A man killed earlier in the same tick, before his squad fires: the bursts his comrades then
/// open carry their new places, and the death is not counted against them again.
#[test]
fn live_a_death_before_the_volley_costs_one_burst_at_most() {
    let Some((mut w, a, b)) = mid_burst() else { return };
    let stream = |model_index| BurstStream {
        by_soldier: true,
        ..BurstStream::open(a, model_index, None, b, 0, WeaponStem::default(), 16, 2.0, None).1.unwrap()
    };
    w.m53.bursts = vec![stream(0), stream(2)];
    let mut opened = vec![stream(1)];
    let key = |model_index| crate::combat::burst_fire::BurstKey {
        squad_id: a,
        model_index,
        slot: None,
        hardpoint: None,
        by_soldier: true,
        opening: false,
    };
    let mut hits = BTreeMap::from([(0, vec![key(0), key(2)])]);
    kill_model_at(w.squads.get_mut(&a).unwrap(), 0);
    w.settle_fallen(a, &mut opened, &mut hits);
    // Bursts opened from here on have the new places.
    w.m53_open_bursts(opened);
    assert_eq!(w.m53.bursts.iter().map(|b| b.model_index).collect::<Vec<_>>(), [1, 0]);
    assert_eq!(hits[&0][1].model_index, 1);
    let (mut shots, mut shooters, mut rows) = Default::default();
    w.m53_step_bursts(&mut shots, &mut shooters, &mut rows);
    assert_eq!(w.m53.bursts.len(), 2, "both still fire");
    // The end of an old burst does not spend the one opened that tick.
    w.m53.bursts = vec![stream(0)];
    w.m53_spend_burst(key(0));
    assert!(!w.m53.bursts[0].load.spent);
    w.m53_spend_burst(crate::combat::burst_fire::BurstKey { opening: true, ..key(0) });
    assert!(w.m53.bursts[0].load.spent);
}

/// Men who climb into a transport stop firing at once, and shells still on their way from a gun
/// that has stopped do not burst.
#[test]
fn live_a_burst_ends_in_the_hold_and_with_the_autocannon() {
    let Some((mut w, a, b)) = mid_burst() else { return };
    while !w.m53.bursts.iter().any(|s| s.squad_id == a) {
        w.step();
    }
    let mut rides = w.clone();
    let truck = rides.spawn_squad(0, SquadRole::Halftrack).unwrap();
    rides.squads.get_mut(&a).unwrap().boarded_in = Some(truck);
    let (mut shots, mut shooters, mut rows) = Default::default();
    let slices = rides.m53_step_bursts(&mut shots, &mut shooters, &mut rows);
    assert!(slices.iter().all(|s| s.squad_id != a));

    let gun = w.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
    let round = crate::combat::burst_fire::LateRound {
        tick: w.tick,
        squad_id: gun,
        target_id: b,
        dx: 0.0,
        dz: 0.0,
        radius: 1.0,
        damage: 10.0,
        structure: 0.0,
        direct: None,
    };
    let due = |stop: &dyn Fn(&mut Squad)| {
        let mut w = w.clone();
        w.m53.late_rounds = vec![round.clone()];
        stop(w.squads.get_mut(&gun).unwrap());
        w.late_rounds_due().len()
    };
    assert_eq!(due(&|_| {}), 1);
    assert_eq!(due(&|s| s.crew_shocked_ticks = 40), 0, "shocked crew");
    assert_eq!(due(&|s| s.hold_fire = true), 0, "Hold Fire");
    w.m53.late_rounds = vec![round.clone()];
    w.after_vehicle_abandoned(gun, 0.0, 0.0);
    assert!(w.m53.late_rounds.is_empty());
}

// ---- BUG-088: Guards Firing Positions ---------------------------------------------------------

#[test]
fn bug088_guards_firing_positions_hold_and_recharge_like_retail() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let rgd = "attrib/abilities/soviet/toggle_ability/guard_hit_the_dirt_mp.rgd";
    let on = rgd_f32(&l, rgd, &["ability_bag", "toggled_recharge_time_on"]);
    let off = rgd_f32(&l, rgd, &["ability_bag", "toggled_recharge_time_off"]);
    assert_eq!(toggled_recharge("guard_hit_the_dirt_mp"), Some((on, off)));
    assert_eq!((on, off), (1.5, 10.0));
    assert_eq!(rgd_f32(&l, rgd, &["ability_bag", "duration_time"]), 10.0);
    assert_eq!(toggled_recharge("conscript_ppsh_mp"), None);

    let g = w
        .spawn_blueprint(0, l.blueprint("guards_troops_mp"))
        .unwrap();
    put(&mut w, g, 10.0, -40.0);
    w.squads.get_mut(&g).unwrap().vet_level = 1;
    let stem = "guard_hit_the_dirt_mp";
    let here = (10.0, -40.0);
    assert!(
        w.squad_retail_abilities(g)
            .iter()
            .any(|a| a.spec.stem == stem)
    );
    assert!(w.activate_squad_ability(0, g, stem, here, None, None));
    steps(&mut w, 1);
    assert!(w.squads[&g].firing_positions_active);
    assert!(
        !w.activate_squad_ability(0, g, stem, here, None, None),
        "too soon to switch off (1.5 s)"
    );
    assert!(w.squads[&g].firing_positions_active);
    // A move order while dug in turns the squad but does not move it.
    let (x0, z0) = (w.squads[&g].x, w.squads[&g].z);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: g,
            x: 10.0,
            z: -20.0,
            facing: None,
        }],
    );
    steps(&mut w, 2 * SIM_TICK_HZ);
    let s = &w.squads[&g];
    assert!(
        dist_sq(s.x, s.z, x0, z0) < 0.25,
        "moved to ({}, {})",
        s.x,
        s.z
    );
    assert!(s.firing_positions_active);
    // After the on-recharge it switches off and starts the 10 s off-recharge.
    assert!(w.activate_squad_ability(0, g, stem, here, None, None));
    steps(&mut w, 1);
    assert!(!w.squads[&g].firing_positions_active);
    let view = w
        .squad_retail_abilities(g)
        .into_iter()
        .find(|a| a.spec.stem == stem)
        .unwrap();
    assert!(view.cooldown_remaining_secs > 9.0, "{view:?}");
    assert!(
        !w.activate_squad_ability(0, g, stem, here, None, None),
        "recharging"
    );
    // It walks again.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: g,
            x: 10.0,
            z: -20.0,
            facing: None,
        }],
    );
    steps(&mut w, 3 * SIM_TICK_HZ);
    let s = &w.squads[&g];
    assert!(
        dist_sq(s.x, s.z, x0, z0) > 4.0,
        "still at ({}, {})",
        s.x,
        s.z
    );
    steps(&mut w, 8 * SIM_TICK_HZ);
    let at = (w.squads[&g].x, w.squads[&g].z);
    assert!(
        w.activate_squad_ability(0, g, stem, at, None, None),
        "recharged after 10 s"
    );
}

// ---- BUG-091: commander field defenses come from the retail rows -----------------------------

fn unlock_commander(w: &mut SimWorld, server: u32) {
    w.set_player_retail_commanders(0, [Some(server), None, None]);
    w.apply_commands(
        0,
        &[SimCommand::SelectRetailCommander { server_id: server }],
    );
    for a in crate::RetailCommander::by_server_id(server)
        .unwrap()
        .doctrine()
    {
        w.players[0].doctrine_unlocks.insert(a.rgd_path.to_string());
    }
}

#[test]
fn bug091_defensive_commanders_open_their_retail_rows() {
    struct Case {
        f: Faction,
        foe: Faction,
        builder: &'static str,
        server: u32,
        locked: &'static [K],
        free: &'static [K],
        never: &'static [K],
    }
    let cases = [
        Case {
            f: Faction::Soviet,
            foe: Faction::Wehrmacht,
            builder: "combat_engineer_squad_mp",
            server: 7546,
            locked: &[K::TankTrap],
            free: &[K::BarbedWire],
            never: &[K::Sandbags, K::Bunker],
        },
        Case {
            f: Faction::Wehrmacht,
            foe: Faction::Soviet,
            builder: "pioneer_squad_mp",
            server: 7541,
            locked: &[K::TankTrap, K::Pak43],
            free: &[K::BarbedWire, K::SMineField, K::Bunker],
            never: &[],
        },
        Case {
            f: Faction::British,
            foe: Faction::Wehrmacht,
            builder: "sapper_squad_mp",
            server: 450553,
            locked: &[K::Sandbags, K::SlitTrench],
            free: &[K::BarbedWire],
            never: &[K::TankTrap],
        },
    ];
    for c in cases {
        let Some((l, mut w)) = live_pair(c.f, c.foe) else {
            return;
        };
        let e = w.spawn_blueprint(0, l.blueprint(c.builder)).unwrap();
        put(&mut w, e, 0.0, -40.0);
        for k in c.locked.iter().chain(c.never) {
            assert!(
                !w.m53_retail_row_unlocks(e, *k),
                "{:?} {k:?} open without a commander",
                c.f
            );
        }
        for k in c.free {
            assert!(
                w.m53_retail_row_unlocks(e, *k),
                "{:?} {k:?} needs no commander",
                c.f
            );
        }
        unlock_commander(&mut w, c.server);
        for k in c.locked.iter().chain(c.free) {
            assert!(
                w.m53_retail_row_unlocks(e, *k),
                "{:?} {k:?} after {}",
                c.f,
                c.server
            );
        }
        for k in c.never {
            assert!(
                !w.m53_retail_row_unlocks(e, *k),
                "{:?} {k:?} is no row of {}",
                c.f,
                c.server
            );
        }
    }
}

#[test]
fn bug091_build_order_follows_the_retail_row() {
    let Some((l, _)) = live_pair(Faction::Wehrmacht, Faction::Soviet) else {
        return;
    };
    let (x, z) = (6.0, -40.0);
    let try_build = |server: Option<u32>, kind: K| {
        let mut w = live_pair(Faction::Wehrmacht, Faction::Soviet).unwrap().1;
        let pio = w
            .spawn_blueprint(0, l.blueprint("pioneer_squad_mp"))
            .unwrap();
        put(&mut w, pio, 0.0, -40.0);
        if let Some(s) = server {
            unlock_commander(&mut w, s);
        }
        let n = w.field_defenses.len();
        w.apply_commands(
            0,
            &[SimCommand::BuildFieldDefense {
                squad_id: pio,
                kind,
                x,
                z,
                yaw: 0.0,
            }],
        );
        w.field_defenses.len() > n
    };
    assert!(!try_build(None, K::TankTrap), "no tank traps by default");
    assert!(
        !try_build(Some(5927), K::TankTrap),
        "a non-defensive commander opens none"
    );
    assert!(
        try_build(Some(7541), K::TankTrap),
        "Defensive Doctrine opens tank traps"
    );
    assert!(try_build(None, K::BarbedWire), "wire needs no commander");
}

#[test]
fn bug091_can_build_no_longer_grants_commander_rows() {
    for c in [
        None,
        Some(CommanderId::FestungArmor),
        Some(CommanderId::JaegerArmor),
    ] {
        assert!(!K::can_build(
            Faction::Wehrmacht,
            SquadRole::Pioneer,
            c,
            K::Pak43
        ));
        assert!(!K::can_build(
            Faction::Wehrmacht,
            SquadRole::Pioneer,
            c,
            K::TankTrap
        ));
        assert!(!K::can_build(
            Faction::Okw,
            SquadRole::Pioneer,
            c,
            K::SMineField
        ));
        assert!(!K::can_build(
            Faction::British,
            SquadRole::Pioneer,
            c,
            K::Sandbags
        ));
        assert!(K::can_build(
            Faction::Wehrmacht,
            SquadRole::Pioneer,
            c,
            K::SMineField
        ));
        assert!(K::can_build(
            Faction::British,
            SquadRole::Pioneer,
            c,
            K::BarbedWire
        ));
    }
}

// ---- BUG-092: AT guns versus infantry, barrages hold the main gun -----------------------------

#[test]
fn bug092_at_weapons_read_the_retail_infantry_row() {
    let Some((l, _)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let zis = "attrib/weapon/soviet/ballistic_weapon/anti_tank_gun/zis3_76mm_m1942__at_gun_mp.rgd";
    assert_eq!(infantry_row(&l, zis, "accuracy_multiplier"), Some(1.0));
    assert_eq!(infantry_row(&l, zis, "damage_multiplier"), Some(0.25));
    let bp = l.blueprint("m1942_zis-3_76mm_at_gun_squad_mp");
    assert_eq!(
        (bp.weapon.infantry_acc_mult, bp.weapon.infantry_dmg_mult),
        (1.0, 0.25)
    );
    let slots = l.db.live_slot_weapons.as_ref().unwrap();
    for (stem, acc, dmg) in [
        ("panzerschreck_54_atw_mp", 0.5, 0.25),
        ("m9_bazooka_mp", 0.5, 0.75),
        ("piat_launcher_mp", 0.5, 0.75),
    ] {
        let wp = &slots[stem];
        assert_eq!(
            (wp.infantry_acc_mult, wp.infantry_dmg_mult),
            (acc, dmg),
            "{stem}"
        );
    }
    let rifle = l.blueprint("conscript_squad_mp");
    assert_eq!(
        (
            rifle.weapon.infantry_acc_mult,
            rifle.weapon.infantry_dmg_mult
        ),
        (1.0, 1.0),
        "no row stays 1"
    );
}

#[test]
fn bug092_zis3_hurts_infantry_at_a_quarter_of_its_damage() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let zis = w
        .spawn_blueprint(0, l.blueprint("m1942_zis-3_76mm_at_gun_squad_mp"))
        .unwrap();
    put(&mut w, zis, 0.0, -50.0);
    let raw = w.squads[&zis].weapon.damage;
    assert_eq!(raw, 160.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -25.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let mut worst = 0.0f32;
    for _ in 0..(40 * SIM_TICK_HZ) {
        let before: Vec<f32> = w.squads[&foe].model_hps.clone();
        w.step();
        let Some(f) = w.squads.get_mut(&foe) else {
            break;
        };
        for (b, a) in before.iter().zip(f.model_hps.iter()) {
            worst = worst.max(b - a);
        }
        f.model_hps.iter_mut().for_each(|h| *h = 1.0e4);
    }
    assert!(worst > 0.0, "the gun hit someone");
    assert!(
        worst <= raw * 0.25 + 1e-3,
        "one soldier took {worst} (> 160 x 0.25)"
    );
}

#[test]
fn bug092_su76_holds_its_gun_while_the_barrage_fires() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let su = w.spawn_blueprint(0, l.blueprint("su-76m_mp")).unwrap();
    put(&mut w, su, 0.0, -60.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -35.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    assert!(w.activate_squad_ability(0, su, "su-76_barrage_ability_mp", (20.0, -5.0), None, None));
    let (mut during, mut after, mut busy_ticks) = (0usize, 0usize, 0usize);
    for _ in 0..(60 * SIM_TICK_HZ) {
        let busy = w.m53_barrage_active(su);
        w.step();
        // The SU-76 is team 0's only shooter (vehicle cannon shots carry no ShotShooter).
        let fired = w.last_shots.iter().filter(|s| s.team == 0).count();
        if busy && w.m53_barrage_active(su) {
            busy_ticks += 1;
            during += fired;
        } else if !busy {
            after += fired;
        }
        if let Some(f) = w.squads.get_mut(&foe) {
            f.model_hps.iter_mut().for_each(|h| *h = 1.0e4);
        }
    }
    assert!(
        busy_ticks >= 15 * SIM_TICK_HZ as usize,
        "the barrage ran ({busy_ticks} ticks)"
    );
    assert_eq!(during, 0, "no main-gun shots while the barrage fires");
    assert!(after > 0, "the gun fires again afterwards");
}

// ---- BUG-093: SU-76 barrage shells and their low arc -----------------------------------------

#[test]
fn bug093_76mm_he_shells_fly_the_retail_low_arc() {
    let Some((l, w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    for (ability, proj) in LOW_ARC_GUN_BARRAGES {
        let p = format!("attrib/ebps/projectile/{proj}.rgd");
        assert_eq!(
            rgd_f32(&l, &p, &["projectile_ext", "speed"]),
            LOW_ARC_76MM_HE.speed
        );
        assert_eq!(
            rgd_f32(&l, &p, &["projectile_ext", "acceleration"]),
            LOW_ARC_76MM_HE.gravity
        );
        assert_eq!(
            w.retail_projectile_arc(proj),
            Some(LOW_ARC_76MM_HE),
            "{proj}"
        );
        let (stem, arc) = w.m53_gun_barrage_arc(ability).unwrap();
        assert_eq!((stem, arc), (proj, LOW_ARC_76MM_HE));
    }
    assert!(
        w.m53_gun_barrage_arc("katyusha_barrage_ability_mp")
            .is_none()
    );
    let arc = LOW_ARC_76MM_HE;
    let (flight, apex) = (arc.flight_secs(60.0), arc_apex_m(&arc, 60.0));
    assert!((1.7..2.1).contains(&flight), "{flight}");
    assert!((1.5..3.0).contains(&apex), "{apex}");
    let (v, theta) = arc_solution(&arc, 60.0);
    assert!(v >= 29.0 && theta < 0.35, "{v} {theta}");
}

#[test]
fn bug093_su76_barrage_fires_six_spaced_low_arc_shells() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let su = w.spawn_blueprint(0, l.blueprint("su-76m_mp")).unwrap();
    put(&mut w, su, 0.0, -60.0);
    let stem = "su-76_barrage_ability_mp";
    let spec = w
        .squad_retail_abilities(su)
        .into_iter()
        .find(|a| a.spec.stem == stem)
        .unwrap()
        .spec;
    assert_eq!(spec.shells, 6);
    assert!(
        (spec.shell_interval_secs - 3.5625).abs() < 0.01,
        "{}",
        spec.shell_interval_secs
    );
    assert_eq!(spec.damage, 80.0);
    assert_eq!(spec.range_max, 80.0);
    assert!(w.activate_squad_ability(0, su, stem, (0.0, -10.0), None, None));
    let mut seen: BTreeMap<u32, (u64, f32, ShellArc)> = BTreeMap::new();
    for _ in 0..(40 * SIM_TICK_HZ) {
        w.step();
        for g in &w.grenades {
            if seen.contains_key(&g.id) {
                continue;
            }
            let arc = w
                .shell_arc(g.id)
                .cloned()
                .unwrap_or_else(|| panic!("shell {} has no arc", g.id));
            seen.insert(g.id, (w.tick, g.fuse_total, arc));
        }
    }
    assert_eq!(seen.len(), 6, "{seen:?}");
    let ticks: Vec<u64> = seen.values().map(|s| s.0).collect();
    for pair in ticks.windows(2) {
        let gap = (pair[1] - pair[0]) as f32 * SIM_DT;
        assert!(
            (gap - 3.5625).abs() <= SIM_DT + 0.01,
            "gap {gap} s: {ticks:?}"
        );
    }
    for (id, (_, fuse, arc)) in &seen {
        assert_eq!(arc.grenade_id, *id);
        assert_eq!(arc.projectile_stem, "su76_he_76mm_shell_mp");
        assert!(arc.low_angle);
        let d = dist_sq(arc.from.0, arc.from.1, arc.to.0, arc.to.1).sqrt();
        assert!(
            (*fuse - LOW_ARC_76MM_HE.flight_secs(d)).abs() < 1e-3,
            "fuse {fuse} over {d} m"
        );
        assert!((*fuse - arc.flight_secs).abs() < 1e-6);
        assert!(arc.apex_m > 0.5 && arc.apex_m < 3.0, "apex {}", arc.apex_m);
    }
    assert!(
        w.m53.shell_arcs.is_empty(),
        "arcs are dropped once the shells land"
    );
}

#[test]
fn bug093_zis3_he_barrage_is_retail() {
    let Some((l, mut w)) = live_pair(Faction::Soviet, Faction::Wehrmacht) else {
        return;
    };
    let zis = w
        .spawn_blueprint(0, l.blueprint("m1942_zis-3_76mm_at_gun_squad_mp"))
        .unwrap();
    put(&mut w, zis, 0.0, -60.0);
    let spec = w
        .squad_retail_abilities(zis)
        .into_iter()
        .find(|a| a.spec.stem == "at_76mm_he_barrage_ability_mp")
        .unwrap()
        .spec;
    assert_eq!(spec.shells, 4);
    // Milestone 85 (BUG-501): the reload takes the cooldown's place, 1 s less than their sum.
    assert!(
        (spec.shell_interval_secs - 4.25).abs() < 0.01,
        "{}",
        spec.shell_interval_secs
    );
    assert_eq!((spec.damage, spec.range_max), (80.0, 60.0));
}
