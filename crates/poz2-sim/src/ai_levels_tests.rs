//! Milestone 45: the levelled competitive AI (levels 1 to 20).
//!
//! Levels change only speed and intellect: think cadence, orders per think, ability
//! timing, threat memory and which skills are on. Every level starts with the same
//! resources, earns the same income, has the same popcap and sees only its own fog of war.
use super::*;
use crate::ai_tactics::*;

// ---- helpers ------------------------------------------------------------------------

fn world(f0: Faction, f1: Faction, seed: u64) -> SimWorld {
    SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed,
            players: vec![(0, f0), (1, f1)],
        },
    )
}

/// One levelled decision round, as the bench and soak harness drive it: every AI is asked
/// every tick and thinks on its own cadence, from its own observation only.
fn drive(w: &mut SimWorld, ais: &mut [TacticalAiController]) -> Vec<(PlayerId, SimCommand)> {
    let mut sent = Vec::new();
    let mut all = Vec::new();
    for (pid, ai) in ais.iter_mut().enumerate() {
        if ai.thinks_at(w.tick) {
            let obs = w.observe(pid as PlayerId);
            all.push((pid as PlayerId, ai.decide(&obs)));
        }
    }
    for (pid, cmds) in all {
        sent.extend(cmds.iter().cloned().map(|c| (pid, c)));
        w.apply_commands(pid, &cmds);
    }
    sent
}

fn levelled(w: &SimWorld, levels: [u8; 2]) -> Vec<TacticalAiController> {
    w.players
        .iter()
        .map(|p| TacticalAiController::new_with_level(p.id, levels[p.team as usize]))
        .collect()
}

