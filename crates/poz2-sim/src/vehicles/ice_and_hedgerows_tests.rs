//! Milestone 20 lane A: opposing team starts, retail crush tiers and hedgerows, building
//! corner scrapes and fire, breakable winter ice, the Kübelwagen's capture rate and
//! camouflage, and the City 17 / Langres / Red Ball Express pathing audit.
use poz2_map::portable_math::PortableMath;
use crate::*;

// ---- helpers ------------------------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn live_map(vfs: &poz2_vfs::Vfs, query: &str) -> Option<ScenarioMap> {
    ScenarioMap::load_from_vfs(vfs, query).ok()
}

fn setup(players: &[(TeamId, Faction)]) -> MatchSetup {
    MatchSetup {
        seed: 2020,
        players: players.to_vec(),
    }
}

fn world_with(map: ScenarioMap, db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(map, db, &setup(&[(0, f0), (1, f1)]));
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn offline(f0: Faction, f1: Faction) -> SimWorld {
    world_with(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        f0,
        f1,
    )
}

fn spawn_roster(w: &mut SimWorld, player: PlayerId, sbps: &str) -> SquadId {
    let bp = w.stats.roster_blueprint(roster_unit(sbps).unwrap());
    let id = w.spawn_blueprint(player, bp).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    if sq.retail_squad.is_empty() {
        sq.retail_squad = sbps.to_string();
    }
    id
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.order = OrderKind::None;
}

fn hold_all(w: &mut SimWorld) {
    for sq in w.squads.values_mut() {
        sq.hold_fire = true;
    }
}

/// Step `secs`, collecting every ticker text that appears.
fn run(w: &mut SimWorld, secs: f32, seen: &mut BTreeSet<String>) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
        for t in &w.tickers {
            seen.insert(t.text.clone());
        }
    }
}

fn steps(w: &mut SimWorld, secs: f32) {
    let mut seen = BTreeSet::new();
    run(w, secs, &mut seen);
}

fn mv(w: &mut SimWorld, player: PlayerId, id: SquadId, x: f32, z: f32) {
    w.apply_commands(
        player,
        &[SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: None,
        }],
    );
}

fn hedge(id: u32, x: f32, z: f32) -> CoverObject {
    CoverObject {
        entity_id: id,
        destructible: true,
        x,
        z,
        half_len: 3.0,
        half_depth: 0.8,
        level: 2,
        crush_tier: CrushTier::Heavy,
        hp: poz2_map::HEDGEROW_HP,
        max_hp: poz2_map::HEDGEROW_HP,
        blocks_infantry: true,
        ..CoverObject::default()
    }
}

/// The synthetic 256 m map with a wall-to-wall hedgerow at z = 30 (6 m segments, 5 m
/// apart, like Red Ball Express's `wild_hedge_01`).
fn hedgerow_world(f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    let mut x = -126.0;
    let mut id = 9000;
    while x <= 126.0 {
        map.cover.objects.push(hedge(id, x, 30.0));
        x += 5.0;
        id += 1;
    }
    world_with(map, ArmyStatsDb::defaults(), f0, f1)
}

fn hedges_standing(w: &SimWorld) -> usize {
    w.map
        .cover
        .objects
        .iter()
        .filter(|o| o.is_heavy_hedgerow())
        .count()
}

fn span(w: &SimWorld) -> f32 {
    w.playable_width.max(w.playable_height)
}

// ---- 1. Teams start on opposing sides ----------------------------------------------

#[test]
fn one_v_one_starts_far_apart_on_8p_maps() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let mut checked = 0;
    for query in [
        "8p_coh2_city_17_spring_frontline",
        "8p_coh2_city_17_winter",
        "8p_redball_express/8p_redball_express",
        "8p_whiteball_express/8p_whiteball_express",
    ] {
        let Some(map) = live_map(&vfs, query) else {
            continue;
        };
        let w = SimWorld::from_map_with_setup(
            map,
            ArmyStatsDb::defaults(),
            &setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)]),
        );
        let (a, b) = (&w.players[0], &w.players[1]);
        let d = dist_sq(a.hq_x, a.hq_z, b.hq_x, b.hq_z).sqrt();
        assert!(
            d > span(&w) * 0.5,
            "{query}: 1v1 HQs ({:.0},{:.0}) and ({:.0},{:.0}) only {d:.0} m apart",
            a.hq_x,
            a.hq_z,
            b.hq_x,
            b.hq_z
        );
        checked += 1;
    }
    assert!(checked >= 3, "City 17, Red Ball and Whiteball load");
}

/// 2v2, 3v3 and 4v4: every player stands nearer its own team's centroid than the enemy's,
/// and the two teams' centroids are more than half the map apart.
#[test]
fn team_games_keep_each_team_on_its_own_side() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    for query in [
        "8p_redball_express/8p_redball_express",
        "8p_coh2_city_17_spring_frontline",
        "8p_whiteball_express/8p_whiteball_express",
    ] {
        let Some(map) = live_map(&vfs, query) else {
            continue;
        };
        for per_team in 2..=4usize {
            let mut players = Vec::new();
            for i in 0..per_team * 2 {
                players.push((
                    (i % 2) as TeamId,
                    if i % 2 == 0 {
                        Faction::Soviet
                    } else {
                        Faction::Wehrmacht
                    },
                ));
            }
            let w = SimWorld::from_map_with_setup(
                map.clone(),
                ArmyStatsDb::defaults(),
                &setup(&players),
            );
            let centroid = |team: TeamId| {
                let ps: Vec<&PlayerState> = w.players.iter().filter(|p| p.team == team).collect();
                let n = ps.len() as f32;
                (
                    ps.iter().map(|p| p.hq_x).sum::<f32>() / n,
                    ps.iter().map(|p| p.hq_z).sum::<f32>() / n,
                )
            };
            let c = [centroid(0), centroid(1)];
            let apart = dist_sq(c[0].0, c[0].1, c[1].0, c[1].1).sqrt();
            assert!(
                apart > span(&w) * 0.5,
                "{query} {per_team}v{per_team}: {apart:.0} m"
            );
            for p in &w.players {
                let own = c[p.team as usize];
                let foe = c[1 - p.team as usize];
                assert!(
                    dist_sq(p.hq_x, p.hq_z, own.0, own.1) < dist_sq(p.hq_x, p.hq_z, foe.0, foe.1),
                    "{query} {per_team}v{per_team}: player {} at ({:.0},{:.0}) on the wrong side",
                    p.id,
                    p.hq_x,
                    p.hq_z
                );
            }
            // No two players share a start.
            for (i, a) in w.players.iter().enumerate() {
                for b in w.players.iter().skip(i + 1) {
                    assert!(
                        dist_sq(a.hq_x, a.hq_z, b.hq_x, b.hq_z) > 25.0,
                        "{query}: shared start"
                    );
                }
            }
        }
    }
}

