//! Milestone 68 lane A gates: JD's 2026-12-14 playtest (BUG-250..270), sim, map and AI side.
//! Each test names the bug it pins down.
use poz2_map::portable_math::PortableMath;
use crate::*;

/// The flat test map on a 2 m nav grid (128 x 128 cells over 256 m).
fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 6868,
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
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
}

fn spawn_stem(w: &mut SimWorld, pid: PlayerId, sbps: &str, x: f32, z: f32) -> SquadId {
    let unit = roster_unit(sbps).unwrap_or_else(|| panic!("{sbps} in the roster"));
    let id = w
        .spawn_blueprint(pid, w.stats.roster_blueprint(unit))
        .unwrap();
    put(w, id, x, z);
    id
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..((secs * SIM_TICK_HZ as f32).round() as usize) {
        w.step();
    }
}

fn drive_ai(w: &mut SimWorld, ais: &mut [Option<crate::ai::TacticalAiController>]) {
    use crate::PlayerController;
    let mut all = Vec::new();
    for (pid, ai) in ais.iter_mut().enumerate() {
        if let Some(ai) = ai
            && ai.thinks_at(w.tick)
        {
            let obs = w.observe(pid as PlayerId);
            let c = ai.decide(&obs);
            all.push((pid as PlayerId, c));
        }
    }
    for (pid, cmds) in all {
        w.apply_commands(pid, &cmds);
    }
}

/// An unkillable squad that holds its fire.
fn dummy(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).unwrap();
    put(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.hold_fire = true;
    sq.model_hps.iter_mut().for_each(|h| *h = 1.0e6);
    id
}

fn shells_in_flight(w: &SimWorld, seen: &mut BTreeSet<u32>) {
    for g in w
        .grenades
        .iter()
        .filter(|g| matches!(g.payload, GrenadePayload::Shell { .. }))
    {
        seen.insert(g.id);
    }
}

// ---- BUG-261: the AI fires its Walking Stuka -----------------------------------------

/// BUG-261: an AI Walking Stuka with two seen Conscript squads 55 m away (no MG, gun or
/// garrison among them) fires its creeping barrage on them, at every level.
#[test]
fn ai_walking_stuka_barrages_seen_infantry() {
    for level in [5u8, 10, 18] {
        let mut w = world(Faction::Okw, Faction::Soviet);
        w.squads.clear();
        let stuka = spawn_stem(
            &mut w,
            0,
            "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
            0.0,
            0.0,
        );
        assert_eq!(w.squads[&stuka].role, SquadRole::RocketArtillery);
        w.squads
            .get_mut(&stuka)
            .unwrap()
            .model_hps
            .iter_mut()
            .for_each(|h| *h = 1.0e6);
        // A spotter 25 m short of the enemy, so the knot is seen.
        dummy(&mut w, 0, SquadRole::LineInfantry, 0.0, 30.0);
        dummy(&mut w, 1, SquadRole::LineInfantry, -4.0, 55.0);
        dummy(&mut w, 1, SquadRole::LineInfantry, 4.0, 57.0);
        w.players[0].resources = Resources {
            manpower: 0.0,
            munitions: 0.0,
            fuel: 0.0,
        };
        let mut ais = [
            Some(
                crate::ai::TacticalAiController::new_with_level(0, level)
                    .with_strategy_seed(w.seed),
            ),
            None,
        ];
        let mut shells = BTreeSet::new();
        for _ in 0..(25 * SIM_TICK_HZ) {
            drive_ai(&mut w, &mut ais);
            w.step();
            shells_in_flight(&w, &mut shells);
        }
        assert!(
            shells.len() >= 6,
            "level {level}: the Walking Stuka fired {} rockets",
            shells.len()
        );
    }
}

// ---- BUG-254 / BUG-260 / BUG-265: towed AT guns ------------------------------------------

fn pak40(w: &mut SimWorld) -> SquadId {
    let gun = spawn_stem(w, 0, "pak40_75mm_at_gun_squad_mp", 0.0, 0.0);
    w.squads
        .get_mut(&gun)
        .unwrap()
        .model_hps
        .iter_mut()
        .for_each(|h| *h = 1.0e6);
    gun
}

/// BUG-254: a PaK 40 drops its trails in the retail 1.5 s before it can fire and reports
/// it to the renderer.
#[test]
fn at_gun_drops_trails_before_it_is_set_up() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let gun = pak40(&mut w);
    {
        let sq = w.squads.get_mut(&gun).unwrap();
        sq.setup_progress = 0.0;
    }
    let st = w.squads[&gun].at_gun_motion_state().expect("an AT gun");
    assert_eq!(
        (st.setup_secs, st.teardown_secs),
        (
            crate::combat::at_gun_handling::AT_GUN_TRAIL_DROP_SECS,
            crate::combat::at_gun_handling::AT_GUN_TRAIL_LIFT_SECS
        )
    );
    assert!((st.cone_half_angle_rad - 30f32.to_radians()).abs() < 1e-5);
    steps(&mut w, 1.0);
    let st = w.squads[&gun].at_gun_motion_state().unwrap();
    assert_eq!(st.phase, crate::combat::at_gun_handling::AtGunPhase::SettingUp, "{st:?}");
    assert!(!w.squads[&gun].is_deployed(), "not braced after 1 s");
    steps(&mut w, 0.625);
    let st = w.squads[&gun].at_gun_motion_state().unwrap();
    assert!(w.squads[&gun].is_deployed(), "braced after 1.5 s");
    assert_eq!(st.phase, crate::combat::at_gun_handling::AtGunPhase::SetUp);
    assert!(!st.trails_lifted && st.trail_lift == 0.0);
    let rifle = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    assert!(w.squads[&rifle].at_gun_motion_state().is_none());
}