fn own(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedSquad {
    ObservedSquad {
        id,
        role,
        x,
        z,
        hp_ratio: 1.0,
        models: 4,
        max_models: 4,
        suppression: 0.0,
        retreating: false,
        cover: CoverLevel::Open,
        idle: true,
        order: OrderKind::None,
        in_combat: false,
        can_snare: false,
        garrisoned: false,
        ambulance: false,
    }
}

fn enemy(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedEnemy {
    ObservedEnemy {
        squad_id: id,
        owner: 1,
        role,
        x,
        z,
        models: 4,
        ticks_since_seen: 0,
        garrisoned: false,
    }
}

/// A player-0 observation of the test map with no squads of its own.
fn bare_obs(faction: Faction) -> PlayerObservation {
    let mut obs = world(faction, Faction::Wehrmacht, 45).observe(0);
    obs.own_squads.clear();
    obs.enemies.clear();
    obs
}

fn point(id: u32, kind: PointKind, sector: u8, owner: Option<TeamId>) -> ObservedPoint {
    ObservedPoint {
        id,
        kind,
        x: f32::from(sector) * 30.0,
        z: 0.0,
        owner_team: owner,
        capture_progress: 0.0,
        sector_id: sector,
    }
}

// ---- 1. the level profile -----------------------------------------------------------

#[test]
fn levels_clamp_to_one_through_twenty_and_default_to_ten() {
    assert_eq!(AiLevel::new(0).get(), 1);
    assert_eq!(AiLevel::new(99).get(), 20);
    assert_eq!(AiLevel::default().get(), 10);
    assert_eq!(AiLevel::from(7).get(), 7);
    // The old constructor stays a level-10 AI the caller paces, as before Milestone 45.
    let classic = TacticalAiController::new("AI-0", 0.8);
    assert_eq!(classic.level().get(), 10);
    assert!((0..40).all(|t| classic.thinks_at(t)));
    let l20 = TacticalAiController::new_with_level(0, 20);
    assert_eq!(l20.level().get(), 20);
    assert_eq!(l20.name(), "AI-0 L20");
}

#[test]
fn reaction_orders_and_memory_scale_monotonically_with_level() {
    let skills: Vec<AiSkill> = (1..=20).map(|l| AiLevel::new(l).skill()).collect();
    assert_eq!(skills[0].think_every_ticks, 24, "level 1 thinks every 3 s");
    assert_eq!(
        skills[9].think_every_ticks, 8,
        "level 10 thinks every second"
    );
    assert!(
        (2..=3).contains(&skills[19].think_every_ticks),
        "level 20 thinks every 2-3 ticks, got {}",
        skills[19].think_every_ticks
    );
    for w in skills.windows(2) {
        let (lo, hi) = (&w[0], &w[1]);
        assert!(
            hi.think_every_ticks <= lo.think_every_ticks,
            "cadence at L{}",
            hi.level
        );
        assert!(
            hi.orders_per_think >= lo.orders_per_think,
            "orders at L{}",
            hi.level
        );
        assert!(
            hi.ability_cooldown_secs <= lo.ability_cooldown_secs,
            "abilities at L{}",
            hi.level
        );
        assert!(
            hi.threat_memory_ticks >= lo.threat_memory_ticks,
            "memory at L{}",
            hi.level
        );
        assert!(hi.reaction_secs() <= lo.reaction_secs());
    }
    assert!(skills[19].orders_per_think > skills[9].orders_per_think);
    assert!(skills[9].orders_per_think > skills[0].orders_per_think);
}

#[test]
fn skills_switch_on_at_their_tiers_and_never_switch_off() {
    type Gate = fn(&AiSkill) -> bool;
    let gates: [(&str, Gate, u8); 14] = [
        ("cover", |s| s.seeks_cover, 5),
        ("retreat", |s| s.preserves_squads, 5),
        ("snares", |s| s.uses_snares, 5),
        ("repair", |s| s.repairs_vehicles, 5),
        ("reverse", |s| s.reverse_kites, 10),
        ("mg arcs / flanking", |s| s.avoids_mg_arcs, 10),
        ("garrisons", |s| s.garrisons, 10),
        ("mines and sandbags", |s| s.fieldcraft, 10),
        ("counters", |s| s.counter_picks, 10),
        ("grenade dodge", |s| s.dodges_grenades, 10),
        ("cutoffs", |s| s.full_influence, 15),
        ("front-armor kiting", |s| s.strict_front_armor, 15),
        ("combined arms staging", |s| s.combined_arms, 15),
        ("salvage and recrew", |s| s.salvages, 15),
    ];
    for (name, gate, from) in gates {
        for l in 1..=20u8 {
            assert_eq!(
                gate(&AiLevel::new(l).skill()),
                l >= from,
                "{name} at level {l}"
            );
        }
    }
}

// ---- 2. zero resource cheats ----------------------------------------------------------

/// Fuel and munitions per minute a player earns by the sim's own rule: base income, held
/// supplied points, its own caches. Nothing in it can see an AI level.
fn expected_income(w: &SimWorld, pid: PlayerId) -> (f32, f32) {
    let team = w.players[pid as usize].team;
    let (mut fuel, mut mun) = (4.0f32, 6.0048f32);
    for pt in &w.points {
        if pt.owner_team == Some(team) && w.is_sector_supplied(team, pt.sector_id) {
            match pt.kind {
                PointKind::Fuel => fuel += 7.0,
                PointKind::Munition => mun += 11.0,
                PointKind::Strategic => {
                    fuel += 3.0;
                    mun += 5.0;
                }
                PointKind::Victory => {}
            }
        }
    }
    let (cf, cm) = w.cache_income_per_min(pid);
    let rate = w.m40_income_mult();
    (
        (fuel + cf) * w.stats.fuel_income_mult * rate,
        (mun + cm) * w.stats.munitions_income_mult * rate,
    )
}

#[test]
fn every_level_starts_earns_and_caps_exactly_like_a_human() {
    for faction in [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ] {
        let mut w = world(faction, faction, 9);
        let start = |p: &PlayerState| {
            (
                p.resources.manpower,
                p.resources.munitions,
                p.resources.fuel,
                p.popcap_max,
            )
        };
        // The same army starts the same at level 20 (player 0) and level 1 (player 1).
        assert_eq!(
            start(&w.players[0]),
            start(&w.players[1]),
            "{faction:?} starts differ"
        );
        let human = world(faction, faction, 9);
        let mut ais = levelled(&w, [20, 1]);
        let per_tick = SIM_DT / 60.0;
        for _ in 0..960 {
            let sent = drive(&mut w, &mut ais);
            // Commands are the AI's only lever on the world, and none of them moves resources.
            assert!(
                !sent
                    .iter()
                    .any(|(_, c)| matches!(c, SimCommand::TransferResources { .. }))
            );
            let before: Vec<(f32, f32)> = w
                .players
                .iter()
                .map(|p| (p.resources.fuel, p.resources.munitions))
                .collect();
            let expect: Vec<(f32, f32)> = (0..2).map(|i| expected_income(&w, i)).collect();
            w.step();
            for i in 0..2 {
                let p = &w.players[i];
                let got = (
                    p.resources.fuel - before[i].0,
                    p.resources.munitions - before[i].1,
                );
                // Gains are never above the rule (spending inside a step can only lower them).
                assert!(
                    got.0 <= expect[i].0 * per_tick + 1e-3,
                    "P{i} fuel {got:?} vs {:?}",
                    expect[i]
                );
                assert!(
                    got.1 <= expect[i].1 * per_tick + 1e-3,
                    "P{i} munitions {got:?} vs {:?}",
                    expect[i]
                );
            }
            // Popcap is a human's at every level.
            assert_eq!(w.players[0].popcap_max, human.players[0].popcap_max);
            assert_eq!(w.players[1].popcap_max, human.players[1].popcap_max);
        }
    }
}

#[test]
fn the_ai_only_ever_sees_its_own_fog_of_war() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht, 3);
    let mut ais = levelled(&w, [20, 20]);
    for _ in 0..1600 {
        drive(&mut w, &mut ais);
        w.step();
        if !w.tick.is_multiple_of(40) {
            continue;
        }
        for pid in 0..2u8 {
            let team = w.players[pid as usize].team;
            let obs = w.observe(pid);
            for e in obs.enemies.iter().filter(|e| e.ticks_since_seen == 0) {
                assert!(
                    w.is_squad_visible_to_team(e.squad_id, team),
                    "P{pid} saw enemy {} outside its vision at tick {}",
                    e.squad_id,
                    w.tick
                );
            }
            for h in &obs.incoming_hazards {
                assert!(
                    w.is_point_visible_to_team(team, h.x, h.z),
                    "hazard outside vision"
                );
            }
        }
    }
}

