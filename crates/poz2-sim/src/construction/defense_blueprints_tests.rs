//! Milestone 46: JD's playtest fixes. German Pioneer MP40 cadence (retail burst range
//! curves), dragged wire / sandbag lines built end to end, unbuilt free blueprints that
//! die, and shift-queued captures.
use crate::*;
use crate::construction::defense_blueprints::*;
use crate::protocol::QueuedOrder;

fn live_db() -> Option<ArmyStatsDb> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    let vfs = poz2_vfs::Vfs::mount(&dir, "english").ok()?;
    Some(ArmyStatsDb::load_from_vfs(&vfs))
}

fn live_world(f0: Faction, f1: Faction, db: ArmyStatsDb) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 46,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 4646,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// The retail German Pioneer MP40 (`eg_pioneer_mp40_smg_mp`, patch 4.0.24336.0): burst
/// `1.75-2.5 s` at `8 /s` with duration curve `0.75 / 0.5 / 0.25` and rate curve
/// `1 / 0.875 / 0.75`, cooldown `1.25-2 s` x `0.75 / 1.25 / 1.5`, fire aim `0.25-0.5 s`
/// x `0.375 / 1.25 / 2`, ranges 8 / 15 / 30 m, moving burst x0.375.
fn pioneer_mp40() -> WeaponStats {
    WeaponStats {
        name: "MP40".into(),
        damage: 4.0,
        range_near: 8.0,
        range_mid: 15.0,
        range_far: 35.0,
        range_far_band: 30.0,
        acc_near: 0.463,
        acc_mid: 0.27,
        acc_far: 0.115,
        cooldown_secs: 1.625,
        cd_mult_near: 0.75,
        cd_mult_mid: 1.25,
        cd_mult_far: 1.5,
        aim_time_secs: 0.375,
        aim_mult_near: 0.375,
        aim_mult_mid: 1.25,
        aim_mult_far: 2.0,
        burst_duration_secs: 2.125,
        rounds_per_burst: 17,
        burst_dur_mult_near: 0.75,
        burst_dur_mult_mid: 0.5,
        burst_dur_mult_far: 0.25,
        burst_rof_mult_near: 1.0,
        burst_rof_mult_mid: 0.875,
        burst_rof_mult_far: 0.75,
        moving_burst_mult: 0.375,
        mag_size: 5,
        reload_secs: 3.15,
        ..Default::default()
    }
}

#[test]
fn pioneer_mp40_burst_shortens_with_range_like_retail() {
    let w = pioneer_mp40();
    // Burst seconds: 2.125 x 0.75 / 0.5 / 0.25.
    assert!((w.burst_secs(0.0, false) - 1.59375).abs() < 1e-4);
    assert!((w.burst_secs(15.0, false) - 1.0625).abs() < 1e-4);
    assert!((w.burst_secs(30.0, false) - 0.53125).abs() < 1e-4);
    assert!((w.burst_secs(0.0, true) - 1.59375 * 0.375).abs() < 1e-4);
    // Rounds: 17 x 0.75 = 12.75 -> 13 near, 17 x 0.5 x 0.875 = 7.4 -> 7 mid,
    // 17 x 0.25 x 0.75 = 3.2 -> 3 far.
    assert_eq!(w.rounds_in_burst(0.0, false), 13);
    assert_eq!(w.rounds_in_burst(15.0, false), 7);
    assert_eq!(w.rounds_in_burst(30.0, false), 3);
    // Cycle: aim + burst + cooldown. Retail 2.95 / 3.56 / 3.72 s; before the fix the full
    // 2.125 s burst made it 3.48 / 4.63 / 5.31 s at the same ranges.
    let near = w.effective_shot_cycle_secs(0.0, false, 1.0);
    let mid = w.effective_shot_cycle_secs(15.0, false, 1.0);
    let far = w.effective_shot_cycle_secs(30.0, false, 1.0);
    assert!(
        (near - (0.140625 + 1.59375 + 1.21875)).abs() < 1e-3,
        "near {near}"
    );
    assert!(
        (mid - (0.46875 + 1.0625 + 2.03125)).abs() < 1e-3,
        "mid {mid}"
    );
    assert!((far - (0.75 + 0.53125 + 2.4375)).abs() < 1e-3, "far {far}");
    // Single-shot weapons keep one round.
    let rifle = WeaponStats {
        rounds_per_burst: 1,
        ..Default::default()
    };
    assert_eq!(rifle.rounds_in_burst(20.0, true), 1);
}

