//! Milestone 25 lane A: heavy hedgerows block sight and direct fire until breached, AT guns
//! that only withdraw, the retail AT-gun shot cycle and AT snares, and the 12 US Forces
//! Ardennes Assault reward bulletins.
use crate::*;
use crate::battlefield_terrain::TerrainBlastKind;
use crate::protocol::RETAIL_BULLETINS;
use crate::stats::{RETAIL_AT_SNARES, retail_at_snare_for_squad};

// ---- helpers ------------------------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn setup(f0: Faction, f1: Faction) -> MatchSetup {
    MatchSetup {
        seed: 2525,
        players: vec![(0, f0), (1, f1)],
    }
}

fn world_with(map: ScenarioMap, db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(map, db, &setup(f0, f1));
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
    let id = match roster_unit(sbps) {
        Some(unit) => {
            let bp = w.stats.roster_blueprint(unit);
            w.spawn_blueprint(player, bp).unwrap()
        }
        // HQ squads (engineers, Tommies) are not on the building roster.
        None => {
            let role = match sbps {
                "combat_engineer_squad_mp"
                | "pioneer_squad_mp"
                | "rear_echelon_squad_mp"
                | "assault_pioneer_squad_mp"
                | "sapper_squad_mp" => SquadRole::Pioneer,
                "tommy_squad_mp" | "conscript_squad_mp" => SquadRole::LineInfantry,
                "t_34_76_squad_mp" => SquadRole::LightTank,
                "m3a1_scout_car_squad_mp" => SquadRole::ScoutVehicle,
                _ => panic!("{sbps} is not on the roster"),
            };
            let id = w.spawn_squad(player, role).unwrap();
            w.squads.get_mut(&id).unwrap().retail_squad = sbps.to_string();
            id
        }
    };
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

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// Hit points left in a squad (every model, or the vehicle).
fn health(w: &SimWorld, id: SquadId) -> f32 {
    let Some(sq) = w.squads.get(&id) else {
        return 0.0;
    };
    if sq.models == 0 {
        return 0.0;
    }
    sq.model_hps.iter().take(sq.models as usize).sum::<f32>()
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

/// The synthetic 256 m map with a wall-to-wall heavy hedgerow along z = 30 (6 m segments
/// every 5 m, like Red Ball Express's `wild_hedge_01`). One segment is centred on x = -1.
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

/// The lane straight through the hedge segment at x = -1.
const LANE_X: f32 = -1.0;

/// Breach whatever hedge stands at `(x, z)` with a demolition blast.
fn breach(w: &mut SimWorld, x: f32, z: f32) {
    let before = w.destroyed_props.len();
    w.terrain_blast(x, z, 1.0, 100_000.0, TerrainBlastKind::Demolition, None);
    assert!(
        w.destroyed_props.len() > before,
        "the demolition opened the hedgerow"
    );
}

fn hold(w: &mut SimWorld, id: SquadId, hold: bool) {
    w.squads.get_mut(&id).unwrap().hold_fire = hold;
}

// ---- 1. Hedgerows block sight and direct fire --------------------------------------

#[test]
fn hedgerow_los_segment_test_is_exact() {
    let w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    // Straight across, slanted across, and along one side.
    assert!(w.hedgerow_blocks_los(LANE_X, 24.0, LANE_X, 36.0));
    assert!(w.hedgerow_blocks_los(-20.0, 10.0, 15.0, 55.0));
    assert!(!w.hedgerow_blocks_los(-40.0, 25.0, 40.0, 25.0));
    assert!(!w.hedgerow_blocks_los(-40.0, 35.0, 40.0, 35.0));
    // The 5 m spacing of 6 m segments leaves no gap to see through.
    for i in 0..50 {
        let x = -60.0 + i as f32 * 2.37;
        assert!(w.hedgerow_blocks_los(x, 20.0, x, 40.0), "gap at x = {x}");
    }
    // A light hedge (not heavy) never blocks.
    let mut map = gameplay_tests::test_map(false);
    let mut light = hedge(1, 0.0, 30.0);
    light.crush_tier = CrushTier::Light;
    map.cover.objects.push(light);
    let w = world_with(
        map,
        ArmyStatsDb::defaults(),
        Faction::Soviet,
        Faction::Wehrmacht,
    );
    assert!(!w.hedgerow_blocks_los(0.0, 24.0, 0.0, 36.0));
}

#[test]
fn intact_hedgerow_blocks_sight_and_a_breach_opens_it_at_once() {
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    let sov = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let ger = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, sov, LANE_X, 24.0);
    put(&mut w, ger, LANE_X, 36.0);
    hold(&mut w, sov, true);
    hold(&mut w, ger, true);
    w.step();
    assert!(w.hedgerow_blocks_los(LANE_X, 24.0, LANE_X, 36.0));
    assert!(
        !w.is_squad_visible_to_team(ger, 0),
        "Soviets saw through the hedge"
    );
    assert!(
        !w.is_squad_visible_to_team(sov, 1),
        "Germans saw through the hedge"
    );
    assert!(!w.is_point_visible_to_team(0, LANE_X, 36.0));

    breach(&mut w, LANE_X, 30.0);
    // No tick needed: sight is open the moment the hedge is gone.
    assert!(!w.hedgerow_blocks_los(LANE_X, 24.0, LANE_X, 36.0));
    assert!(w.is_squad_visible_to_team(ger, 0));
    assert!(w.is_squad_visible_to_team(sov, 1));
    w.step();
    assert!(w.is_squad_visible_to_team(ger, 0));
    assert!(w.is_point_visible_to_team(0, LANE_X, 36.0));
}

#[test]
fn small_arms_and_mgs_do_not_fire_through_an_intact_hedgerow() {
    for (role0, role1) in [
        (SquadRole::LineInfantry, SquadRole::LineInfantry),
        (SquadRole::MachineGun, SquadRole::LineInfantry),
    ] {
        let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
        let sov = w.spawn_squad(0, role0).unwrap();
        let ger = w.spawn_squad(1, role1).unwrap();
        put(&mut w, sov, LANE_X, 22.0);
        put(&mut w, ger, LANE_X, 38.0);
        let (s0, g0) = (health(&w, sov), health(&w, ger));
        steps(&mut w, 8.0);
        assert_eq!(health(&w, sov), s0, "{role0:?} took fire through the hedge");
        assert_eq!(health(&w, ger), g0, "{role0:?} fired through the hedge");
        assert_eq!(
            w.squads[&ger].suppression, 0.0,
            "{role0:?} suppressed through it"
        );

        breach(&mut w, LANE_X, 30.0);
        steps(&mut w, 8.0);
        assert!(
            health(&w, ger) < g0 || health(&w, sov) < s0,
            "{role0:?}: no shot crossed the breach"
        );
        assert!(
            health(&w, ger) < g0,
            "{role0:?} did not fire through the breach"
        );
    }
}

#[test]
fn tank_cannons_and_at_guns_do_not_fire_through_an_intact_hedgerow() {
    // A Panzer IV against Soviet infantry, and a ZiS-3 against the Panzer IV.
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    let p4 = spawn_roster(&mut w, 1, "panzer_iv_squad_mp");
    let sov = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let zis = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    put(&mut w, p4, LANE_X, 40.0);
    put(&mut w, sov, LANE_X - 1.5, 22.0);
    put(&mut w, zis, LANE_X + 1.5, 18.0);
    hold(&mut w, sov, true);
    w.squads.get_mut(&zis).unwrap().facing_yaw = 0.0;
    let (t0, s0) = (health(&w, p4), health(&w, sov));
    steps(&mut w, 10.0);
    assert_eq!(health(&w, p4), t0, "the ZiS-3 shot through the hedge");
    assert_eq!(health(&w, sov), s0, "the Panzer IV shot through the hedge");
    assert!(w.hedgerow_blocks_direct_fire(&w.squads[&p4], LANE_X, 18.0));

    breach(&mut w, LANE_X, 30.0);
    // A 2 m wide breach can still clip a neighbour on a slant: aim straight down the lane.
    assert!(
        !w.hedgerow_blocks_direct_fire(&w.squads[&zis], LANE_X, 40.0) || {
            let (zx, zz) = (w.squads[&zis].x, w.squads[&zis].z);
            w.hedgerow_blocks_los(zx, zz, LANE_X, 40.0)
        }
    );
    steps(&mut w, 16.0);
    assert!(
        health(&w, p4) < t0 || health(&w, sov) < s0,
        "nothing fired through the breach"
    );
}

#[test]
fn mortars_still_arc_over_an_intact_hedgerow() {
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    let spotter = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let ger = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, mortar, LANE_X, 0.0);
    put(&mut w, spotter, LANE_X + 8.0, 40.0);
    put(&mut w, ger, LANE_X, 42.0);
    hold(&mut w, spotter, true);
    hold(&mut w, ger, true);
    assert!(w.hedgerow_blocks_los(LANE_X, 0.0, LANE_X, 42.0));
    assert!(!w.hedgerow_blocks_direct_fire(&w.squads[&mortar], LANE_X, 42.0));
    assert!(w.squads[&mortar].weapon.is_mortar);
    let g0 = health(&w, ger);
    let mut hit = false;
    for _ in 0..(40 * SIM_TICK_HZ) {
        w.step();
        if health(&w, ger) < g0 {
            hit = true;
            break;
        }
    }
    assert!(
        hit,
        "the mortar did not shell a spotted target over the hedge"
    );
}