// ---- 3. determinism ---------------------------------------------------------------------

#[test]
fn a_levelled_match_is_deterministic() {
    let run = |levels: [u8; 2]| {
        let mut w = world(Faction::UsForces, Faction::Okw, 77);
        let mut ais = levelled(&w, levels);
        let mut hashes = Vec::new();
        for _ in 0..1600 {
            drive(&mut w, &mut ais);
            w.step();
            if w.tick.is_multiple_of(200) {
                hashes.push(w.state_hash());
            }
        }
        hashes
    };
    assert_eq!(run([20, 3]), run([20, 3]));
    assert_eq!(run([1, 14]), run([1, 14]));
}

#[test]
fn a_level_twenty_ai_thinks_about_eight_times_as_often_as_level_one() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht, 5);
    let mut ais = levelled(&w, [20, 1]);
    let mut thinks = [0u32; 2];
    for _ in 0..480 {
        for (pid, ai) in ais.iter().enumerate() {
            thinks[pid] += u32::from(ai.thinks_at(w.tick));
        }
        drive(&mut w, &mut ais);
        w.step();
    }
    // 60 s: level 1 every 3 s (20 thinks), level 20 every 2-3 ticks (160-240).
    assert!(
        (19..=21).contains(&thinks[1]),
        "level 1 thought {} times",
        thinks[1]
    );
    assert!(thinks[0] >= 160, "level 20 thought {} times", thinks[0]);
}