/// Live archive: the Pioneer squad carries `eg_pioneer_mp40_smg_mp` with its burst curves,
/// and over a minute it fires the retail number of bursts at every range.
#[test]
fn live_pioneers_fire_retail_mp40_bursts() {
    let Some(db) = live_db() else {
        return;
    };
    let w = &db.german_pioneer.weapon;
    assert_eq!(w.weapon_stem, "eg_pioneer_mp40_smg_mp");
    assert_eq!(w.rounds_per_burst, 17);
    assert_eq!(
        (
            w.burst_dur_mult_near,
            w.burst_dur_mult_mid,
            w.burst_dur_mult_far
        ),
        (0.75, 0.5, 0.25)
    );
    assert_eq!(
        (
            w.burst_rof_mult_near,
            w.burst_rof_mult_mid,
            w.burst_rof_mult_far
        ),
        (1.0, 0.875, 0.75)
    );
    assert!((w.moving_burst_mult - 0.375).abs() < 1e-6);
    assert!((w.effective_shot_cycle_secs(30.0, false, 1.0) - 3.71875).abs() < 1e-3);
    // Sturmpioneer MP44: `0.125` far burst curve.
    assert!((db.okw_sturmpioneer.weapon.burst_dur_mult_far - 0.125).abs() < 1e-6);
    for (dist, min_bursts) in [(6.0f32, 18), (25.0, 16)] {
        let mut w = live_world(Faction::Wehrmacht, Faction::Soviet, db.clone());
        let a = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let t = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, a, 0.0, 0.0);
        put(&mut w, t, dist, 0.0);
        w.squads.get_mut(&t).unwrap().hold_fire = true;
        let mut bursts = 0;
        for _ in 0..(60 * SIM_TICK_HZ) {
            if let Some(sq) = w.squads.get_mut(&t) {
                for h in sq.model_hps.iter_mut() {
                    *h = 10_000.0;
                }
                sq.suppression = 0.0;
            }
            w.step();
            bursts += w.last_shots.iter().filter(|s| s.team == 0).count();
        }
        // Before the fix: 16 bursts a minute at 6 m and 12 at 25 m.
        assert!(bursts >= min_bursts, "{bursts} bursts at {dist} m");
    }
}

// ---- 2. dragged lines --------------------------------------------------------------------

fn line_segments(n: usize) -> Vec<(f32, f32, f32)> {
    (0..n)
        .map(|i| (10.0 + 3.6 * i as f32, -30.0, std::f32::consts::FRAC_PI_2))
        .collect()
}

/// The commands a plain (non-Shift) drag sends: every segment at once, far end first.
fn drag_line(w: &mut SimWorld, eng: SquadId, kind: FieldDefenseKind, n: usize) -> Vec<u32> {
    let before = w.next_defense_id;
    let cmds: Vec<SimCommand> = line_segments(n)
        .iter()
        .rev()
        .map(|&(x, z, yaw)| SimCommand::BuildFieldDefense {
            squad_id: eng,
            kind,
            x,
            z,
            yaw,
        })
        .collect();
    w.apply_commands(0, &cmds);
    w.field_defenses
        .iter()
        .filter(|d| d.id >= before)
        .map(|d| d.id)
        .collect()
}

fn engineer(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    // Defensive Fortifications (`advanced_defensive_fortifications`) opens the Pioneers'
    // retail tank-trap row; their sandbag fence needs nothing (Milestone 53, BUG-091).
    let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| r.upgrade == "advanced_defensive_fortifications")
        .unwrap();
    w.players[0]
        .doctrine_unlocks
        .insert(row.rgd_path.to_string());
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(w, eng, x, z);
    eng
}

#[test]
fn engineers_build_every_segment_of_a_dragged_wire_line() {
    for kind in [
        FieldDefenseKind::BarbedWire,
        FieldDefenseKind::Sandbags,
        FieldDefenseKind::TankTrap,
    ] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let eng = engineer(&mut w, 8.0, -36.0);
        let ids = drag_line(&mut w, eng, kind, 5);
        assert_eq!(ids.len(), 5, "{kind:?}: every blueprint goes down at once");
        // The builder starts at the anchor (first) segment.
        let anchor = *ids
            .iter()
            .min_by(|a, b| {
                let x = |id: &u32| w.field_defenses.iter().find(|d| d.id == *id).unwrap().x;
                x(a).total_cmp(&x(b))
            })
            .unwrap();
        assert_eq!(
            w.squads[&eng].order,
            OrderKind::ConstructDefense(anchor),
            "{kind:?}"
        );
        for _ in 0..(240 * SIM_TICK_HZ) {
            w.step();
            if ids.iter().all(|id| {
                w.field_defenses
                    .iter()
                    .any(|d| d.id == *id && d.build_progress >= 1.0)
            }) {
                break;
            }
        }
        for id in &ids {
            let d = w.field_defenses.iter().find(|d| d.id == *id).unwrap();
            assert!(
                !d.destroyed,
                "{kind:?} segment {id} died while its line was being built"
            );
            assert!(
                d.build_progress >= 1.0,
                "{kind:?} segment {id} at {:.2}",
                d.build_progress
            );
        }
        assert_eq!(
            w.squads[&eng].order,
            OrderKind::None,
            "{kind:?}: done with the line"
        );
    }
}