#[test]
fn hedgerow_cache_follows_breaches_and_map_swaps() {
    let mut w = hedgerow_world(Faction::Soviet, Faction::Wehrmacht);
    w.step();
    assert!(w.hedgerow_blocks_los(LANE_X, 24.0, LANE_X, 36.0));
    let mut copy = w.clone();
    breach(&mut copy, LANE_X, 30.0);
    copy.step();
    assert!(!copy.hedgerow_blocks_los(LANE_X, 24.0, LANE_X, 36.0));
    // The original keeps its own hedge.
    assert!(w.hedgerow_blocks_los(LANE_X, 24.0, LANE_X, 36.0));
}

/// A heavy hedgerow segment on Red Ball Express with open ground 7 m either side, crossed
/// by no other hedge: `(entity id, centre, south side, north side)`.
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
            if w.nav.is_blocked_world_for(x, z, NavAgent::Infantry) {
                continue 'outer;
            }
        }
        return Some((o.entity_id, (o.x, o.z), a, b));
    }
    None
}

#[test]
fn red_ball_express_hedgerow_blocks_sight_and_fire_until_breached() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let Ok(map) = ScenarioMap::load_from_vfs(&vfs, "8p_redball_express/8p_redball_express") else {
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mut w = world_with(map, db, Faction::Soviet, Faction::Wehrmacht);
    let (hid, (cx, cz), a, b) = red_ball_hedge(&w).expect("a clear hedgerow crossing");
    let sov = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let ger = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, sov, a.0, a.1);
    put(&mut w, ger, b.0, b.1);
    w.step();
    assert!(
        w.hedgerow_blocks_los(a.0, a.1, b.0, b.1),
        "Red Ball hedge {hid}"
    );
    assert!(!w.is_squad_visible_to_team(ger, 0));
    assert!(!w.is_squad_visible_to_team(sov, 1));
    let (s0, g0) = (health(&w, sov), health(&w, ger));
    // Hold both in place: the squads would otherwise go round the hedge to fight.
    for id in [sov, ger] {
        w.squads.get_mut(&id).unwrap().speed = 0.0;
    }
    steps(&mut w, 8.0);
    assert_eq!(
        (health(&w, sov), health(&w, ger)),
        (s0, g0),
        "fire crossed hedge {hid}"
    );

    breach(&mut w, cx, cz);
    assert!(w.destroyed_props.contains(&hid));
    let (sx, sz) = (w.squads[&sov].x, w.squads[&sov].z);
    let (gx, gz) = (w.squads[&ger].x, w.squads[&ger].z);
    assert!(!w.hedgerow_blocks_los(sx, sz, gx, gz));
    assert!(w.is_squad_visible_to_team(ger, 0));
    steps(&mut w, 8.0);
    assert!(
        health(&w, sov) < s0 && health(&w, ger) < g0,
        "both sides fire through the breach of hedge {hid}"
    );
}

// ---- 2. AT guns withdraw only -------------------------------------------------------

#[test]
fn standard_at_guns_refuse_the_retreat_order_but_forced_retreats_work() {
    for (faction, sbps) in [
        (Faction::UsForces, "m1_57mm_at_gun_squad_mp"),
        (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp"),
    ] {
        let mut w = offline(faction, Faction::Soviet);
        let gun = spawn_roster(&mut w, 0, sbps);
        put(&mut w, gun, 0.0, 40.0);
        assert!(!squad_can_manually_retreat(&w.squads[&gun]), "{sbps}");
        w.apply_commands(0, &[SimCommand::Retreat { squad_id: gun }]);
        assert!(!w.squads[&gun].retreating, "{sbps} retreated on order");
        assert!(w.force_retreat(gun), "{sbps}");
        assert!(w.squads[&gun].retreating, "{sbps} ignored a forced retreat");
    }
    // ZiS-3 (the Soviet AT gun role) and the 6-pounder.
    for faction in [Faction::Soviet, Faction::British] {
        let mut w = offline(faction, Faction::Wehrmacht);
        let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        put(&mut w, gun, 0.0, 40.0);
        let name = w.squads[&gun].retail_squad.clone();
        assert!(
            !squad_can_manually_retreat(&w.squads[&gun]),
            "{faction:?} {name}"
        );
        w.apply_commands(0, &[SimCommand::Retreat { squad_id: gun }]);
        assert!(!w.squads[&gun].retreating, "{faction:?} {name}");
    }
    for sbps in [
        "m1942_zis-3_76mm_at_gun_squad_mp",
        "brit_6_pounder_at_gun_squad_mp",
        "pak40_75mm_at_gun_squad_wg_mp",
        "m1_57mm_at_gun_squad_mp",
    ] {
        assert!(RETAIL_WITHDRAW_ONLY_TEAM_WEAPONS.contains(&sbps), "{sbps}");
    }
}

#[test]
fn raketenwerfer_infantry_and_mgs_still_retreat_on_order() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let rak = spawn_roster(
        &mut w,
        0,
        "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
    );
    put(&mut w, rak, 0.0, 40.0);
    assert!(squad_can_manually_retreat(&w.squads[&rak]));
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: rak }]);
    assert!(
        w.squads[&rak].retreating,
        "the Raketenwerfer 43 may retreat"
    );

    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    for role in [
        SquadRole::LineInfantry,
        SquadRole::MachineGun,
        SquadRole::Mortar,
    ] {
        let id = w.spawn_squad(0, role).unwrap();
        put(&mut w, id, 10.0, 40.0);
        assert!(squad_can_manually_retreat(&w.squads[&id]), "{role:?}");
        w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
        assert!(w.squads[&id].retreating, "{role:?}");
    }
}

// ---- 3. AT-gun shot cycle -----------------------------------------------------------

/// Seconds between shots of `gun` at `target`, measured over its first few shots.
fn shot_intervals(w: &mut SimWorld, gun: SquadId, shots: usize) -> Vec<f32> {
    let mut times = Vec::new();
    let mut prev = w.squads[&gun].shot_cooldown;
    for tick in 0..(60 * SIM_TICK_HZ) {
        w.step();
        let Some(sq) = w.squads.get(&gun) else {
            break;
        };
        if sq.shot_cooldown > prev + 0.5 {
            times.push(tick as f32 / SIM_TICK_HZ as f32);
            if times.len() > shots {
                break;
            }
        }
        prev = sq.shot_cooldown;
    }
    times.windows(2).map(|p| p[1] - p[0]).collect()
}

/// Fire `gun` (spawned by `spawn`) at a heavy, held, unkillable tank 30 m away and check
/// every interval against the retail cycle; returns the cycle.
fn check_at_gun_cadence(
    mut w: SimWorld,
    spawn: impl Fn(&mut SimWorld) -> SquadId,
    label: &str,
) -> f32 {
    let gun = spawn(&mut w);
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, gun, 0.0, 0.0);
    put(&mut w, tank, 0.0, 30.0);
    w.squads.get_mut(&gun).unwrap().facing_yaw = 0.0;
    hold(&mut w, tank, true);
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.hp_per_model = 1.0e6;
        t.model_hps.fill(1.0e6);
    }
    let weapon = w.squads[&gun].weapon.clone();
    let cycle = weapon.effective_reload_cycle_secs(30.0, 1.0);
    let reload = weapon.effective_reload_secs(30.0, 1.0);
    if weapon.wind_down_secs > 0.0 || weapon.wind_up_secs > 0.0 || weapon.aim_time_secs > 0.0 {
        assert!(
            cycle > reload,
            "{label}: the cycle adds aim, wind-up and wind-down"
        );
    }
    let gaps = shot_intervals(&mut w, gun, 3);
    assert!(gaps.len() >= 2, "{label} fired {} times", gaps.len() + 1);
    for gap in gaps {
        assert!(
            (gap - cycle).abs() <= 2.0 * SIM_DT + 1e-3,
            "{label}: {gap:.3} s between shots, retail cycle {cycle:.3} s"
        );
    }
    cycle
}

#[test]
fn at_guns_fire_on_the_retail_aim_windup_winddown_reload_cycle() {
    check_at_gun_cadence(
        offline(Faction::Soviet, Faction::Wehrmacht),
        |w| w.spawn_squad(0, SquadRole::AtGun).unwrap(),
        "ZiS-3 (offline)",
    );
    for (faction, enemy, sbps) in [
        (
            Faction::UsForces,
            Faction::Wehrmacht,
            "m1_57mm_at_gun_squad_mp",
        ),
        (
            Faction::Wehrmacht,
            Faction::Soviet,
            "pak40_75mm_at_gun_squad_mp",
        ),
    ] {
        check_at_gun_cadence(offline(faction, enemy), |w| spawn_roster(w, 0, sbps), sbps);
    }
}