/// On a 2-start map, extra players of a 3v3 spread along their own side.
#[test]
fn extra_players_spread_on_their_own_side() {
    let players = [
        (0, Faction::Soviet),
        (1, Faction::Wehrmacht),
        (0, Faction::UsForces),
        (1, Faction::Okw),
        (0, Faction::British),
        (1, Faction::Wehrmacht),
    ];
    let w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &setup(&players),
    );
    for p in &w.players {
        if p.team == 0 {
            assert!(p.hq_x < -40.0, "team 0 player {} at x {:.0}", p.id, p.hq_x);
        } else {
            assert!(p.hq_x > 40.0, "team 1 player {} at x {:.0}", p.id, p.hq_x);
        }
    }
    assert_eq!((w.players[0].hq_x, w.players[0].hq_z), (-80.0, 0.0));
    assert_eq!((w.players[1].hq_x, w.players[1].hq_z), (80.0, 0.0));
}

// ---- 2. Tiered crush and hedgerows -------------------------------------------------

#[test]
fn retail_vehicle_crush_tiers() {
    use CrushTier::*;
    for (sbps, tier) in [
        ("panzer_iv_squad_mp", Medium),
        ("panther_squad_mp", Heavy),
        ("tiger_squad_mp", Heavy),
        ("king_tiger_squad_mp", Heavy),
        ("t_34_76_squad_mp", Medium),
        ("m4a3_sherman_squad_mp", Medium),
        ("m4a3_76mm_sherman_bulldozer_squad_mp", Heavy),
        ("kubelwagen_squad_mp", Light),
        ("sturmtiger_squad_mp", Heavy),
    ] {
        assert_eq!(retail_vehicle_crush_tier(sbps, ""), tier, "{sbps}");
    }
    assert_eq!(
        retail_vehicle_crush_tier("m5_halftrack_squad_mp", "M5 Half-track"),
        Light
    );
    assert_eq!(retail_vehicle_ice_damage("king_tiger_squad_mp", ""), 225.0);
    assert_eq!(retail_vehicle_ice_damage("panther_squad_mp", ""), 170.0);
    assert_eq!(retail_vehicle_ice_damage("panzer_iv_squad_mp", ""), 110.0);
    // Issue #133: weight on ice is its own number, not a matter of the crush class.
    assert!(retail_vehicle_ice_damage("m4a3_76mm_sherman_bulldozer_squad_mp", "") < ICE_HEAVY_WEIGHT);
    assert!(retail_vehicle_ice_damage("comet_tank_squad_mp", "") < ICE_HEAVY_WEIGHT);
    assert_eq!(retail_vehicle_crush_tier("hetzer_squad_mp", ""), Medium);
    assert!(retail_vehicle_ice_damage("hetzer_squad_mp", "") >= ICE_HEAVY_WEIGHT);
    // A mod's vehicle goes by its name.
    assert_eq!(retail_vehicle_crush_tier("my_mod_squad", "Tiger II"), Heavy);
    assert_eq!(retail_vehicle_crush_tier("my_mod_squad", "Jeep"), Light);
    assert_eq!(NavAgent::tracked_for(Heavy), NavAgent::HeavyTracked);
    assert_eq!(NavAgent::from(true), NavAgent::Tracked);
}

#[test]
fn hedgerow_blocks_infantry_light_and_medium_but_not_heavy() {
    let w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    for agent in [
        NavAgent::Infantry,
        NavAgent::Wheeled,
        NavAgent::LightTracked,
        NavAgent::Tracked,
    ] {
        assert!(w.nav.is_blocked_world_for(0.0, 30.0, agent), "{agent:?}");
        assert!(
            w.nav.step_blocked_for(0.0, 28.0, 0.0, 30.0, agent),
            "{agent:?}"
        );
        // The wall-to-wall row leaves no way round.
        assert!(
            !w.nav.reach_from_for(0.0, 10.0, agent).contains(0.0, 50.0),
            "{agent:?}"
        );
    }
    assert!(
        !w.nav
            .is_blocked_world_for(0.0, 30.0, NavAgent::HeavyTracked)
    );
    assert!(
        w.nav
            .reach_from_for(0.0, 10.0, NavAgent::HeavyTracked)
            .contains(0.0, 50.0)
    );
    assert!(w.nav.is_hedgerow_world(0.0, 30.0));
    assert_eq!(w.nav.crush_rank_world(0.0, 30.0), Some(CrushTier::Heavy));
}

#[test]
fn panzer_iv_is_stopped_by_a_hedgerow() {
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    assert_eq!(w.squads[&p4].crush_tier(), Some(CrushTier::Medium));
    put(&mut w, p4, 0.0, 20.0);
    hold_all(&mut w);
    let before = hedges_standing(&w);
    mv(&mut w, 1, p4, 0.0, 42.0);
    steps(&mut w, 15.0);
    let sq = &w.squads[&p4];
    assert!(
        sq.z < 30.0,
        "Panzer IV stopped at the hedge line z 30 (z {:.1})",
        sq.z
    );
    assert_eq!(hedges_standing(&w), before, "no hedge crushed");
}

#[test]
fn panther_crushes_a_gap_that_infantry_then_use() {
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    let panther = spawn_roster(&mut w, 1, "panther_squad_mp");
    assert_eq!(w.squads[&panther].crush_tier(), Some(CrushTier::Heavy));
    let grens = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, panther, 0.0, 20.0);
    put(&mut w, grens, 8.0, 14.0);
    hold_all(&mut w);
    let before = hedges_standing(&w);
    assert!(
        !w.nav
            .reach_from_for(8.0, 14.0, NavAgent::Infantry)
            .contains(0.0, 45.0)
    );
    mv(&mut w, 1, panther, 0.0, 42.0);
    let mut seen = BTreeSet::new();
    run(&mut w, 15.0, &mut seen);
    assert!(
        w.squads[&panther].z > 36.0,
        "Panther drove through (z {:.1})",
        w.squads[&panther].z
    );
    let crushed = before - hedges_standing(&w);
    assert!(
        (1..=2).contains(&crushed),
        "one or two segments crushed, not {crushed}"
    );
    assert!(seen.contains("HEDGEROW CRUSHED!"), "{seen:?}");
    assert!(w.destroyed_props.iter().any(|id| (9000..9100).contains(id)));
    // The gap: 4-9 m wide, open to infantry and medium tanks.
    let open: Vec<f32> = (-60..=60)
        .map(|i| i as f32 * 0.5)
        .filter(|&x| !w.nav.is_blocked_world_for(x, 30.0, NavAgent::Infantry))
        .collect();
    let width = open.last().unwrap() - open.first().unwrap();
    assert!((2.0..=10.0).contains(&width), "gap {width:.1} m: {open:?}");
    assert!(!w.nav.is_blocked_world_for(0.0, 30.0, NavAgent::Tracked));
    mv(&mut w, 1, grens, 0.0, 45.0);
    steps(&mut w, 20.0);
    assert!(
        w.squads[&grens].z > 38.0,
        "infantry followed through (z {:.1})",
        w.squads[&grens].z
    );
}