/// BUG-254: a set-up PaK 40 lays its barrel on a tank 20 degrees off its heading; the
/// carriage never moves.
#[test]
fn set_up_at_gun_traverses_barrel_only_inside_its_cone() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let gun = pak40(&mut w);
    steps(&mut w, 2.0);
    assert!(w.squads[&gun].is_deployed());
    let a = 20f32.to_radians();
    dummy(
        &mut w,
        1,
        SquadRole::LightTank,
        30.0 * a.psin(),
        30.0 * a.pcos(),
    );
    let mut fired = false;
    for _ in 0..(4 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&gun];
        assert_eq!(sq.facing_yaw, 0.0, "the carriage slewed");
        assert!(sq.is_deployed(), "the trails came up for an in-cone target");
        fired |= sq.shot_cooldown > 0.0;
    }
    let st = w.squads[&gun].at_gun_motion_state().unwrap();
    assert!(
        (st.barrel_yaw - a).abs() < 5f32.to_radians(),
        "barrel at {:.1} deg",
        st.barrel_yaw.to_degrees()
    );
    assert!(fired, "it fired once laid");
}

/// BUG-260 / BUG-265: a tank ordered as target 90 degrees off the cone: the crew lifts the
/// trails (1.3 s) with the carriage still, only then turns it (75 deg/s), and drops the
/// trails (1.5 s) before the first shot. The carriage never turns with a trail down.
#[test]
fn at_gun_lifts_trails_pivots_then_sets_up_for_out_of_cone_target() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let gun = pak40(&mut w);
    steps(&mut w, 2.0);
    let tank = dummy(&mut w, 1, SquadRole::LightTank, 30.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: gun,
            target_id: tank,
        }],
    );
    let (mut first_turn, mut lifted_at, mut set_up_at, mut fired_at) = (None, None, None, None);
    let mut prev = w.squads[&gun].clone();
    for t in 1..=(10 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&gun];
        let st = sq.at_gun_motion_state().unwrap();
        if sq.facing_yaw != prev.facing_yaw {
            assert!(
                prev.setup_progress == 0.0 && sq.packup_timer_secs == 0.0,
                "t{t}: carriage turned with the trails down"
            );
            first_turn.get_or_insert(t);
        }
        if st.phase == crate::combat::at_gun_handling::AtGunPhase::TearingDown {
            assert_eq!(sq.facing_yaw, 0.0);
        }
        if lifted_at.is_none() && prev.packup_timer_secs > 0.0 && sq.packup_timer_secs == 0.0 {
            lifted_at = Some(t);
        }
        if first_turn.is_some() && set_up_at.is_none() && sq.is_deployed() {
            set_up_at = Some(t);
        }
        if fired_at.is_none() && sq.shot_cooldown > prev.shot_cooldown {
            fired_at = Some(t);
        }
        prev = sq.clone();
    }
    let hz = SIM_TICK_HZ as f32;
    let first_turn = first_turn.expect("the carriage turned") as f32 / hz;
    let lifted = lifted_at.expect("trails lifted") as f32 / hz;
    let set_up = set_up_at.expect("set up again") as f32 / hz;
    let fired = fired_at.expect("fired") as f32 / hz;
    assert!(
        lifted >= crate::combat::at_gun_handling::AT_GUN_TRAIL_LIFT_SECS - 0.2,
        "lift took {lifted:.2} s"
    );
    assert!(
        first_turn >= lifted,
        "turned at {first_turn:.2} s before the trails were up at {lifted:.2}"
    );
    // 90 deg at 75 deg/s, then 1.5 s down.
    assert!(
        set_up >= first_turn + 1.1 + crate::combat::at_gun_handling::AT_GUN_TRAIL_DROP_SECS - 0.2,
        "set up at {set_up:.2} s"
    );
    assert!(
        fired >= set_up,
        "fired at {fired:.2} s before the trails were down at {set_up:.2}"
    );
    let yaw = w.squads[&gun].facing_yaw;
    assert!(
        (yaw - std::f32::consts::FRAC_PI_2).abs() < 0.1,
        "carriage at {:.1} deg",
        yaw.to_degrees()
    );
}

/// BUG-254: a set-up gun ordered to move holds still while its crew lifts the trails.
#[test]
fn at_gun_tears_down_before_it_moves() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let gun = pak40(&mut w);
    steps(&mut w, 2.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: gun,
            x: 0.0,
            z: 20.0,
            facing: None,
        }],
    );
    steps(&mut w, crate::combat::at_gun_handling::AT_GUN_TRAIL_LIFT_SECS - 0.25);
    assert!(
        w.squads[&gun].z.abs() < 0.01,
        "moved off while lifting the trails"
    );
    assert_eq!(
        w.squads[&gun].at_gun_motion_state().unwrap().phase,
        crate::combat::at_gun_handling::AtGunPhase::TearingDown
    );
    steps(&mut w, 2.0);
    assert!(w.squads[&gun].z > 1.0, "moving once the trails are up");
    assert!(w.squads[&gun].at_gun_motion_state().unwrap().trails_lifted);
}

/// The live retail AT gun rows (4.0.24336.0).
#[test]
fn at_gun_retail_rows_match_the_archive() {
    let g = |s: &str| crate::combat::at_gun_handling::at_gun_retail(s).unwrap_or_else(|| panic!("{s}"));
    let pak43 = g("pak43_88mm_at_gun_squad_mp");
    assert_eq!(
        (
            pak43.cone_half_deg,
            pak43.range_max,
            pak43.rotation_rate,
            pak43.ignores_shot_blocking
        ),
        (20.0, 80.0, 20.0, true)
    );
    assert_eq!(
        (
            g("m1_57mm_at_gun_squad_mp").cone_half_deg,
            g("m1_57mm_at_gun_squad_mp").traverse_speed
        ),
        (40.0, 18.0)
    );
    assert_eq!(g("brit_6_pounder_at_gun_squad_mp").traverse_speed, 12.0);
    assert_eq!(g("m1937_53-k_45mm_at_gun_squad_mp").rotation_rate, 135.0);
    assert_eq!(g("zis3_76mm_at_gun_squad_mp").cone_half_deg, 30.0);
    let rw = g("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp");
    assert_eq!(
        (rw.setup_secs, rw.teardown_secs, rw.cone_half_deg),
        (0.75, 0.0, 35.0)
    );
    assert!(
        crate::combat::at_gun_handling::AT_GUN_RETAIL
            .iter()
            .filter(|g| g.ignores_shot_blocking)
            .count()
            == 1
    );
}