// ---- 4. the influence map: danger arcs, memory and flank routes -------------------------

#[test]
fn mg_danger_arcs_cover_the_front_not_the_back_and_fade_from_memory() {
    let mut obs = bare_obs(Faction::Soviet);
    obs.own_squads = vec![own(1, SquadRole::LineInfantry, 0.0, -45.0)];
    obs.enemies = vec![enemy(900, SquadRole::MachineGun, 0.0, 0.0)];
    let mut map = InfluenceMap::new(25 * 8, true);
    map.update(&obs);
    // The gun faces the squad it saw: its front is deadly, its back is safe.
    assert!(
        map.infantry_danger(0.0, -30.0) >= DANGER_HIGH,
        "front {}",
        map.infantry_danger(0.0, -30.0)
    );
    assert_eq!(map.infantry_danger(0.0, 30.0), 0.0);
    assert_eq!(map.infantry_danger(0.0, -60.0), 0.0, "out of range");
    // Out of sight it is remembered, then forgotten after its memory.
    obs.enemies.clear();
    obs.tick += 20 * 8;
    map.update(&obs);
    assert!(map.infantry_danger(0.0, -30.0) > 0.0, "remembered for 20 s");
    obs.tick += 10 * 8;
    map.update(&obs);
    assert_eq!(map.infantry_danger(0.0, -30.0), 0.0, "forgotten after 25 s");
}

#[test]
fn routes_bend_around_an_mg_arc_and_flankers_go_wide() {
    let mut obs = bare_obs(Faction::Soviet);
    obs.own_squads = vec![own(1, SquadRole::LineInfantry, 0.0, -45.0)];
    obs.enemies = vec![enemy(900, SquadRole::MachineGun, 0.0, 0.0)];
    let mut map = InfluenceMap::new(25 * 8, true);
    map.update(&obs);
    let (from, to) = ((-50.0, -40.0), (50.0, -40.0));
    let direct = map.route_danger(from.0, from.1, to.0, to.1, false);
    assert!(
        direct >= DANGER_HIGH * 0.5,
        "the straight walk crosses the arc ({direct})"
    );
    let (wx, wz) = map
        .safe_waypoint(from.0, from.1, to.0, to.1, false)
        .expect("a way around");
    let bent = map
        .route_danger(from.0, from.1, wx, wz, false)
        .max(map.route_danger(wx, wz, to.0, to.1, false));
    assert!(
        bent < direct * 0.5,
        "detour via ({wx:.0},{wz:.0}) still reads {bent}"
    );
    // A safe walk needs no detour.
    assert!(map.safe_waypoint(-50.0, 40.0, 50.0, 40.0, false).is_none());
    // The flank spot sits outside the cone.
    let mg = map
        .nearest_threat(0.0, 0.0, 5.0, &[ThreatKind::MachineGun])
        .unwrap();
    let (fx, fz) = map.flank_spot(mg, -30.0, -40.0, 20.0);
    assert!(
        !mg.covers(fx, fz),
        "flank spot ({fx:.0},{fz:.0}) is in the arc"
    );
}

#[test]
fn level_ten_routes_infantry_around_a_known_mg_and_level_five_walks_into_it() {
    let mut obs = bare_obs(Faction::Soviet);
    obs.tick = 2000;
    // An enemy-held point behind the gun's arc from the squad's side.
    obs.points = vec![ObservedPoint {
        id: 7,
        kind: PointKind::Victory,
        x: 50.0,
        z: -40.0,
        owner_team: None,
        capture_progress: 0.0,
        sector_id: 0,
    }];
    obs.own_squads = vec![own(1, SquadRole::LineInfantry, -50.0, -40.0)];
    obs.enemies = vec![enemy(900, SquadRole::MachineGun, 0.0, 0.0)];
    let detours = |level: u8| {
        let mut ai = TacticalAiController::new_with_level(0, level);
        let cmds = ai.decide(&obs);
        cmds.iter().any(|c| matches!(c, SimCommand::Queued(_)))
            && cmds
                .iter()
                .any(|c| matches!(c, SimCommand::Move { squad_id: 1, .. }))
    };
    assert!(detours(10), "level 10 detours around the remembered arc");
    assert!(!detours(5), "level 5 has no danger map");
}