#[test]
fn live_at_gun_cycles_match_the_retail_weapons() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    // Retail cycles at 30 m: aim x range multiplier + wind-up + wind-down + reload.
    for (faction, enemy, range, label) in [
        (Faction::Soviet, Faction::Wehrmacht, 5.3..=6.2, "ZiS-3"),
        (Faction::Wehrmacht, Faction::Soviet, 4.3..=5.2, "PaK 40"),
        (Faction::UsForces, Faction::Wehrmacht, 3.8..=4.6, "M1 57mm"),
    ] {
        let w = world_with(gameplay_tests::test_map(false), db.clone(), faction, enemy);
        let cycle = check_at_gun_cadence(w, |w| w.spawn_squad(0, SquadRole::AtGun).unwrap(), label);
        assert!(range.contains(&cycle), "{label} cycle {cycle:.3}");
    }
}

// ---- 4. AT snares by army and ability -----------------------------------------------

#[test]
fn at_snares_use_each_armys_retail_damage_and_range() {
    let s = |f, sbps| retail_at_snare_for_squad(f, sbps);
    let conscript = s(Faction::Soviet, "conscript_squad_mp");
    assert_eq!(
        (conscript.ability, conscript.damage, conscript.range),
        ("anti_tank_grenade_mp", 100.0, 15.0)
    );
    let gren = s(Faction::Wehrmacht, "grenadier_squad_mp");
    assert_eq!(
        (gren.ability, gren.damage, gren.range),
        ("grenadier_panzerfaust_mp", 100.0, 18.0)
    );
    assert_eq!(gren.recharge_secs, 20.0);
    let volks = s(Faction::Okw, "volksgrenadier_squad_mp");
    assert_eq!((volks.damage, volks.range), (100.0, 15.0));
    let rifle = s(Faction::UsForces, "riflemen_squad_mp");
    assert_eq!(
        (rifle.ability, rifle.damage, rifle.range),
        ("rifleman_at_rifle_grenade_vet", 100.0, 15.0)
    );
    let tommy = s(Faction::British, "tommy_squad_mp");
    assert_eq!(
        (tommy.weapon, tommy.damage, tommy.range),
        ("heat_grenade", 100.0, 15.0)
    );
    let fusilier = s(Faction::Okw, "panzerfusilier_squad_mp");
    assert_eq!(fusilier.range, 18.0);
    // An unknown squad falls back to its army's mainline snare.
    assert_eq!(
        s(Faction::Wehrmacht, "x").ability,
        "grenadier_panzerfaust_mp"
    );
    assert_eq!(s(Faction::Soviet, "x").ability, "anti_tank_grenade_mp");
    // Panzerfausts and HEAT grenades snare harder than thrown grenades.
    assert!(gren.engine_snare_weight > conscript.engine_snare_weight);
    assert_eq!(AT_GRENADE_RANGE, 15.0);
}

#[test]
fn live_at_snares_match_the_installed_game() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let find = |prefix: &str, stem: &str| {
        let tail = format!("/{stem}.rgd");
        vfs.find(stem)
            .into_iter()
            .map(|e| e.vfs_path.clone())
            .find(|p| p.starts_with(prefix) && p.ends_with(&tail))
    };
    let read = |path: &str| poz2_rgd::RgdFile::parse(&vfs.read(path).ok()?).ok();
    for row in RETAIL_AT_SNARES {
        let Some(ability) = find("attrib/abilities/", row.ability) else {
            panic!("no ability file {}", row.ability);
        };
        let a = read(&ability).unwrap();
        let num = |path: &[&str]| a.root.get_path(path).and_then(|v| v.as_f32());
        assert_eq!(
            num(&["ability_bag", "range"]),
            Some(row.range),
            "{ability} range"
        );
        assert_eq!(
            num(&["ability_bag", "cost", "munition"]),
            Some(row.cost_mun),
            "{ability} cost"
        );
        assert_eq!(
            num(&["ability_bag", "recharge_time"]),
            Some(row.recharge_secs),
            "{ability} recharge"
        );
        let Some(weapon) = find("attrib/weapon/", row.weapon) else {
            panic!("no weapon file {}", row.weapon);
        };
        let wf = read(&weapon).unwrap();
        let dmg = wf
            .root
            .get_path(&["weapon_bag", "damage", "max"])
            .and_then(|v| v.as_f32());
        assert_eq!(dmg, Some(row.damage), "{weapon} damage");
    }
}

// ---- 5. Ardennes Assault reward bulletins -------------------------------------------

const ARDENNES: [u32; 12] = [
    395923, 395920, 395921, 395919, 395922, 395924, 395927, 395926, 395925, 395930, 395931, 395929,
];

fn usf_with(bulletin: Option<u32>) -> SimWorld {
    let mut w = offline(Faction::UsForces, Faction::Wehrmacht);
    if let Some(id) = bulletin {
        assert_eq!(
            w.set_player_retail_bulletins(0, [Some(id), None, None]),
            [Some(id), None, None],
            "bulletin {id} equips"
        );
    }
    w
}