// ---- BUG-267: shot blockers -----------------------------------------------------------

/// A retail `movement_blocker_shot_block_only` (9.4 m by 2.8 m, stops shots, not sight)
/// standing across the line from the origin to (0, 30).
fn shot_block_between(w: &mut SimWorld) {
    std::sync::Arc::make_mut(&mut w.map)
        .placed_entities
        .push(poz2_map::PlacedEntity {
            id: 6767,
            ebp_name: "environment/gameplay/movement_blocker_shot_block_only".into(),
            pos: [0.0, 0.0, 15.0],
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
        });
}

/// Whether the gun of retail stem `stem` fires on a tank 30 m off behind a shot blocker
/// within 8 s.
fn gun_fires_through_blocker(faction: Faction, stem: &str) -> bool {
    let mut w = world(faction, Faction::Wehrmacht);
    w.squads.clear();
    shot_block_between(&mut w);
    assert!(
        w.shot_blocker_between(0.0, 0.0, 0.0, 30.0),
        "the blocker stands across the line"
    );
    assert!(
        !w.shot_blocker_between(10.0, 0.0, 10.0, 30.0),
        "but not beside it"
    );
    assert!(w.shot_blockers().iter().any(|b| b.entity_id == 6767));
    let gun = if roster_unit(stem).is_some() {
        spawn_stem(&mut w, 0, stem, 0.0, 0.0)
    } else {
        // The army's own AT gun (the Soviet ZiS-3 is no roster row of its own).
        let id = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        put(&mut w, id, 0.0, 0.0);
        id
    };
    if stem.starts_with("pak43") {
        // Offline stats spawn the commander PaK 43 on the PaK 40 row; a live squad carries
        // its retail stem and weapon.
        let sq = w.squads.get_mut(&gun).unwrap();
        sq.retail_squad = stem.into();
        sq.weapon.weapon_stem = "pak43_88mm_atg_mp".into();
        sq.weapon.range_far = crate::combat::shot_blockers::PAK43_RANGE_MAX_M;
        assert!(crate::combat::shot_blockers::ignores_shot_blocking(sq));
    }
    let key = format!(
        "{} {}",
        w.squads[&gun].retail_squad, w.squads[&gun].display_name
    )
    .to_ascii_lowercase();
    assert!(
        crate::combat::at_gun_handling::at_gun_retail(&key.replace(' ', "")).is_some(),
        "{stem}: spawned {key}"
    );
    w.squads
        .get_mut(&gun)
        .unwrap()
        .model_hps
        .iter_mut()
        .for_each(|h| *h = 1.0e6);
    steps(&mut w, 2.5);
    assert!(w.squads[&gun].is_deployed(), "{stem} set up");
    let tank = dummy(&mut w, 1, SquadRole::LightTank, 0.0, 30.0);
    assert!(
        w.is_squad_visible_to_team(tank, 0) || {
            w.step();
            w.is_squad_visible_to_team(tank, 0)
        },
        "{stem}: the blocker does not hide the tank"
    );
    let mut fired = false;
    for _ in 0..(8 * SIM_TICK_HZ) {
        w.step();
        fired |= w.squads[&gun].shot_cooldown > 0.0;
    }
    fired
}

/// BUG-267: the 57 mm, PaK 40 and ZiS-3 hold fire on a tank behind a shot blocker; the
/// PaK 43 (retail `ignore_shot_blocking`) fires straight through it.
#[test]
fn shot_blockers_stop_at_guns_but_not_the_pak43() {
    for (faction, stem) in [
        (Faction::UsForces, "m1_57mm_at_gun_squad_mp"),
        (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp"),
        (Faction::Soviet, "m1942_zis-3_76mm_at_gun_squad_mp"),
    ] {
        assert!(
            !gun_fires_through_blocker(faction, stem),
            "{stem} fired through the shot blocker"
        );
    }
    assert!(
        gun_fires_through_blocker(Faction::Wehrmacht, "pak43_88mm_at_gun_squad_mp"),
        "the PaK 43 ignores shot blockers"
    );
}

/// BUG-267: small arms and HMGs are blocked too; mortars arc over.
#[test]
fn shot_blockers_stop_small_arms_and_hmgs_not_mortars() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    shot_block_between(&mut w);
    let mg = spawn_stem(&mut w, 0, "mg42_heavy_machine_gun_squad_mp", 0.0, 0.0);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, 0.0);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    put(&mut w, mortar, 0.0, 0.0);
    w.step();
    for id in [mg, gren] {
        assert!(
            w.hedgerow_blocks_direct_fire(&w.squads[&id], 0.0, 30.0),
            "{:?} shoots through",
            w.squads[&id].role
        );
        assert!(
            !w.hedgerow_blocks_direct_fire(&w.squads[&id], 20.0, 30.0),
            "clear line"
        );
    }
    assert!(w.squads[&mortar].weapon.is_mortar);
    assert!(
        !w.hedgerow_blocks_direct_fire(&w.squads[&mortar], 0.0, 30.0),
        "mortars lob over"
    );
    assert!(!w.shot_blockers().is_empty());
}

// ---- BUG-259 / BUG-264: Pathfinder radio beacons -------------------------------------------