// ---- 5. strategic cutoffs ---------------------------------------------------------------

#[test]
fn cutoffs_find_the_point_that_severs_a_chain_of_sectors() {
    // HQ 1 (team 0) - 2 - 3 - 4 - HQ 5 (team 1); team 0 holds 2, 3 and 4.
    let mut obs = bare_obs(Faction::Soviet);
    obs.sector_links = vec![(1, 2), (2, 3), (3, 4), (4, 5)];
    obs.hq_sectors = vec![(0, 1), (1, 5)];
    obs.points = vec![
        point(10, PointKind::Strategic, 2, Some(0)),
        point(11, PointKind::Fuel, 3, Some(0)),
        point(12, PointKind::Strategic, 4, Some(0)),
    ];
    let cuts = cutoff_points(&obs);
    assert_eq!(
        cuts,
        vec![Cutoff {
            point_id: 10,
            owner: Some(0),
            severs: 2
        }]
    );
    // A second route into sector 3 makes the chain whole again.
    obs.sector_links.push((1, 3));
    assert!(cutoff_points(&obs).is_empty());
    // No territory map: nothing to cut.
    obs.sector_links.clear();
    assert!(cutoff_points(&obs).is_empty());
}

// ---- 6. micro: grenade dodge and front-armor kiting -------------------------------------

#[test]
fn grenade_dodge_starts_at_level_ten() {
    // (From level 14 until BUG-543, M85.)
    let mut obs = bare_obs(Faction::Soviet);
    obs.own_squads = vec![own(1, SquadRole::LineInfantry, 0.0, 0.0)];
    obs.incoming_hazards = vec![ObservedHazard {
        x: 1.0,
        z: 1.0,
        from_x: 1.0,
        from_z: 25.0,
        radius: 5.0,
        secs_left: 1.5,
        satchel: false,
        shell: false,
    }];
    let clear = |x: f32, z: f32| {
        let h = &obs.incoming_hazards[0];
        ((x - h.x).powi(2) + (z - h.z).powi(2)).sqrt() > h.radius + 1.0
    };
    let dodge = best_dodge(0.0, 0.0, &obs.incoming_hazards).unwrap();
    assert!(clear(dodge.0, dodge.1));
    let moves_out = |level: u8| {
        let mut ai = TacticalAiController::new_with_level(0, level);
        ai.decide(&obs)
            .iter()
            .any(|c| matches!(*c, SimCommand::Move { squad_id: 1, x, z, .. } if clear(x, z)))
    };
    assert!(moves_out(10));
    assert!(moves_out(14));
    assert!(moves_out(20));
    assert!(!moves_out(9));
    assert!(!moves_out(1));
}

#[test]
fn a_hurt_tank_reverses_with_its_front_to_the_at_gun_from_level_ten() {
    let mut obs = bare_obs(Faction::Soviet);
    let mut tank = own(1, SquadRole::LightTank, 20.0, 0.0);
    tank.hp_ratio = 0.45;
    tank.models = 1;
    tank.max_models = 1;
    tank.in_combat = true;
    obs.own_squads = vec![tank];
    obs.enemies = vec![enemy(900, SquadRole::AtGun, 20.0, 30.0)];
    let reverse = |level: u8| {
        let mut ai = TacticalAiController::new_with_level(0, level);
        ai.decide(&obs).into_iter().find_map(|c| match c {
            SimCommand::ReverseMove { squad_id: 1, x, z } => Some((x, z)),
            _ => None,
        })
    };
    // (From level 15 until BUG-546, M85.) It backs toward its base, up to 60 degrees off the
    // line of fire: a shot from anywhere before its beam meets the front armor.
    for level in [10, 15, 20] {
        let (x, z) = reverse(level).unwrap_or_else(|| panic!("level {level} stays"));
        assert!(
            keeps_front_to(20.0, 0.0, x, z, 20.0, 30.0, 1.05),
            "level {level}: nose off the gun reversing to ({x:.0},{z:.0})"
        );
        assert!(
            ((x - 20.0).powi(2) + (z - 30.0).powi(2)).sqrt() > 40.0,
            "level {level} backs away from the gun"
        );
        assert!(x < 10.0, "level {level} backs toward its base");
    }
    assert!(reverse(4).is_none(), "level 4 has no vehicle preservation");
    // The kite point always keeps the threat dead ahead.
    let p = kite_point(0.0, 0.0, 0.0, 40.0, Some((-80.0, 0.0)), 24.0, 0.61);
    assert!(keeps_front_to(0.0, 0.0, p.0, p.1, 0.0, 40.0, 0.62));
}