#[test]
fn all_twelve_ardennes_rewards_are_usf_bulletins_with_live_effects() {
    for id in ARDENNES {
        let row = RetailBulletin::by_server_id(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(row.factions, &[Faction::UsForces], "{}", row.name);
        assert_eq!(row.rarity, "reward", "{}", row.name);
        assert!(
            row.rgd_path
                .starts_with("attrib/intel_bulletin/ardennes_rewards/")
        );
        assert!(!row.effects().modifiers.is_empty(), "{}", row.name);
        let support = row.support(Faction::UsForces);
        // Officer Rally is an `add_aura` action, modeled since Milestone 70.
        assert_eq!(support, BulletinSupport::Supported, "{}", row.name);
    }
    assert!(
        Faction::UsForces
            .bulletin_roster()
            .iter()
            .any(|r| r.server_id == 395923)
    );
    assert_eq!(RETAIL_BULLETINS.len(), 332);
}

#[test]
fn backbone_of_the_army_trains_and_reinforces_riflemen_and_rear_echelon_10_percent_faster() {
    let plain = usf_with(None);
    let backbone = usf_with(Some(395923));
    for sbps in ["riflemen_squad_mp", "rear_echelon_squad_mp"] {
        let bp = plain.stats.roster_blueprint(roster_unit(sbps).unwrap());
        let base = plain.production_blueprint(0, bp.clone());
        let fast = backbone.production_blueprint(0, bp);
        assert!(
            (fast.build_time_secs / base.build_time_secs - 0.9).abs() < 1e-4,
            "{sbps} trains in {} vs {}",
            fast.build_time_secs,
            base.build_time_secs
        );
        assert_eq!(fast.cost_mp, base.cost_mp);
        assert!((backbone.reinforce_time_mult(0, sbps) - 0.9).abs() < 1e-6);
        assert_eq!(plain.reinforce_time_mult(0, sbps), 1.0);
    }
    // Other units are untouched.
    let mortar = plain
        .stats
        .roster_blueprint(roster_unit("m1_81mm_mortar_squad_mp").unwrap());
    assert_eq!(
        backbone
            .production_blueprint(0, mortar.clone())
            .build_time_secs,
        plain.production_blueprint(0, mortar).build_time_secs
    );
    assert_eq!(
        backbone.reinforce_time_mult(0, "m1_81mm_mortar_squad_mp"),
        1.0
    );

    // A depleted Riflemen squad at the HQ reinforces each model 10% faster.
    let reinforce = |mut w: SimWorld| {
        let id = spawn_roster(&mut w, 0, "riflemen_squad_mp");
        let hq = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
            .map(|b| (b.x, b.z))
            .unwrap();
        put(&mut w, id, hq.0 + 8.0, hq.1 + 8.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.models -= 1;
        sq.model_hps.pop();
        w.apply_commands(0, &[SimCommand::Reinforce { squad_id: id }]);
        let total = w.squads[&id].reinforce_timer_total_secs;
        assert!(total > 0.0, "the reinforcement started");
        // Run it out and count the ticks.
        let mut ticks = 0;
        while w.squads[&id].reinforce_queue > 0 && ticks < 200 * SIM_TICK_HZ {
            w.step();
            ticks += 1;
        }
        (total, ticks)
    };
    let (base_total, base_ticks) = reinforce(usf_with(None));
    let (fast_total, fast_ticks) = reinforce(usf_with(Some(395923)));
    assert!(
        (fast_total / base_total - 0.9).abs() < 1e-4,
        "{fast_total} vs {base_total}"
    );
    assert!(
        fast_ticks < base_ticks,
        "{fast_ticks} vs {base_ticks} ticks"
    );
}

#[test]
fn ardennes_cache_team_weapon_ambulance_and_upgrade_bulletins_change_prices_and_times() {
    let plain = usf_with(None);
    // Extra Munitions: munitions cache 5% cheaper, 5% quicker (retail cost_ticks 0.95).
    let w = usf_with(Some(395921));
    let ((mp, _, _), secs) = w.field_defense_terms(0, FieldDefenseKind::MunitionsCache);
    let ((mp0, _, _), secs0) = plain.field_defense_terms(0, FieldDefenseKind::MunitionsCache);
    assert!((mp / mp0 - 0.95).abs() < 1e-5 && (secs / secs0 - 0.95).abs() < 1e-5);
    // Priority Fuel: fuel cache 5% cheaper, 10% faster.
    let w = usf_with(Some(395924));
    let ((mp, _, _), secs) = w.field_defense_terms(0, FieldDefenseKind::FuelCache);
    assert!((mp / mp0 - 0.95).abs() < 1e-5 && (secs / secs0 - 0.9).abs() < 1e-5);
    // Cheap / Abundant Team Weapons on the 57 mm and .50 cal.
    for sbps in ["m1_57mm_at_gun_squad_mp", "m2hb_50cal_hmg_squad_mp"] {
        let bp = plain.stats.roster_blueprint(roster_unit(sbps).unwrap());
        let base = plain.production_blueprint(0, bp.clone());
        let cheap = usf_with(Some(395929)).production_blueprint(0, bp.clone());
        let quick = usf_with(Some(395930)).production_blueprint(0, bp);
        assert!((cheap.cost_mp / base.cost_mp - 0.95).abs() < 1e-5, "{sbps}");
        assert!(
            (quick.build_time_secs / base.build_time_secs - 0.92).abs() < 1e-5,
            "{sbps}"
        );
    }
    // Veteran Medic: the WC51 ambulance builds 10% faster.
    let amb = plain
        .stats
        .roster_blueprint(roster_unit("dodge_wc51_ambulance_squad_mp").unwrap());
    let medic = usf_with(Some(395925)).production_blueprint(0, amb.clone());
    let base = plain.production_blueprint(0, amb);
    assert!((medic.build_time_secs / base.build_time_secs - 0.9).abs() < 1e-5);
    // LMG & Bazooka Supplies: Weapon Racks 10% cheaper in manpower and fuel.
    let (mp, mun, fuel) = usf_with(Some(395922)).faction_tech_cost(0, FactionTech::UsfWeaponRacks);
    let (bmp, bmun, bfuel) = FactionTech::UsfWeaponRacks.cost();
    assert!((mp - bmp * 0.9).abs() < 1e-3 && (fuel - bfuel * 0.9).abs() < 1e-3 && mun == bmun);
    let mut w = usf_with(Some(395922));
    let before = w.players[0].resources.clone();
    w.apply_commands(
        0,
        &[SimCommand::ResearchFactionTech {
            tech: FactionTech::UsfWeaponRacks,
        }],
    );
    let paid = before.manpower - w.players[0].resources.manpower;
    assert!((paid - bmp * 0.9).abs() < 1e-3, "paid {paid}");
}

#[test]
fn ardennes_pathfinder_grenade_bazooka_and_capture_bulletins_reach_their_units() {
    // Assassinate: Pathfinders see 5% further and aim 2% better.
    let w = usf_with(Some(395920));
    let mods = w.unit_bulletin_mods(0, "pathfinder_squad_mp");
    assert!((mods.sight - 1.05).abs() < 1e-5 && (mods.accuracy - 1.02).abs() < 1e-5);
    assert!(w.unit_bulletin_mods(0, "riflemen_squad_mp").is_neutral());

    // Grenade Supplies: Mk 2, paratrooper Mk 2 and the M23 smoke grenades.
    let w = usf_with(Some(395927));
    for ability in [
        "mk2_fragmentation_grenade_mp",
        "paratrooper_mk2_fragmentation_grenade_mp",
        "m23_smoke_stream_rifle_grenade_vet_mp",
        "m23_smoke_stream_echelon_grenade_vet_mp",
    ] {
        let cost = w.bulletin_target_mult(0, ability, BulletinStat::AbilityMunitionCost);
        let recharge = w.bulletin_target_mult(0, ability, BulletinStat::AbilityRecharge);
        assert!(
            (cost - 0.93).abs() < 1e-5 && (recharge - 0.95).abs() < 1e-5,
            "{ability}"
        );
    }

    // Bazooka Range: a bazooka picked up later reaches 5% further.
    let mut w = usf_with(Some(395931));
    let id = spawn_roster(&mut w, 0, "riflemen_squad_mp");
    let base = stats::retail_slot_weapon("m9_bazooka_mp")
        .unwrap()
        .range_far;
    let sq = w.squads.get_mut(&id).unwrap();
    push_slot_weapon(sq, "m9_bazooka_mp", 1, None, None);
    let range = sq.slot_weapons.last().unwrap().weapon.range_far;
    assert!((range / base - 1.05).abs() < 1e-5, "{range} vs {base}");

    // Fast Capture: Pathfinders and Paratroopers capture 5% faster, Riflemen do not.
    let mut w = usf_with(Some(395919));
    let pf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.squads.get_mut(&pf).unwrap().retail_squad = "pathfinder_squad_mp".into();
    w.squads.get_mut(&rifles).unwrap().retail_squad = "riflemen_squad_mp".into();
    assert!((w.bulletin_capture_mult(&w.squads[&pf]) - 1.05).abs() < 1e-5);
    assert_eq!(w.bulletin_capture_mult(&w.squads[&rifles]), 1.0);
    w.squads.get_mut(&pf).unwrap().retail_squad = "paratrooper_squad_mp".into();
    assert!((w.bulletin_capture_mult(&w.squads[&pf]) - 1.05).abs() < 1e-5);
}

#[test]
fn fast_capture_takes_a_point_sooner() {
    let take = |bulletin: Option<u32>| {
        let mut w = usf_with(bulletin);
        let pt = w.points.iter().position(|p| p.owner_team.is_none())?;
        let (px, pz) = (w.points[pt].x, w.points[pt].z);
        let pf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        w.squads.get_mut(&pf).unwrap().retail_squad = "pathfinder_squad_mp".into();
        put(&mut w, pf, px, pz);
        for tick in 0..(180 * SIM_TICK_HZ) {
            w.step();
            if w.points[pt].owner_team == Some(0) {
                return Some(tick);
            }
        }
        None
    };
    let (Some(base), Some(fast)) = (take(None), take(Some(395919))) else {
        panic!("the pathfinders never took the point");
    };
    assert!(fast < base, "{fast} vs {base} ticks");
}

#[test]
fn artillery_bulletins_group_in_tier_four() {
    let tier = |id| RetailBulletin::by_server_id(id).unwrap().tier_category();
    // Priest, Sexton, Calliope, Katyusha, Panzerwerfer, Walking Stuka, Land Mattress,
    // B-4, ML-20 and leFH 18.
    for id in [
        389802, 259809, 450293, 450529, 5807, 5806, 388304, 5809, 5808, 388301, 259861, 450405,
        18438, 5800, 5805, 5857, 5858,
    ] {
        let row = RetailBulletin::by_server_id(id).unwrap();
        assert_eq!(tier(id), "artillery", "{} ({})", row.name, row.rgd_path);
    }
    // The retail category stays as the game files it.
    assert_eq!(
        RetailBulletin::by_server_id(389802).unwrap().category,
        "medium_tanks"
    );
    // Not artillery units: a Panther that kills Katyushas, the IG 18, pack howitzer and
    // M8 Scott keep their own group.
    assert_eq!(tier(5903), "medium_tanks");
    assert_eq!(tier(387941), "mortars");
    assert_eq!(tier(259869), "mortars");
    assert_eq!(tier(261306), "light_tanks");
    assert_eq!(tier(395923), "infantry");
}

// ---- 5. Retail engineer constructions ----------------------------------------------

/// Grant `player` the commander upgrade `upgrade` (`attrib/upgrade` stem).
fn unlock(w: &mut SimWorld, player: PlayerId, upgrade: &str) {
    let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| r.upgrade == upgrade)
        .unwrap_or_else(|| panic!("no commander ability grants {upgrade}"));
    w.players[player as usize]
        .doctrine_unlocks
        .insert(row.rgd_path.to_string());
}

fn purse(w: &SimWorld, player: PlayerId) -> (f32, f32, f32) {
    let r = &w.players[player as usize].resources;
    (r.manpower, r.munitions, r.fuel)
}

fn spec_of(ebp: &str) -> RetailConstructionRow {
    offline_retail_constructions()
        .iter()
        .find(|r| r.spec.ebp == ebp)
        .cloned()
        .unwrap_or_else(|| panic!("{ebp} is in the table"))
}

struct Built {
    id: u32,
    spent: (f32, f32, f32),
    builder: SquadId,
}

/// Order `builder_sbps` (spawned for `player`) to build `ebp` at `(x, z)`, check the price it
/// paid, and step until it stands complete. The builder then walks 50 m off.
fn build_retail(
    w: &mut SimWorld,
    player: PlayerId,
    builder_sbps: &str,
    ebp: &str,
    x: f32,
    z: f32,
) -> Built {
    let builder = spawn_roster(w, player, builder_sbps);
    put(w, builder, x - 3.0, z);
    hold(w, builder, true);
    let before = purse(w, player);
    let placed = w.field_defenses.len();
    w.apply_commands(
        player,
        &[SimCommand::BuildRetailConstruction {
            squad_id: builder,
            ebp: ebp.to_string(),
            x,
            z,
            yaw: 0.0,
        }],
    );
    let after = purse(w, player);
    assert_eq!(w.field_defenses.len(), placed + 1, "{ebp} was placed");
    let d = w.field_defenses.last().unwrap();
    let id = d.id;
    assert_eq!(w.retail_construction(id).map(|p| p.ebp.as_str()), Some(ebp));
    let row = spec_of(ebp);
    assert_eq!(d.max_hp, row.hitpoints, "{ebp} has its retail hit points");
    assert!(
        (d.build_time_secs - row.spec.build_secs).abs() < 1e-3,
        "{ebp} takes its retail time"
    );
    let spent = (before.0 - after.0, before.1 - after.1, before.2 - after.2);
    let want = (row.spec.cost_mp, row.spec.cost_mun, row.spec.cost_fuel);
    assert!(
        (spent.0 - want.0).abs() < 1e-3
            && (spent.1 - want.1).abs() < 1e-3
            && (spent.2 - want.2).abs() < 1e-3,
        "{ebp} cost {spent:?}, retail {want:?}"
    );
    let limit = ((row.spec.build_secs * 4.0 + 60.0) * SIM_TICK_HZ as f32) as u32;
    let mut done = false;
    for _ in 0..limit {
        w.step();
        if w.field_defenses
            .iter()
            .any(|d| d.id == id && d.build_progress >= 0.999)
        {
            done = true;
            break;
        }
    }
    assert!(done, "{ebp} finished building");
    put(w, builder, x - 50.0, z);
    Built { id, spent, builder }
}

fn defense_alive(w: &SimWorld, id: u32) -> bool {
    w.field_defenses.iter().any(|d| d.id == id && !d.destroyed)
}

fn victim(w: &mut SimWorld, player: PlayerId, sbps: &str, x: f32, z: f32) -> SquadId {
    let id = spawn_roster(w, player, sbps);
    put(w, id, x, z);
    hold(w, id, true);
    id
}

#[test]
fn every_builder_menu_lists_its_retail_constructions() {
    let table = offline_retail_constructions();
    assert_eq!(table.len(), 125);
    let menus = [
        (Faction::Soviet, "combat_engineer_squad_mp", 12),
        (Faction::Wehrmacht, "pioneer_squad_mp", 12),
        (Faction::UsForces, "rear_echelon_squad_mp", 8),
        (Faction::Okw, "assault_pioneer_squad_mp", 9),
        // BUG-232 (M66): the two caches moved to the Infantry Section.
        (Faction::British, "sapper_squad_mp", 9),
    ];
    for (faction, sbps, n) in menus {
        let mut w = offline(faction, Faction::Soviet);
        let id = spawn_roster(&mut w, 0, sbps);
        let menu = w.squad_retail_constructions(id);
        assert_eq!(menu.len(), n, "{sbps} menu");
        assert!(
            menu.windows(2)
                .all(|p| p[0].spec.ui_pos_raw <= p[1].spec.ui_pos_raw)
        );
        assert!(menu.iter().all(|v| v.builder_sbps == sbps));
        assert!(
            menu.iter()
                .all(|v| !v.spec.display_name.is_empty() && !v.spec.icon_name.is_empty())
        );
        // `retail_builder_sbps` names the same builder.
        assert_eq!(retail_builder_sbps(faction), sbps);
    }
    // A non-builder lists nothing.
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let shocks = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    assert!(w.squad_retail_constructions(shocks).is_empty());

    // The required items and their retail prices.
    let want = [
        (
            "anti_personnel_mines",
            ConstructionCategory::AntiPersonnelMine,
            (0.0, 7.0, 0.0),
            10.0,
        ),
        (
            "light_anti_vehicle_mines",
            ConstructionCategory::LightAtMine,
            (0.0, 10.0, 0.0),
            25.0,
        ),
        (
            "m7_mines_mp",
            ConstructionCategory::LightAtMine,
            (0.0, 10.0, 0.0),
            20.0,
        ),
        (
            "schu_mine_42_mp",
            ConstructionCategory::StandardMine,
            (0.0, 30.0, 0.0),
            40.0,
        ),
        (
            "concrete_bunker_commander_mp",
            ConstructionCategory::Bunker,
            (300.0, 0.0, 0.0),
            140.0,
        ),
        (
            "concrete_repair_bunker_commander_mp",
            ConstructionCategory::RepairBunker,
            (300.0, 0.0, 0.0),
            140.0,
        ),
        (
            "flak_emplacement",
            ConstructionCategory::FlakEmplacement,
            (200.0, 0.0, 20.0),
            90.0,
        ),
        (
            "repair_station_mp",
            ConstructionCategory::RepairBunker,
            (125.0, 45.0, 0.0),
            60.0,
        ),
        (
            "soviet_forward_hq_urban_defense_mp",
            ConstructionCategory::ForwardHq,
            (200.0, 0.0, 25.0),
            150.0,
        ),
        (
            "brit_forward_hq_mp",
            ConstructionCategory::ForwardHq,
            (200.0, 0.0, 0.0),
            150.0,
        ),
    ];
    for (ebp, cat, (mp, mun, fuel), secs) in want {
        let row = spec_of(ebp);
        assert_eq!(row.spec.category, cat, "{ebp}");
        assert_eq!(
            (row.spec.cost_mp, row.spec.cost_mun, row.spec.cost_fuel),
            (mp, mun, fuel),
            "{ebp}"
        );
        assert_eq!(row.spec.build_secs, secs, "{ebp}");
        assert_ne!(
            construction_runtime(ebp),
            ConstructionRuntime::Unsimulated,
            "{ebp} runs"
        );
    }
    // Howitzer emplacements and the Airborne Rally Point run since M42; fire pits are
    // listed only.
    for ebp in [
        "howitzer_105mm_le_fh18_mp",
        "soviet_rally_point_airbourne_mp",
    ] {
        assert_ne!(
            construction_runtime(ebp),
            ConstructionRuntime::Unsimulated,
            "{ebp} runs"
        );
    }
    assert_eq!(
        construction_runtime("buildable_campfire_mp"),
        ConstructionRuntime::Unsimulated
    );
}

#[test]
fn commander_upgrades_unlock_retail_constructions() {
    let mut w = offline(Faction::Wehrmacht, Faction::Soviet);
    let pio = spawn_roster(&mut w, 0, "pioneer_squad_mp");
    let view = |w: &SimWorld, ebp: &str| {
        w.squad_retail_constructions(pio)
            .into_iter()
            .find(|v| v.spec.ebp == ebp)
            .unwrap()
    };
    assert!(view(&w, "bunker_mp").unlocked);
    assert!(!view(&w, "concrete_bunker_commander_mp").unlocked);
    assert!(!view(&w, "concrete_repair_bunker_commander_mp").unlocked);
    // A locked item is refused and costs nothing.
    let before = purse(&w, 0);
    let n = w.field_defenses.len();
    w.apply_commands(
        0,
        &[SimCommand::BuildRetailConstruction {
            squad_id: pio,
            ebp: "concrete_bunker_commander_mp".into(),
            x: 0.0,
            z: -60.0,
            yaw: 0.0,
        }],
    );
    assert_eq!(w.field_defenses.len(), n);
    assert_eq!(purse(&w, 0), before);
    unlock(&mut w, 0, "advanced_defensive_fortifications");
    assert!(view(&w, "concrete_bunker_commander_mp").unlocked);
    // Milestone 54b (BUG-095): retail `requirement_ext` of the repair bunker is
    // `required_any_in_list` over the two upgrades, so either one opens it.
    assert!(view(&w, "concrete_repair_bunker_commander_mp").unlocked);
    let mut w2 = offline(Faction::Wehrmacht, Faction::Soviet);
    let pio2 = spawn_roster(&mut w2, 0, "pioneer_squad_mp");
    let repair = |w: &SimWorld| {
        w.squad_retail_constructions(pio2)
            .into_iter()
            .find(|v| v.spec.ebp == "concrete_repair_bunker_commander_mp")
            .unwrap()
            .unlocked
    };
    assert!(!repair(&w2));
    unlock(&mut w2, 0, "forward_repair_station");
    assert!(repair(&w2));
    // An unsimulated item is refused and costs nothing.
    let before = purse(&w, 0);
    w.apply_commands(
        0,
        &[SimCommand::BuildRetailConstruction {
            squad_id: pio,
            ebp: "buildable_campfire_mp".into(),
            x: 0.0,
            z: -60.0,
            yaw: 0.0,
        }],
    );
    assert_eq!(w.field_defenses.len(), n);
    assert_eq!(purse(&w, 0), before);
    // The British forward assembly needs the platoon command post.
    let mut w = offline(Faction::British, Faction::Wehrmacht);
    let sap = spawn_roster(&mut w, 0, "sapper_squad_mp");
    let hq = |w: &SimWorld| {
        w.squad_retail_constructions(sap)
            .into_iter()
            .find(|v| v.spec.ebp == "brit_forward_hq_mp")
            .unwrap()
            .unlocked
    };
    assert!(!hq(&w));
    w.players[0].unlocked_platoon_post = true;
    assert!(hq(&w));
    // The command names the squad and replaces its order.
    let cmd = SimCommand::BuildRetailConstruction {
        squad_id: sap,
        ebp: "brit_mine_mp".into(),
        x: 0.0,
        z: 0.0,
        yaw: 0.0,
    };
    assert_eq!(cmd.squad_id(), Some(sap));
    assert!(cmd.replaces_squad_order());
}

#[test]
fn pmd6_mines_cost_7_munitions_arm_after_laying_and_only_infantry_set_them_off() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    // No multiplayer commander grants `anti_personnel_mines` itself; Advanced Fortifications'
    // `tank_traps` is the other upgrade the menu accepts.
    unlock(&mut w, 0, "tank_traps");
    let (mx, mz) = (0.0, -60.0);
    let mine = build_retail(
        &mut w,
        0,
        "combat_engineer_squad_mp",
        "anti_personnel_mines",
        mx,
        mz,
    );
    assert_eq!(mine.spent, (0.0, 7.0, 0.0));
    assert_eq!(
        w.field_defenses
            .iter()
            .find(|d| d.id == mine.id)
            .unwrap()
            .kind,
        FieldDefenseKind::LandMine
    );
    // A tank rolls over it: nothing.
    let tank = victim(&mut w, 1, "panzer_iv_squad_mp", mx, mz);
    let tank_hp = health(&w, tank);
    steps(&mut w, 4.0);
    assert!(defense_alive(&w, mine.id), "PMD-6 ignores vehicles");
    assert_eq!(health(&w, tank), tank_hp);
    put(&mut w, tank, mx + 60.0, mz);
    // Infantry steps on it.
    let gren = victim(&mut w, 1, "grenadier_squad_mp", mx + 0.5, mz);
    let hp = health(&w, gren);
    steps(&mut w, 0.5);
    assert!(!defense_alive(&w, mine.id), "PMD-6 went off under infantry");
    let lost = hp - health(&w, gren);
    assert!(lost >= 39.0, "PMD-6 dealt {lost}");
    assert!(w.retail_construction(mine.id).is_none());
}