fn pathfinders(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    // USF Sniper-role stats with the retail Pathfinder stem, as the live roster spawns them.
    let id = w.spawn_squad(0, SquadRole::Sniper).unwrap();
    put(w, id, x, z);
    w.squads.get_mut(&id).unwrap().retail_squad = "pathfinder_squad_mp".into();
    assert!(crate::retail_mechanics::is_pathfinder(&w.squads[&id]));
    w.squads
        .get_mut(&id)
        .unwrap()
        .model_hps
        .iter_mut()
        .for_each(|h| *h = 1.0e6);
    id
}

fn plant(w: &mut SimWorld, pf: SquadId, x: f32, z: f32) {
    put(w, pf, x, z);
    w.apply_commands(
        0,
        &[SimCommand::PlaceRadioBeacon {
            squad_id: pf,
            x,
            z: z + 1.0,
        }],
    );
}

/// BUG-259: an army holds three beacons; the fourth order is refused with
/// "Beacon limit reached (3/3)". A scuttle runs 5 s, can be cancelled, and frees the slot.
#[test]
fn radio_beacons_cap_at_three_and_scuttle_frees_a_slot() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    w.squads.clear();
    let a = pathfinders(&mut w, -60.0, -60.0);
    let b = pathfinders(&mut w, 60.0, -60.0);
    plant(&mut w, a, -60.0, -60.0);
    plant(&mut w, b, 60.0, -60.0);
    steps(
        &mut w,
        crate::retail_mechanics::RADIO_BEACON_RECHARGE_SECS + 0.5,
    );
    plant(&mut w, a, -60.0, 60.0);
    steps(
        &mut w,
        crate::retail_mechanics::RADIO_BEACON_BUILD_SECS + 0.5,
    );
    assert_eq!(w.beacon_count(0), 3);
    assert!(w.radio_beacons.iter().all(|b| b.is_built()));
    assert!(w.beacon_limit_reached(0));
    assert!(
        !w.can_place_radio_beacon(0, b, 60.0, 60.0),
        "the cap refuses a fourth"
    );
    plant(&mut w, b, 60.0, 60.0);
    assert_eq!(w.beacon_count(0), 3, "no fourth beacon, none replaced");
    assert!(
        w.tickers
            .iter()
            .any(|t| t.text == crate::abilities::radio_beacons::BEACON_LIMIT_MESSAGE),
        "refusal shown"
    );
    assert_eq!(
        crate::abilities::radio_beacons::BEACON_LIMIT_MESSAGE,
        "Beacon limit reached (3/3)"
    );
    assert!(w.m68.last_beacon_refusal.is_some_and(|(p, _)| p == 0));

    // Scuttle, cancel inside the 5 s window: the beacon stays.
    let third = w.radio_beacons.iter().max_by_key(|b| b.id).unwrap().id;
    w.apply_commands(0, &[SimCommand::ScuttleBeacon { beacon_id: third }]);
    assert_eq!(
        w.beacon_scuttle_remaining(third),
        Some(crate::abilities::radio_beacons::BEACON_SCUTTLE_SECS)
    );
    steps(&mut w, 3.0);
    let left = w.beacon_scuttle_remaining(third).unwrap();
    assert!((left - 2.0).abs() < 0.2, "{left}");
    w.apply_commands(0, &[SimCommand::CancelScuttleBeacon { beacon_id: third }]);
    assert_eq!(w.beacon_scuttle_remaining(third), None);
    steps(&mut w, 6.0);
    assert_eq!(w.beacon_count(0), 3, "a cancelled scuttle keeps the beacon");
    // An enemy cannot scuttle it.
    w.apply_commands(1, &[SimCommand::ScuttleBeacon { beacon_id: third }]);
    assert_eq!(w.beacon_scuttle_remaining(third), None);
    // Scuttle again and let it run: the slot frees and a new beacon goes down.
    w.apply_commands(0, &[SimCommand::ScuttleBeacon { beacon_id: third }]);
    steps(&mut w, crate::abilities::radio_beacons::BEACON_SCUTTLE_SECS - 0.5);
    assert_eq!(w.beacon_count(0), 3, "still counting down");
    steps(&mut w, 0.75);
    assert_eq!(w.beacon_count(0), 2, "scuttled after 5 s");
    assert!(!w.radio_beacons.iter().any(|b| b.id == third));
    plant(&mut w, b, 60.0, 60.0);
    assert_eq!(w.beacon_count(0), 3, "the freed slot takes a new beacon");
}

/// BUG-264: a beacon is camouflaged (retail `tp_mine`, 15 m detection): hidden from an
/// enemy 20 m off, shown once one comes within 15 m; always shown to its own team.
#[test]
fn radio_beacon_camouflage_hides_until_an_enemy_comes_close() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    w.squads.clear();
    let pf = pathfinders(&mut w, 0.0, 0.0);
    plant(&mut w, pf, 0.0, 0.0);
    steps(
        &mut w,
        crate::retail_mechanics::RADIO_BEACON_BUILD_SECS + 0.5,
    );
    let bid = w.radio_beacons[0].id;
    put(&mut w, pf, -80.0, -80.0);
    let gren = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, 21.0);
    w.step();
    assert!(w.is_beacon_camouflaged(bid));
    assert!(w.is_beacon_visible_to_team(bid, 0), "own team");
    assert!(!w.is_beacon_visible_to_team(bid, 1), "hidden at 20 m");
    put(&mut w, gren, 0.0, 14.0);
    w.step();
    assert!(!w.is_beacon_camouflaged(bid));
    assert!(w.is_beacon_visible_to_team(bid, 1), "seen inside 15 m");
    assert!(w.radio_beacon_visible_to_team(bid, 1));
    // A mine sweeper uncovers it the same way.
    put(&mut w, gren, 0.0, 60.0);
    w.step();
    assert!(!w.is_beacon_visible_to_team(bid, 1));
    let sweeper = dummy(&mut w, 1, SquadRole::Pioneer, 0.0, 9.0);
    w.squads.get_mut(&sweeper).unwrap().has_minesweeper = true;
    w.step();
    assert!(w.is_beacon_visible_to_team(bid, 1), "a sweeper finds it");
}