#[test]
fn satchel_charge_breaches_a_hedgerow() {
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    let penal = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    put(&mut w, penal, 1.0, 22.0);
    hold_all(&mut w);
    let before = hedges_standing(&w);
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: penal,
            x: 0.0,
            z: 30.0,
        }],
    );
    assert_eq!(
        w.squads[&penal].pending_throw.map(|t| t.payload),
        Some(GrenadePayload::SatchelCharge)
    );
    let mut seen = BTreeSet::new();
    run(
        &mut w,
        1.0 + SATCHEL_FLIGHT_SECS + SATCHEL_FUSE_SECS + 1.0,
        &mut seen,
    );
    let breached = before - hedges_standing(&w);
    assert!(breached >= 1, "satchel breached the hedge");
    assert!(seen.contains("HEDGEROW BREACHED!"), "{seen:?}");
    assert!(!w.nav.is_blocked_world_for(0.0, 30.0, NavAgent::Infantry));
}

#[test]
fn attack_ground_chips_a_hedgerow_open() {
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    put(&mut w, p4, 0.0, 5.0);
    hold_all(&mut w);
    let before = hedges_standing(&w);
    w.apply_commands(
        1,
        &[SimCommand::AttackGround {
            squad_id: p4,
            x: 0.0,
            z: 30.0,
        }],
    );
    let mut hp_seen = Vec::new();
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        if let Some(h) = w
            .map
            .cover
            .objects
            .iter()
            .find(|o| o.is_heavy_hedgerow() && o.distance_to_line(0.0, 30.0) < 0.1)
            && hp_seen.last() != Some(&h.hp)
        {
            hp_seen.push(h.hp);
        }
        if hedges_standing(&w) < before {
            break;
        }
    }
    assert!(
        hedges_standing(&w) < before,
        "cannon fire broke the hedge; hp seen {hp_seen:?}"
    );
    assert!(hp_seen.len() >= 2, "it took several shells: {hp_seen:?}");
    assert!(!w.nav.is_blocked_world_for(0.0, 30.0, NavAgent::Infantry));
    assert!(!w.nav.is_blocked_world_for(0.0, 30.0, NavAgent::Tracked));
}

/// A heavy hedgerow segment on Red Ball Express with open ground 7 m either side, crossed
/// by no other hedge: `(index, centre, south side, north side)`.
#[allow(
    clippy::type_complexity,
    reason = "tuple result, destructured at its few call sites"
)]
fn red_ball_hedge(w: &SimWorld) -> Option<(u32, (f32, f32), (f32, f32), (f32, f32))> {
    let objs = &w.map.cover.objects;
    'outer: for o in objs.iter().filter(|o| o.is_heavy_hedgerow()) {
        if o.x.abs() > w.playable_width * 0.35 || o.z.abs() > w.playable_height * 0.35 {
            continue;
        }
        let a = (o.x - o.normal_x * 7.0, o.z - o.normal_z * 7.0);
        let b = (o.x + o.normal_x * 7.0, o.z + o.normal_z * 7.0);
        if !w.nav.is_blocked_world_for(o.x, o.z, NavAgent::Tracked)
            || !w.nav.is_blocked_world_for(o.x, o.z, NavAgent::Infantry)
        {
            continue;
        }
        for i in 0..=28 {
            let t = i as f32 / 28.0;
            let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            if w.nav.is_blocked_world_for(p.0, p.1, NavAgent::HeavyTracked) {
                continue 'outer;
            }
            if objs.iter().any(|q| {
                q.entity_id != o.entity_id
                    && q.crush_tier >= CrushTier::Medium
                    && q.distance_to_line(p.0, p.1) < 3.0
            }) {
                continue 'outer;
            }
            if w.world_buildings
                .iter()
                .any(|wb| dist_sq(wb.x, wb.z, p.0, p.1) < (wb.radius + 6.0).powi(2))
            {
                continue 'outer;
            }
        }
        for &(x, z) in &[a, b] {
            for agent in [NavAgent::Infantry, NavAgent::Tracked] {
                if w.nav.is_blocked_world_for(x, z, agent) {
                    continue 'outer;
                }
            }
        }
        return Some((o.entity_id, (o.x, o.z), a, b));
    }
    None
}

#[test]
fn red_ball_express_hedgerows_by_tier() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let Some(map) = live_map(&vfs, "8p_redball_express/8p_redball_express") else {
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let base = world_with(map, db, Faction::Soviet, Faction::Wehrmacht);
    let hedges = base
        .map
        .cover
        .objects
        .iter()
        .filter(|o| o.is_heavy_hedgerow())
        .count();
    assert!(
        hedges >= 100,
        "Red Ball keeps its wild_hedge_01 rows ({hedges})"
    );
    let (hid, (cx, cz), a, b) = red_ball_hedge(&base).expect("a clear hedgerow crossing");
    let gone = |w: &SimWorld| !w.map.cover.objects.iter().any(|o| o.entity_id == hid);

    // Panzer IV: blocked.
    let mut w = base.clone();
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    put(&mut w, p4, a.0, a.1);
    hold_all(&mut w);
    mv(&mut w, 1, p4, b.0, b.1);
    steps(&mut w, 12.0);
    assert!(!gone(&w), "Panzer IV crushed Red Ball hedge {hid}");
    assert!(w.nav.is_blocked_world_for(cx, cz, NavAgent::Tracked));

    // Panther: crushes through; infantry follow.
    let mut w = base.clone();
    let panther = spawn_roster(&mut w, 1, "panther_squad_mp");
    put(&mut w, panther, a.0, a.1);
    hold_all(&mut w);
    mv(&mut w, 1, panther, b.0, b.1);
    steps(&mut w, 15.0);
    assert!(gone(&w), "Panther crushed Red Ball hedge {hid}");
    assert!(w.destroyed_props.contains(&hid));
    assert!(!w.nav.is_blocked_world_for(cx, cz, NavAgent::Infantry));
    let path = w.nav.find_path_for(a.0, a.1, b.0, b.1, NavAgent::Infantry);
    let mut len = 0.0;
    let mut prev = a;
    for &p in &path {
        len += dist_sq(prev.0, prev.1, p.0, p.1).sqrt();
        prev = p;
    }
    assert!(
        len < 20.0,
        "infantry walk through the gap ({len:.1} m for a 14 m crossing)"
    );

    // Penal satchel: breaches.
    let mut w = base.clone();
    let penal = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    let (sx, sz) = (cx + (a.0 - cx) * 0.9, cz + (a.1 - cz) * 0.9);
    put(&mut w, penal, sx, sz);
    hold_all(&mut w);
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: penal,
            x: cx,
            z: cz,
        }],
    );
    steps(&mut w, 1.0 + SATCHEL_FLIGHT_SECS + SATCHEL_FUSE_SECS + 1.0);
    assert!(gone(&w), "satchel breached Red Ball hedge {hid}");

    // Attack Ground: a Panzer IV shells it open.
    let mut w = base.clone();
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    let (gx, gz) = (cx + (a.0 - cx) * 2.5, cz + (a.1 - cz) * 2.5);
    put(&mut w, p4, gx, gz);
    hold_all(&mut w);
    w.apply_commands(
        1,
        &[SimCommand::AttackGround {
            squad_id: p4,
            x: cx,
            z: cz,
        }],
    );
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        if gone(&w) {
            break;
        }
    }
    assert!(gone(&w), "Attack Ground opened Red Ball hedge {hid}");
}