#[test]
fn shift_queued_line_chains_and_keeps_each_segment_yaw() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, 8.0, -36.0);
    let cmds: Vec<SimCommand> = line_segments(3)
        .into_iter()
        .map(|(x, z, yaw)| {
            SimCommand::Queued(Box::new(SimCommand::BuildFieldDefense {
                squad_id: eng,
                kind: FieldDefenseKind::BarbedWire,
                x,
                z,
                yaw,
            }))
        })
        .collect();
    w.apply_commands(0, &cmds);
    steps(&mut w, 120.0);
    let wire: Vec<&FieldDefense> = w
        .field_defenses
        .iter()
        .filter(|d| d.kind == FieldDefenseKind::BarbedWire)
        .collect();
    assert_eq!(wire.len(), 3);
    for d in wire {
        assert!(
            d.build_progress >= 1.0 && !d.destroyed,
            "segment {} at {:.2}",
            d.id,
            d.build_progress
        );
        assert!(
            (d.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "line yaw kept: {}",
            d.yaw
        );
    }
}

#[test]
fn a_squad_with_queued_orders_keeps_them_after_a_segment() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, 8.0, -36.0);
    let ids = drag_line(&mut w, eng, FieldDefenseKind::BarbedWire, 2);
    w.apply_commands(
        0,
        &[SimCommand::QueueOrder {
            squad_id: eng,
            order: QueuedOrder::Move {
                x: -20.0,
                z: -40.0,
                facing: None,
            },
        }],
    );
    steps(&mut w, 60.0);
    let sq = &w.squads[&eng];
    assert!(
        dist_sq(sq.x, sq.z, -20.0, -40.0) < 4.0 * 4.0,
        "the queued move ran ({}, {})",
        sq.x,
        sq.z
    );
    // The other segment was left behind and fell down.
    let built = ids
        .iter()
        .filter(|id| {
            w.field_defenses
                .iter()
                .any(|d| d.id == **id && d.build_progress >= 1.0)
        })
        .count();
    assert_eq!(built, 1);
}

// ---- 3. unbuilt free blueprints die ------------------------------------------------------

#[test]
fn an_abandoned_free_blueprint_collapses_and_a_tended_line_does_not() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, 8.0, -36.0);
    let ids = drag_line(&mut w, eng, FieldDefenseKind::BarbedWire, 4);
    // While he works on segment 1 the other three stand, even past the grace windows.
    steps(&mut w, ABANDONED_BLUEPRINT_GRACE_SECS + 4.0);
    for id in &ids {
        assert!(
            !w.field_defenses
                .iter()
                .find(|d| d.id == *id)
                .unwrap()
                .destroyed,
            "segment {id}"
        );
    }
    // He is ordered away: the unfinished blueprints go after their grace.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: eng,
            x: -40.0,
            z: -40.0,
            facing: None,
        }],
    );
    steps(&mut w, ABANDONED_BLUEPRINT_GRACE_SECS + 1.0);
    for id in &ids {
        let d = w.field_defenses.iter().find(|d| d.id == *id).unwrap();
        if d.build_progress < 0.999 {
            assert!(
                d.destroyed,
                "abandoned segment {id} at {:.2} still stands",
                d.build_progress
            );
        }
    }
    assert!(w.m46.unattended_secs.is_empty());
}

#[test]
fn an_unstarted_blueprint_whose_builder_dies_goes_quickly() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, -60.0, -36.0);
    let ids = drag_line(&mut w, eng, FieldDefenseKind::Sandbags, 1);
    steps(&mut w, 1.0);
    w.squads.get_mut(&eng).unwrap().models = 0;
    steps(&mut w, UNSTARTED_BLUEPRINT_GRACE_SECS + 0.5);
    let d = w.field_defenses.iter().find(|d| d.id == ids[0]).unwrap();
    assert_eq!(d.build_progress, 0.0);
    assert!(d.destroyed);
}

#[test]
fn paid_and_finished_defenses_never_decay() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, -60.0, -36.0);
    let wire = drag_line(&mut w, eng, FieldDefenseKind::BarbedWire, 1)[0];
    w.field_defenses
        .iter_mut()
        .find(|d| d.id == wire)
        .unwrap()
        .build_progress = 1.0;
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: eng,
            kind: FieldDefenseKind::Bunker,
            x: 30.0,
            z: 30.0,
            yaw: 0.0,
        }],
    );
    let bunker = w
        .field_defenses
        .iter()
        .find(|d| d.kind == FieldDefenseKind::Bunker)
        .map(|d| d.id);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: eng,
            x: -80.0,
            z: -40.0,
            facing: None,
        }],
    );
    steps(&mut w, 30.0);
    assert!(
        !w.field_defenses
            .iter()
            .find(|d| d.id == wire)
            .unwrap()
            .destroyed
    );
    if let Some(b) = bunker {
        assert!(
            !w.field_defenses
                .iter()
                .find(|d| d.id == b)
                .unwrap()
                .destroyed,
            "a paid bunker waits"
        );
    }
}