#[test]
fn retail_mines_arm_two_and_a_half_seconds_after_they_are_laid() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    // No multiplayer commander grants `anti_personnel_mines` itself; Advanced Fortifications'
    // `tank_traps` is the other upgrade the menu accepts.
    unlock(&mut w, 0, "tank_traps");
    let (mx, mz) = (0.0, -60.0);
    let mine = build_retail(
        &mut w,
        0,
        "combat_engineer_squad_mp",
        "anti_personnel_mines",
        mx,
        mz,
    );
    let gren = victim(&mut w, 1, "grenadier_squad_mp", mx, mz);
    steps(&mut w, 1.5);
    assert!(defense_alive(&w, mine.id), "not armed yet");
    steps(&mut w, 1.5);
    assert!(!defense_alive(&w, mine.id), "armed and set off");
    assert!(health(&w, gren) < w.squads[&gren].hp_per_model * w.squads[&gren].max_models as f32);
}

#[test]
fn pmd6m_mines_snare_vehicles_and_ignore_infantry() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    unlock(&mut w, 0, "light_anti_vehicle_mines");
    let (mx, mz) = (0.0, -60.0);
    let mine = build_retail(
        &mut w,
        0,
        "combat_engineer_squad_mp",
        "light_anti_vehicle_mines",
        mx,
        mz,
    );
    assert_eq!(mine.spent, (0.0, 10.0, 0.0));
    let gren = victim(&mut w, 1, "grenadier_squad_mp", mx, mz);
    let gren_hp = health(&w, gren);
    steps(&mut w, 4.0);
    assert!(defense_alive(&w, mine.id), "PMD-6M ignores infantry");
    assert_eq!(health(&w, gren), gren_hp);
    put(&mut w, gren, mx + 60.0, mz);
    let tank = victim(&mut w, 1, "panzer_iv_squad_mp", mx, mz + 0.5);
    let hp = health(&w, tank);
    steps(&mut w, 0.5);
    assert!(!defense_alive(&w, mine.id));
    assert!(
        (hp - health(&w, tank) - 40.0).abs() < 1.0,
        "PMD-6M dealt {}",
        hp - health(&w, tank)
    );
    let sq = &w.squads[&tank];
    assert!(sq.engine_damaged_ticks > 0, "the debuff slows the tank");
    assert!(!sq.engine_damaged, "the debuff wears off without repairs");
    steps(&mut w, 8.5);
    assert_eq!(w.squads[&tank].engine_damaged_ticks, 0, "8 s debuff");
}