#[test]
fn medium_tank_still_flattens_fences_and_walls() {
    let mut map = gameplay_tests::test_map(false);
    let mut fence = CoverObject {
        entity_id: 501,
        x: 0.0,
        z: 30.0,
        half_len: 2.0,
        crush_tier: CrushTier::Medium,
        ..CoverObject::default()
    };
    map.cover.objects.push(fence.clone());
    fence.entity_id = 502;
    fence.x = 40.0;
    map.cover.objects.push(fence);
    let mut w = world_with(
        map,
        ArmyStatsDb::defaults(),
        Faction::Soviet,
        Faction::Wehrmacht,
    );
    // A Kübelwagen (light) is stopped by the medium wall, a Panzer IV flattens it.
    assert!(w.nav.is_blocked_world_for(0.0, 30.0, NavAgent::Wheeled));
    assert!(!w.nav.is_blocked_world_for(0.0, 30.0, NavAgent::Tracked));
    assert!(
        !w.nav.is_blocked_world_for(0.0, 30.0, NavAgent::Infantry),
        "infantry vault walls"
    );
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    put(&mut w, p4, 0.0, 20.0);
    hold_all(&mut w);
    mv(&mut w, 1, p4, 0.0, 42.0);
    steps(&mut w, 10.0);
    assert!(w.destroyed_props.contains(&501));
    assert!(!w.destroyed_props.contains(&502));
}

// ---- 3. Building corner scrapes and fire -------------------------------------------

fn house(id: u32, x: f32, z: f32) -> WorldBuilding {
    WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: 5.0,
        hp: WORLD_BUILDING_HP,
        max_hp: WORLD_BUILDING_MAX_HP,
        destroyed: false,
        num_slots: 6,
        num_squad_slots: 1,
        percent_unload_on_death: 0.0,
        ..Default::default()
    }
}

#[test]
fn tanks_scrape_house_corners_on_a_cooldown_and_slide_off() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(7001, 0.0, 40.0));
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    // Just outside the hull clearance, heading past the south-west corner.
    put(&mut w, p4, -4.0, 33.5);
    hold_all(&mut w);
    mv(&mut w, 1, p4, 2.0, 60.0);
    let hp0 = w.world_buildings[0].hp;
    let mut seen = BTreeSet::new();
    let mut drops = Vec::new();
    let mut last = hp0;
    for tick in 0..(12 * SIM_TICK_HZ) {
        w.step();
        for t in &w.tickers {
            seen.insert(t.text.clone());
        }
        let hp = w.world_buildings[0].hp;
        if hp < last {
            drops.push((tick, last - hp));
            last = hp;
        }
    }
    assert!(!drops.is_empty(), "the Panzer IV scraped the house");
    assert!(seen.contains("SCRAPE!"));
    for &(_, d) in &drops {
        assert!((25.0..=40.0).contains(&d), "scrape chip {d}");
    }
    let cooldown = (BUILDING_SCRAPE_COOLDOWN_SECS * SIM_TICK_HZ as f32).round() as u32;
    for pair in drops.windows(2) {
        assert!(
            pair[1].0 - pair[0].0 >= cooldown,
            "cooldown kept: {drops:?}"
        );
    }
    let sq = &w.squads[&p4];
    assert!(
        sq.z > 46.0,
        "slid round the corner instead of snagging (at {:.1},{:.1})",
        sq.x,
        sq.z
    );
    let d = dist_sq(sq.x, sq.z, 0.0, 40.0).sqrt();
    assert!(
        d >= 5.0 * WORLD_BUILDING_VEHICLE_BLOCK_FRAC,
        "never drove into the house"
    );
}

#[test]
fn light_vehicles_do_not_scrape() {
    let mut w = offline(Faction::Okw, Faction::Okw);
    w.world_buildings.push(house(7002, 0.0, 40.0));
    let kubel = spawn_roster(&mut w, 1, "kubelwagen_squad_mp");
    put(&mut w, kubel, -4.0, 33.5);
    hold_all(&mut w);
    mv(&mut w, 1, kubel, 2.0, 60.0);
    steps(&mut w, 8.0);
    assert_eq!(w.world_buildings[0].hp, WORLD_BUILDING_HP);
}

#[test]
fn flame_heat_smokes_then_burns_then_cools() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(7003, 30.0, 60.0));
    let grens = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, grens, 30.0, 60.0);
    w.squads.get_mut(&grens).unwrap().garrisoned_in = Some(7003);
    w.world_buildings[0].occupants = vec![grens];
    hold_all(&mut w);
    assert_eq!(w.building_fire_stage(7003), BuildingFireStage::None);
    let to_smoke = BUILDING_SMOKE_HEAT / BUILDING_HEAT_PER_FLAME_DAMAGE;
    w.heat_building(7003, to_smoke + 1.0, None);
    assert_eq!(w.building_fire_stage(7003), BuildingFireStage::Smoking);
    let to_burn = (BUILDING_IGNITE_HEAT - BUILDING_SMOKE_HEAT) / BUILDING_HEAT_PER_FLAME_DAMAGE;
    w.heat_building(7003, to_burn + 1.0, None);
    let fire = w.building_fire(7003);
    assert_eq!(fire.fire_stage, BuildingFireStage::Burning);
    assert!(fire.fire_heat >= BUILDING_IGNITE_HEAT && fire.fire_ticks_remaining > 0);
    let (bhp, ghp) = (w.world_buildings[0].hp, w.squads[&grens].total_hp());
    steps(&mut w, 5.0);
    assert!(
        w.world_buildings[0].hp < bhp - BUILDING_FIRE_DPS * 4.0,
        "the house burns"
    );
    assert!(
        w.squads[&grens].total_hp() < ghp - BUILDING_FIRE_OCCUPANT_DPS * 4.0,
        "so does its garrison"
    );
    let mut seen = BTreeSet::new();
    run(&mut w, BUILDING_BURN_SECS, &mut seen);
    assert!(seen.contains("FIRE BURNT OUT"), "{seen:?}");
    assert_eq!(
        w.building_fire_stage(7003),
        BuildingFireStage::Smoking,
        "smoulders after"
    );
    steps(
        &mut w,
        BUILDING_COOL_DELAY_SECS + 1.0 / BUILDING_COOL_PER_SEC + 1.0,
    );
    assert_eq!(
        w.building_fire_stage(7003),
        BuildingFireStage::None,
        "cooled down"
    );
    assert!(w.building_fires.is_empty());
}

#[test]
fn small_heat_cools_off_without_burning() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(7004, 30.0, 60.0));
    w.heat_building(7004, 0.5 / BUILDING_HEAT_PER_FLAME_DAMAGE, None);
    assert_eq!(w.building_fire_stage(7004), BuildingFireStage::Smoking);
    steps(
        &mut w,
        BUILDING_COOL_DELAY_SECS + (0.5 - BUILDING_SMOKE_HEAT) / BUILDING_COOL_PER_SEC + 1.0,
    );
    assert_eq!(w.building_fire_stage(7004), BuildingFireStage::None);
    assert_eq!(
        w.world_buildings[0].hp, WORLD_BUILDING_HP,
        "smoke alone does no damage"
    );
}