// ---- 7. combined arms -------------------------------------------------------------------

#[test]
fn level_fifteen_stages_a_combined_arms_push_and_level_fourteen_does_not() {
    let mut obs = bare_obs(Faction::Soviet);
    obs.tick = 4000;
    obs.points = vec![ObservedPoint {
        id: 3,
        kind: PointKind::Victory,
        x: 60.0,
        z: 0.0,
        owner_team: Some(1),
        capture_progress: 0.0,
        sector_id: 0,
    }];
    obs.own_squads = vec![
        own(1, SquadRole::LineInfantry, -20.0, -6.0),
        own(2, SquadRole::LineInfantry, -20.0, 6.0),
        own(3, SquadRole::LineInfantry, -24.0, 0.0),
        own(4, SquadRole::LightTank, -30.0, 0.0),
    ];
    obs.enemies = vec![enemy(900, SquadRole::LineInfantry, 64.0, 0.0)];
    let mut l15 = TacticalAiController::new_with_level(0, 15);
    l15.decide(&obs);
    let plan = l15.active_push().expect("level 15 plans a push");
    assert_eq!(plan.point_id, 3);
    assert_eq!(plan.phase, PushPhase::Staging);
    assert!(plan.members.contains(&4), "the tank goes with the infantry");
    assert!(plan.members.len() >= 3);
    // The staging spot is short of the target, on our side.
    let short = ((plan.stage.0 - 60.0).powi(2) + plan.stage.1.powi(2)).sqrt();
    assert!(
        short > 25.0 && plan.stage.0 < 60.0,
        "stage at {:?}",
        plan.stage
    );
    let mut l14 = TacticalAiController::new_with_level(0, 14);
    l14.decide(&obs);
    assert!(l14.active_push().is_none());
    // Too strong a defense: no push.
    obs.enemies = (0..6)
        .map(|i| enemy(900 + i, SquadRole::MachineGun, 60.0, i as f32))
        .collect();
    let mut wary = TacticalAiController::new_with_level(0, 20);
    wary.decide(&obs);
    assert!(wary.active_push().is_none());
}

// ---- 8. counters and economy ------------------------------------------------------------

#[test]
fn the_observation_carries_the_armys_own_build_prices() {
    for faction in [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ] {
        let obs = world(faction, Faction::Wehrmacht, 1).observe(0);
        let tank = obs
            .role_costs
            .iter()
            .find(|c| c.0 == SquadRole::LightTank)
            .expect("tank price");
        assert!(tank.1 > 0.0 && tank.3 > 0.0, "{faction:?} tank {tank:?}");
        assert_eq!(obs.role_costs.len(), 13);
    }
}