#[test]
fn m7_mines_cost_10_munitions_and_hit_vehicles_only() {
    let mut w = offline(Faction::UsForces, Faction::Wehrmacht);
    let (mx, mz) = (0.0, -60.0);
    let mine = build_retail(&mut w, 0, "rear_echelon_squad_mp", "m7_mines_mp", mx, mz);
    assert_eq!(mine.spent, (0.0, 10.0, 0.0));
    let gren = victim(&mut w, 1, "grenadier_squad_mp", mx, mz);
    steps(&mut w, 4.0);
    assert!(defense_alive(&w, mine.id), "M7 ignores infantry");
    put(&mut w, gren, mx + 60.0, mz);
    let tank = victim(&mut w, 1, "panzer_iv_squad_mp", mx, mz);
    let hp = health(&w, tank);
    steps(&mut w, 0.5);
    assert!(!defense_alive(&w, mine.id));
    assert!(
        (hp - health(&w, tank) - 80.0).abs() < 1.0,
        "M7 dealt {}",
        hp - health(&w, tank)
    );
    assert!(w.squads[&tank].engine_damaged_ticks > 0);
}

#[test]
fn schu_mines_catch_infantry_and_light_vehicles_but_not_tanks() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let (mx, mz) = (0.0, -60.0);
    let mine = build_retail(
        &mut w,
        0,
        "assault_pioneer_squad_mp",
        "schu_mine_42_mp",
        mx,
        mz,
    );
    assert_eq!(mine.spent, (0.0, 30.0, 0.0));
    let t34 = victim(&mut w, 1, "t_34_76_squad_mp", mx, mz);
    let t34_hp = health(&w, t34);
    steps(&mut w, 4.0);
    assert!(
        defense_alive(&w, mine.id),
        "a medium tank does not set it off"
    );
    assert_eq!(health(&w, t34), t34_hp);
    put(&mut w, t34, mx + 60.0, mz);
    let car = victim(&mut w, 1, "m3a1_scout_car_squad_mp", mx, mz);
    let hp = health(&w, car);
    steps(&mut w, 0.5);
    assert!(!defense_alive(&w, mine.id), "a scout car sets it off");
    assert!(
        hp - health(&w, car) >= 150.0 || !w.squads.contains_key(&car) || health(&w, car) == 0.0
    );
    if let Some(sq) = w.squads.get(&car).filter(|s| s.models > 0) {
        assert!(sq.engine_damaged, "the engine is damaged until repaired");
    }
    // A second mine for infantry.
    let mine = build_retail(
        &mut w,
        0,
        "assault_pioneer_squad_mp",
        "schu_mine_42_mp",
        mx,
        mz - 20.0,
    );
    steps(&mut w, 3.0);
    let cons = victim(&mut w, 1, "conscript_squad_mp", mx, mz - 20.0);
    let hp = health(&w, cons);
    steps(&mut w, 0.5);
    assert!(!defense_alive(&w, mine.id), "infantry sets it off");
    assert!(health(&w, cons) < hp);
}

#[test]
fn reinforced_hmg_bunker_costs_300_manpower_fires_and_reinforces() {
    let mut w = offline(Faction::Wehrmacht, Faction::Soviet);
    unlock(&mut w, 0, "advanced_defensive_fortifications");
    let (bx, bz) = (0.0, -60.0);
    assert!(!w.can_reinforce_at(0, bx + 10.0, bz));
    let bunker = build_retail(
        &mut w,
        0,
        "pioneer_squad_mp",
        "concrete_bunker_commander_mp",
        bx,
        bz,
    );
    assert_eq!(bunker.spent, (300.0, 0.0, 0.0));
    let d = w.field_defenses.iter().find(|d| d.id == bunker.id).unwrap();
    assert_eq!(
        (d.kind, d.bunker_upgrade, d.max_hp),
        (FieldDefenseKind::Bunker, BunkerUpgrade::Mg, 960.0)
    );
    assert!(
        w.can_reinforce_at(0, bx + 10.0, bz),
        "reinforces within 15 m"
    );
    assert!(!w.can_reinforce_at(0, bx + 20.0, bz));
    assert!(!w.can_reinforce_at(1, bx + 10.0, bz), "not for the enemy");
    let cons = victim(&mut w, 1, "conscript_squad_mp", bx + 2.0, bz + 20.0);
    let hp = health(&w, cons);
    steps(&mut w, 6.0);
    assert!(health(&w, cons) < hp, "the MG bunker fires");
    let _ = bunker.builder;
}