#[test]
fn molotov_fire_against_a_house_sets_it_smoking() {
    // Milestone 60 (BUG-168): at the retail thresholds one Molotov (7.5 DPS x 1.25 on a
    // building for 20 s = 187.5 of the 180 that smokes and the 480 that lights) has the
    // house smoking as it dies down and never alight. It used to light it in 8 s.
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(7005, 30.0, 60.0));
    let src = DamageSource::labeled(0, "Conscripts", SquadRole::LineInfantry, false);
    w.spawn_fire_zone(
        30.0,
        54.0,
        3.0,
        0,
        MOLOTOV_FIRE_TICKS,
        MOLOTOV_FIRE_DPS,
        &src,
    );
    steps(&mut w, 8.0);
    assert_eq!(
        w.building_fire_stage(7005),
        BuildingFireStage::None,
        "8 s of Molotov only warms a house"
    );
    assert!(w.building_fire(7005).fire_heat > 0.0);
    steps(&mut w, MOLOTOV_FIRE_TICKS as f32 * SIM_DT - 8.0);
    assert_eq!(w.building_fire_stage(7005), BuildingFireStage::Smoking);
    assert_eq!(
        w.world_buildings[0].hp, WORLD_BUILDING_HP,
        "and never lights it"
    );
}

#[test]
fn flamethrowers_set_garrisoned_houses_alight() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(7006, 30.0, 60.0));
    let grens = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, grens, 30.0, 60.0);
    w.squads.get_mut(&grens).unwrap().garrisoned_in = Some(7006);
    w.world_buildings[0].occupants = vec![grens];
    let flamer = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, flamer, 30.0, 48.0);
    {
        let sq = w.squads.get_mut(&flamer).unwrap();
        sq.has_flamethrower = true;
    }
    assert!(squad_fires_flame(&w.squads[&flamer]));
    w.squads.get_mut(&grens).unwrap().hold_fire = true;
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: flamer,
            target_id: grens,
        }],
    );
    // The flame hits on the garrison must heat the house itself. How fast it then smokes
    // and ignites is the threshold tests' business (`heat_building` above): whether 30 s of
    // 5-HP hits from 12 m happened to cluster past the smoke line hung on the dice, and the
    // Milestone 29 seed fix (every seed used to roll the same stream) changed the dice, and
    // Milestone 52's per-soldier clocks spread the hits out: the heat cools between two
    // lone hits, so 60 s gives three hits room to land inside one warm spell.
    let mut stage = BuildingFireStage::None;
    let mut peak_heat = 0.0f32;
    let mut flamed = false;
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        let fire = w.building_fire(7006);
        peak_heat = peak_heat.max(fire.fire_heat);
        flamed |= fire.last_flame_tick > 0;
        stage = stage.max_stage(fire.fire_stage);
        if stage == BuildingFireStage::Burning {
            break;
        }
    }
    assert!(flamed, "flame hits on the garrison reached the house");
    assert!(
        peak_heat >= 3.0 * 5.0 * BUILDING_HEAT_PER_FLAME_DAMAGE - 1e-4,
        "the flamer heated the house: peak heat {peak_heat}"
    );
    // Milestone 60 (BUG-168): a minute of one flamethrower is past the retail ignition
    // threshold (480 flame damage at about 9.6 a second), so the house is alight.
    assert_eq!(stage, BuildingFireStage::Burning, "peak heat {peak_heat}");
}

trait MaxStage {
    fn max_stage(self, other: Self) -> Self;
}

impl MaxStage for BuildingFireStage {
    fn max_stage(self, other: Self) -> Self {
        let rank = |s: BuildingFireStage| match s {
            BuildingFireStage::None => 0,
            BuildingFireStage::Smoking => 1,
            BuildingFireStage::Burning => 2,
        };
        if rank(other) > rank(self) {
            other
        } else {
            self
        }
    }
}

// ---- 4. Breakable winter ice -------------------------------------------------------

fn icy_world() -> SimWorld {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let mut grid = w.blank_ice_grid();
    grid.freeze_rect(-30.0, 30.0, 30.0, 70.0);
    w.set_ice_grid(Some(grid));
    w
}

#[test]
fn explosions_crack_then_shatter_ice() {
    let mut w = icy_world();
    assert_eq!(w.ice_state_at(0.0, 50.0), IceCellState::SolidIce);
    assert_eq!(w.ice_state_at(0.0, 0.0), IceCellState::Land);
    assert!((w.ice.as_ref().unwrap().hp_at_world(0.0, 50.0) - ICE_CELL_HP).abs() < 1e-3);
    // Solid ice is passable.
    assert!(!w.nav.is_blocked_world_for(0.0, 50.0, NavAgent::Infantry));
    assert!(
        !w.nav
            .is_blocked_world_for(0.0, 50.0, NavAgent::HeavyTracked)
    );
    w.damage_ice_near(0.0, 50.0, 2.0, 80.0, None);
    assert_eq!(w.ice_state_at(0.0, 50.0), IceCellState::CrackedIce);
    assert!(w.tickers.is_empty(), "cracks show on the ice, not as text");
    assert!(
        !w.nav.is_blocked_world_for(0.0, 50.0, NavAgent::Infantry),
        "cracked ice still holds"
    );
    w.damage_ice_near(0.0, 50.0, 2.0, 120.0, None);
    assert_eq!(w.ice_state_at(0.0, 50.0), IceCellState::OpenWater);
    assert!(w.nav.is_water_hole_world(0.0, 50.0));
    for agent in [
        NavAgent::Infantry,
        NavAgent::Wheeled,
        NavAgent::HeavyTracked,
    ] {
        assert!(w.nav.is_blocked_world_for(0.0, 50.0, agent), "{agent:?}");
    }
    // A real explosion (Attack Ground) cracks ice too.
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    put(&mut w, p4, 20.0, 10.0);
    hold_all(&mut w);
    w.apply_commands(
        1,
        &[SimCommand::AttackGround {
            squad_id: p4,
            x: 20.0,
            z: 50.0,
        }],
    );
    steps(&mut w, 10.0);
    assert_ne!(
        w.ice_state_at(20.0, 50.0),
        IceCellState::SolidIce,
        "shells crack the ice"
    );
}

#[test]
fn units_on_shattered_ice_sink() {
    let mut w = icy_world();
    let victim = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let tank = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    put(&mut w, victim, 0.0, 50.0);
    put(&mut w, tank, 15.0, 50.0);
    hold_all(&mut w);
    let mortar = DamageSource::labeled(0, "Mortar", SquadRole::Mortar, true);
    let kills0 = w.match_stats.players[0].units_killed;
    // Shatter a wide hole under both.
    for _ in 0..3 {
        w.damage_ice_near(0.0, 50.0, 7.0, 200.0, Some(&mortar));
        w.damage_ice_near(15.0, 50.0, 5.0, 200.0, Some(&mortar));
    }
    let mut seen = BTreeSet::new();
    run(&mut w, 1.0, &mut seen);
    assert!(seen.contains("SUNK!"), "{seen:?}");
    assert!(!w.squads.contains_key(&tank), "the tank went under");
    assert!(
        w.squads.get(&victim).is_none_or(|s| s.models == 0),
        "the squad on the hole drowned"
    );
    assert!(
        w.match_stats.players[0].units_killed > kills0,
        "kill credit to the mortar"
    );
}