#[test]
fn an_okw_truck_cannot_be_sent_onto_ground_it_cannot_drive() {
    let mut w = world(Faction::Okw, Faction::Wehrmacht, 2);
    w.players[0].resources.manpower = 2000.0;
    w.players[0].resources.fuel = 2000.0;
    // Block the nav cell under a site in supplied territory near the HQ.
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let (sx, sz) = (hx + 20.0, hz + 10.0);
    w.nav.set_obstacle_disc(sx, sz, 1.5, true);
    let before = w.players[0].resources.fuel;
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: sx,
            z: sz,
        }],
    );
    assert!(w.sws_dispatches().is_empty(), "no truck for a blocked site");
    assert_eq!(w.players[0].resources.fuel, before, "nothing paid");
    // The observation names a truck in transit so the AI leaves it alone.
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: hx + 20.0,
            z: hz - 14.0,
        }],
    );
    if let Some(d) = w.sws_dispatches().first() {
        let obs = w.observe(0);
        assert_eq!(obs.sws_in_transit, vec![(d.truck, BuildingKind::Barracks)]);
    }
}

#[test]
fn counters_follow_what_was_scouted() {
    let mut intel = EnemyIntel::default();
    let mut obs = bare_obs(Faction::Soviet);
    obs.enemies = vec![
        enemy(1, SquadRole::Sniper, 0.0, 0.0),
        enemy(2, SquadRole::MachineGun, 0.0, 0.0),
        enemy(3, SquadRole::MachineGun, 0.0, 0.0),
        enemy(4, SquadRole::LightTank, 0.0, 0.0),
        enemy(5, SquadRole::TankDestroyer, 0.0, 0.0),
    ];
    intel.update(&obs);
    let needs = intel.needs();
    assert_eq!(needs.snipers, 1);
    assert_eq!(needs.machine_guns, 2);
    assert!(needs.armor() >= 2);
    // Units never seen with fresh eyes are not counted (no map hack).
    let mut stale = bare_obs(Faction::Soviet);
    stale.enemies = vec![ObservedEnemy {
        ticks_since_seen: 40,
        ..enemy(9, SquadRole::Sniper, 0.0, 0.0)
    }];
    let mut fresh = EnemyIntel::default();
    fresh.update(&stale);
    assert_eq!(fresh.needs().snipers, 0);
}

// ---- 9. USF armor in a 20-minute Langres match (live retail data) -----------------------

#[test]
fn live_usf_fields_armor_inside_twenty_minutes_on_langres() {
    let Some(dir) = poz2_vfs::discover_coh2_install(None).ok() else {
        return;
    };
    let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
        return;
    };
    let Ok(map) = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres") else {
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let setup = MatchSetup {
        seed: 42,
        players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)],
    };
    let mut w = SimWorld::from_map_with_setup(map, db, &setup);
    let mut ais = levelled(&w, [10, 1]);
    let mut first_armor = None;
    while w.tick < 9600 && w.winner_team.is_none() {
        drive(&mut w, &mut ais);
        w.step();
        if w.tick.is_multiple_of(8)
            && w.squads.values().any(|s| {
                s.owner == 0
                    && s.models > 0
                    && matches!(
                        s.role,
                        SquadRole::LightTank | SquadRole::AssaultGun | SquadRole::TankDestroyer
                    )
            })
        {
            first_armor = Some(w.tick);
            break;
        }
    }
    let tick = first_armor.expect("USF fielded no armor in 20 minutes");
    eprintln!(
        "M45 live Langres: USF L10 first armor at {:.1} min",
        tick as f32 / 480.0
    );
    assert!(tick <= 9600);
}

// ---- M75 (BUG-402): the AI's own supply line ------------------------------------------

/// HQ 1 (team 0) - 2 - 3 - HQ 4 (team 1): team 0 holds the fuel in 3, nobody holds 2, so
/// sector 3 is cut off and taking point 10 puts it back in supply.
fn cut_off_obs() -> PlayerObservation {
    let mut obs = bare_obs(Faction::Soviet);
    obs.sector_links = vec![(1, 2), (2, 3), (3, 4)];
    obs.hq_sectors = vec![(0, 1), (1, 4)];
    obs.points = vec![
        point(10, PointKind::Strategic, 2, None),
        point(11, PointKind::Fuel, 3, Some(0)),
    ];
    obs
}