#[test]
fn unbuilt_blueprint_health_grows_with_progress_and_one_hit_kills_it() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, -60.0, -36.0);
    let id = drag_line(&mut w, eng, FieldDefenseKind::Sandbags, 1)[0];
    let d = w.field_defenses.iter().find(|d| d.id == id).unwrap();
    assert!(
        (d.hp - d.max_hp * UNBUILT_DEFENSE_HP_FLOOR).abs() < 1e-3,
        "fresh blueprint {}",
        d.hp
    );
    assert_eq!(
        initial_defense_hp(FieldDefenseKind::Bunker, 100.0),
        20.0,
        "paid kinds unchanged"
    );
    // One rifle volley's worth breaks it.
    w.damage_field_defense(id, 12.0);
    assert!(
        w.field_defenses
            .iter()
            .find(|d| d.id == id)
            .unwrap()
            .destroyed
    );
}

#[test]
fn enemies_shoot_unbuilt_blueprints_and_any_vehicle_crushes_a_fresh_one() {
    // An idle enemy rifle squad with nothing else to shoot opens up on a blueprint.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, -60.0, -36.0);
    let id = drag_line(&mut w, eng, FieldDefenseKind::BarbedWire, 1)[0];
    let (bx, bz) = w
        .field_defenses
        .iter()
        .find(|d| d.id == id)
        .map(|d| (d.x, d.z))
        .unwrap();
    let rifles = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, rifles, bx + 14.0, bz);
    steps(&mut w, 2.0);
    assert!(
        w.field_defenses
            .iter()
            .find(|d| d.id == id)
            .unwrap()
            .destroyed,
        "shot to pieces"
    );

    // A friendly light vehicle drives straight over a fresh tank-trap blueprint.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let eng = engineer(&mut w, -60.0, -36.0);
    let id = drag_line(&mut w, eng, FieldDefenseKind::TankTrap, 1)[0];
    let (bx, bz) = w
        .field_defenses
        .iter()
        .find(|d| d.id == id)
        .map(|d| (d.x, d.z))
        .unwrap();
    let car = w.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
    put(&mut w, car, bx, bz);
    w.squads.get_mut(&car).unwrap().cur_speed = 3.0;
    w.step_m46_crush_fragile_blueprints();
    assert!(
        w.field_defenses
            .iter()
            .find(|d| d.id == id)
            .unwrap()
            .destroyed,
        "crushed"
    );
}

// ---- 5. shift-queued captures -------------------------------------------------------------

#[test]
fn shift_queued_captures_take_each_point_in_turn() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, -40.0, -40.0);
    let mut ids = Vec::new();
    for (x, z) in [(-30.0, -40.0), (-30.0, -10.0), (-55.0, 10.0)] {
        let id = w.points.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        w.points.push(CapturePoint {
            id,
            kind: PointKind::Strategic,
            x,
            z,
            sector_id: 0,
            owner_team: if ids.len() == 1 { Some(1) } else { None },
            capture_progress: if ids.len() == 1 { 1.0 } else { 0.0 },
            capturing_team: None,
            contested: false,
        });
        ids.push(id);
    }
    // A plain capture, then two Shift+right-clicks (the battlefield's typed form and the
    // minimap's `Queued` form).
    w.apply_commands(
        0,
        &[
            SimCommand::Capture {
                squad_id: inf,
                point_id: ids[0],
            },
            SimCommand::QueueOrder {
                squad_id: inf,
                order: QueuedOrder::Capture { point_id: ids[1] },
            },
            SimCommand::Queued(Box::new(SimCommand::Capture {
                squad_id: inf,
                point_id: ids[2],
            })),
        ],
    );
    assert_eq!(w.squads[&inf].order_queue.len(), 2);
    assert_eq!(
        w.queued_order_waypoints(inf).len(),
        2,
        "both queued flags get a preview line"
    );
    let mut order = Vec::new();
    for _ in 0..(300 * SIM_TICK_HZ) {
        w.step();
        for id in &ids {
            if !order.contains(id)
                && w.points
                    .iter()
                    .any(|p| p.id == *id && p.owner_team == Some(0))
            {
                order.push(*id);
            }
        }
        if order.len() == ids.len() {
            break;
        }
    }
    assert_eq!(order, ids, "captured one after another");
}