#[test]
fn paths_go_round_holes_in_the_ice() {
    let mut w = icy_world();
    w.damage_ice_near(0.0, 50.0, 6.0, 1000.0, None);
    assert_eq!(w.ice_state_at(0.0, 50.0), IceCellState::OpenWater);
    for agent in [
        NavAgent::Infantry,
        NavAgent::Tracked,
        NavAgent::HeavyTracked,
    ] {
        let path = w.nav.find_path_for(-20.0, 50.0, 20.0, 50.0, agent);
        let mut prev = (-20.0f32, 50.0f32);
        for &p in &path {
            let n = (dist_sq(prev.0, prev.1, p.0, p.1).sqrt() / 0.5)
                .ceil()
                .max(1.0) as i32;
            for k in 0..=n {
                let t = k as f32 / n as f32;
                let (x, z) = (prev.0 + (p.0 - prev.0) * t, prev.1 + (p.1 - prev.1) * t);
                assert!(
                    !w.nav.is_water_hole_world(x, z),
                    "{agent:?} path crosses the hole at ({x:.1},{z:.1})"
                );
            }
            prev = p;
        }
        assert!(path.len() >= 2, "{agent:?} detours: {path:?}");
    }
}

#[test]
fn heavy_tank_breaks_badly_cracked_ice() {
    let mut w = icy_world();
    let kt = spawn_roster(&mut w, 1, "panther_squad_mp");
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    put(&mut w, kt, -10.0, 50.0);
    put(&mut w, p4, 10.0, 50.0);
    hold_all(&mut w);
    {
        let g = w.ice.as_mut().unwrap();
        for x in [-10.0f32, 10.0] {
            let (cx, cz) = g.cell_at_world(x, 50.0).unwrap();
            let i = cz * g.width + cx;
            g.hp[i] = ICE_CELL_HP * 0.25;
            g.cells[i] = IceCellState::CrackedIce;
            g.refreeze_secs[i] = ICE_REGEN_DELAY_SECS;
        }
    }
    let mut seen = BTreeSet::new();
    run(&mut w, 4.0, &mut seen);
    assert!(!w.squads.contains_key(&kt), "the Panther broke through");
    assert!(
        seen.contains("ICE GAVE WAY!") && seen.contains("SUNK!"),
        "{seen:?}"
    );
    assert!(w.squads.contains_key(&p4), "a medium tank is light enough");
    assert_eq!(w.ice_state_at(10.0, 50.0), IceCellState::CrackedIce);
}

#[test]
fn holes_refreeze() {
    let mut w = icy_world();
    w.damage_ice_near(0.0, 50.0, 2.0, 1000.0, None);
    assert_eq!(w.ice_state_at(0.0, 50.0), IceCellState::OpenWater);
    steps(&mut w, ICE_REFREEZE_SECS - 2.0);
    assert_eq!(
        w.ice_state_at(0.0, 50.0),
        IceCellState::OpenWater,
        "still open"
    );
    steps(&mut w, 3.0);
    assert_eq!(
        w.ice_state_at(0.0, 50.0),
        IceCellState::CrackedIce,
        "skinned over"
    );
    assert!(!w.nav.is_water_hole_world(0.0, 50.0));
    assert!(!w.nav.is_blocked_world_for(0.0, 50.0, NavAgent::Infantry));
    steps(&mut w, ICE_THICKEN_SECS + 1.0);
    assert_eq!(
        w.ice_state_at(0.0, 50.0),
        IceCellState::SolidIce,
        "thick again"
    );
    // Two and a quarter minutes from shattering to solid: a hole is an obstacle to fight
    // round, not a pause.
    assert_eq!(ICE_REFREEZE_SECS + ICE_THICKEN_SECS, 135.0);
}

/// Cracked ice thickens only after [`ICE_REGEN_DELAY_SECS`] without another blast.
#[test]
fn damaged_ice_waits_before_it_thickens() {
    let mut w = icy_world();
    w.damage_ice_near(0.0, 50.0, 2.0, ICE_CELL_HP * 0.5, None);
    let hp = |w: &SimWorld| w.ice.as_ref().unwrap().hp_at_world(0.0, 50.0);
    let hurt = hp(&w);
    assert!(hurt > 0.0 && hurt < ICE_CELL_HP);
    steps(&mut w, ICE_REGEN_DELAY_SECS - 1.0);
    assert_eq!(hp(&w), hurt);
    steps(&mut w, 3.0);
    assert!(hp(&w) > hurt);
}

#[test]
fn winter_maps_get_ice_and_summer_maps_do_not() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    if let Some(map) = live_map(&vfs, "8p_coh2_city_17_spring_frontline") {
        let w = world_with(
            map,
            ArmyStatsDb::defaults(),
            Faction::Soviet,
            Faction::Wehrmacht,
        );
        assert!(w.ice.is_none(), "City 17 spring has no ice");
    }
    let mut frozen = 0;
    for query in [
        "2p_semois_winter",
        "4p_semois_winter",
        "bystraya_voda",
        "don_river",
    ] {
        let Some(map) = live_map(&vfs, query) else {
            continue;
        };
        let name = map.vfs_base.clone();
        let w = world_with(
            map,
            ArmyStatsDb::defaults(),
            Faction::Soviet,
            Faction::Wehrmacht,
        );
        if let Some(ice) = &w.ice {
            assert!(ice.count(IceCellState::SolidIce) > 0, "{name}");
            frozen += 1;
        }
    }
    assert!(frozen >= 1, "at least one winter river map freezes");
}

/// The synthetic map as a frozen valley: a river 40 m wide along `z = 60`, 1.5 m under a water
/// plane whose mark lies in another basin, so only its paint (`paint(x, z)`) says it is ice.
/// The painted ice is kept by name, so every test takes its own.
fn painted_river(name: &str, paint: impl Fn(f32, f32) -> bool) -> ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    map.vfs_base = format!("test/{name}_winter");
    let n = 129usize;
    let heights = (0..n * n)
        .map(|i| {
            let (x, z) = ((i % n) as f32 * 2.0 - 128.0, (i / n) as f32 * 2.0 - 128.0);
            let pond = (x - 100.0).abs() < 10.0 && (z - 110.0).abs() < 10.0;
            if on_river(z) { -1.5 } else if pond { -3.0 } else { 1.0 }
        })
        .collect();
    map.heightfield = poz2_map::Heightfield {
        width: n,
        height: n,
        cell_size: 2.0,
        heights,
        min_height: -3.0,
        max_height: 1.0,
    };
    map.set_water_marks(vec![poz2_map::WaterMark { x: 100.0, y: 0.0, z: 110.0 }]);
    let (w, h) = (map.info.playable_width as usize, map.info.playable_height as usize);
    let cells = (0..w * h)
        .map(|i| paint((i % w) as f32 + 0.5 - w as f32 * 0.5, (i / w) as f32 + 0.5 - h as f32 * 0.5))
        .collect();
    map.set_painted_ice(Some(poz2_map::PaintedIce::new(w, h, [w as f32, h as f32], cells)));
    map
}