#[test]
fn m75_reconnect_points_find_the_point_that_restores_supply() {
    let obs = cut_off_obs();
    assert_eq!(reconnect_points(&obs, 0), vec![(10, 1)]);
    // The enemy has nothing cut off.
    assert!(reconnect_points(&obs, 1).is_empty());
    // Holding 2 puts 3 back in supply: nothing to retake; 2 is now a one-sector cutoff.
    let mut held = obs.clone();
    held.points[0].owner_team = Some(0);
    assert!(reconnect_points(&held, 0).is_empty());
    assert_eq!(cutoff_points_severing(&held, 1).len(), 1);
    assert!(cutoff_points(&held).is_empty(), "one sector is below the raid bar");
}

#[test]
fn m75_the_ai_retakes_its_cut_off_supply_line_first() {
    let mut obs = cut_off_obs();
    // A victory point right next to the squad would win any other day.
    obs.points.push(ObservedPoint {
        id: 12,
        kind: PointKind::Victory,
        x: -32.0,
        z: 0.0,
        owner_team: None,
        capture_progress: 0.0,
        sector_id: 0,
    });
    obs.own_squads = vec![own(1, SquadRole::LineInfantry, -30.0, 0.0)];
    let lanes = crate::ai_team_lanes::LanePlan::new(&obs);
    assert_eq!(crate::ai::own_cutoff_target(&obs, &lanes), Some(10));
    for level in [1u8, 10, 20] {
        let mut ai = TacticalAiController::new_with_level(0, level);
        let cmds = ai.decide(&obs);
        let goes = |c: &SimCommand| match c {
            SimCommand::Capture { squad_id: 1, point_id } => *point_id == 10,
            SimCommand::Move { squad_id: 1, x, .. } => *x > 30.0,
            SimCommand::Queued(inner) => matches!(
                inner.as_ref(),
                SimCommand::Capture { squad_id: 1, point_id: 10 }
            ),
            _ => false,
        };
        assert!(cmds.iter().any(goes), "level {level}: {cmds:?}");
    }
}

#[test]
fn m75_the_ai_holds_a_threatened_cutoff_and_raids_only_when_it_pays() {
    // Team 0 holds 2 and 3: point 10 is its one-sector cutoff. An enemy near it calls
    // squads to hold it.
    let mut obs = cut_off_obs();
    obs.points[0].owner_team = Some(0);
    let lanes = crate::ai_team_lanes::LanePlan::new(&obs);
    assert_eq!(crate::ai::own_cutoff_target(&obs, &lanes), None, "no threat");
    obs.enemies = vec![enemy(900, SquadRole::LineInfantry, 62.0, 5.0)];
    assert_eq!(crate::ai::own_cutoff_target(&obs, &lanes), Some(10));

    // Team 1's chain HQ 4 - 3 - 2 - 1? Seen from team 0: enemy holds 3 and 2 off HQ 4.
    let mut raid = bare_obs(Faction::Soviet);
    raid.sector_links = vec![(1, 2), (2, 3), (3, 4), (4, 5)];
    raid.hq_sectors = vec![(0, 1), (1, 5)];
    raid.points = vec![
        point(20, PointKind::Strategic, 2, Some(1)),
        point(21, PointKind::Fuel, 3, Some(1)),
        point(22, PointKind::Strategic, 4, Some(1)),
    ];
    let lanes = crate::ai_team_lanes::LanePlan::new(&raid);
    // Point 22 (sector 4, next to the enemy HQ) severs 2 and 3.
    raid.own_squads = vec![own(1, SquadRole::LineInfantry, 110.0, 0.0)];
    assert_eq!(crate::ai::cutoff_raid_target(&raid, &lanes), Some(22));
    // Three enemy squads around it and one of ours: not worth it.
    raid.enemies = (0..3)
        .map(|i| enemy(900 + i, SquadRole::LineInfantry, 120.0, i as f32 * 3.0))
        .collect();
    assert_eq!(crate::ai::cutoff_raid_target(&raid, &lanes), None);
}