// ---- BUG-262: Pathfinder camouflage ----------------------------------------------------

/// BUG-262: Pathfinders standing in heavy cover and out of combat 4 s go camouflaged:
/// hidden from an enemy 25 m off, seen by one within 10 m. In the open, or walking, they
/// show. Their camouflage is the retail `pathfinder_recon_mp` one.
#[test]
fn pathfinders_camouflage_in_cover_and_show_inside_detection_radius() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    w.squads.clear();
    for gx in 60..=68 {
        for gz in 60..=68 {
            w.map_mut().cover.cells[gz * 128 + gx] = poz2_map::COVER_CELL_HEAVY;
        }
    }
    let pf = pathfinders(&mut w, 0.0, 0.0);
    assert_eq!(
        crate::visibility::camouflage::squad_camo_profile(&w.squads[&pf]),
        Some(crate::visibility::camouflage::PATHFINDER_CAMO)
    );
    let gren = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, 25.0);
    w.squads.get_mut(&pf).unwrap().hold_fire = true;
    steps(&mut w, 1.0);
    assert_eq!(w.squads[&pf].cover, CoverLevel::Heavy);
    assert!(w.squads[&pf].stealthed, "camouflaged in cover");
    assert!(!w.is_squad_visible_to_team(pf, 1), "hidden at 25 m");
    put(&mut w, gren, 0.0, 8.0);
    w.step();
    assert!(w.is_squad_visible_to_team(pf, 1), "seen inside 10 m");
    put(&mut w, gren, 0.0, 25.0);
    // In combat within 4 s: no camouflage.
    w.squads.get_mut(&pf).unwrap().last_combat_tick = Some(w.tick);
    w.step();
    assert!(!w.squads[&pf].stealthed, "fighting");
    steps(
        &mut w,
        crate::visibility::camouflage::PATHFINDER_CAMO_OUT_OF_COMBAT_SECS + 0.25,
    );
    assert!(w.squads[&pf].stealthed, "quiet again");
    // In the open: seen.
    put(&mut w, pf, 50.0, 0.0);
    put(&mut w, gren, 50.0, 25.0);
    w.step();
    w.step();
    assert_eq!(w.squads[&pf].cover, CoverLevel::Open);
    assert!(!w.squads[&pf].stealthed, "no camouflage in the open");
    assert!(w.is_squad_visible_to_team(pf, 1));
    // Walking through cover: seen.
    put(&mut w, pf, 0.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: pf,
            x: 0.0,
            z: -60.0,
            facing: None,
        }],
    );
    w.step();
    w.step();
    assert!(!w.squads[&pf].stealthed, "moving");
}

// ---- BUG-253: cover behind tank traps --------------------------------------------------

pub(crate) fn finished_defense(
    w: &mut SimWorld,
    owner: PlayerId,
    kind: FieldDefenseKind,
    x: f32,
    z: f32,
    yaw: f32,
) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    let max_hp = kind.max_hp();
    let team = w.players[owner as usize].team;
    let faction = w.players[owner as usize].faction;
    w.field_defenses.push(FieldDefense {
        id,
        owner,
        team,
        faction,
        kind,
        x,
        z,
        yaw,
        hp: max_hp,
        max_hp,
        build_progress: 1.0,
        build_time_secs: 30.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    id
}

/// BUG-253: riflemen sent to a tank trap with a seen enemy 35 m north crouch on its south
/// side, the trap between them and the enemy, never on the enemy's side or inside it.
/// Mirrored with the enemy south, they take the north side.
#[test]
fn infantry_take_cover_on_the_far_side_of_a_tank_trap() {
    for threat_z in [35.0f32, -35.0] {
        let mut w = world(Faction::UsForces, Faction::Wehrmacht);
        w.squads.clear();
        finished_defense(&mut w, 0, FieldDefenseKind::TankTrap, 0.0, 0.0, 0.0);
        let foe = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, threat_z);
        let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, rifles, 12.0, 0.0);
        w.squads.get_mut(&rifles).unwrap().hold_fire = true;
        // Walk in sideways, so the squad's own heading says nothing about the threat.
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: rifles,
                x: 0.0,
                z: 0.0,
                facing: None,
            }],
        );
        steps(&mut w, 8.0);
        assert!(w.is_squad_visible_to_team(foe, 0));
        let sq = &w.squads[&rifles];
        let men: Vec<(f32, f32)> = sq
            .slot_goal_offsets
            .iter()
            .take(sq.models as usize)
            .map(|&(ox, oz)| (sq.x + ox, sq.z + oz))
            .collect();
        let by_trap: Vec<&(f32, f32)> = men
            .iter()
            .filter(|p| dist_sq(p.0, p.1, 0.0, 0.0) <= 2.0 * 2.0)
            .collect();
        assert!(
            !by_trap.is_empty(),
            "threat {threat_z}: nobody took the trap: {men:?}"
        );
        for &&(x, z) in &by_trap {
            assert!(
                x.abs().max(z.abs())
                    >= crate::cover::tank_trap_cover::TANK_TRAP_HALF_EXTENT_M - 1e-3,
                "threat {threat_z}: a man inside the trap at ({x:.2}, {z:.2})"
            );
            assert!(
                z * threat_z.signum() < -0.3,
                "threat {threat_z}: a man on the enemy's side at ({x:.2}, {z:.2})"
            );
        }
        // The trap has a side (retail `is_cover_directional`), and it is the right one.
        let from = |z: f32| w.effective_cover_against(&w.squads[&rifles], 0.0, z).0;
        assert_eq!(from(threat_z), CoverLevel::Heavy, "threat {threat_z}: {men:?}");
        assert_eq!(from(-threat_z), CoverLevel::Open, "threat {threat_z}: {men:?}");
    }
}