fn on_river(z: f32) -> bool {
    (z - 60.0).abs() < 20.0
}

fn river_world(map: ScenarioMap) -> SimWorld {
    world_with(map, ArmyStatsDb::defaults(), Faction::Soviet, Faction::Wehrmacht)
}

#[test]
fn painted_river_ice_cracks_and_breaks_under_shells() {
    let map = painted_river("painted_river_shells", |_, z| on_river(z));
    assert!(!map.is_underwater(0.0, 60.0, ICE_BASIN_DEPTH_M), "no mark floods the river");
    let mut w = river_world(map);
    assert_eq!(w.ice_state_at(0.0, 60.0), IceCellState::SolidIce);
    assert_eq!(w.ice_state_at(100.0, 110.0), IceCellState::SolidIce, "the pond of the mark");
    let squad = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, squad, 0.0, 60.0);
    hold_all(&mut w);
    w.damage_ice_near(0.0, 60.0, 6.0, ICE_CELL_HP * 0.5, None);
    assert_eq!(w.ice_state_at(0.0, 60.0), IceCellState::CrackedIce);
    w.damage_ice_near(0.0, 60.0, 6.0, 1000.0, None);
    assert_eq!(w.ice_state_at(0.0, 60.0), IceCellState::OpenWater);
    steps(&mut w, 0.5);
    assert!(w.squads.get(&squad).is_none_or(|s| s.models == 0), "the squad went through");
}

#[test]
fn painted_ground_above_the_water_plane_is_no_ice() {
    let w = river_world(painted_river("painted_dry_bank", |_, _| true));
    assert_eq!(w.ice_state_at(0.0, 60.0), IceCellState::SolidIce);
    assert_eq!(w.ice_state_at(0.0, 10.0), IceCellState::Land, "a painted dry bank");
    let bare = river_world(painted_river("painted_nothing", |_, _| false));
    assert_eq!(bare.ice_state_at(0.0, 60.0), IceCellState::Land, "nothing says it is ice");
}

#[test]
fn a_heavy_tank_goes_through_painted_ice() {
    let mut w = river_world(painted_river("painted_river_panther", |_, z| on_river(z)));
    let panther = spawn_roster(&mut w, 1, "panther_squad_mp");
    put(&mut w, panther, 0.0, 60.0);
    hold_all(&mut w);
    w.damage_ice_near(0.0, 60.0, 3.0, ICE_CELL_HP * 0.7, None);
    assert_eq!(w.ice_state_at(0.0, 60.0), IceCellState::CrackedIce);
    steps(&mut w, 4.0);
    assert!(!w.squads.contains_key(&panther), "the Panther broke through");
}

#[test]
fn ice_under_a_bridge_deck_carries_no_one_away() {
    let mut map = painted_river("painted_river_bridge", |_, z| on_river(z));
    // The span lies along local x: laid across the river, which runs along world x.
    map.placed_entities.push(poz2_map::PlacedEntity {
        id: 7_700,
        ebp_name: "bridge_25_01".into(),
        pos: [0.0, 1.0, 60.0],
        basis_x: [0.0, 0.0, 1.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [-1.0, 0.0, 0.0],
    });
    let mut w = river_world(map);
    assert!(w.bridges[0].contains(0.0, 60.0));
    assert_eq!(w.ice_state_at(0.0, 60.0), IceCellState::Land, "under the deck");
    assert_eq!(w.ice_state_at(20.0, 60.0), IceCellState::SolidIce, "beside it");
    let squad = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, squad, 0.0, 60.0);
    hold_all(&mut w);
    let men = w.squads[&squad].models;
    w.damage_ice_near(0.0, 60.0, 12.0, 1000.0, None);
    steps(&mut w, 0.5);
    assert_eq!(w.squads.get(&squad).map(|s| s.models), Some(men), "the deck still carries them");
}

/// A pier is no bridge the simulation can blow up, but men walk on it all the same: the ice
/// beneath may break, and they stay dry, at its edges too.
#[test]
fn ice_under_a_pier_carries_no_one_away() {
    for stem in ["wooden_pier", "wooden_pier_rural_small"] {
        let mut map = painted_river(&format!("painted_river_{stem}"), |_, z| on_river(z));
        let deck = poz2_map::retail_walk_deck(stem).unwrap();
        let edge = |k: usize| deck.vertices.iter().map(|v| v[k]).fold(0.0, f32::max);
        // Its long side runs across the river, one end over the bank at z = 40, and its middle
        // lies off the middle of the cells below.
        map.placed_entities.push(poz2_map::PlacedEntity {
            id: 7_701,
            ebp_name: stem.into(),
            pos: [0.4, 1.0 - deck.vertices[0][1], 39.5 + edge(0)],
            basis_x: [0.0, 0.0, 1.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [-1.0, 0.0, 0.0],
        });
        let standing = |x: f32, z: f32| map.decks().height_at(x, z, |_| true).is_some();
        let end = 39.5 + 2.0 * edge(0);
        let places: Vec<(f32, f32)> = [-0.95, 0.0, 0.95]
            .into_iter()
            .flat_map(|side| [end - 2.0, end - 0.6].map(|z| (0.4 + side * edge(2), z)))
            .filter(|&(x, z)| standing(x, z))
            .collect();
        assert!(places.len() >= 4, "{stem}: {places:?}");
        let mut w = river_world(map);
        assert!(w.bridges.is_empty());
        assert_eq!(w.ice_state_at(12.0, 60.0), IceCellState::SolidIce, "beside it");
        for (x, z) in places {
            let squad = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
            put(&mut w, squad, x, z);
            hold_all(&mut w);
            let sq = w.squads.get_mut(&squad).unwrap();
            sq.slot_offsets.iter_mut().for_each(|o| *o = (0.0, 0.0));
            let men = sq.models;
            w.damage_ice_near(x, z, 12.0, 1000.0, None);
            w.sink_units_on_open_water();
            let left = w.squads.get(&squad).map(|s| s.models);
            assert_eq!(left, Some(men), "{stem}: the deck still carries them at ({x}, {z})");
            assert!(!w.nav.is_blocked_world(x, z), "{stem}: closed at ({x}, {z})");
        }
        let holes = w.ice.as_ref().unwrap().count(IceCellState::OpenWater);
        assert!(holes > 20, "{stem}: {holes} cells of ice broke beside the deck");
    }
}

/// The rivers the installed winter maps paint are ice to the simulation, and nowhere does the
/// paint cost a map ice it had.
#[test]
fn live_painted_rivers_are_ice_to_the_simulation() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let mut bases: Vec<String> = vfs
        .iter()
        .filter_map(|e| e.vfs_path.strip_suffix(".sgb"))
        .filter(|b| b.contains("/mp/") || b.contains("/pvp/"))
        .map(str::to_string)
        .collect();
    bases.sort_unstable();
    let mut gained = BTreeMap::new();
    let mut spared = 0;
    for base in bases {
        let Some(map) = live_map(&vfs, &format!("{base}.sgb")) else {
            continue;
        };
        if !map.is_winter_climate() || map.water_marks().is_empty() {
            continue;
        }
        let nav = NavGrid::from_map(&map);
        let bridges = construction::bridges::gather_map_bridges(&map.placed_entities);
        let decks = map.decks();
        let on_deck = |x: f32, z: f32| {
            decks
                .height_at(x, z, |_| true)
                .is_some_and(|deck| map.water_plane_at(x, z).is_none_or(|plane| deck > plane))
        };
        let ice = IceGrid::from_map(&map, &nav);
        let (w, h) = nav.dims();
        let mut gain = 0;
        for i in 0..w * h {
            let (x, z) = nav.cell_center(i % w, i / w);
            let frozen = ice.as_ref().is_some_and(|g| g.cells[i] != IceCellState::Land);
            let flooded = map.is_underwater(x, z, ICE_BASIN_DEPTH_M) && !nav.is_blocked_world(x, z);
            if frozen {
                assert!(!on_deck(x, z), "{base}: ice under the deck at ({x}, {z})");
                let plane = map.water_plane_at(x, z).unwrap();
                assert!(
                    flooded || plane - map.heightfield.sample_world(x, z) >= ICE_BASIN_DEPTH_M,
                    "{base}: ice on dry ground at ({x}, {z})"
                );
                gain += usize::from(!flooded);
            } else if flooded {
                let half = 1.0;
                let decked = [-half, 0.0, half]
                    .iter()
                    .any(|dx| [-half, 0.0, half].iter().any(|dz| on_deck(x + dx, z + dz)));
                spared += usize::from(decked);
                assert!(
                    decked || bridges.iter().any(|b| b.contains(x, z)),
                    "{base}: ({x}, {z}) lost its ice"
                );
            }
        }
        gained.insert(base.rsplit('/').next().unwrap_or("").to_string(), gain);
    }
    for stem in ["4p_rzhev_frontline", "6p_rzhev_frontline", "2p_semois_winter", "4p_semois_winter"] {
        if let Some(&n) = gained.get(stem) {
            assert!(n > 100, "{stem}: {n} painted ice cells; {gained:?}");
        }
    }
    assert!(spared > 0, "piers and bridges stand in frozen water on some of these maps");
}