#[test]
fn repair_bunker_and_repair_station_mend_friendly_vehicles() {
    for (faction, enemy, builder, ebp, ups, cost, tank) in [
        (
            Faction::Wehrmacht,
            Faction::Soviet,
            "pioneer_squad_mp",
            "concrete_repair_bunker_commander_mp",
            &[
                "advanced_defensive_fortifications",
                "forward_repair_station",
            ][..],
            (300.0, 0.0, 0.0),
            "panzer_iv_squad_mp",
        ),
        (
            Faction::Soviet,
            Faction::Wehrmacht,
            "combat_engineer_squad_mp",
            "repair_station_mp",
            &["repair_bunker"][..],
            (125.0, 45.0, 0.0),
            "t_34_76_squad_mp",
        ),
    ] {
        let mut w = offline(faction, enemy);
        for up in ups {
            unlock(&mut w, 0, up);
        }
        let (bx, bz) = (0.0, -60.0);
        let site = build_retail(&mut w, 0, builder, ebp, bx, bz);
        assert_eq!(site.spent, cost, "{ebp}");
        let id = victim(&mut w, 0, tank, bx + 10.0, bz);
        {
            let sq = w.squads.get_mut(&id).unwrap();
            for hp in &mut sq.model_hps {
                *hp *= 0.5;
            }
            sq.engine_damaged = true;
        }
        let hurt = health(&w, id);
        steps(&mut w, 20.0);
        assert!(
            health(&w, id) > hurt + 50.0,
            "{ebp} repairs ({hurt} -> {})",
            health(&w, id)
        );
        assert!(
            w.attendants.iter().any(
                |a| a.kind == crate::attendants::AttendantKind::RepairPioneer
                    && a.source == crate::attendants::AttendantSource::FieldDefense(site.id)
            ),
            "{ebp} keeps repair pioneers"
        );
    }
}

#[test]
fn flak_emplacement_costs_200_manpower_20_fuel_and_shoots_infantry_and_light_vehicles() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    unlock(&mut w, 0, "heavy_fortifications");
    let (fx, fz) = (0.0, -60.0);
    let flak = build_retail(
        &mut w,
        0,
        "assault_pioneer_squad_mp",
        "flak_emplacement",
        fx,
        fz,
    );
    assert_eq!(flak.spent, (200.0, 0.0, 20.0));
    assert_eq!(
        w.field_defenses
            .iter()
            .find(|d| d.id == flak.id)
            .unwrap()
            .max_hp,
        470.0
    );
    // Out of range: no fire.
    let far = victim(&mut w, 1, "conscript_squad_mp", fx + 45.0, fz);
    let far_hp = health(&w, far);
    steps(&mut w, 3.0);
    assert_eq!(health(&w, far), far_hp, "40 m range");
    put(&mut w, far, fx + 30.0, fz);
    steps(&mut w, 6.0);
    assert!(
        health(&w, far) < far_hp,
        "the flak shoots infantry inside 40 m"
    );
    put(&mut w, far, fx + 120.0, fz);
    // A scout car takes the burst; a T-34's armour (150) turns four hits in five.
    let car = victim(&mut w, 1, "m3a1_scout_car_squad_mp", fx + 20.0, fz);
    let car_hp = health(&w, car);
    steps(&mut w, 6.0);
    assert!(
        health(&w, car) < car_hp,
        "30 penetration goes through a scout car"
    );
    put(&mut w, car, fx + 120.0, fz + 40.0);
    let t34 = victim(&mut w, 1, "t_34_76_squad_mp", fx + 20.0, fz);
    let t34_hp = health(&w, t34);
    steps(&mut w, 12.0);
    assert!(
        t34_hp - health(&w, t34) <= 60.0,
        "a T-34 turns most 20 mm flak"
    );
}

#[test]
fn forward_hqs_reinforce_and_heal_infantry() {
    for (faction, enemy, builder, ebp, cost, inf) in [
        (
            Faction::Soviet,
            Faction::Wehrmacht,
            "combat_engineer_squad_mp",
            "soviet_forward_hq_urban_defense_mp",
            (200.0, 0.0, 25.0),
            "conscript_squad_mp",
        ),
        (
            Faction::British,
            Faction::Wehrmacht,
            "sapper_squad_mp",
            "brit_forward_hq_mp",
            (200.0, 0.0, 0.0),
            "tommy_squad_mp",
        ),
    ] {
        let mut w = offline(faction, enemy);
        unlock(&mut w, 0, "forward_hq");
        w.players[0].unlocked_platoon_post = true;
        let (bx, bz) = (0.0, -60.0);
        assert!(!w.can_reinforce_at(0, bx + 15.0, bz));
        let hq = build_retail(&mut w, 0, builder, ebp, bx, bz);
        assert_eq!(hq.spent, cost, "{ebp}");
        assert!(
            w.can_reinforce_at(0, bx + 15.0, bz),
            "{ebp} reinforces within 20 m"
        );
        assert!(!w.can_reinforce_at(0, bx + 25.0, bz));
        if faction == Faction::British {
            // BUG-228 (M66): the Forward Assembly's medics come with its researched
            // medical station (60 MU, 25 s).
            w.players[0].resources.munitions += 60.0;
            w.apply_commands(
                0,
                &[SimCommand::UpgradeForwardAssembly {
                    defense_id: hq.id,
                    upgrade: crate::ForwardAssemblyUpgrade::MedicStation,
                }],
            );
            steps(&mut w, 26.0);
            assert!(
                w.forward_assembly_status(hq.id).done,
                "the medical station is researched"
            );
        }
        let id = spawn_roster(&mut w, 0, inf);
        put(&mut w, id, bx + 8.0, bz);
        {
            let sq = w.squads.get_mut(&id).unwrap();
            for hp in &mut sq.model_hps {
                *hp *= 0.5;
            }
        }
        let hurt = health(&w, id);
        steps(&mut w, 20.0);
        assert!(
            health(&w, id) > hurt + 20.0,
            "{ebp} medics heal ({hurt} -> {})",
            health(&w, id)
        );
        // A depleted squad reinforces there.
        {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.models -= 1;
        }
        let models = w.squads[&id].models;
        w.apply_commands(0, &[SimCommand::Reinforce { squad_id: id }]);
        steps(&mut w, 30.0);
        assert!(
            w.squads[&id].models > models,
            "{ebp} reinforces a squad beside it"
        );
    }
}

#[test]
fn standard_defenses_build_from_the_retail_menu() {
    let mut w = offline(Faction::Wehrmacht, Faction::Soviet);
    let cases = [
        ("bunker_mp", FieldDefenseKind::Bunker),
        ("teller_mine_mp", FieldDefenseKind::TellerMine),
        (
            "german_sandbag_fence__construction__",
            FieldDefenseKind::Sandbags,
        ),
        (
            "barbed_wire_fence__construction__mp",
            FieldDefenseKind::BarbedWire,
        ),
    ];
    for (i, (ebp, kind)) in cases.into_iter().enumerate() {
        let built = build_retail(
            &mut w,
            0,
            "pioneer_squad_mp",
            ebp,
            -20.0 + 12.0 * i as f32,
            -60.0,
        );
        let d = w.field_defenses.iter().find(|d| d.id == built.id).unwrap();
        assert_eq!(d.kind, kind, "{ebp}");
        assert!(d.hp > 0.0 && !d.destroyed);
    }
    let mut w = offline(Faction::Okw, Faction::Soviet);
    unlock(&mut w, 0, "heavy_fortifications");
    let built = build_retail(
        &mut w,
        0,
        "assault_pioneer_squad_mp",
        "mine_field_westgerman_mp",
        0.0,
        -60.0,
    );
    assert_eq!(
        w.field_defenses
            .iter()
            .find(|d| d.id == built.id)
            .unwrap()
            .kind,
        FieldDefenseKind::SMineField
    );
    let mut w = offline(Faction::British, Faction::Soviet);
    let built = build_retail(&mut w, 0, "sapper_squad_mp", "brit_mine_mp", 0.0, -60.0);
    assert_eq!(
        w.field_defenses
            .iter()
            .find(|d| d.id == built.id)
            .unwrap()
            .kind,
        FieldDefenseKind::LandMine
    );
    assert!(
        !w.is_retail_mine(built.id),
        "the standard mine keeps the generic trigger"
    );
}

#[test]
fn retail_construction_prices_follow_bulletins_and_engineers_without_a_retail_squad() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    w.squads.get_mut(&eng).unwrap().retail_squad.clear();
    let menu = w.squad_retail_constructions(eng);
    assert_eq!(
        menu.len(),
        12,
        "a bare Soviet engineer gets the combat engineer menu"
    );
    let pmd = menu
        .iter()
        .find(|v| v.spec.ebp == "anti_personnel_mines")
        .unwrap();
    assert_eq!((pmd.cost_mun, pmd.build_secs), (7.0, 10.0));
    assert!(pmd.affordable);
    w.players[0].resources.munitions = 5.0;
    let menu = w.squad_retail_constructions(eng);
    assert!(
        !menu
            .iter()
            .find(|v| v.spec.ebp == "anti_personnel_mines")
            .unwrap()
            .affordable
    );
}