// ---- BUG-256: US Forces Tier 3 (Major) unlock -----------------------------------------------

/// Research `tech` and run it out; panics if the sim refuses it.
fn research(w: &mut SimWorld, tech: BuildingTech) {
    assert!(
        w.can_research_building_tech(0, tech),
        "{tech:?} refused (site {:?}, running {:?})",
        w.building_tech_site(0, tech),
        w.players[0]
            .building_tech_research
            .keys()
            .collect::<Vec<_>>()
    );
    w.apply_commands(0, &[SimCommand::ResearchBuildingTech { tech }]);
    assert!(
        w.building_tech_progress(0, tech).is_some(),
        "{tech:?} started"
    );
    steps(w, tech.research_secs() + 0.5);
    assert!(w.has_building_tech(0, tech), "{tech:?} finished");
}

/// BUG-256: each retail `major_dispatched_upgrade_mp` path reaches the Major (Tier 3):
/// Lieutenant + Mechanized Platoon, Captain + Mechanized Company, Lieutenant + Captain.
#[test]
fn usf_major_unlocks_by_every_retail_path() {
    use BuildingTech as T;
    let paths: [&[T]; 3] = [
        &[T::UsfActivatePlatoon, T::UsfMechanizedPlatoon],
        &[T::UsfActivateCompany, T::UsfMechanizedCompany],
        &[T::UsfActivatePlatoon, T::UsfActivateCompany],
    ];
    for path in paths {
        let mut w = world(Faction::UsForces, Faction::Wehrmacht);
        assert!(
            !w.can_research_building_tech(0, T::UsfActivateBattalion),
            "{path:?}: no Major at the start"
        );
        for (i, &t) in path.iter().enumerate() {
            research(&mut w, t);
            if i + 1 < path.len() {
                assert!(
                    !w.can_research_building_tech(0, T::UsfActivateBattalion),
                    "{path:?}: Major after {t:?} alone"
                );
            }
        }
        research(&mut w, T::UsfActivateBattalion);
        assert!(
            w.has_building(0, BuildingKind::MotorPool),
            "{path:?}: the Battalion post stands"
        );
        assert!(
            w.squads
                .values()
                .any(|s| s.owner == 0 && s.retail_squad == "major_squad_mp"),
            "{path:?}: the Major reports"
        );
    }
}

/// BUG-256: the Major's research never waits on the HQ's own research: it starts from the
/// HQ, the Platoon post or the Company post while the HQ researches grenades.
#[test]
fn usf_major_research_is_not_blocked_by_hq_research() {
    use BuildingTech as T;
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    research(&mut w, T::UsfActivatePlatoon);
    research(&mut w, T::UsfMechanizedPlatoon);
    w.apply_commands(
        0,
        &[SimCommand::ResearchBuildingTech {
            tech: T::UsfGrenades,
        }],
    );
    assert!(
        w.building_tech_progress(0, T::UsfGrenades).is_some(),
        "HQ busy with grenades"
    );
    assert!(
        w.can_research_building_tech(0, T::UsfActivateBattalion),
        "the Major waits on the grenades"
    );
    assert!(
        w.building_techs_for(0, BuildingKind::Barracks)
            .contains(&T::UsfActivateBattalion),
        "on the Platoon post card"
    );
    assert!(
        w.building_techs_for(0, BuildingKind::SupportDepot)
            .contains(&T::UsfActivateBattalion),
        "on the Company post card"
    );
    // With the HQ gone the Platoon post still calls the Major.
    let mut no_hq = w.clone();
    no_hq
        .buildings
        .retain(|b| !(b.owner == 0 && b.kind == BuildingKind::Hq));
    assert_eq!(
        no_hq.building_tech_site(0, T::UsfActivateBattalion),
        Some(BuildingKind::Barracks)
    );
    assert!(no_hq.can_research_building_tech(0, T::UsfActivateBattalion));
    research(&mut w, T::UsfActivateBattalion);
}

// ---- BUG-251: US Forces base layout -------------------------------------------------------

/// BUG-251: every US Forces pad, and every post raised on it, stands inside the 17 m
/// sandbag ring with the renderer's clearance, no two footprints touch, and the base keeps
/// its retail M2HB nests (`aef_mg_nest_aef_base`).
#[test]
fn usf_posts_stand_inside_the_base_ring() {
    use BuildingTech as T;
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let pads: Vec<_> = w
        .base_modules
        .iter()
        .filter(|m| m.owner == 0)
        .cloned()
        .collect();
    assert_eq!(pads.len(), 4, "Platoon, Company, Battalion and rack pads");
    for m in &pads {
        let d = dist_sq(m.x, m.z, hx, hz).sqrt();
        let r = crate::base::usf_base::usf_module_radius(m.kind);
        assert!(
            crate::base::usf_base::usf_pad_inside_ring(d, r),
            "{:?} pad {d:.1} m out (radius {r})",
            m.kind
        );
    }
    let nests: Vec<_> = w
        .buildings
        .iter()
        .filter(|b| b.owner == 0 && b.kind == BuildingKind::BaseBunker)
        .cloned()
        .collect();
    assert!(!nests.is_empty(), "the base keeps its M2HB nests");
    assert_eq!(
        BaseDefenseKind::for_faction(Faction::UsForces).retail_ebps(),
        Some("aef_mg_nest_aef_base")
    );
    research(&mut w, T::UsfActivatePlatoon);
    research(&mut w, T::UsfActivateCompany);
    research(&mut w, T::UsfActivateBattalion);
    let posts: Vec<_> = w
        .buildings
        .iter()
        .filter(|b| {
            b.owner == 0
                && matches!(
                    b.kind,
                    BuildingKind::Barracks | BuildingKind::SupportDepot | BuildingKind::MotorPool
                )
        })
        .cloned()
        .collect();
    assert_eq!(posts.len(), 3);
    for b in &posts {
        let d = dist_sq(b.x, b.z, hx, hz).sqrt();
        let r = building_obstacle_radius(b.kind);
        assert!(
            crate::base::usf_base::usf_pad_inside_ring(d, r),
            "{:?} raised {d:.1} m from the HQ",
            b.kind
        );
        let pad = pads
            .iter()
            .find(|m| m.kind.building() == Some(b.kind))
            .unwrap();
        assert!(
            dist_sq(pad.x, pad.z, b.x, b.z) < 0.01,
            "{:?} on its own pad",
            b.kind
        );
    }
    let all: Vec<_> = w
        .buildings
        .iter()
        .filter(|b| b.owner == 0 && b.hp > 0.0)
        .collect();
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            let min = building_obstacle_radius(a.kind) + building_obstacle_radius(b.kind);
            assert!(
                dist_sq(a.x, a.z, b.x, b.z) >= min * min,
                "{:?} and {:?} overlap",
                a.kind,
                b.kind
            );
        }
    }
    // Infantry still walks out from the HQ between the posts.
    let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, rifles, hx, hz + 7.0);
    let path = w.nav.find_path(hx, hz + 7.0, 0.0, 0.0);
    assert!(!path.is_empty(), "a way out of the base");
}