// ---- 5. Kübelwagen -----------------------------------------------------------------

#[test]
fn kubelwagen_caps_faster_and_camouflages_by_default() {
    /// Its rate in the game's files is read live (`squads::capture_rates`).
    const FASTER: f32 = 1.2;
    let progress_after = |sbps: Option<&str>| {
        let mut w = offline(Faction::Okw, Faction::Okw);
        let (px, pz) = {
            let p = w
                .points
                .iter()
                .find(|p| p.kind == PointKind::Victory)
                .unwrap();
            (p.x, p.z)
        };
        let id = match sbps {
            Some(s) => {
                let id = spawn_roster(&mut w, 0, s);
                w.squads.get_mut(&id).unwrap().capture_rates.capture = FASTER;
                id
            }
            None => w.spawn_squad(0, SquadRole::LineInfantry).unwrap(),
        };
        put(&mut w, id, px + 4.0, pz + 4.0);
        hold_all(&mut w);
        steps(&mut w, 5.0);
        w.points
            .iter()
            .find(|p| p.kind == PointKind::Victory)
            .unwrap()
            .capture_progress
    };
    let base = progress_after(None);
    let kubel = progress_after(Some("kubelwagen_squad_mp"));
    assert!(base > 0.1, "infantry cap ({base})");
    let ratio = kubel / base;
    assert!(
        (ratio - FASTER).abs() < 0.03,
        "Kübel/infantry cap ratio {ratio:.3}"
    );

    let mut w = offline(Faction::Okw, Faction::Okw);
    let kubel = spawn_roster(&mut w, 0, "kubelwagen_squad_mp");
    let other = spawn_roster(&mut w, 0, "panther_squad_mp");
    assert!(
        w.squads[&kubel].vehicle_camo,
        "Kübelwagen camo on from spawn"
    );
    assert!(!w.squads[&other].vehicle_camo);
}

// ---- 6. City 17, Langres and Red Ball pathing audit --------------------------------

/// From every HQ, infantry and medium and heavy tanks reach every capture point, and every
/// map house's garrison exit is open ground connected to the infantry's HQ region.
#[test]
fn audit_paths_from_starts_to_points_and_garrison_exits() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    for query in [
        "8p_coh2_city_17_spring_frontline",
        "(2-4)_langres/langres",
        "8p_redball_express/8p_redball_express",
    ] {
        let Some(map) = live_map(&vfs, query) else {
            continue;
        };
        let w = world_with(
            map,
            ArmyStatsDb::defaults(),
            Faction::Soviet,
            Faction::Wehrmacht,
        );
        for p in &w.players {
            for agent in [
                NavAgent::Infantry,
                NavAgent::Tracked,
                NavAgent::HeavyTracked,
            ] {
                let reach = w.nav.reach_from_for(p.hq_x + 12.0, p.hq_z, agent);
                let reach = if reach.contains(p.hq_x + 12.0, p.hq_z) {
                    reach
                } else {
                    w.nav.reach_from_for(p.hq_x, p.hq_z + 12.0, agent)
                };
                for pt in &w.points {
                    let ok = [(0.0, 0.0), (4.0, 0.0), (-4.0, 0.0), (0.0, 4.0), (0.0, -4.0)]
                        .iter()
                        .any(|&(dx, dz)| reach.contains(pt.x + dx, pt.z + dz));
                    assert!(
                        ok,
                        "{query}: {agent:?} from player {} cannot reach point {} at ({:.0},{:.0})",
                        p.id, pt.id, pt.x, pt.z
                    );
                }
            }
        }
        let inf = w
            .nav
            .reach_from_for(w.points[0].x, w.points[0].z, NavAgent::Infantry);
        let mut bad = Vec::new();
        for b in w.world_buildings.iter().filter(|b| !b.destroyed) {
            match w.garrison_exit_point(b.id) {
                Some((x, z))
                    if inf.contains(x, z)
                        && !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry) => {}
                other => {
                    // City 17's outermost blocks of flats back onto closed yards; most of the
                    // ground round them is out of everybody's reach, and a squad in one
                    // leaves by `garrison_connected_exit`, not by this last resort.
                    let open_sides = (0..64)
                        .filter(|i| {
                            let (s, c) = (*i as f32 / 64.0 * std::f32::consts::TAU).psin_cos();
                            (4..14).any(|r| inf.contains(b.x + s * r as f32, b.z + c * r as f32))
                        })
                        .count();
                    if open_sides >= 32 {
                        bad.push((b.id, b.x, b.z, other));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{query}: garrison exits shut: {bad:?}");
    }
}