#[test]
fn live_retail_constructions_match_the_embedded_table() {
    let Some(vfs) = live_vfs() else {
        eprintln!("CoH2 not installed; skipping");
        return;
    };
    let ucs = poz2_rgd::UcsTable::load_from_coh2_dir(&vfs.root_dir, "english").unwrap_or_default();
    let live = crate::construction::retail_constructions::load_retail_constructions_from_vfs(&vfs, &ucs);
    let offline = offline_retail_constructions();
    assert_eq!(live.len(), offline.len());
    for (l, o) in live.iter().zip(offline.iter()) {
        assert!(vfs.read(&l.rgd_path).is_ok(), "{} exists", l.rgd_path);
        assert_eq!(l.spec, o.spec, "{} matches the archive", l.spec.ebp);
        assert_eq!(l.hitpoints, o.hitpoints, "{} hit points", l.spec.ebp);
    }
}

// ---- BUG-249 (M67): heavy AT mines break treads -----------------------------------------

/// Lay `ability` from a fresh `sbps` squad of `player` at `at` through the kit, move the layer
/// off, and return the mine's defense id.
fn lay_heavy_mine_by_ability(
    w: &mut SimWorld,
    player: PlayerId,
    sbps: &str,
    ability: &str,
    at: (f32, f32),
) -> u32 {
    let layer = spawn_roster(w, player, sbps);
    put(w, layer, at.0 - 3.0, at.1);
    let spec = w
        .squad_kit(&w.squads[&layer])
        .and_then(|k| k.abilities.iter().find(|a| a.stem == ability))
        .cloned()
        .unwrap_or_else(|| panic!("{sbps} carries {ability}"));
    let placed = w.field_defenses.len();
    assert!(
        w.execute_kit_ability(layer, &spec, at, None, None),
        "{ability} went off"
    );
    assert_eq!(
        w.field_defenses.len(),
        placed + 1,
        "{ability} laid one mine"
    );
    let id = w.field_defenses.last().unwrap().id;
    put(w, layer, at.0 - 60.0, at.1);
    id
}

/// Drive `tank_sbps` (player 1) onto mine `id` at `at` once it has armed; return the tank,
/// the damage it took and whether the immobilized ticker showed.
fn drive_onto_mine(
    w: &mut SimWorld,
    id: u32,
    tank_sbps: &str,
    at: (f32, f32),
) -> (SquadId, f32, bool) {
    steps(w, crate::construction::retail_constructions::RETAIL_MINE_ARM_SECS + 0.5);
    assert!(defense_alive(w, id), "armed and waiting");
    let tank = victim(w, 1, tank_sbps, at.0, at.1 + 0.5);
    let hp = health(w, tank);
    let mut ticker = false;
    for _ in 0..SIM_TICK_HZ {
        w.step();
        ticker |= w
            .tickers
            .iter()
            .any(|t| t.text == MINE_TREADS_DESTROYED_TICKER);
        if !defense_alive(w, id) {
            break;
        }
    }
    assert!(!defense_alive(w, id), "{tank_sbps} set the mine off");
    (tank, hp - health(w, tank), ticker)
}

#[test]
fn heavy_at_mine_profiles_match_the_retail_archive() {
    // `axis_riegel_43_mine_mp`: 320, infantry x0.35, `vehicle_lose_treads_or_wheels`.
    assert_eq!(RIEGEL_43_MINE.vehicle_damage, 320.0);
    assert!((RIEGEL_43_MINE.infantry_damage - 320.0 * 0.35).abs() < 1e-3);
    assert_eq!(RIEGEL_43_MINE.trigger, MineTrigger::Vehicles);
    assert_eq!(
        RIEGEL_43_MINE.vehicle_critical,
        MineVehicleCritical::EngineDestroyed
    );
    // `m20_m6_mine_mp`: 400, `vehicle_lose_treads_or_wheels`.
    assert_eq!(M20_M6_MINE.vehicle_damage, 400.0);
    assert_eq!(M20_M6_MINE.trigger, MineTrigger::Vehicles);
    assert_eq!(
        M20_M6_MINE.vehicle_critical,
        MineVehicleCritical::EngineDestroyed
    );
    assert_eq!(
        ability_mine_ebp("lay_heavy_at_mine"),
        Some("halftrack_riegel_43_mine_mp")
    );
    assert_eq!(
        ability_mine_ebp("m8_lay_heavy_mine"),
        Some("m20_m6_at_mine_mp")
    );
    assert_eq!(
        ability_mine_ebp("m8_lay_heavy_mine_vet_3"),
        Some("m20_m6_at_mine_mp")
    );
    for ebp in ["riegel_43_mine_mp", "halftrack_riegel_43_mine_mp"] {
        assert_eq!(
            construction_runtime(ebp),
            ConstructionRuntime::Mine(RIEGEL_43_MINE),
            "{ebp}"
        );
    }
    for ebp in ["m20_m6_at_mine_mp", "m20_m6_at_mine_vet_3_mp"] {
        assert_eq!(
            construction_runtime(ebp),
            ConstructionRuntime::Mine(M20_M6_MINE),
            "{ebp}"
        );
    }
    // The standard AT mines keep the engine critical (`vehicle_damage_engine`).
    assert_eq!(
        construction_runtime("teller_mine_mp"),
        ConstructionRuntime::Field(FieldDefenseKind::TellerMine)
    );
    match construction_runtime("schu_mine_42_mp") {
        ConstructionRuntime::Mine(p) => {
            assert_eq!(p.vehicle_critical, MineVehicleCritical::EngineDamage)
        }
        other => panic!("schu mine runs as {other:?}"),
    }
}

#[test]
fn riegel_43_mine_immobilizes_a_tank() {
    let mut w = offline(Faction::Wehrmacht, Faction::Soviet);
    let at = (0.0, -60.0);
    let id = lay_heavy_mine_by_ability(
        &mut w,
        0,
        "sdkfz_251_halftrack_squad_mp",
        "lay_heavy_at_mine",
        at,
    );
    assert_eq!(
        w.retail_construction(id).map(|p| p.runtime),
        Some(ConstructionRuntime::Mine(RIEGEL_43_MINE)),
        "the 251 lays a retail Riegel 43, not a generic Teller"
    );
    let (tank, lost, ticker) = drive_onto_mine(&mut w, id, "t_34_76_squad_mp", at);
    assert!((lost - 320.0).abs() < 1.0, "Riegel 43 dealt {lost}");
    let sq = &w.squads[&tank];
    assert!(sq.models > 0, "a T-34 survives 320");
    assert!(
        sq.engine_destroyed,
        "vehicle_lose_treads_or_wheels immobilizes the tank"
    );
    assert!(ticker, "the ticker reads {MINE_TREADS_DESTROYED_TICKER}");
    assert!(MINE_TREADS_DESTROYED_TICKER.contains("TREADS DESTROYED!"));
    assert!(MINE_TREADS_DESTROYED_TICKER.contains("IMMOBILIZED!"));
    assert!(
        w.tickers
            .iter()
            .any(|t| t.text == "RIEGEL 43 ANTI-TANK MINE DETONATED!")
    );
}

#[test]
fn m20_m6_mine_immobilizes_a_tank() {
    let mut w = offline(Faction::UsForces, Faction::Wehrmacht);
    let at = (0.0, -60.0);
    let id = lay_heavy_mine_by_ability(
        &mut w,
        0,
        "m20_utility_car_squad_mp",
        "m8_lay_heavy_mine",
        at,
    );
    assert_eq!(
        w.retail_construction(id).map(|p| p.runtime),
        Some(ConstructionRuntime::Mine(M20_M6_MINE))
    );
    let (tank, lost, ticker) = drive_onto_mine(&mut w, id, "panzer_iv_squad_mp", at);
    assert!((lost - 400.0).abs() < 1.0, "M6 dealt {lost}");
    let sq = &w.squads[&tank];
    assert!(sq.models > 0, "a Panzer IV survives 400");
    assert!(
        sq.engine_destroyed,
        "vehicle_lose_treads_or_wheels immobilizes the tank"
    );
    assert!(ticker, "the ticker reads {MINE_TREADS_DESTROYED_TICKER}");
    // Immobilized: an order does not move it.
    let (x0, z0) = (sq.x, sq.z);
    w.apply_commands(
        1,
        &[SimCommand::Move {
            squad_id: tank,
            x: x0 + 30.0,
            z: z0,
            facing: None,
        }],
    );
    steps(&mut w, 3.0);
    let sq = &w.squads[&tank];
    assert!(dist_sq(sq.x, sq.z, x0, z0) < 0.25, "the tank stays put");
}

#[test]
fn standard_teller_mine_still_only_damages_the_engine() {
    let mut w = offline(Faction::Wehrmacht, Faction::Soviet);
    let (mx, mz) = (0.0, -60.0);
    let mine = build_retail(&mut w, 0, "pioneer_squad_mp", "teller_mine_mp", mx, mz);
    let (tank, lost, ticker) = drive_onto_mine(&mut w, mine.id, "t_34_76_squad_mp", (mx, mz));
    assert!(lost > 0.0);
    let sq = &w.squads[&tank];
    assert!(sq.models > 0);
    assert!(sq.engine_damaged, "vehicle_damage_engine");
    assert!(
        !sq.engine_destroyed,
        "a standard AT mine does not immobilize"
    );
    assert!(!ticker, "no treads ticker from a standard AT mine");
}