// ---- BUG-263: the AI finishes or cancels half-built caches -------------------------------

fn half_built_cache(w: &mut SimWorld, x: f32, z: f32) -> u32 {
    let id = finished_defense(w, 0, FieldDefenseKind::MunitionsCache, x, z, 0.0);
    let d = w.field_defenses.iter_mut().find(|d| d.id == id).unwrap();
    d.build_progress = 0.3;
    d.hp = d.max_hp * 0.3;
    id
}

/// BUG-263: an AI with an idle Pioneer walks it to a cache left at 30 % and finishes it.
#[test]
fn ai_finishes_a_half_built_cache() {
    for level in [5u8, 18] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        w.squads.clear();
        let cache = half_built_cache(&mut w, 20.0, 20.0);
        let pio = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        put(&mut w, pio, 0.0, 0.0);
        w.squads
            .get_mut(&pio)
            .unwrap()
            .model_hps
            .iter_mut()
            .for_each(|h| *h = 1.0e6);
        w.players[0].resources = Resources {
            manpower: 0.0,
            munitions: 0.0,
            fuel: 0.0,
        };
        let mut ais = [
            Some(
                crate::ai::TacticalAiController::new_with_level(0, level)
                    .with_strategy_seed(w.seed),
            ),
            None,
        ];
        for _ in 0..(90 * SIM_TICK_HZ) {
            drive_ai(&mut w, &mut ais);
            w.step();
        }
        let d = w.field_defenses.iter().find(|d| d.id == cache).unwrap();
        assert!(
            !d.destroyed && d.build_progress >= 0.999,
            "level {level}: cache at {:.0} %",
            d.build_progress * 100.0
        );
    }
}

/// BUG-263: with nobody able to build it, the AI cancels a stalled cache after 120 s (and
/// gets the refund), not before.
#[test]
fn ai_cancels_a_cache_nobody_can_finish_after_120_s() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let cache = half_built_cache(&mut w, 20.0, 20.0);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, -40.0, -40.0);
    w.players[0].resources = Resources {
        manpower: 0.0,
        munitions: 0.0,
        fuel: 0.0,
    };
    // No room to train a Pioneer either.
    w.players[0].popcap_max = 0;
    let mut ais = [
        Some(crate::ai::TacticalAiController::new_with_level(0, 10u8).with_strategy_seed(w.seed)),
        None,
    ];
    let gone = |w: &SimWorld| {
        w.field_defenses
            .iter()
            .find(|d| d.id == cache)
            .is_none_or(|d| d.destroyed)
    };
    for _ in 0..(110 * SIM_TICK_HZ) {
        drive_ai(&mut w, &mut ais);
        w.step();
    }
    assert!(!gone(&w), "cancelled before 120 s");
    for _ in 0..(15 * SIM_TICK_HZ) {
        drive_ai(&mut w, &mut ais);
        w.step();
    }
    assert!(
        gone(&w),
        "a cache nobody can finish still stands after 125 s: {:?}",
        w.field_defenses.iter().find(|d| d.id == cache)
    );
}

// ---- BUG-268: AI sandbags ---------------------------------------------------------------

/// A Soviet AI holding the victory point nearest the centre, three minutes in, with
/// Conscripts on it and Combat Engineers beside it, plus an enemy seen 110 m off on the
/// east flank (beyond the point's front). Returns the world, the point and the AI's
/// orders.
fn sandbag_scene(level: u8, enemy_near: bool) -> (SimWorld, (f32, f32), Vec<SimCommand>) {
    use crate::PlayerController;
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let (vx, vz, vid) = w
        .points
        .iter()
        .filter(|p| p.kind == PointKind::Victory)
        .min_by(|a, b| (a.x.phypot(a.z)).total_cmp(&b.x.phypot(b.z)))
        .map(|p| (p.x, p.z, p.id))
        .expect("a victory point");
    for p in w.points.iter_mut().filter(|p| p.id == vid) {
        p.owner_team = Some(0);
        p.capture_progress = 1.0;
    }
    let cons = dummy(&mut w, 0, SquadRole::LineInfantry, vx + 3.0, vz);
    w.squads.get_mut(&cons).unwrap().hold_fire = false;
    dummy(&mut w, 0, SquadRole::Pioneer, vx - 6.0, vz);
    // The far flank: an enemy and the friend who sees it.
    dummy(&mut w, 0, SquadRole::LineInfantry, vx + 100.0, vz);
    dummy(&mut w, 1, SquadRole::LineInfantry, vx + 110.0, vz);
    if enemy_near {
        dummy(&mut w, 1, SquadRole::LineInfantry, vx, vz + 25.0);
    }
    w.tick = 181 * u64::from(SIM_TICK_HZ);
    w.step();
    let mut ai =
        crate::ai::TacticalAiController::new_with_level(0, level).with_strategy_seed(w.seed);
    let obs = w.observe(0);
    let cmds = ai.decide(&obs);
    (w, (vx, vz), cmds)
}

/// BUG-268: the AI wall at an open victory point runs across the enemy HQ axis (a far
/// flank sighting does not turn it), stands on the enemy side of the point, and its barbed
/// wire is ordered first, further toward the enemy.
#[test]
fn ai_sandbags_face_the_front_with_wire_first() {
    for level in [10u8, 18] {
        let (w, (vx, vz), cmds) = sandbag_scene(level, false);
        let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
        let (fx, fz) = {
            let (dx, dz) = (-hx - vx, -hz - vz);
            let l = dx.phypot(dz);
            (dx / l, dz / l)
        };
        let builds: Vec<(usize, FieldDefenseKind, f32, f32, f32)> = cmds
            .iter()
            .enumerate()
            .filter_map(|(i, c)| match c {
                SimCommand::BuildFieldDefense {
                    kind, x, z, yaw, ..
                } => Some((i, *kind, *x, *z, *yaw)),
                SimCommand::Queued(inner) => match **inner {
                    SimCommand::BuildFieldDefense {
                        kind, x, z, yaw, ..
                    } => Some((i, kind, x, z, yaw)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let bag = builds
            .iter()
            .find(|b| b.1 == FieldDefenseKind::Sandbags)
            .unwrap_or_else(|| panic!("level {level}: no sandbags: {cmds:?}"));
        let wire = builds
            .iter()
            .find(|b| b.1 == FieldDefenseKind::BarbedWire)
            .unwrap_or_else(|| panic!("level {level}: no wire: {cmds:?}"));
        let (ax, az) = protocol::defense_axis(bag.4);
        assert!(
            (ax * fx + az * fz).abs() < 0.1,
            "level {level}: the wall runs along the front axis (axis {ax:.2},{az:.2} front {fx:.2},{fz:.2})"
        );
        assert!(
            (bag.2 - vx) * fx + (bag.3 - vz) * fz > 2.0,
            "level {level}: the wall stands on the enemy side"
        );
        assert!(
            (wire.2 - bag.2) * fx + (wire.3 - bag.3) * fz > 0.5,
            "level {level}: the wire lies on the enemy side of the wall"
        );
        assert!(
            wire.0 < bag.0,
            "level {level}: the wire is ordered first: {cmds:?}"
        );
    }
}

/// BUG-268: no wall goes up with an enemy seen 25 m from the point.
#[test]
fn ai_sandbags_wait_while_under_fire() {
    let (_, _, cmds) = sandbag_scene(10, true);
    assert!(
        !cmds.iter().any(|c| matches!(
            c,
            SimCommand::BuildFieldDefense {
                kind: FieldDefenseKind::Sandbags,
                ..
            }
        )),
        "dug in under fire: {cmds:?}"
    );
}

/// Soak gate (City 17, M68): a wheeled car drives a goal it can reach in a forward arc
/// round in that arc. It used to back and fill toward any goal within 18 m and 40 deg off
/// its nose, and near a corner the stall watchdog planned it back behind itself and the
/// turn began again. A goal inside its turning circle still gets the three-point turn.
#[test]
fn a_wheeled_car_arcs_forward_unless_the_goal_is_inside_its_turning_circle() {
    // (goal angle off the nose (rad), goal distance (m), whether it must back up)
    for (angle, dist, backs) in [
        (1.0_f32, 10.0_f32, false),
        (0.8, 14.0, false),
        (1.75, 4.0, true),
    ] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let car = w
            .spawn_squad(0, SquadRole::ScoutVehicle)
            .expect("a scout car");
        assert!(
            w.squads[&car].uses_wheeled_drive(),
            "the test needs a wheeled car"
        );
        put(&mut w, car, 0.0, -20.0);
        let goal = (dist * angle.psin(), -20.0 + dist * angle.pcos());
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: car,
                x: goal.0,
                z: goal.1,
                facing: None,
            }],
        );
        let mut backed = 0;
        let mut arrived = None;
        for tick in 0..(20 * SIM_TICK_HZ as usize) {
            let (x0, z0, yaw0) = {
                let sq = &w.squads[&car];
                (sq.x, sq.z, sq.facing_yaw)
            };
            w.step();
            let sq = &w.squads[&car];
            if (sq.x - x0) * yaw0.psin() + (sq.z - z0) * yaw0.pcos() < -0.01 {
                backed += 1;
            }
            if sq.target_pos.is_none() && sq.waypoints.is_empty() {
                arrived = Some(tick);
                break;
            }
        }
        let sq = &w.squads[&car];
        assert!(
            arrived.is_some(),
            "goal {angle} rad {dist} m: never arrived, at ({:.1}, {:.1}) yaw {:.2}",
            sq.x,
            sq.z,
            sq.facing_yaw
        );
        assert!(
            dist_sq(sq.x, sq.z, goal.0, goal.1) < 3.0 * 3.0,
            "goal {angle} rad {dist} m: stopped at ({:.1}, {:.1})",
            sq.x,
            sq.z
        );
        if backs {
            assert!(
                backed > 0,
                "goal {angle} rad {dist} m inside the turning circle: no three-point turn"
            );
        } else {
            assert_eq!(
                backed, 0,
                "goal {angle} rad {dist} m: backed up {backed} ticks for a goal a forward arc reaches"
            );
        }
    }
}
