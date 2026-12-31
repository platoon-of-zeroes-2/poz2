//! Milestone 85 tests: the AI rules of BUG-527 to BUG-558, one by one. What they are worth
//! together is measured over whole matches (`poz2 gameplay-bench`, `docs/bug-log.md`).
use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use crate::{
    dist_sq, wrap_angle, BuildingKind, BuildingTech, BunkerUpgrade, CoverLevel, Faction,
    FactionTech, FieldDefenseKind, ObservedEnemy, ObservedPoint, ObservedSquad, OrderKind,
    PlayerObservation, PointId, PointKind, SimCommand, SimWorld, SquadId, SquadRole, SquadUpgrade,
};
use crate::ai::{TacticalAiController, TechStep};
use crate::ai_base_barrage::FLARES;
use crate::ai_gun_posts::bearing;
use crate::ai_healing::{park_ambulances, AID_FROM_TICKS, AMBULANCE, Aid, FORWARD_ASSEMBLY};
use crate::ai_infantry_contact::{
    burn_them_out, contact_distance, contact_order, crawl_on, engineers_step_back, keep_dodging,
    keep_off_fires, let_them_throw, no_chase, WALK_ON_TICKS,
};
use crate::ai_objectives::{AiM85, Clock, LightPlan, SEC, Wishes};
use crate::ai_observed_match::{
    AID_HOME_M, ArmsOffer, BaseGuns, BurningGround, GrenadeThrow, GunPose, HullPose, M85Observation,
};
use crate::ai_route_memory::{keep_the_way_round, settle, Heading, WayRound};
use crate::ai_spending::{only_smoke, own_path, Purse, Refill};
use crate::ai_team_lanes::LanePlan;
use crate::ai_vehicle_tactics::{way_home, Light, Mend, VEHICLE_STAND_M};
use crate::ai_tactics::PushPhase;
use crate::ai_observed_team::AllySquad;
use crate::ai_observed_captures::Capturing;
use crate::{ArmyStatsDb, MatchSetup, ObservedHazard, PlayerController, gameplay_tests};
use poz2_map::CoverGrid;

const FACTIONS: [Faction; 5] = [
    Faction::Soviet,
    Faction::Wehrmacht,
    Faction::Okw,
    Faction::UsForces,
    Faction::British,
];

// ---- helpers ------------------------------------------------------------------------

fn world(faction: Faction) -> SimWorld {
    SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 85,
            players: vec![(0, faction), (1, Faction::Wehrmacht)],
        },
    )
}

/// What player 0 of `faction` sees at minute eight with nobody and nothing about. The HQ
/// stands at (-110, 0), far from the middle, where the scenes play.
fn bare(faction: Faction) -> PlayerObservation {
    let mut obs = world(faction).observe(0);
    obs.own_squads.clear();
    obs.enemies.clear();
    obs.points.clear();
    obs.incoming_hazards.clear();
    obs.m85 = M85Observation::default();
    obs.tick = 480 * SEC;
    obs.hq = (-110.0, 0.0);
    obs.map_half_extent = (160.0, 160.0);
    obs
}

/// A healthy squad standing idle in the open.
fn squad(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedSquad {
    let men = if role.is_vehicle() || role == SquadRole::Sniper {
        1
    } else {
        4
    };
    ObservedSquad {
        id,
        role,
        x,
        z,
        hp_ratio: 1.0,
        models: men,
        max_models: men,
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

fn riflemen(id: u32, x: f32, z: f32) -> ObservedSquad {
    squad(id, SquadRole::LineInfantry, x, z)
}

/// An enemy squad of four in plain sight.
fn foe(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedEnemy {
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

fn point(id: PointId, kind: PointKind, x: f32, z: f32, owner: Option<u8>) -> ObservedPoint {
    ObservedPoint {
        id,
        kind,
        x,
        z,
        owner_team: owner,
        capture_progress: if owner.is_some() { 1.0 } else { 0.0 },
        sector_id: 0,
    }
}

fn level(n: u8) -> TacticalAiController {
    TacticalAiController::new_with_level(0, n).with_strategy_seed(85)
}

/// `ai` with patches of cover, `(x, z, 1 light or 2 heavy)`, on otherwise open ground.
fn with_cover(ai: TacticalAiController, spots: &[(f32, f32, u8)]) -> TacticalAiController {
    const CELLS: usize = 320;
    let mut grid = CoverGrid {
        width: CELLS,
        height: CELLS,
        cells: vec![0; CELLS * CELLS],
        objects: Vec::new(),
    };
    for &(x, z, kind) in spots {
        for dx in -1..=1 {
            for dz in -1..=1 {
                let at = grid.cell_index_at_world(x + dx as f32, z + dz as f32, 320.0, 320.0);
                grid.cells[at.expect("on the map")] = kind;
            }
        }
    }
    ai.with_map_cover(grid, 320.0, 320.0)
}

fn gap(a: (f32, f32), b: (f32, f32)) -> f32 {
    dist_sq(a.0, a.1, b.0, b.1).sqrt()
}

/// Where a move, attack-move or reverse order in `cmds` sends squad `id`.
fn sent_to(cmds: &[SimCommand], id: u32) -> Option<(f32, f32)> {
    cmds.iter().find_map(|c| match *c {
        SimCommand::Move { squad_id, x, z, .. }
        | SimCommand::AttackMove { squad_id, x, z }
        | SimCommand::ReverseMove { squad_id, x, z }
            if squad_id == id =>
        {
            Some((x, z))
        }
        _ => None,
    })
}

fn go(id: u32, x: f32, z: f32) -> SimCommand {
    SimCommand::Move {
        squad_id: id,
        x,
        z,
        facing: None,
    }
}

fn at_him(id: u32, target: u32) -> SimCommand {
    SimCommand::AttackSquad {
        squad_id: id,
        target_id: target,
    }
}

/// `obs` `secs` later.
fn later(obs: &PlayerObservation, secs: u64) -> PlayerObservation {
    let mut o = obs.clone();
    o.tick += secs * SEC;
    o
}

/// An [`AiM85`] that has watched the enemies of `obs` stand where they are for four seconds.
fn watched(obs: &PlayerObservation) -> AiM85 {
    let mut m85 = AiM85::default();
    for ago in (0..=4u64).rev() {
        let mut o = obs.clone();
        o.tick -= ago * SEC;
        m85.survey(&o);
    }
    m85
}

// ---- BUG-527, BUG-528, BUG-552: where squads go ---------------------------------------

/// Where [`AiM85::objective`] sends the squads of `obs`, one after the other as in a think.
fn errands(m85: &AiM85, obs: &PlayerObservation) -> Vec<Option<PointId>> {
    let mut claimed = Vec::new();
    obs.own_squads
        .iter()
        .map(|sq| {
            let wishes = Wishes {
                claimed: &claimed,
                ..Wishes::default()
            };
            let p = m85.objective(obs, sq, wishes, &LanePlan::default());
            claimed.extend(p.map(|p| p.id));
            p.map(|p| p.id)
        })
        .collect()
}

/// A victory point in the middle, fuel and munitions to either side and a plain point on
/// the way, nobody's yet.
fn ground() -> Vec<ObservedPoint> {
    vec![
        point(1, PointKind::Victory, -10.0, 0.0, None),
        point(2, PointKind::Fuel, -50.0, 40.0, None),
        point(3, PointKind::Munition, -50.0, -40.0, None),
        point(4, PointKind::Strategic, -60.0, 10.0, None),
    ]
}

#[test]
fn bug527_squads_share_out_the_ground() {
    let mut obs = bare(Faction::Soviet);
    obs.points = ground();
    obs.own_squads = (0..6)
        .map(|i| riflemen(10 + i, -100.0, 3.0 * i as f32 - 8.0))
        .collect();
    let mut m85 = AiM85::default();
    m85.survey(&obs);
    let sent = errands(&m85, &obs);
    let to = |id: PointId| sent.iter().filter(|p| **p == Some(id)).count();
    assert!((1..=3).contains(&to(1)), "the victory point: {sent:?}");
    for id in [2, 3, 4] {
        assert_eq!(to(id), 1, "one squad for point {id}: {sent:?}");
    }
}

/// A squad that comes out of the base later knows where the ones before it went.
#[test]
fn bug527_the_ai_remembers_the_errands_of_its_squads() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![
        point(2, PointKind::Fuel, -50.0, 40.0, None),
        point(3, PointKind::Munition, -50.0, -40.0, None),
    ];
    obs.own_squads = vec![riflemen(10, -100.0, 0.0)];
    let mut m85 = AiM85::default();
    m85.survey(&obs);
    assert_eq!(errands(&m85, &obs), [Some(2)], "the fuel first");
    m85.note(
        &obs,
        &[SimCommand::Capture {
            squad_id: 10,
            point_id: 2,
        }],
    );

    // Three seconds on: the first is on its way, a second comes out of the HQ.
    let mut next = later(&obs, 3);
    next.own_squads[0].idle = false;
    next.own_squads[0].x += 9.0;
    next.own_squads.push(riflemen(11, -100.0, 2.0));
    let second = |m85: &mut AiM85, o: &PlayerObservation| {
        m85.survey(o);
        let lanes = LanePlan::default();
        m85.objective(o, &o.own_squads[1], Wishes::default(), &lanes)
            .map(|p| p.id)
    };
    assert_eq!(
        second(&mut m85.clone(), &next),
        Some(3),
        "not after the first"
    );
    // The first runs home: the fuel is free again.
    next.own_squads[0].retreating = true;
    assert_eq!(second(&mut m85, &next), Some(2));
}

#[test]
fn bug527_ground_held_by_more_than_a_squad_can_beat_is_left_alone() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![
        point(2, PointKind::Fuel, -50.0, 0.0, Some(1)),
        point(3, PointKind::Fuel, -20.0, 60.0, Some(1)),
    ];
    obs.own_squads = vec![riflemen(10, -100.0, 0.0)];
    let first = |obs: &PlayerObservation| {
        let mut m85 = AiM85::default();
        m85.survey(obs);
        errands(&m85, obs)[0]
    };
    assert_eq!(first(&obs), Some(2), "the nearer one while nobody is there");
    for i in 0..3 {
        obs.enemies
            .push(foe(900 + i, SquadRole::LineInfantry, -45.0, 4.0 * i as f32));
    }
    assert_eq!(first(&obs), Some(3), "three squads hold the nearer one");
    // Seen a quarter of a minute ago: they may be anywhere by now.
    for e in &mut obs.enemies {
        e.ticks_since_seen = 15 * SEC;
    }
    assert_eq!(first(&obs), Some(2));
}

#[test]
fn bug527_a_lead_in_victory_points_sends_the_next_squad_for_fuel() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, -100.0, 0.0)];
    let scene = |ours: Option<u8>| {
        vec![
            point(1, PointKind::Victory, 0.0, -60.0, ours),
            point(2, PointKind::Victory, 0.0, 60.0, ours),
            point(3, PointKind::Victory, 10.0, 0.0, None),
            point(4, PointKind::Fuel, -50.0, 40.0, None),
        ]
    };
    let mut first = |points: Vec<ObservedPoint>| {
        obs.points = points;
        let mut m85 = AiM85::default();
        m85.survey(&obs);
        errands(&m85, &obs)[0]
    };
    assert_ne!(first(scene(None)), Some(4), "nobody leads: a victory point");
    assert_eq!(first(scene(Some(0))), Some(4), "two of three are ours");
    let behind = first(scene(Some(1)));
    assert!(
        behind.is_some_and(|p| p != 4),
        "he holds two of three: {behind:?}"
    );
}

/// #140: with two of three victory points and the match nearly won, the third one comes before
/// more fuel.
#[test]
fn a_won_match_sends_a_squad_for_the_third_point() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, -100.0, 0.0)];
    obs.points = vec![
        point(1, PointKind::Victory, 0.0, -60.0, Some(0)),
        point(2, PointKind::Victory, 0.0, 60.0, Some(0)),
        point(3, PointKind::Victory, 10.0, 0.0, None),
        point(4, PointKind::Strategic, -50.0, 40.0, None),
    ];
    let first = |clock: Clock| {
        let mut m85 = AiM85::default();
        m85.clock = clock;
        m85.survey(&obs);
        errands(&m85, &obs)[0]
    };
    assert_eq!(first(Clock::default()), Some(4), "as it was");
    let close = Clock {
        close: true,
        ..Clock::default()
    };
    assert_eq!(first(close), Some(3));
}

/// #140: with everything taken, an idle squad guards a victory point, not the flag at home that
/// happens to be nearest.
#[test]
fn an_idle_squad_guards_a_victory_point_not_the_nearest_flag() {
    use crate::ai_capture_discipline::something_to_do;
    use crate::ai_ladder::Rule;
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![
        point(1, PointKind::Strategic, -80.0, 0.0, Some(0)),
        point(2, PointKind::Victory, 0.0, 0.0, Some(0)),
        point(3, PointKind::Victory, 0.0, 70.0, Some(0)),
    ];
    obs.own_squads = vec![riflemen(10, -90.0, 0.0)];
    let post = |rule: bool| {
        let cover = [(-76.0, 4.0, 2), (4.0, 4.0, 2), (4.0, 74.0, 2)];
        let mut ai = with_cover(level(10), &cover);
        ai.m86.rules = if rule {
            ai.m86.rules.with(Rule::CloseOut)
        } else {
            ai.m86.rules.without(Rule::CloseOut)
        };
        something_to_do(&ai, &obs, &obs.own_squads[0], &[]).map(|(_, at)| at)
    };
    let near = |at: Option<(f32, f32)>, p: (f32, f32)| at.is_some_and(|at| gap(at, p) <= 18.0);
    assert!(near(post(false), (-80.0, 0.0)), "{:?}", post(false));
    assert!(near(post(true), (0.0, 0.0)), "the nearest victory point: {:?}", post(true));
}

/// The flag's only cover lies on the far side of it, outside the circle. The squad stood in
/// it, nobody took the point, and the same walk was ordered every think.
#[test]
fn bug528_a_squad_beside_a_flag_that_takes_nothing_goes_onto_it() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![point(1, PointKind::Fuel, 0.0, 0.0, None)];
    let mut sq = riflemen(10, 11.5, 0.0);
    sq.cover = CoverLevel::Heavy;
    obs.own_squads = vec![sq];
    let captures = |obs: &PlayerObservation| {
        let mut ai = with_cover(level(10), &[(8.0, 0.0, 2)]);
        let cmds = ai.decide(obs);
        cmds.contains(&SimCommand::Capture {
            squad_id: 10,
            point_id: 1,
        })
    };
    assert!(captures(&obs));
    // One that is taking it already is left alone.
    obs.m80.capturing = vec![Capturing {
        squad: 10,
        point: 1,
    }];
    assert!(!captures(&obs));
}

/// BUG-552: a squad on its way turns off when a friend took the point or the enemy is there
/// in strength, not for a little more, and not in its first steps.
#[test]
fn bug552_a_squad_on_its_way_has_second_thoughts_for_much_better_ground_only() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![
        point(1, PointKind::Fuel, 20.0, 40.0, None),
        point(2, PointKind::Fuel, 20.0, -45.0, None),
    ];
    obs.own_squads = vec![riflemen(10, -40.0, 0.0)];
    let mut m85 = AiM85::default();
    m85.survey(&obs);
    let order = SimCommand::Capture {
        squad_id: 10,
        point_id: 1,
    };
    m85.note(&obs, &[order]);
    let thinks = |m85: &AiM85, secs: u64, change: &dyn Fn(&mut PlayerObservation)| {
        let mut m85 = m85.clone();
        let mut o = later(&obs, secs);
        o.own_squads[0].idle = false;
        change(&mut o);
        m85.survey(&o);
        m85.second_thoughts(&o, &o.own_squads[0], &[], &LanePlan::default(), 3.0)
    };
    let three = |o: &mut PlayerObservation| {
        for i in 0..3 {
            o.enemies
                .push(foe(900 + i, SquadRole::LineInfantry, 25.0, 40.0));
        }
    };
    assert!(!thinks(&m85, 5, &|_| {}), "nothing changed");
    assert!(thinks(&m85, 5, &three), "three squads wait there");
    assert!(!thinks(&m85, 1, &three), "a second after it set out");
    assert!(
        thinks(&m85, 5, &|o| {
            o.points[0].owner_team = Some(0);
            o.points[0].capture_progress = 1.0;
        }),
        "a friend took it"
    );
}

// ---- BUG-533 and BUG-548: weapons ------------------------------------------------------

/// The weapon `m85` buys, everybody being free.
fn arm(m85: &mut AiM85, obs: &PlayerObservation, armor: usize) -> Option<SimCommand> {
    m85.arm(obs, armor, &|_| false).map(|o| o.0)
}

fn offer(squad: SquadId, upgrade: SquadUpgrade, munitions: f32) -> ArmsOffer {
    ArmsOffer {
        squad,
        upgrade,
        munitions,
        away: 0.0,
        second: false,
    }
}

#[test]
fn bug533_munitions_are_kept_for_the_next_weapon_and_a_refused_one_is_asked_for_again() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![riflemen(10, -60.0, 0.0)];
    obs.m85.arms = vec![offer(10, SquadUpgrade::Mg42Lmg, 60.0)];
    let mut m85 = AiM85::default();
    obs.resources.munitions = 45.0;
    assert_eq!(arm(&mut m85, &obs, 0), None);
    assert_eq!(m85.saving(), 60.0, "nothing else is bought with them");
    obs.resources.munitions = 80.0;
    let order = SimCommand::UpgradeSquad {
        squad_id: 10,
        upgrade: SquadUpgrade::Mg42Lmg,
    };
    assert_eq!(arm(&mut m85, &obs, 0), Some(order.clone()));
    assert_eq!(m85.saving(), 0.0);
    // The sim refused it (the squad had just been hit): the offer still stands. The old rule
    // had written the squad down as armed.
    assert_eq!(arm(&mut m85, &later(&obs, 5), 0), None);
    assert_eq!(arm(&mut m85, &later(&obs, 21), 0), Some(order));
}

/// British squads walk to the racks by themselves, US squads are armed when they are home.
#[test]
fn bug533_racks_arm_the_squads_near_the_base() {
    let armed = |faction, upgrade, away: f32| {
        let mut obs = bare(faction);
        obs.resources.munitions = 200.0;
        obs.own_squads = vec![riflemen(10, -110.0 + away, 0.0)];
        obs.m85.arms = vec![ArmsOffer {
            away,
            ..offer(10, upgrade, 60.0)
        }];
        let mut m85 = AiM85::default();
        let order = arm(&mut m85, &obs, 0).is_some();
        assert_eq!(m85.saving(), if order { 0.0 } else { 60.0 });
        order
    };
    assert!(armed(Faction::British, SquadUpgrade::Bren, 30.0));
    assert!(!armed(Faction::British, SquadUpgrade::Bren, 70.0));
    assert!(!armed(Faction::UsForces, SquadUpgrade::Bar, 30.0));
    assert!(armed(Faction::UsForces, SquadUpgrade::Bar, 0.0));
}

#[test]
fn bug533_anti_tank_weapons_wait_for_armour() {
    let mut obs = bare(Faction::UsForces);
    obs.resources.munitions = 200.0;
    obs.own_squads = vec![riflemen(10, -108.0, 0.0), riflemen(11, -108.0, 5.0)];
    obs.m85.arms = vec![
        offer(10, SquadUpgrade::Bazooka, 50.0),
        offer(10, SquadUpgrade::Bar, 60.0),
    ];
    let weapon =
        |obs: &PlayerObservation, armor: usize| match arm(&mut AiM85::default(), obs, armor) {
            Some(SimCommand::UpgradeSquad { upgrade, .. }) => Some(upgrade),
            _ => None,
        };
    assert_eq!(weapon(&obs, 0), Some(SquadUpgrade::Bar));
    assert_eq!(weapon(&obs, 1), Some(SquadUpgrade::Bazooka));
    // Somebody carries one already, and one tank was seen.
    obs.m66.anti_tank = vec![11];
    assert_eq!(weapon(&obs, 1), Some(SquadUpgrade::Bar));
}

#[test]
fn bug548_every_squad_gets_its_first_weapon_before_one_gets_its_second() {
    let mut obs = bare(Faction::UsForces);
    obs.resources.munitions = 200.0;
    obs.own_squads = vec![riflemen(10, -108.0, 0.0), riflemen(11, -108.0, 5.0)];
    obs.m85.arms = vec![
        ArmsOffer {
            second: true,
            ..offer(10, SquadUpgrade::Bar, 60.0)
        },
        offer(11, SquadUpgrade::Bar, 60.0),
    ];
    let mut m85 = AiM85::default();
    let order = |id| SimCommand::UpgradeSquad {
        squad_id: id,
        upgrade: SquadUpgrade::Bar,
    };
    assert_eq!(arm(&mut m85, &obs, 0), Some(order(11)));
    assert_eq!(
        arm(&mut m85, &obs, 0),
        Some(order(10)),
        "and then the second one"
    );
}

/// Medics, racks and Soviet grenades come after the first post, with three line squads out.
#[test]
fn bug533_side_research_comes_early() {
    use BuildingTech as T;
    let first = [
        (Faction::Soviet, Some(T::SovietFieldInfirmary)),
        (Faction::Wehrmacht, None),
        (Faction::Okw, Some(T::OkwBattlegroupMedics)),
        (Faction::UsForces, Some(T::UsfWeaponRacks)),
        (Faction::British, Some(T::BritishWeaponRacks)),
    ];
    for (faction, tech) in first {
        let mut obs = bare(faction);
        obs.own_squads = (0..3).map(|i| riflemen(10 + i, -60.0, 0.0)).collect();
        obs.building_techs_available = tech.into_iter().collect();
        obs.built_structures = vec![BuildingKind::Barracks];
        obs.resources.manpower = 400.0;
        obs.resources.fuel = 60.0;
        let m85 = AiM85::default();
        let want = tech.map(|tech| SimCommand::ResearchBuildingTech { tech });
        assert_eq!(m85.side_tech(&obs, faction), want, "{faction:?}");
        if tech.is_none() {
            continue;
        }
        let mut two = obs.clone();
        two.own_squads.pop();
        assert_eq!(
            m85.side_tech(&two, faction),
            None,
            "{faction:?}: two squads"
        );
        let mut poor = obs.clone();
        poor.resources.manpower = 60.0;
        assert_eq!(m85.side_tech(&poor, faction), None, "{faction:?}: no money");
        let mut busy = obs.clone();
        busy.building_techs_researching = vec![T::UsfGrenades];
        assert_eq!(m85.side_tech(&busy, faction), None, "{faction:?}: busy");
    }
}

// ---- BUG-534 and BUG-535: guns, and going home in time -----------------------------------

fn pose(squad: SquadId, facing: f32) -> GunPose {
    GunPose {
        squad,
        facing,
        half_arc: 0.6,
        setup: 1.0,
        retreats: true,
    }
}

#[test]
fn bug534_a_gun_in_contact_stays_and_turns_to_the_enemy() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(10, SquadRole::MachineGun, 0.0, 0.0)];
    obs.m85.guns = vec![pose(10, 0.0)];
    let gun = obs.own_squads[0].clone();
    let mut m85 = AiM85::default();
    assert_eq!(m85.gun_in_contact(&obs, &gun), None, "nobody about");
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 0.0, 30.0)];
    assert_eq!(m85.gun_in_contact(&obs, &gun), Some(None), "it covers him");
    // Two come from the side.
    obs.enemies = vec![
        foe(900, SquadRole::LineInfantry, 30.0, 0.0),
        foe(901, SquadRole::LineInfantry, 34.0, 4.0),
    ];
    let Some(Some(SimCommand::Move {
        squad_id: 10,
        x,
        z,
        facing: Some(yaw),
    })) = m85.gun_in_contact(&obs, &gun)
    else {
        panic!("it turns where it stands");
    };
    assert_eq!((x, z), (0.0, 0.0));
    assert!(
        wrap_angle(yaw - std::f32::consts::FRAC_PI_2).abs() < 0.2,
        "{yaw}"
    );
    // It is not turned again before it is set up, and stays all the while.
    assert_eq!(m85.gun_in_contact(&later(&obs, 2), &gun), Some(None));
    assert!(matches!(
        m85.gun_in_contact(&later(&obs, 11), &gun),
        Some(Some(_))
    ));
    // Vehicles are the anti-tank gun's business, and riflemen are not.
    obs.enemies = vec![foe(900, SquadRole::LightTank, 0.0, 30.0)];
    assert_eq!(m85.gun_in_contact(&obs, &gun), None);
    let mut at = gun.clone();
    at.role = SquadRole::AtGun;
    assert_eq!(m85.gun_in_contact(&obs, &at), Some(None));
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 0.0, 30.0)];
    assert_eq!(m85.gun_in_contact(&obs, &at), None);
}

/// A gun on its post is not sent to the same post again, nor to one beside it for a while.
#[test]
fn bug534_a_gun_keeps_its_post() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(10, SquadRole::MachineGun, 0.0, 0.0)];
    obs.m85.guns = vec![pose(10, 0.0)];
    let gun = obs.own_squads[0].clone();
    let post = |x: f32, facing: f32| SimCommand::Move {
        squad_id: 10,
        x,
        z: 0.0,
        facing: Some(facing),
    };
    let mut m85 = AiM85::default();
    assert!(m85.on_post(&obs, &gun, &post(4.0, 0.2)), "it stands there");
    assert!(
        !m85.on_post(&obs, &gun, &post(4.0, 1.5)),
        "it looks the wrong way"
    );
    let mut m85 = AiM85::default();
    assert!(!m85.on_post(&obs, &gun, &post(12.0, 0.0)), "off it goes");
    assert!(
        m85.on_post(&later(&obs, 10), &gun, &post(-12.0, 0.0)),
        "not to the next one ten seconds later"
    );
    assert!(!m85.on_post(&later(&obs, 21), &gun, &post(-12.0, 0.0)));
    assert!(
        !m85.on_post(&later(&obs, 22), &gun, &post(60.0, 0.0)),
        "a post far away is another matter"
    );
}

/// Whichever rules want a gun to look another way where it stands, it is turned once and then
/// left to shoot. A move to somewhere else goes through.
#[test]
fn a_gun_is_not_turned_by_one_rule_after_the_other() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(10, SquadRole::MachineGun, 0.0, 0.0)];
    obs.m85.guns = vec![pose(10, 0.0)];
    let mut m85 = AiM85::default();
    let mut passes = |secs: u64, x: f32, yaw: f32| {
        let mut cmds = vec![SimCommand::Move { squad_id: 10, x, z: 0.0, facing: Some(yaw) }];
        m85.guns_finish_turning(&later(&obs, secs), &mut cmds);
        !cmds.is_empty()
    };
    assert!(passes(0, 0.0, 1.5));
    assert!(!passes(2, 0.0, -1.5));
    assert!(passes(3, 30.0, -1.5), "off to another post");
    assert!(!passes(9, 0.0, 0.0));
    assert!(passes(10, 0.0, 0.0));
}

/// An infantry gun shoots all round: its crew is not made to take it up for that.
#[test]
fn an_infantry_gun_is_not_turned_for_its_target() {
    let mut obs = bare(Faction::Okw);
    obs.own_squads = vec![squad(10, SquadRole::Mortar, 0.0, 0.0)];
    obs.m85.guns = vec![GunPose { half_arc: std::f32::consts::PI, ..pose(10, 0.0) }];
    let gun = obs.own_squads[0].clone();
    let cmd = SimCommand::Move { squad_id: 10, x: 0.0, z: 0.0, facing: Some(3.0) };
    assert!(AiM85::default().on_post(&obs, &gun, &cmd));
}

#[test]
fn bug535_a_beaten_squad_goes_home_while_it_still_can() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.m85.guns = vec![pose(10, 0.0)];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 0.0, 20.0)];
    let mut gun = squad(10, SquadRole::MachineGun, 0.0, 0.0);
    gun.in_combat = true;
    let breaks = |obs: &PlayerObservation, sq: &ObservedSquad| {
        let mut o = obs.clone();
        o.own_squads.insert(0, sq.clone());
        AiM85::default().breaks_off(&o, sq)
    };
    assert!(!breaks(&obs, &gun), "a whole crew stays");
    let mut half = gun.clone();
    half.models = 2;
    half.hp_ratio = 0.5;
    assert!(breaks(&obs, &half), "half the crew is gone");
    // With two squads beside it the fight is not lost.
    let mut helped = obs.clone();
    helped.own_squads = vec![riflemen(11, 6.0, 0.0), riflemen(12, -6.0, 0.0)];
    assert!(!breaks(&helped, &half));
    // Two squads on top of the gun, and it leaves whole.
    let mut rushed = obs.clone();
    rushed.enemies = vec![
        foe(900, SquadRole::LineInfantry, 0.0, 8.0),
        foe(901, SquadRole::LineInfantry, 5.0, 9.0),
    ];
    assert!(breaks(&rushed, &gun));
    // Riflemen hold out longer; near the base nobody runs; a towed gun cannot.
    let mut rifles = riflemen(13, 0.0, 0.0);
    rifles.in_combat = true;
    rifles.hp_ratio = 0.5;
    assert!(!breaks(&obs, &rifles));
    rifles.hp_ratio = 0.38;
    assert!(breaks(&obs, &rifles));
    let mut home = obs.clone();
    home.hq = (-20.0, 0.0);
    assert!(!breaks(&home, &rifles));
    let mut towed = obs.clone();
    towed.m85.guns[0].retreats = false;
    assert!(!breaks(&towed, &half));
}

// ---- BUG-536 and BUG-547: where cards and shells fall ---------------------------------------

#[test]
fn bug536_smoke_cards_are_told_from_damage_strikes() {
    let card = |name: &str| {
        crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no card {name}"))
    };
    for name in ["Off Map Smoke Barrage", "Cover to Cover"] {
        assert!(only_smoke(card(name)), "{name}");
    }
    let damage = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .filter(|c| c.kind == crate::doctrine::DoctrineKind::Strike && !only_smoke(c))
        .count();
    assert!(damage >= 20, "{damage} strikes do harm");
}

#[test]
fn bug536_strikes_fall_on_what_stands_still_and_never_on_friends() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.enemies = vec![
        foe(900, SquadRole::MachineGun, 40.0, 0.0),
        foe(901, SquadRole::LineInfantry, 43.0, 3.0),
        foe(902, SquadRole::LineInfantry, -20.0, 60.0),
    ];
    let m85 = watched(&obs);
    let (x, z, worth) = m85
        .still_target(&obs, 10.0)
        .expect("two squads stand there");
    assert!(
        gap((x, z), (41.0, 1.0)) < 6.0 && worth > 1.5,
        "{x} {z} {worth}"
    );
    // Seen for the first time: who knows where they are going.
    let mut fresh = AiM85::default();
    fresh.survey(&obs);
    assert_eq!(fresh.still_target(&obs, 10.0), None);
    // Ours, or a teammate's men, beside them: the lone squad then.
    let mut close = obs.clone();
    close.own_squads = vec![riflemen(10, 30.0, 0.0)];
    let at = m85.still_target(&close, 10.0).expect("the lone squad");
    assert_eq!((at.0, at.1), (-20.0, 60.0));
    let mut mate = obs.clone();
    mate.m71.allies = vec![AllySquad {
        squad_id: 70,
        owner: 2,
        role: SquadRole::LineInfantry,
        x: 30.0,
        z: 0.0,
        retreating: false,
    }];
    let at = m85.still_target(&mate, 10.0).expect("the lone squad");
    assert_eq!((at.0, at.1), (-20.0, 60.0));
}

/// PT-20: Fear Propaganda fell on tanks.
#[test]
fn propaganda_is_aimed_at_men_and_never_at_vehicles() {
    let mut obs = bare(Faction::Soviet);
    obs.enemies = vec![
        foe(900, SquadRole::TankDestroyer, 40.0, 0.0),
        foe(901, SquadRole::LightTank, 43.0, 3.0),
    ];
    let m85 = watched(&obs);
    assert!(m85.still_target(&obs, 12.0).is_some(), "bombs may fall on them");
    assert_eq!(m85.still_infantry(&obs, 12.0), None);
    obs.enemies.push(foe(902, SquadRole::LineInfantry, -20.0, 60.0));
    let m85 = watched(&obs);
    let at = m85.still_infantry(&obs, 12.0).expect("the riflemen");
    assert_eq!((at.0, at.1), (-20.0, 60.0));
}

#[test]
fn bug547_a_battery_shells_guns_that_stand_within_its_reach() {
    let mut obs = bare(Faction::Soviet);
    obs.enemies = vec![
        foe(900, SquadRole::LineInfantry, 20.0, 40.0),
        foe(901, SquadRole::MachineGun, 40.0, 0.0),
        foe(902, SquadRole::LightTank, 40.0, -40.0),
    ];
    let everywhere = |_: f32, _: f32| true;
    let m85 = watched(&obs);
    let hit = |m85: &AiM85, obs: &PlayerObservation| {
        m85.shell_target(obs, &everywhere, 7.0, None)
            .map(|t| (t.0, t.1))
    };
    assert_eq!(hit(&m85, &obs), Some((40.0, 0.0)), "the machine gun");
    // Too near for the mortar: the riflemen then.
    let beyond = |x: f32, z: f32| gap((x, z), (30.0, 0.0)) > 15.0;
    let t = m85
        .shell_target(&obs, &beyond, 7.0, None)
        .expect("a target");
    assert_eq!((t.0, t.1), (20.0, 40.0));
    // Men of ours 9 m from the gun.
    let mut close = obs.clone();
    close.own_squads = vec![riflemen(10, 31.0, 0.0)];
    assert_eq!(hit(&m85, &close), Some((20.0, 40.0)));
    // A tank alone is worth next to nothing, a squad on the move a quarter.
    let mut tank = obs.clone();
    tank.enemies.remove(0);
    tank.enemies.remove(0);
    let (.., worth) = m85.shell_target(&tank, &everywhere, 7.0, None).unwrap();
    assert!(worth < 0.2, "{worth}");
    let mut fresh = AiM85::default();
    fresh.survey(&obs);
    let (.., worth) = fresh.shell_target(&obs, &everywhere, 7.0, None).unwrap();
    assert!(worth < 0.5, "{worth}");
    // The gun that pins a friend comes first, wherever others stand in a bunch.
    let mut bunch = obs.clone();
    bunch.enemies = vec![
        foe(901, SquadRole::MachineGun, 40.0, 0.0),
        foe(903, SquadRole::MachineGun, 0.0, 60.0),
        foe(904, SquadRole::Pioneer, 2.0, 62.0),
    ];
    let m85 = watched(&bunch);
    assert_eq!(hit(&m85, &bunch), Some((0.0, 60.0)));
    let pins = m85.shell_target(&bunch, &everywhere, 7.0, Some((40.0, 0.0)));
    assert_eq!(pins.map(|t| (t.0, t.1)), Some((40.0, 0.0)));
}

#[test]
fn bug547_two_batteries_do_not_plough_the_same_spot() {
    let mut obs = bare(Faction::Soviet);
    obs.enemies = vec![
        foe(900, SquadRole::MachineGun, 40.0, 0.0),
        foe(901, SquadRole::MachineGun, 40.0, 50.0),
    ];
    let mut m85 = watched(&obs);
    let mut shell = |tick: u64| {
        let (x, z, _) = m85.shell_target(&obs, &|_, _| true, 7.0, None).unwrap();
        m85.note_shelled(tick, x, z);
        (x, z)
    };
    let first = shell(obs.tick);
    let second = shell(obs.tick);
    assert!(gap(first, second) > 40.0, "{first:?} and {second:?}");
}

/// The British 25-pounders: one Section takes the flares, then they fall on what settled.
#[test]
fn bug547_the_british_base_guns_answer_a_section_with_flares() {
    let mut obs = bare(Faction::British);
    obs.resources.munitions = 120.0;
    obs.own_squads = (0..3)
        .map(|i| riflemen(10 + i, -60.0, 8.0 * i as f32))
        .collect();
    obs.own_squads[0].hp_ratio = 0.7;
    obs.own_squads[2].hp_ratio = 0.8;
    obs.enemies = vec![foe(900, SquadRole::MachineGun, 10.0, 0.0)];
    let mut m85 = watched(&obs);
    assert_eq!(m85.base_barrage(&obs), None, "no post, no guns");
    obs.m85.base_guns = Some(BaseGuns {
        spotters: Vec::new(),
        candidates: vec![10, 11, 12],
        flares: 40.0,
        carried: false,
    });
    assert_eq!(
        m85.base_barrage(&obs),
        Some(SimCommand::PurchaseSquadKitUpgrade {
            squad_id: 11,
            upgrade_stem: FLARES.to_string(),
        }),
        "the healthiest squad carries them"
    );
    // BUG-611: the one that has them sits in a house, or is being given them. No second set.
    obs.m85.base_guns.as_mut().unwrap().carried = true;
    assert_eq!(m85.base_barrage(&obs), None, "one set is enough");
    obs.m85.base_guns = Some(BaseGuns {
        spotters: vec![(-60.0, 0.0, 80.0)],
        ..BaseGuns::default()
    });
    let Some(SimCommand::FireBaseArtillery { x, z, .. }) = m85.base_barrage(&obs) else {
        panic!("the guns fire on the machine gun");
    };
    assert_eq!((x, z), (10.0, 0.0));
    obs.enemies[0].role = SquadRole::Pioneer;
    let mut m85 = watched(&obs);
    assert_eq!(m85.base_barrage(&obs), None, "not on a few engineers");
}

// ---- BUG-537: what to build --------------------------------------------------------------

/// The one unit `ai` orders for `obs`.
fn trains(ai: &mut TacticalAiController, obs: &PlayerObservation) -> Option<SquadRole> {
    ai.decide(obs).iter().find_map(|c| match c {
        SimCommand::Produce { role } => Some(*role),
        _ => None,
    })
}

#[test]
fn bug537_riflemen_come_before_a_second_squad_of_engineers() {
    // The ladder itself, without the decision model's leaning to riflemen.
    let ladder = || {
        let mut ai = level(10);
        ai.m86.rules = ai.m86.rules.without(crate::ai_ladder::Rule::DecisionModel);
        ai
    };
    let mut obs = bare(Faction::Wehrmacht);
    obs.tick = 300 * SEC;
    // Enough for a squad beside the 100 set aside for the Battle Phase.
    obs.resources.manpower = 420.0;
    obs.resources.fuel = 0.0;
    obs.built_structures = vec![BuildingKind::Barracks];
    obs.own_squads = vec![
        squad(1, SquadRole::Pioneer, -60.0, 0.0),
        squad(2, SquadRole::MachineGun, -60.0, 20.0),
    ];
    obs.own_squads
        .extend((0..4).map(|i| riflemen(10 + i, -60.0, 30.0 + 6.0 * i as f32)));
    // BUG-624 (M86): the mortar came after the third.
    assert_eq!(trains(&mut ladder(), &obs), Some(SquadRole::Mortar));
    obs.own_squads
        .push(squad(3, SquadRole::Mortar, -60.0, 10.0));
    assert_eq!(
        trains(&mut ladder(), &obs),
        Some(SquadRole::LineInfantry),
        "four squads: a fifth"
    );
    obs.own_squads.push(riflemen(14, -60.0, 60.0));
    assert_eq!(
        trains(&mut ladder(), &obs),
        Some(SquadRole::Pioneer),
        "five squads: more engineers"
    );
}

#[test]
fn bug537_the_soviets_raise_no_barracks_nobody_trains_in() {
    for faction in FACTIONS {
        let path = own_path(faction);
        let barracks = path.contains(&TechStep::Build(BuildingKind::Barracks));
        assert_eq!(barracks, faction != Faction::Soviet, "{faction:?}");
        assert!(path.len() >= 2, "{faction:?}: {path:?}");
    }
}

#[test]
fn bug609_the_oberkommando_west_goes_for_its_vehicles_first() {
    use BuildingKind as B;
    let built = |ai: TacticalAiController| {
        let mut obs = bare(Faction::Okw);
        obs.own_squads = vec![squad(10, SquadRole::Pioneer, -100.0, 0.0)];
        obs.own_squads
            .extend((11..16).map(|k| riflemen(k, -90.0, 4.0 * k as f32 - 52.0)));
        (obs.resources.manpower, obs.resources.fuel) = (900.0, 300.0);
        obs.built_structures.clear();
        let mut ai = ai;
        ai.decide(&obs).iter().find_map(|c| match c {
            SimCommand::BuildStructure { kind, .. } => Some(*kind),
            _ => None,
        })
    };
    let m85 = |rank| {
        let mut ai = level(rank).with_strategy_seed(3);
        ai.m86.rules = crate::ai_ladder::RuleSet::default();
        ai
    };
    assert_eq!(built(m85(10)), Some(B::SupportDepot));
    assert_eq!(built(level(5)), Some(B::Barracks), "the old order");
    // BUG-625 (M86): the upper levels go back to it for the infantry guns.
    assert_eq!(built(level(10)), Some(B::Barracks));
    assert_eq!(built(level(20).with_strategy_seed(3)), Some(B::Barracks));
    // Without that rule the upper levels too, unless their strategy's own light vehicle comes
    // out of the Battlegroup headquarters.
    for seed in 0..24 {
        let mut ai = m85(20).with_strategy_seed(seed);
        let obs = bare(Faction::Okw);
        ai.decide(&obs);
        let own = ai.elite_light(&obs).map(|l| l.building);
        let first = ai.elite_path(&obs, Faction::Okw).expect("a strategy")[0];
        let want = match own {
            Some(B::Barracks) => B::Barracks,
            _ => B::SupportDepot,
        };
        assert_eq!(first, TechStep::Build(want), "seed {seed}, {own:?}");
    }
    let order = [B::SupportDepot, B::MotorPool, B::Barracks].map(TechStep::Build);
    assert_eq!(own_path(Faction::Okw), order);
}

// ---- BUG-538 and BUG-539: mended and refilled -----------------------------------------------

#[test]
fn bug538_medics_for_the_armies_whose_hq_research_has_none() {
    let at = (-97.0, 11.0, 1.57);
    let scene = |faction| {
        let mut obs = bare(faction);
        obs.resources.manpower = 400.0;
        obs.resources.munitions = 100.0;
        obs.resources.fuel = 50.0;
        obs.built_structures = vec![BuildingKind::Barracks];
        obs.own_squads = (0..3).map(|i| riflemen(10 + i, -40.0, 0.0)).collect();
        obs.own_squads
            .push(squad(1, SquadRole::Pioneer, -90.0, 0.0));
        obs.own_squads.push(squad(2, SquadRole::Pioneer, 10.0, 0.0));
        obs.m85.aid.site = Some(at);
        obs
    };
    let asks =
        |obs: &PlayerObservation| AiM85::default().healing(obs, obs.faction.expect("an army"));
    let bunker = SimCommand::BuildFieldDefense {
        squad_id: 1,
        kind: FieldDefenseKind::Bunker,
        x: at.0,
        z: at.1,
        yaw: at.2,
    };
    let ost = scene(Faction::Wehrmacht);
    assert_eq!(asks(&ost), Some(Aid::Order(bunker)), "the nearer engineers");
    let forward = SimCommand::BuildRetailConstruction {
        squad_id: 1,
        ebp: FORWARD_ASSEMBLY.to_string(),
        x: at.0,
        z: at.1,
        yaw: at.2,
    };
    assert_eq!(asks(&scene(Faction::British)), Some(Aid::Order(forward)));
    let ambulance = SimCommand::ProduceRetail {
        sbps: AMBULANCE.to_string(),
    };
    assert_eq!(asks(&scene(Faction::UsForces)), Some(Aid::Order(ambulance)));
    for faction in [Faction::Soviet, Faction::Okw] {
        assert_eq!(asks(&scene(faction)), None, "{faction:?} researches them");
    }

    // The manpower is saved up; nothing before minute four or without a line.
    let mut poor = ost.clone();
    poor.resources.manpower = 120.0;
    assert_eq!(asks(&poor), Some(Aid::Save));
    let mut early = ost.clone();
    early.tick = 200 * SEC;
    assert_eq!(asks(&early), None);
    let mut few = ost.clone();
    few.own_squads.remove(0);
    assert_eq!(asks(&few), None);
    // The bunker stands: the medics move in, and that is that.
    let mut up = ost.clone();
    up.m85.aid.station = Some(7);
    let medics = SimCommand::UpgradeBunker {
        defense_id: 7,
        upgrade: BunkerUpgrade::Medic,
    };
    assert_eq!(asks(&up), Some(Aid::Order(medics)));
    up.m85.aid.medics = true;
    assert_eq!(asks(&up), None);
    // While the bunker is dug nobody orders another.
    let mut m85 = AiM85::default();
    assert!(m85.healing(&ost, Faction::Wehrmacht).is_some());
    assert_eq!(m85.healing(&later(&ost, 5), Faction::Wehrmacht), None);
}

/// In a match: the station goes up beside the yard, the medics move in, and a wounded squad
/// that stands before the HQ is mended. The ambulance drives in and heals from where it stops.
#[test]
fn bug538_what_the_ai_orders_mends_the_squads_at_home() {
    for faction in [Faction::Wehrmacht, Faction::British, Faction::UsForces] {
        let mut w = world(faction);
        for p in &mut w.players {
            p.resources.manpower = 2000.0;
            p.resources.munitions = 500.0;
            p.resources.fuel = 200.0;
        }
        w.step();
        let site = w
            .observe(0)
            .m85
            .aid
            .site
            .expect("open ground beside the yard");
        let hq = (w.players[0].hq_x, w.players[0].hq_z);
        assert!(
            gap(hq, (site.0, site.1)) <= AID_HOME_M,
            "{faction:?}: {site:?}"
        );
        if faction == Faction::British {
            w.apply_commands(
                0,
                &[SimCommand::ResearchUpgrade {
                    upgrade: crate::TechUpgrade::BritishPlatoonPost,
                }],
            );
            w.spawn_squad(0, SquadRole::Pioneer).expect("engineers");
        }
        let mut m85 = AiM85::default();
        let mut ordered = 0;
        for _ in 0..240 * SEC {
            if w.tick.is_multiple_of(SEC) {
                let mut obs = w.observe(0);
                obs.tick += AID_FROM_TICKS;
                if faction != Faction::British {
                    obs.built_structures.push(BuildingKind::Barracks);
                }
                let line = 3 - obs
                    .own_squads
                    .iter()
                    .filter(|s| s.role == SquadRole::LineInfantry)
                    .count()
                    .min(3);
                for i in 0..line as u32 {
                    obs.own_squads.push(riflemen(9000 + i, hq.0, hq.1));
                }
                let mut cmds = Vec::new();
                if let Some(Aid::Order(cmd)) = m85.healing(&obs, faction) {
                    ordered += 1;
                    cmds.push(cmd);
                }
                park_ambulances(&obs, &mut cmds);
                w.apply_commands(0, &cmds);
            }
            w.step();
        }
        assert!(w.observe(0).m85.aid.medics, "{faction:?}: medics");
        assert!(ordered <= 2, "{faction:?}: {ordered} orders");
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("a squad");
        gameplay_tests::place(&mut w, id, (hq.0 + site.0) * 0.5, (hq.1 + site.1) * 0.5);
        let sq = w.squads.get_mut(&id).unwrap();
        for hp in &mut sq.model_hps {
            *hp *= 0.4;
        }
        let was = sq.hp_ratio();
        for _ in 0..30 * SEC {
            w.step();
        }
        let now = w.squads[&id].hp_ratio();
        assert!(
            now > was + 0.2,
            "{faction:?}: {was:.2}, half a minute on {now:.2}"
        );
    }
}

#[test]
fn bug538_the_ambulance_stays_at_home() {
    let mut obs = bare(Faction::UsForces);
    let mut car = squad(30, SquadRole::Halftrack, 20.0, 0.0);
    car.ambulance = true;
    obs.own_squads = vec![car, riflemen(10, 0.0, 0.0)];
    obs.m85.aid.site = Some((-97.0, 11.0, 1.57));
    let park = |obs: &PlayerObservation, cmds: &[SimCommand]| {
        let mut cmds = cmds.to_vec();
        park_ambulances(obs, &mut cmds);
        cmds
    };
    // Whatever another rule wanted of it, it drives home; the riflemen's order stands.
    let front = SimCommand::AttackMove {
        squad_id: 30,
        x: 60.0,
        z: 0.0,
    };
    let home = SimCommand::Move {
        squad_id: 30,
        x: -97.0,
        z: 11.0,
        facing: Some(1.57),
    };
    assert_eq!(
        park(&obs, &[front.clone(), go(10, 5.0, 5.0)]),
        [go(10, 5.0, 5.0), home.clone()]
    );
    // At home it stays, and wakes up when it stands with its heal area off.
    obs.own_squads[0].x = -97.0;
    obs.own_squads[0].z = 11.0;
    assert_eq!(park(&obs, &[front]), []);
    obs.m85.aid.asleep = Some(30);
    assert_eq!(
        park(&obs, &[]),
        [SimCommand::ToggleAmbulanceHeal { squad_id: 30 }]
    );
    // A whole think ends with it.
    obs.own_squads[0].x = 20.0;
    let cmds = level(10).decide(&obs);
    assert!(cmds.contains(&home), "{cmds:?}");
}

/// BUG-539: a US army of six squads, three men each, stood in its yard for a minute and more
/// with 240 manpower in the bank for the next officer.
#[test]
fn bug539_squads_at_home_are_refilled_while_the_bank_is_saved_up() {
    let mut obs = bare(Faction::UsForces);
    obs.resources.manpower = 240.0;
    obs.resources.fuel = 90.0;
    obs.own_squads = (0..6)
        .map(|i| {
            let mut sq = riflemen(10 + i, -100.0, 4.0 * i as f32 - 10.0);
            sq.models = 3;
            sq.hp_ratio = 0.7;
            sq
        })
        .collect();
    obs.m85.refills = (0..6)
        .map(|i| Refill {
            squad: 10 + i,
            price: 28.0,
        })
        .collect();
    let refilled = |obs: &PlayerObservation| {
        level(10)
            .decide(obs)
            .iter()
            .filter(|c| matches!(c, SimCommand::Reinforce { .. }))
            .count()
    };
    assert_eq!(refilled(&obs), 6);
    // Only as many as there is money for (BUG-553), and nobody whose man is on the way.
    obs.resources.manpower = 100.0;
    assert_eq!(refilled(&obs), 3);
    obs.resources.manpower = 240.0;
    obs.m85.refills.truncate(2);
    assert_eq!(refilled(&obs), 2);
}

// ---- BUG-540 to BUG-542: contact ------------------------------------------------------------

#[test]
fn bug540_a_squad_that_meets_an_enemy_gets_behind_the_nearest_cover() {
    let e = foe(900, SquadRole::LineInfantry, 28.0, 0.0);
    let sq = riflemen(10, 0.0, 0.0);
    let ai = with_cover(level(10), &[(0.0, 6.5, 2)]);
    let mut taken = Vec::new();
    let (cmd, moves) = contact_order(&ai, &sq, &e, 28.0, &mut taken);
    let SimCommand::Move {
        squad_id: 10,
        x,
        z,
        facing: Some(yaw),
    } = cmd
    else {
        panic!("into cover, not {cmd:?}");
    };
    assert!(moves && gap((x, z), (0.0, 6.5)) < 2.0, "{x} {z}");
    assert!(wrap_angle(yaw - bearing((x, z), (28.0, 0.0))).abs() < 0.05);
    // The next squad does not go to the same place.
    let (cmd, _) = contact_order(&ai, &riflemen(11, 0.0, 2.0), &e, 28.0, &mut taken);
    assert_ne!(sent_to(&[cmd], 11), Some((x, z)));

    let stop = SimCommand::Stop { squad_id: 10 };
    let alone = |ai: &TacticalAiController, sq: &ObservedSquad| {
        contact_order(ai, sq, &e, 28.0, &mut Vec::new())
    };
    // In cover it stays; two steps from the best place it finds its seats from there.
    let mut behind = sq.clone();
    behind.cover = CoverLevel::Light;
    assert_eq!(alone(&ai, &behind), (stop.clone(), false));
    let here = with_cover(level(10), &[(0.0, 0.0, 2)]);
    assert_eq!(alone(&here, &sq), (stop, false));
    // Nothing about: at him, halting to shoot.
    let on = SimCommand::AttackMove {
        squad_id: 10,
        x: 28.0,
        z: 0.0,
    };
    assert_eq!(alone(&with_cover(level(10), &[]), &sq), (on, false));
}

/// The same in a think: a squad on the march turns into cover, and is left to it.
#[test]
fn bug540_a_marching_squad_turns_into_cover_and_is_left_to_it() {
    let mut obs = bare(Faction::Soviet);
    let mut sq = riflemen(10, 0.0, 0.0);
    sq.idle = false;
    obs.own_squads = vec![sq];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 28.0, 0.0)];
    let mut ai = with_cover(level(10), &[(0.0, 6.5, 2)]);
    let cmds = ai.decide(&obs);
    let to = sent_to(&cmds, 10).expect("into cover");
    assert!(gap(to, (0.0, 6.5)) < 2.0, "{cmds:?}");
    for secs in 1..5 {
        let mut o = later(&obs, secs);
        o.own_squads[0].z = 1.2 * secs as f32;
        let cmds = ai.decide(&o);
        assert_eq!(sent_to(&cmds, 10), None, "{secs} s on: {cmds:?}");
    }
}

#[test]
fn bug540_the_upper_levels_see_a_fight_coming_earlier() {
    let reach: Vec<f32> = (1..=20).map(contact_distance).collect();
    assert!(reach.windows(2).all(|w| w[1] >= w[0]), "{reach:?}");
    assert_eq!((reach[4], reach[9], reach[19]), (30.0, 30.0, 34.0));
    assert!(reach[14] > 30.5 && reach[14] < 33.0);
}

#[test]
fn bug541_engineers_leave_riflemen_to_the_riflemen() {
    let base = {
        let mut obs = bare(Faction::Wehrmacht);
        obs.own_squads = vec![squad(10, SquadRole::Pioneer, 0.0, 0.0)];
        obs.enemies = vec![foe(900, SquadRole::LineInfantry, 20.0, 0.0)];
        obs
    };
    let step = |obs: &PlayerObservation| {
        let mut cmds = vec![at_him(10, 900)];
        let gone = engineers_step_back(&mut BTreeMap::new(), obs, &[], &mut cmds);
        (gone, cmds)
    };
    let (gone, cmds) = step(&base);
    assert_eq!(gone, [10]);
    let to = sent_to(&cmds, 10).expect("they walk away");
    assert!(gap(to, (20.0, 0.0)) > 38.0 && to.0 < 0.0, "{to:?}");
    assert_eq!(cmds.len(), 1, "the attack is off: {cmds:?}");
    // They go on walking, whatever the other rules want of them.
    let mut walking = BTreeMap::from([(10, base.tick)]);
    let mut o = later(&base, 2);
    o.own_squads[0].idle = false;
    let mut cmds = vec![at_him(10, 900)];
    assert_eq!(engineers_step_back(&mut walking, &o, &[], &mut cmds), [10]);
    assert_eq!(cmds, []);

    let stays = |change: &dyn Fn(&mut PlayerObservation)| {
        let mut o = base.clone();
        change(&mut o);
        let (gone, cmds) = step(&o);
        gone.is_empty() && cmds == [at_him(10, 900)]
    };
    assert!(
        stays(&|o| o.own_squads.push(riflemen(11, -5.0, 0.0))),
        "a friend beside them"
    );
    assert!(
        stays(&|o| o.own_squads.push(riflemen(11, 20.0, -34.0))),
        "a friend who shoots at the same enemy from the other side"
    );
    assert!(
        !stays(&|o| o.own_squads.push(riflemen(11, -40.0, 0.0))),
        "one far behind"
    );
    assert!(
        stays(&|o| o.enemies[0].role = SquadRole::Pioneer),
        "engineers like them"
    );
    assert!(stays(&|o| o.faction = Some(Faction::Okw)), "Sturmpioneers");
    assert!(stays(&|o| o.hq = (-20.0, 0.0)), "at home everybody fights");
    // Hurt, they go home at once.
    let mut hurt = base.clone();
    hurt.own_squads[0].hp_ratio = 0.5;
    assert_eq!(step(&hurt).1, [SimCommand::Retreat { squad_id: 10 }]);
}

/// The close-quarters rule of Milestone 60 sends a flamethrower at infantry up to 38 m away.
#[test]
fn bug541_no_assault_the_engineers_would_break_off_after_four_steps() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(10, SquadRole::Pioneer, 0.0, 0.0)];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 37.0, 0.0)];
    let goes = |obs: &PlayerObservation| {
        let mut cmds = vec![at_him(10, 900)];
        engineers_step_back(&mut BTreeMap::new(), obs, &[], &mut cmds);
        !cmds.is_empty()
    };
    assert!(!goes(&obs));
    obs.own_squads.push(riflemen(11, 6.0, 5.0));
    assert!(goes(&obs));
}

/// BUG-541 between two thinks: engineers with a friend in the same fight do not walk in,
/// find themselves alone in front, and come back.
#[test]
fn bug541_engineers_ahead_of_their_friend_do_not_turn_back() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 0.0, 0.0)];
    let mut walking = BTreeMap::new();
    for x in (8..=32).rev().step_by(4) {
        // The friend stays where he shoots from.
        obs.own_squads = vec![
            squad(10, SquadRole::Pioneer, -(x as f32), 0.0),
            riflemen(11, -33.0, 8.0),
        ];
        let mut cmds = vec![at_him(10, 900)];
        let gone = engineers_step_back(&mut walking, &obs, &[], &mut cmds);
        assert!(
            gone.is_empty() && cmds.len() == 1,
            "{x} m from him: {cmds:?}"
        );
        obs.tick += SEC;
    }
}

/// They walked 5 seconds, the riflemen were 41 m off by then, and an errand on the far side of
/// these turned the engineers back into their arms.
#[test]
fn bug541_engineers_walk_all_the_way_before_the_next_errand() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(10, SquadRole::Pioneer, 0.0, 0.0)];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 30.0, 0.0)];
    let mut walking = BTreeMap::new();
    let mut cmds = Vec::new();
    assert_eq!(
        engineers_step_back(&mut walking, &obs, &[], &mut cmds),
        [10]
    );
    assert!(
        sent_to(&cmds, 10).is_some_and(|to| to.0 < -20.0),
        "{cmds:?}"
    );
    let errand = |obs: &PlayerObservation, walking: &mut BTreeMap<u32, u64>| {
        let mut cmds = vec![go(10, 60.0, -30.0)];
        let gone = engineers_step_back(walking, obs, &[], &mut cmds);
        (gone, cmds)
    };
    // Six seconds on, crawling most of the way: he follows, or is out of sight round a corner.
    let mut o = later(&obs, 6);
    o.own_squads[0].x = -10.0;
    o.own_squads[0].idle = false;
    assert_eq!(errand(&o, &mut walking.clone()), (vec![10], vec![]));
    let mut unseen = o.clone();
    unseen.enemies.clear();
    assert_eq!(errand(&unseen, &mut walking.clone()), (vec![10], vec![]));
    // There, or held up somewhere for a long time: whatever comes next.
    let mut there = o.clone();
    there.own_squads[0].idle = true;
    let sent = (Vec::new(), vec![go(10, 60.0, -30.0)]);
    assert_eq!(errand(&there, &mut walking.clone()), sent);
    let mut long = o.clone();
    long.tick = obs.tick + WALK_ON_TICKS;
    assert_eq!(errand(&long, &mut walking), sent);
}

/// A towed gun `role` of ours at the origin, a hundred metres from home, and riflemen thirty
/// metres before it.
fn gun_before_riflemen(role: SquadRole) -> PlayerObservation {
    let mut obs = bare(Faction::Okw);
    let mut gun = squad(10, role, 0.0, 0.0);
    (gun.models, gun.max_models) = (4, 4);
    obs.own_squads = vec![gun];
    obs.m85.guns = vec![GunPose {
        retreats: false,
        ..pose(10, 0.0)
    }];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 30.0, 0.0)];
    obs
}

#[test]
fn bug608_a_gun_with_riflemen_before_it_and_no_friends_goes_back() {
    let post = go(10, 40.0, 0.0);
    let step = |obs: &PlayerObservation| {
        let mut cmds = vec![post.clone()];
        AiM85::default().guns_step_back(obs, &mut cmds, false);
        cmds
    };
    for role in [SquadRole::Mortar, SquadRole::AtGun] {
        let base = gun_before_riflemen(role);
        let cmds = step(&base);
        let to = sent_to(&cmds, 10).expect("it goes back");
        assert!(gap(to, (30.0, 0.0)) > 48.0 && to.0 < 0.0, "{role:?} {to:?}");
        assert_eq!(cmds.len(), 1, "and not to its post: {cmds:?}");
        assert!(
            matches!(cmds[0], SimCommand::Move { facing: Some(f), .. } if f.psin() > 0.9),
            "it looks at them from there: {cmds:?}"
        );
        let stays = |change: &dyn Fn(&mut PlayerObservation)| {
            let mut o = base.clone();
            change(&mut o);
            step(&o) == [post.clone()]
        };
        assert!(
            stays(&|o| o.own_squads.push(riflemen(11, 5.0, 8.0))),
            "{role:?}: a friend beside it"
        );
        assert!(
            stays(&|o| o.own_squads.push(riflemen(11, 40.0, 30.0))),
            "{role:?}: a friend who fights them"
        );
        assert!(
            !stays(&|o| o.own_squads.push(riflemen(11, -60.0, 0.0))),
            "{role:?}: one far behind"
        );
        assert!(stays(&|o| o.enemies[0].x = 45.0), "{role:?}: out of reach");
        assert!(
            stays(&|o| o.m85.fleeing.push(900)),
            "{role:?}: they run home"
        );
        assert!(stays(&|o| o.hq = (-20.0, 0.0)), "{role:?}: at home");
        // A tank to shoot at keeps an anti-tank gun there, until they are upon it.
        let tank = |o: &mut PlayerObservation| {
            o.enemies.push(foe(901, SquadRole::LightTank, 40.0, 10.0));
        };
        assert_eq!(stays(&tank), role == SquadRole::AtGun, "{role:?}: a tank");
        assert!(
            !stays(&|o| {
                tank(o);
                o.enemies[0].x = 12.0;
            }),
            "{role:?}: a tank, and riflemen upon it"
        );
    }
    // A machine gun is there for them.
    let mg = gun_before_riflemen(SquadRole::MachineGun);
    assert_eq!(step(&mg), std::slice::from_ref(&post));
}

/// It goes all the way, and is not sent back at them the moment they are out of sight.
#[test]
fn bug608_a_gun_that_went_back_stays_there_for_a_while() {
    let obs = gun_before_riflemen(SquadRole::AtGun);
    let mut m85 = AiM85::default();
    let mut cmds = Vec::new();
    m85.guns_step_back(&obs, &mut cmds, false);
    let to = sent_to(&cmds, 10).expect("it goes back");
    let mut next = |secs: u64, idle: bool, seen: bool| {
        let mut o = later(&obs, secs);
        o.own_squads[0].idle = idle;
        if idle {
            (o.own_squads[0].x, o.own_squads[0].z) = to;
        }
        if !seen {
            o.enemies.clear();
        }
        let mut cmds = vec![go(10, 40.0, 0.0)];
        m85.guns_step_back(&o, &mut cmds, false);
        cmds
    };
    assert_eq!(next(3, false, true), [], "on its way");
    assert_eq!(next(9, true, false), [], "there");
    assert_eq!(next(15, true, false), []);
    assert_eq!(next(21, true, false), [go(10, 40.0, 0.0)], "to its post");
}

/// Its crew cannot run: it walks home for new men.
#[test]
fn bug608_a_towed_gun_with_half_a_crew_goes_home() {
    let mut obs = gun_before_riflemen(SquadRole::Mortar);
    obs.enemies.clear();
    obs.own_squads[0].models = 2;
    obs.own_squads[0].hp_ratio = 0.45;
    let sent = |obs: &PlayerObservation| {
        let mut cmds = vec![go(10, 40.0, 0.0)];
        AiM85::default().guns_step_back(obs, &mut cmds, false);
        sent_to(&cmds, 10).expect("somewhere")
    };
    assert!(gap(sent(&obs), obs.hq) < 24.0, "{:?}", sent(&obs));
    let mut whole = obs.clone();
    whole.own_squads[0].models = 4;
    whole.own_squads[0].hp_ratio = 0.9;
    assert_eq!(sent(&whole), (40.0, 0.0));
    // One whose crew can run has its own rule for that.
    obs.m85.guns[0].retreats = true;
    assert_eq!(sent(&obs), (40.0, 0.0));
}

#[test]
fn bug542_nobody_runs_after_somebody_who_leaves() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 20.0, 0.0)];
    let after = |obs: &PlayerObservation, cmds: &[SimCommand]| {
        let mut cmds = cmds.to_vec();
        no_chase(obs, &mut cmds);
        cmds
    };
    let attack = [at_him(10, 900)];
    assert_eq!(after(&obs, &attack), attack, "he stands and fights");
    let mut runs = obs.clone();
    runs.m85.fleeing = vec![900];
    assert_eq!(after(&runs, &attack), []);
    runs.own_squads[0].order = OrderKind::AttackSquad(900);
    assert_eq!(
        after(&runs, &[]),
        [SimCommand::Stop { squad_id: 10 }],
        "an order given before he ran"
    );
    runs.own_squads[0].idle = false;
    let cmds = level(10).decide(&runs);
    assert!(
        cmds.contains(&SimCommand::Stop { squad_id: 10 }),
        "in a whole think: {cmds:?}"
    );
    let mut far = obs.clone();
    far.enemies[0].x = 36.0;
    assert_eq!(after(&far, &attack), [], "out of rifle range");
    far.m60.close_range = vec![(10, 8.0)];
    assert_eq!(
        after(&far, &attack),
        attack,
        "submachine guns have to go there"
    );
    far.m60.close_range.clear();
    far.enemies[0].role = SquadRole::LightTank;
    assert_eq!(after(&far, &attack), attack, "a tank is followed");
}

// ---- BUG-543: out of the blast -----------------------------------------------------------------

fn grenade(x: f32, z: f32, secs_left: f32) -> ObservedHazard {
    ObservedHazard {
        x,
        z,
        from_x: x + 20.0,
        from_z: z,
        radius: 4.0,
        secs_left,
        satchel: false,
        shell: false,
    }
}

/// From level 10 on a squad walks clear of a grenade in one go, though the man who threw it
/// stands 20 m away: the contact rule used to send it straight back at him.
#[test]
fn bug543_a_squad_steps_out_of_a_grenade_and_no_other_rule_turns_it_back() {
    for n in [10u8, 14, 15, 16, 18, 20] {
        let mut obs = bare(Faction::Soviet);
        obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
        obs.enemies = vec![foe(900, SquadRole::LineInfantry, 20.0, 0.0)];
        let mut ai = with_cover(level(n), &[(3.0, 0.0, 2)]);
        // The level picks its strategy and looks round before the grenade comes.
        for _ in 0..3 {
            ai.decide(&obs);
            obs.tick += SEC;
        }
        let mut went = None;
        for t in 0..16u64 {
            let mut o = obs.clone();
            o.tick += t;
            o.own_squads[0].idle = went.is_none();
            o.incoming_hazards = vec![grenade(1.0, 0.0, 2.0 - t as f32 * 0.125)];
            let cmds = ai.decide(&o);
            let Some(to) = sent_to(&cmds, 10) else {
                assert!(
                    went.is_none() || !cmds.iter().any(|c| c.squad_id() == Some(10)),
                    "level {n}, tick {t}: {cmds:?}"
                );
                continue;
            };
            let clear = gap(to, (1.0, 0.0));
            if went.is_none() && clear < 5.5 {
                continue; // before it has reacted
            }
            assert!(
                clear >= 5.5,
                "level {n}, tick {t}: {clear} m from the grenade"
            );
            went = went.or(Some(to));
        }
        assert!(went.is_some(), "level {n} stays in the blast");
    }
}

#[test]
fn bug543_below_level_ten_nobody_dodges() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
    obs.incoming_hazards = vec![grenade(1.0, 0.0, 2.0)];
    assert_eq!(sent_to(&level(9).decide(&obs), 10), None);
    assert!(sent_to(&level(10).decide(&obs), 10).is_some());
}

/// The rule itself: one walk, clear of every blast, over open ground.
#[test]
fn bug543_the_way_out_is_short_clear_and_open() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
    obs.incoming_hazards = vec![grenade(1.0, 0.0, 2.0), grenade(-7.0, 0.0, 2.0)];
    let dodge = |ai: &mut TacticalAiController, obs: &PlayerObservation| {
        let (mut cmds, mut handled) = (Vec::new(), Vec::new());
        ai.m85_dodge(obs, &mut cmds, &mut handled, false);
        (sent_to(&cmds, 10), handled)
    };
    let mut ai = level(10);
    let (to, handled) = dodge(&mut ai, &obs);
    let to = to.expect("a step");
    assert_eq!(handled, [10]);
    assert!(
        gap(to, (1.0, 0.0)) >= 6.0 && gap(to, (-7.0, 0.0)) >= 6.0,
        "{to:?}"
    );
    assert!(gap(to, (0.0, 0.0)) <= 8.0);
    // The walk stands until they have gone off, and nobody else gives the squad an order.
    assert_eq!(dodge(&mut ai, &later(&obs, 1)), (None, vec![10]));
    assert!(dodge(&mut ai, &later(&obs, 3)).0.is_some());

    // A house stands on the shortest way.
    let house = poz2_map::CoverObject {
        x: to.0 * 0.5,
        z: to.1 * 0.5,
        tangent_x: -to.1 / gap(to, (0.0, 0.0)),
        tangent_z: to.0 / gap(to, (0.0, 0.0)),
        normal_x: to.0 / gap(to, (0.0, 0.0)),
        normal_z: to.1 / gap(to, (0.0, 0.0)),
        half_len: 3.0,
        half_depth: 0.8,
        level: 2,
        destructible: false,
        ..Default::default()
    };
    let grid = CoverGrid {
        width: 0,
        height: 0,
        cells: Vec::new(),
        objects: vec![house],
    };
    let mut ai = level(10).with_map_cover(grid, 320.0, 320.0);
    let round = dodge(&mut ai, &obs).0.expect("another step");
    assert!(gap(round, to) > 1.0, "through the house to {round:?}");
}

#[test]
fn bug543_guns_that_are_set_up_leave_for_a_satchel_only() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![squad(10, SquadRole::MachineGun, 0.0, 0.0)];
    obs.m85.guns = vec![pose(10, 0.0)];
    obs.incoming_hazards = vec![grenade(1.0, 0.0, 2.0)];
    let moves = |obs: &PlayerObservation| {
        let (mut cmds, mut handled) = (Vec::new(), Vec::new());
        level(10).m85_dodge(obs, &mut cmds, &mut handled, false);
        !cmds.is_empty()
    };
    assert!(!moves(&obs));
    obs.incoming_hazards[0].satchel = true;
    obs.incoming_hazards[0].secs_left = 3.5;
    assert!(moves(&obs));
}

/// BUG-610: levels 16 to 20 dodge by a rule of their own, which knew grenades and nothing else.
/// They walk off burning ground too, never out of a blast into a fire, and a gun that is set
/// up stays where it is for anything but a satchel.
#[test]
fn bug610_the_upper_levels_step_out_of_fires_too() {
    for n in [10u8, 15, 16, 18, 20] {
        let mut obs = bare(Faction::Soviet);
        obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
        let sent = |obs: &PlayerObservation| {
            let mut ai = level(n);
            let mut o = obs.clone();
            // Time enough to react in.
            (0..12).find_map(|_| {
                o.tick += 1;
                sent_to(&ai.decide(&o), o.own_squads[0].id).filter(|to| gap(*to, (0.0, 0.0)) < 20.0)
            })
        };
        let fire = |x: f32, z: f32| BurningGround {
            x,
            z,
            radius: 3.0,
            secs_left: 8.0,
        };
        let mut burns = obs.clone();
        burns.m85.fires = vec![fire(1.0, 0.0)];
        let to = sent(&burns).unwrap_or_else(|| panic!("level {n} stays in the fire"));
        assert!(gap(to, (1.0, 0.0)) >= 4.5, "level {n}: {to:?}");

        // A grenade, and fires on three sides.
        obs.incoming_hazards = vec![grenade(0.5, 0.0, 3.0)];
        let ways = [(-9.0, 0.0), (0.0, 9.0), (0.0, -9.0)];
        obs.m85.fires = ways.map(|(x, z)| fire(x, z)).to_vec();
        let to = sent(&obs).unwrap_or_else(|| panic!("level {n} stays in the blast"));
        assert!(gap(to, (0.5, 0.0)) >= 5.0, "level {n}: {to:?}");
        for f in &obs.m85.fires {
            assert!(gap(to, (f.x, f.z)) > f.radius + 1.0, "level {n}: {to:?}");
        }

        let mut gun = bare(Faction::Soviet);
        gun.own_squads = vec![squad(10, SquadRole::MachineGun, 0.0, 0.0)];
        gun.m85.guns = vec![pose(10, 0.0)];
        gun.incoming_hazards = vec![grenade(1.0, 0.0, 2.0)];
        let mut ai = level(n);
        for _ in 0..12 {
            gun.tick += 1;
            assert_eq!(
                sent_to(&ai.decide(&gun), 10),
                None,
                "level {n} packs its gun"
            );
        }

        // Flames all round do not keep a tank beside a satchel.
        let mut tank = bare(Faction::Soviet);
        tank.own_squads = vec![squad(10, SquadRole::LightTank, 0.0, 0.0)];
        tank.incoming_hazards = vec![ObservedHazard {
            satchel: true,
            ..grenade(1.0, 0.0, 3.0)
        }];
        let round = (0..24).map(|k| k as f32 * std::f32::consts::TAU / 24.0);
        tank.m85.fires = round
            .flat_map(|a| [6.0, 9.0, 12.0].map(|d| fire(d * a.psin(), d * a.pcos())))
            .collect();
        if n >= 16 {
            assert!(sent(&tank).is_some(), "level {n}: the tank stays");
        }
    }
}

/// BUG-620: an order that takes the place of another, and a step out of a blast, leave the
/// weapon bought in the same think alone: it is billed, and the squad counts as armed.
#[test]
fn bug620_a_weapon_bought_is_not_taken_back() {
    let weapon = SimCommand::UpgradeSquad {
        squad_id: 10,
        upgrade: SquadUpgrade::Bar,
    };
    let mut cmds = vec![weapon.clone(), go(10, 30.0, 0.0)];
    crate::ai_snares_and_mines::clear_orders(&mut cmds, 10);
    assert_eq!(cmds, std::slice::from_ref(&weapon));
    let used = [
        SimCommand::ActivateOorah { squad_id: 10 },
        SimCommand::PopVehicleSmoke { squad_id: 10 },
    ];
    let mut cmds = used.to_vec();
    crate::ai_snares_and_mines::clear_orders(&mut cmds, 10);
    assert_eq!(cmds, used, "nor what it uses");
    let step = go(10, 0.0, 7.0);
    let mut cmds = vec![weapon.clone(), go(10, 30.0, 0.0)];
    keep_dodging(&[10], std::slice::from_ref(&step), &mut cmds);
    assert_eq!(cmds, [weapon, step]);
}

/// BUG-620: a British squad sent to the rack for its Bren got the next flag as an errand in the
/// same think, and walked off without it; and one that steps out of a blast is not sent there.
#[test]
fn bug620_who_walks_to_the_rack_gets_no_other_errand() {
    let mut obs = bare(Faction::British);
    obs.own_squads = vec![riflemen(10, -80.0, 0.0)];
    obs.points = vec![point(1, PointKind::Fuel, -40.0, 0.0, None)];
    obs.resources.munitions = 200.0;
    let errands = |obs: &PlayerObservation| {
        let cmds = level(10).decide(obs);
        let bought = |c: &&SimCommand| matches!(c, SimCommand::UpgradeSquad { .. });
        let of_ten = cmds.iter().filter(|c| c.squad_id() == Some(10));
        let (arms, other): (Vec<_>, Vec<_>) = of_ten.partition(bought);
        (arms.len(), other.len())
    };
    assert_eq!(errands(&obs), (0, 1), "to the flag");
    obs.m85.arms = vec![ArmsOffer {
        away: 25.0,
        ..offer(10, SquadUpgrade::Bren, 60.0)
    }];
    assert_eq!(errands(&obs), (1, 0), "to the rack");
    obs.incoming_hazards = vec![grenade(-79.0, 0.0, 3.0)];
    assert_eq!(errands(&obs), (0, 1), "out of the blast");

    // While it walks it has no other errand either, and what it will pay is spent.
    obs.incoming_hazards.clear();
    obs.own_squads.push(riflemen(11, -84.0, 6.0));
    obs.m85.arms.push(ArmsOffer {
        away: 25.0,
        ..offer(11, SquadUpgrade::Bren, 60.0)
    });
    obs.m85.arms.remove(0);
    obs.resources.munitions = 70.0;
    let buys = |obs: &PlayerObservation| {
        let mut cmds = level(10).decide(obs).into_iter();
        cmds.any(|c| matches!(c, SimCommand::UpgradeSquad { squad_id: 11, .. }))
    };
    assert!(buys(&obs));
    obs.m85.fetching = vec![(10, 60.0)];
    assert!(!buys(&obs), "two for the munitions of one");
    assert_eq!(errands(&obs), (0, 0), "to the rack");
}

/// ... and the simulation tells it who walks to a rack.
#[test]
fn bug620_the_ai_knows_who_walks_to_a_rack() {
    let mut w = world(Faction::British);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert_eq!(w.observe(0).m85.fetching, []);
    let bren = SquadUpgrade::Bren;
    w.m82.rack_walks.insert(id, (bren, 0));
    let price = w.squad_upgrade_price(0, bren).1;
    assert!(price > 0.0);
    assert_eq!(w.observe(0).m85.fetching, [(id, price)]);
    assert_eq!(w.observe(1).m85.fetching, []);
}

/// BUG-611: an order whose cooldown has begun and that is billed is never the one cut.
#[test]
fn bug611_the_order_cap_cuts_no_purchase() {
    let mut cmds: Vec<SimCommand> = (0..40).map(|i| go(100 + i, 0.0, 0.0)).collect();
    let bought = [
        SimCommand::BuildFieldDefense {
            squad_id: 7,
            kind: crate::FieldDefenseKind::Bunker,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
        },
        SimCommand::UpgradeSquad {
            squad_id: 8,
            upgrade: SquadUpgrade::Mg42Lmg,
        },
        SimCommand::ActivateOorah { squad_id: 9 },
        SimCommand::PopVehicleSmoke { squad_id: 11 },
        SimCommand::ThrowGrenade {
            squad_id: 12,
            x: 0.0,
            z: 0.0,
        },
    ];
    cmds.extend(bought.iter().cloned());
    let mut ai = level(10);
    for _ in 0..12 {
        let kept = ai.cap_unit_orders(cmds.clone());
        assert!(kept.len() < cmds.len());
        assert!(bought.iter().all(|c| kept.contains(c)), "{kept:?}");
        ai.decide(&bare(Faction::Wehrmacht));
    }
}

/// BUG-543 and BUG-550: nobody stays on burning ground; men who crawl leave a blast only when
/// they get clear in time; one that walks out of a strike is not turned aside by a shell.
#[test]
fn bug543_fire_and_men_under_fire() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
    let moves = |ai: &mut TacticalAiController, obs: &PlayerObservation| {
        let (mut cmds, mut handled) = (Vec::new(), Vec::new());
        ai.m85_dodge(obs, &mut cmds, &mut handled, false);
        sent_to(&cmds, 10)
    };
    let mut burns = obs.clone();
    burns.m85.fires = vec![BurningGround {
        x: 1.0,
        z: 0.0,
        radius: 3.0,
        secs_left: 8.0,
    }];
    let to = moves(&mut level(10), &burns).expect("off the burning ground");
    assert!(gap(to, (1.0, 0.0)) >= 5.0);
    burns.own_squads[0].suppression = 0.3;
    assert!(moves(&mut level(10), &burns).is_some(), "crawling too");

    obs.incoming_hazards = vec![grenade(1.0, 0.0, 1.0)];
    assert!(moves(&mut level(10), &obs).is_some());
    let mut crawls = obs.clone();
    crawls.own_squads[0].suppression = 0.3;
    assert_eq!(
        moves(&mut level(10), &crawls),
        None,
        "five metres at 1.2 m/s"
    );
    // Suppression below 0.20 does not put them on their feet before 0.15 (retail).
    crawls.own_squads[0].suppression = 0.17;
    assert!(moves(&mut level(10), &crawls).is_some());
    crawls.m85.crawling = vec![10];
    assert_eq!(moves(&mut level(10), &crawls), None);
}

#[test]
fn bug543_a_step_out_of_the_blast_is_the_last_word() {
    let step = go(10, 0.0, 7.0);
    let mut cmds = vec![
        at_him(10, 900),
        SimCommand::Reinforce { squad_id: 10 },
        go(11, 30.0, 0.0),
        SimCommand::Queued(Box::new(at_him(10, 900))),
        at_him(12, 900),
    ];
    // Squad 10 steps out in this think, squad 12 has been on its way since the last.
    keep_dodging(&[10, 12], std::slice::from_ref(&step), &mut cmds);
    assert_eq!(
        cmds,
        [
            SimCommand::Reinforce { squad_id: 10 },
            go(11, 30.0, 0.0),
            step
        ]
    );
    let home = vec![SimCommand::Retreat { squad_id: 12 }];
    let mut cmds = home.clone();
    keep_dodging(&[12], &[], &mut cmds);
    assert_eq!(cmds, home, "a retreat stands");
}

#[test]
fn bug543_nobody_is_sent_into_a_fire() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![
        riflemen(10, 0.0, 0.0),
        squad(20, SquadRole::LightTank, 0.0, 9.0),
    ];
    obs.m85.fires = vec![BurningGround {
        x: 20.0,
        z: 0.0,
        radius: 4.0,
        secs_left: 6.0,
    }];
    let sent = |obs: &PlayerObservation, cmd: SimCommand| {
        let mut cmds = vec![cmd];
        keep_off_fires(obs, &mut cmds);
        !cmds.is_empty()
    };
    assert!(!sent(&obs, go(10, 22.0, 1.0)));
    assert!(sent(&obs, go(10, 32.0, 1.0)));
    assert!(sent(&obs, go(20, 22.0, 1.0)), "a tank does not mind");
    obs.m85.fires[0].secs_left = 1.0;
    assert!(sent(&obs, go(10, 22.0, 1.0)), "it is nearly out");
    // In a whole think: the flag it would take burns.
    obs.points = vec![point(1, PointKind::Victory, 20.0, 0.0, None)];
    let takes = SimCommand::Capture {
        squad_id: 10,
        point_id: 1,
    };
    assert!(level(10).decide(&obs).contains(&takes), "nearly out");
    obs.m85.fires[0].secs_left = 6.0;
    let cmds = level(10).decide(&obs);
    assert!(!cmds.contains(&takes), "{cmds:?}");
}

// ---- BUG-555: grenades ------------------------------------------------------------------

/// Riflemen in cover, a machine gun `d` metres before them, and a grenade in hand.
fn throwing(d: f32) -> PlayerObservation {
    let mut obs = bare(Faction::Soviet);
    obs.resources.munitions = 100.0;
    let mut sq = riflemen(10, 0.0, 0.0);
    sq.cover = CoverLevel::Heavy;
    sq.in_combat = true;
    obs.own_squads = vec![sq];
    obs.enemies = vec![foe(900, SquadRole::MachineGun, d, 0.0)];
    obs.m85.throws = vec![GrenadeThrow {
        squad: 10,
        reach: 15.0,
        min: 0.0,
        munitions: 30.0,
    }];
    obs
}

/// The Conscripts crawled under fire, three metres behind good cover, and were told to throw
/// a Molotov at somebody 20 m away that they could throw 10 m: they crawled toward him.
#[test]
fn bug555_a_grenade_is_thrown_only_at_what_the_squad_can_reach() {
    let throws = |obs: &PlayerObservation| {
        level(10).decide(obs).iter().any(|c| {
            matches!(c, SimCommand::ThrowGrenade { squad_id: 10, x, .. } if *x == obs.enemies[0].x)
        })
    };
    assert!(throws(&throwing(14.0)));
    assert!(!throws(&throwing(16.0)), "out of reach");
    let mut crawls = throwing(14.0);
    crawls.m85.throws[0].reach *= 0.67;
    assert!(!throws(&crawls), "suppressed men throw less far");
    let mut rifle = throwing(14.0);
    rifle.m85.throws[0].min = 15.0;
    assert!(!throws(&rifle), "too near for a rifle grenade");
    let mut none = throwing(14.0);
    none.m85.throws.clear();
    assert!(!throws(&none), "not researched, or thrown a moment ago");
    let mut dear = throwing(14.0);
    dear.resources.munitions = 44.0;
    assert!(throws(&dear));
    dear.m85.throws[0].munitions = 45.0;
    assert!(!throws(&dear), "a satchel it cannot pay for");
}

/// What the list says a squad can do, the order does: at once, at that price, from that far.
#[test]
fn bug555_the_list_of_throws_is_what_the_order_does() {
    use crate::SquadRole as R;
    let mut seen = 0;
    for faction in FACTIONS {
        for role in [R::LineInfantry, R::Pioneer, R::EliteInfantry] {
            for suppressed in [false, true] {
                let mut w = world(faction);
                let p = &mut w.players[0];
                p.resources.munitions = 300.0;
                p.unlocked_molotov = true;
                p.faction_techs.insert(FactionTech::UsfGrenades);
                p.building_techs.insert(BuildingTech::BritishMillsBomb);
                let id = w.spawn_squad(0, role).expect("a squad");
                gameplay_tests::place(&mut w, id, 0.0, 0.0);
                if suppressed {
                    let sq = w.squads.get_mut(&id).unwrap();
                    sq.suppression = 0.4;
                    sq.refresh_suppression_status();
                }
                let listed = |w: &SimWorld| {
                    let throws = w.observe(0).m85.throws;
                    throws.into_iter().find(|t| t.squad == id)
                };
                let Some(t) = listed(&w) else { continue };
                seen += 1;
                let at = |x: f32| {
                    [SimCommand::ThrowGrenade {
                        squad_id: id,
                        x,
                        z: 0.0,
                    }]
                };
                let scene = format!("{faction:?} {role:?}, suppressed {suppressed}: {t:?}");
                let mut far = w.clone();
                far.apply_commands(0, &at(t.reach + 0.5));
                assert!(far.squads[&id].pending_throw.is_none(), "{scene}: beyond");
                let mut near = w.clone();
                near.apply_commands(0, &at(t.reach - 0.5));
                assert!(
                    near.squads[&id].pending_throw.is_some(),
                    "{scene}: in reach"
                );
                let paid = w.players[0].resources.munitions - near.players[0].resources.munitions;
                assert!((paid - t.munitions).abs() < 0.01, "{scene}: paid {paid}");
                assert_eq!(listed(&near), None, "{scene}: not twice");
                if t.min > 0.0 {
                    let mut close = w.clone();
                    close.apply_commands(0, &at(t.min - 0.5));
                    assert!(
                        close.squads[&id].pending_throw.is_none(),
                        "{scene}: too near"
                    );
                }
            }
        }
    }
    assert!(seen >= 16, "{seen} squads throw something");

    // Without the research there is nothing in the list.
    for faction in [Faction::Soviet, Faction::UsForces, Faction::British] {
        let mut w = world(faction);
        w.players[0].resources.munitions = 300.0;
        let id = w.spawn_squad(0, R::LineInfantry).expect("riflemen");
        let throws = w.observe(0).m85.throws;
        assert!(
            throws.iter().all(|t| t.squad != id),
            "{faction:?}: {throws:?}"
        );
    }
}

// ---- BUG-557: a throw is finished ----------------------------------------------------------

#[test]
fn bug557_nobody_is_sent_off_in_the_middle_of_a_throw() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![riflemen(10, 0.0, 0.0), riflemen(11, 5.0, 0.0)];
    let left = |obs: &PlayerObservation, cmds: &[SimCommand], free: u32| {
        let mut cmds = cmds.to_vec();
        let_them_throw(obs, &mut cmds, |id| id == free);
        cmds
    };
    let queued = SimCommand::Queued(Box::new(go(10, 9.0, 9.0)));
    let stop = SimCommand::Stop { squad_id: 10 };
    let orders = [go(10, 20.0, 0.0), queued, stop, go(11, 20.0, 0.0)];
    assert_eq!(left(&obs, &orders, 0), orders, "nobody throws");
    obs.m85.winding = vec![10];
    assert_eq!(left(&obs, &orders, 0), [go(11, 20.0, 0.0)]);
    assert_eq!(left(&obs, &orders, 10), orders, "out of a blast first");
    let home = [SimCommand::Retreat { squad_id: 10 }];
    assert_eq!(left(&obs, &home, 0), home);
}

/// Grenadiers between a tank and riflemen, with orders for both in every think: the
/// Panzerfaust they take up is fired.
#[test]
fn bug557_a_panzerfaust_once_taken_up_is_fired() {
    for n in [5, 10, 20] {
        let mut w = world(Faction::Wehrmacht);
        let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        gameplay_tests::place(&mut w, gren, 0.0, 0.0);
        let mut enemy = |role, x: f32, z: f32| {
            let id = w.spawn_squad(1, role).unwrap();
            gameplay_tests::place(&mut w, id, x, z);
            let sq = w.squads.get_mut(&id).unwrap();
            sq.hold_fire = true;
            sq.model_hps.iter_mut().for_each(|h| *h = 1.0e6);
        };
        enemy(SquadRole::LightTank, 17.0, 4.0);
        enemy(SquadRole::LineInfantry, -20.0, 14.0);
        enemy(SquadRole::LineInfantry, -6.0, 27.0);
        w.squads.get_mut(&gren).unwrap().model_hps.fill(1.0e6);
        w.players[0].resources.munitions = 300.0;
        let mut ai = [Some(level(n)), None];
        let (mut begun, mut fired) = (0, 0);
        let mut before: Option<f32> = None;
        for _ in 0..40 * SEC {
            crate::construction::emplacements_and_repair_tests::drive_ai(&mut w, &mut ai);
            w.step();
            let now = w.squads[&gren].pending_snare.as_ref();
            let now = now.map(|p| p.windup_remaining);
            match (before, now) {
                (None, Some(_)) => begun += 1,
                (Some(left), None) if left <= 1.5 * crate::SIM_DT => fired += 1,
                _ => {}
            }
            before = now;
        }
        assert!(begun >= 1, "level {n} never took it up");
        assert!(
            fired == begun || before.is_some() && fired + 1 == begun,
            "level {n}: {fired} fired of {begun} taken up"
        );
    }
}

// ---- BUG-545 and BUG-546: vehicles ----------------------------------------------------------

#[test]
fn bug545_a_light_vehicle_comes_before_the_next_tier() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.built_structures = vec![BuildingKind::Barracks, BuildingKind::SupportDepot];
    obs.own_squads = (0..3).map(|i| riflemen(10 + i, -40.0, 0.0)).collect();
    let wants = |obs: &PlayerObservation, mp: f32, fuel: f32| {
        let mut o = obs.clone();
        o.resources.manpower = mp;
        o.resources.fuel = fuel;
        AiM85::default().light_vehicle(&o, o.faction.unwrap())
    };
    let car = |sbps: &str| {
        Some(Light::Order(SimCommand::ProduceRetail {
            sbps: sbps.to_string(),
        }))
    };
    assert_eq!(wants(&obs, 230.0, 35.0), car("scoutcar_sdkfz222_mp"));
    assert_eq!(wants(&obs, 230.0, 20.0), Some(Light::SaveFuel));
    assert_eq!(wants(&obs, 150.0, 35.0), Some(Light::SaveAll));
    // Not without the building or a line, and not beside another vehicle.
    let mut no_depot = obs.clone();
    no_depot.built_structures.pop();
    assert_eq!(wants(&no_depot, 500.0, 90.0), None);
    let mut few = obs.clone();
    few.own_squads.pop();
    assert_eq!(wants(&few, 500.0, 90.0), None);
    let mut has_one = obs.clone();
    has_one
        .own_squads
        .push(squad(20, SquadRole::ScoutVehicle, 0.0, 0.0));
    assert_eq!(wants(&has_one, 500.0, 90.0), None);
    // One order; a lost one is replaced after six minutes.
    let mut m85 = AiM85::default();
    obs.resources.manpower = 500.0;
    obs.resources.fuel = 90.0;
    assert!(m85.light_vehicle(&obs, Faction::Wehrmacht).is_some());
    assert_eq!(
        m85.light_vehicle(&later(&obs, 60), Faction::Wehrmacht),
        None
    );
    assert!(
        m85.light_vehicle(&later(&obs, 361), Faction::Wehrmacht)
            .is_some()
    );

    // The US Forces research the platoon first; a scout car is no reason to go without a Stuart.
    let mut us = obs.clone();
    us.faction = Some(Faction::UsForces);
    let tech = BuildingTech::UsfMechanizedPlatoon;
    assert_eq!(
        wants(&us, 500.0, 90.0),
        Some(Light::Order(SimCommand::ResearchBuildingTech { tech }))
    );
    us.building_techs.push(tech);
    us.own_squads
        .push(squad(20, SquadRole::ScoutVehicle, 0.0, 0.0));
    assert_eq!(wants(&us, 500.0, 90.0), car("m5a1_stuart_squad_mp"));
}

/// Rank 16+: the strategy's own light vehicle in place of the army's.
#[test]
fn bug552_a_strategy_has_its_own_light_vehicle() {
    let mut obs = bare(Faction::Soviet);
    obs.built_structures = vec![BuildingKind::MotorPool];
    obs.own_squads = (0..3).map(|i| riflemen(10 + i, -40.0, 0.0)).collect();
    obs.resources.manpower = 400.0;
    obs.resources.fuel = 80.0;
    let order = SimCommand::ProduceVariant {
        variant: crate::UnitVariant::T70,
    };
    let mut m85 = AiM85::default();
    assert_eq!(m85.light_vehicle(&obs, Faction::Soviet), None);
    m85.light = Some(LightPlan {
        order: order.clone(),
        building: BuildingKind::MotorPool,
        tech: None,
        mp: 260.0,
        fuel: 70.0,
        line: 3,
    });
    assert_eq!(
        m85.light_vehicle(&obs, Faction::Soviet),
        Some(Light::Order(order))
    );
}

/// The orders the vehicle rule gives for `obs`, and whom it keeps other rules off.
fn drives(ai: &mut TacticalAiController, obs: &PlayerObservation) -> (Vec<SimCommand>, Vec<u32>) {
    let (mut cmds, mut handled) = (Vec::new(), Vec::new());
    ai.m85_vehicles(obs, &mut cmds, &mut handled);
    (cmds, handled)
}

#[test]
fn bug546_a_vehicle_backs_out_of_reach_of_infantry_nose_first() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(20, SquadRole::LightTank, 0.0, 0.0)];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 12.0, 0.0)];
    let (cmds, handled) = drives(&mut level(10), &obs);
    let [SimCommand::ReverseMove { squad_id: 20, x, z }] = cmds[..] else {
        panic!("in reverse: {cmds:?}");
    };
    assert_eq!(handled, [20]);
    assert!(gap((x, z), (12.0, 0.0)) > 24.0);
    assert!(crate::ai_tactics::keeps_front_to(
        0.0, 0.0, x, z, 12.0, 0.0, 0.7
    ));
    // One that runs home does not matter.
    obs.m85.fleeing = vec![900];
    let (cmds, _) = drives(&mut level(10), &obs);
    assert!(
        !matches!(cmds[..], [SimCommand::ReverseMove { .. }]),
        "{cmds:?}"
    );
}

#[test]
fn bug546_a_hurt_vehicle_goes_home_and_stays_until_it_is_mended() {
    let mut obs = bare(Faction::Wehrmacht);
    let mut tank = squad(20, SquadRole::LightTank, 0.0, 0.0);
    tank.hp_ratio = 0.5;
    obs.own_squads = vec![tank, riflemen(10, 40.0, 0.0)];
    let mut ai = level(10);
    // An enemy tank 40 m off: backwards first, with the front to it.
    let mut hunted = obs.clone();
    hunted.enemies = vec![foe(900, SquadRole::LightTank, 40.0, 0.0)];
    let (cmds, _) = drives(&mut ai, &hunted);
    let [SimCommand::ReverseMove { x, .. }] = cmds[..] else {
        panic!("in reverse: {cmds:?}");
    };
    assert!(x < -15.0);
    // Out of sight: home, to the engineers.
    let mut o = later(&obs, 5);
    let (cmds, _) = drives(&mut ai, &o);
    let to = sent_to(&cmds, 20).expect("home");
    assert!(gap(to, obs.hq) <= 23.0, "{to:?}");
    // There it stands, half mended as well as not at all, and joins the others when it is fit.
    o.own_squads[0].x = -90.0;
    for (secs, hp) in [(10, 0.5), (20, 0.6), (30, 0.75), (40, 0.88)] {
        o.tick = obs.tick + secs * SEC;
        o.own_squads[0].hp_ratio = hp;
        assert_eq!(drives(&mut ai, &o), (Vec::new(), vec![20]), "at {hp}");
    }
    o.tick += 5 * SEC;
    o.own_squads[0].hp_ratio = 0.92;
    let (cmds, _) = drives(&mut ai, &o);
    assert!(sent_to(&cmds, 20).is_some_and(|to| to.0 > 0.0), "{cmds:?}");

    // Nobody mends it: after forty seconds it goes back with what it has.
    let mut ai = level(10);
    let mut o = obs.clone();
    o.own_squads[0].x = -90.0;
    for secs in 0..=40 {
        o.tick = obs.tick + secs * SEC;
        assert_eq!(drives(&mut ai, &o).0, [], "after {secs} s");
    }
    // BUG-611: for good, not for one think in forty seconds.
    let mut goal = None;
    for _ in 0..20 {
        o.tick += 2 * SEC;
        goal = sent_to(&drives(&mut ai, &o).0, 20).or(goal);
        assert!(goal.is_some_and(|to| to.0 > 0.0), "at the front: {goal:?}");
    }
    // Hit again it comes home again, and stays when it has hardly any health left.
    o.own_squads[0].x = 20.0;
    for hp in [0.45, 0.39] {
        o.own_squads[0].hp_ratio = hp;
        o.tick += 10 * SEC;
        let back = sent_to(&drives(&mut ai, &o).0, 20).is_some_and(|to| to.0 < -50.0);
        assert_eq!(back, hp < 0.4, "at {hp}");
    }
    o.own_squads[0].x = -90.0;
    for _ in 0..30 {
        o.tick += 2 * SEC;
        assert_eq!(drives(&mut ai, &o).0, [], "too weak to go back");
    }

    // Shot at on its way home, it is mended from what it has left: nobody leaves half-way.
    let mut ai = level(10);
    let mut o = obs.clone();
    drives(&mut ai, &o);
    o.own_squads[0].x = -90.0;
    for secs in 1..=80 {
        o.tick = obs.tick + secs * SEC;
        o.own_squads[0].hp_ratio = 0.4 + 0.0025 * secs as f32;
        assert_eq!(drives(&mut ai, &o).0, [], "after {secs} s");
    }

    // Mended at the front it has that much more to lose, and a scratch is no way home.
    let mut ai = level(10);
    let mut o = obs.clone();
    o.own_squads[0].x = -90.0;
    for secs in 0..=42 {
        o.tick = obs.tick + secs * SEC;
        drives(&mut ai, &o);
    }
    o.own_squads[0].x = 20.0;
    for (hp, home) in [(0.8, false), (0.68, false), (0.6, false), (0.54, true)] {
        o.own_squads[0].hp_ratio = hp;
        o.tick += 10 * SEC;
        let back = sent_to(&drives(&mut ai, &o).0, 20).is_some_and(|to| to.0 < -50.0);
        assert_eq!(back, home, "at {hp}");
    }
}

/// Vehicle 20 of `obs` driven by its orders for `secs`, one think a second, at `mps`: where it
/// went.
fn drive(obs: &PlayerObservation, secs: u64, mps: f32) -> Vec<(f32, f32)> {
    let mut ai = level(10);
    let mut o = obs.clone();
    let mut goal = None;
    let mut track = vec![(o.own_squads[0].x, o.own_squads[0].z)];
    for _ in 0..secs {
        let (cmds, _) = drives(&mut ai, &o);
        goal = sent_to(&cmds, 20).or(goal);
        let sq = &mut o.own_squads[0];
        if let Some(to) = goal {
            let d = gap(to, (sq.x, sq.z)).max(0.01);
            let k = (mps / d).min(1.0);
            sq.x += (to.0 - sq.x) * k;
            sq.z += (to.1 - sq.z) * k;
        }
        sq.idle = goal.is_none_or(|to| gap(to, (sq.x, sq.z)) < 0.5);
        track.push((sq.x, sq.z));
        o.tick += SEC;
    }
    track
}

/// An enemy stands beside the way home. The tank destroyer drove for home until he was
/// within 45 m, backed off from him until he was not, and drove for home again.
#[test]
fn bug556_a_hurt_vehicle_gets_home_past_an_enemy_beside_its_way() {
    for (role, keeps) in [
        (SquadRole::AtGun, 45.0f32),
        (SquadRole::LightTank, 42.0),
        (SquadRole::LineInfantry, 30.0),
    ] {
        for (x, z) in [
            (-50.0, 0.0),
            (-50.0, 12.0),
            (-40.0, -25.0),
            (-20.0, 40.0),
            (-60.0, 45.0),
            (25.0, 25.0),
            (30.0, 0.0),
        ] {
            let mut obs = bare(Faction::Soviet);
            let mut su76 = squad(20, SquadRole::AssaultGun, 0.0, 0.0);
            su76.hp_ratio = 0.35;
            obs.own_squads = vec![su76];
            obs.enemies = vec![foe(900, role, x, z)];
            let track = drive(&obs, 120, 2.5);
            let scene = format!("{role:?} at ({x}, {z})");
            let end = *track.last().unwrap();
            assert!(gap(end, obs.hq) <= 34.0, "{scene}: it got to {end:?}");
            // No nearer to him than it was, or than it has to keep off.
            let nearest =
                |t: &[(f32, f32)]| t.iter().map(|p| gap(*p, (x, z))).fold(f32::MAX, f32::min);
            let was = gap((0.0, 0.0), (x, z));
            assert!(
                nearest(&track) >= keeps.min(was) - 4.0,
                "{scene}: {was:.0} m off at first, {:.0} m at the nearest",
                nearest(&track)
            );
            // It never turns back on its own way.
            let back = track
                .windows(7)
                .filter(|w| gap(w[0], w[3]) > 4.0 && gap(w[0], w[6]) < 2.0)
                .count();
            assert_eq!(back, 0, "{scene}: to and fro, {track:?}");
        }
    }
}

#[test]
fn bug556_a_vehicle_backs_out_of_a_fight_and_drives_past_one() {
    let (here, hq) = ((0.0, 0.0), (-110.0, 0.0));
    let (to, reverse) = way_home(here, hq, &[], None);
    assert!(
        gap(to, hq) < 22.5 && !reverse,
        "all quiet: straight home, {to:?}"
    );
    // Before its nose: backwards. Off to one side: forward, round him.
    let (to, reverse) = way_home(here, hq, &[(40.0, 0.0, 56.0)], None);
    assert!(to.0 < -20.0 && reverse, "{to:?}");
    let (to, reverse) = way_home(here, hq, &[(-45.0, 20.0, 56.0)], None);
    assert!(to.1 < -10.0 && !reverse, "{to:?}");
    // He stands right in the way: left or right, whichever it took before.
    let ahead = [(-50.0, 0.0, 56.0)];
    let left = way_home(here, hq, &ahead, Some((-5.0, 20.0))).0;
    let right = way_home(here, hq, &ahead, Some((-5.0, -20.0))).0;
    assert!(left.1 > 5.0 && right.1 < -5.0, "{left:?} {right:?}");

    // In the yard it stands still, and gets behind the HQ from a tank that comes in.
    let mut obs = bare(Faction::Wehrmacht);
    let mut tank = squad(20, SquadRole::LightTank, -90.0, 0.0);
    tank.hp_ratio = 0.4;
    obs.own_squads = vec![tank];
    obs.enemies = vec![foe(900, SquadRole::AtGun, -45.0, 0.0)];
    assert_eq!(drives(&mut level(10), &obs), (Vec::new(), vec![20]));
    obs.enemies = vec![foe(900, SquadRole::LightTank, -60.0, 0.0)];
    let (cmds, _) = drives(&mut level(10), &obs);
    let to = sent_to(&cmds, 20).expect("behind the HQ");
    assert!(to.0 < hq.0 - 10.0, "{to:?}");
    obs.own_squads[0].x = to.0;
    assert_eq!(drives(&mut level(10), &obs).0, []);
}

/// Vehicle 20, a tank, with its nose at `nose`.
fn hull(nose: f32) -> HullPose {
    HullPose {
        squad: 20,
        nose,
        backs_up_m: 22.0,
    }
}

/// Vehicle 20, the first squad of an observation, as its orders drive it: 2.5 m a second,
/// turning on the spot by at most 0.4 rad a second.
struct Tank {
    nose: f32,
    /// Its order: backwards or not, and where to.
    order: Option<(bool, (f32, f32))>,
    /// How far it turned in all (rad).
    turned: f32,
}

impl Tank {
    fn new(nose: f32) -> Self {
        Self {
            nose,
            order: None,
            turned: 0.0,
        }
    }

    /// The last of `cmds` that sends it somewhere: whether that says backwards.
    fn told(&mut self, cmds: &[SimCommand]) -> Option<bool> {
        let order = cmds.iter().rev().find_map(|c| match *c {
            SimCommand::ReverseMove { x, z, .. } => Some((true, (x, z))),
            SimCommand::Move { x, z, .. } => Some((false, (x, z))),
            _ => None,
        })?;
        self.order = Some(order);
        Some(order.0)
    }

    fn drives_a_second(&mut self, obs: &mut PlayerObservation) {
        let sq = &mut obs.own_squads[0];
        let Some((back, to)) = self.order else { return };
        let here = (sq.x, sq.z);
        let off = wrap_angle(hull(self.nose).on_way(here, to, back) - self.nose);
        let turn = off.clamp(-0.4, 0.4);
        self.nose = wrap_angle(self.nose + turn);
        self.turned += turn.abs();
        if off.abs() < 0.5 {
            let k = (2.5 / gap(here, to).max(0.01)).min(1.0);
            sq.x += (to.0 - sq.x) * k;
            sq.z += (to.1 - sq.z) * k;
        }
        sq.idle = gap((sq.x, sq.z), to) < 0.5;
        if sq.idle {
            self.order = None;
        }
        obs.m85.hulls = vec![hull(self.nose)];
    }
}

/// Vehicle 20 of `obs` with its nose at `nose`, the enemy in sight for `seen` of every `of`
/// seconds: how long it takes to the yard, how far it turned in all, and how often it was told
/// to change its gear.
fn goes_home(obs: &PlayerObservation, nose: f32, seen: u64, of: u64) -> (u64, f32, usize) {
    let mut ai = level(10);
    let mut o = obs.clone();
    let mut tank = Tank::new(nose);
    o.m85.hulls = vec![hull(nose)];
    let mut gears: Vec<bool> = Vec::new();
    let changes = |gears: &[bool]| gears.windows(2).filter(|g| g[0] != g[1]).count();
    for secs in 0..240u64 {
        o.tick = obs.tick + secs * SEC;
        o.enemies = if secs % of < seen {
            obs.enemies.clone()
        } else {
            Vec::new()
        };
        if gap((o.own_squads[0].x, o.own_squads[0].z), obs.hq) <= 34.0 {
            return (secs, tank.turned, changes(&gears));
        }
        gears.extend(tank.told(&drives(&mut ai, &o).0));
        tank.drives_a_second(&mut o);
    }
    (240, tank.turned, changes(&gears))
}

/// A Luchs at The Steppes and an SU-76M at Red Ball Express, both on their way home for
/// repairs, swung to and fro on one spot for 21 s: forward, reverse and forward again with
/// every enemy who came into sight or went out of it.
#[test]
fn bug598_a_hurt_vehicle_keeps_its_gear_on_the_way_home() {
    let mut obs = bare(Faction::Soviet);
    let mut su76 = squad(20, SquadRole::AssaultGun, -10.0, 0.0);
    su76.hp_ratio = 0.4;
    obs.own_squads = vec![su76];
    let way = gap((-10.0, 0.0), obs.hq) - 34.0;
    let (to_foe, to_home) = (std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2);
    // Somebody behind it, in sight all the time, now and then, or hardly ever.
    for (x, z) in [(35.0, 0.0), (30.0, 25.0), (25.0, -30.0)] {
        obs.enemies = vec![foe(900, SquadRole::LightTank, x, z)];
        for (seen, of) in [(1, 1), (3, 6), (2, 7), (1, 11), (4, 15)] {
            for nose in [to_foe, to_home, 0.3, 2.9] {
                let (secs, turned, changes) = goes_home(&obs, nose, seen, of);
                let scene = format!("({x}, {z}), seen {seen} s of {of}, nose {nose:.1}");
                assert_eq!(changes, 0, "{scene}");
                assert!(turned < 2.0, "{scene}: it turned {turned:.1} rad in all");
                let least = way / 2.5;
                assert!(
                    (secs as f32) < least + 10.0,
                    "{scene}: {secs} s for {least:.0}"
                );
            }
        }
    }

    // Alone on a long way home it turns round once; near home that is not worth it.
    obs.enemies = vec![foe(900, SquadRole::LightTank, 60.0, 0.0)];
    obs.own_squads[0].x = 30.0;
    let (_, turned, changes) = goes_home(&obs, to_foe, 1, 1000);
    assert!(
        changes == 1 && (3.0..3.4).contains(&turned),
        "{changes} {turned}"
    );
    obs.own_squads[0].x = -20.0;
    obs.enemies[0].x = 20.0;
    let (_, turned, changes) = goes_home(&obs, to_foe, 1, 1000);
    assert!(changes == 0 && turned < 0.3, "{changes} {turned}");

    // Its way turns back on itself, an enemy before it: it needs no turn to go the other way.
    let mut m = Mend::new(0.4, 0);
    assert!(!m.backs(to_home, 90.0, Some(to_home), false, 0));
    m.foe_at = Some(2 * SEC);
    assert!(m.backs(to_foe, 90.0, Some(to_home), true, 2 * SEC));
    assert!(m.backs(to_foe + 0.8, 90.0, Some(to_home), false, 4 * SEC));
}

/// Two reasons to go two ways, each there for some seconds only. In 60 matches vehicles were
/// told 2,384 times to turn round again within six seconds, up to twelve times in a row, and
/// stood there turning.
#[test]
fn bug602_a_vehicle_does_something_with_a_turn_before_the_next() {
    type Scene = (&'static str, fn(u64, &mut PlayerObservation));
    // Out of sight for `n` seconds now.
    fn unseen(o: &mut PlayerObservation, k: usize, n: u64) {
        o.enemies[k].ticks_since_seen = n * SEC;
    }
    let scenes: [Scene; 4] = [
        ("an enemy in sight now and then", |s, o| {
            unseen(o, 0, (s % 7).saturating_sub(1));
            o.enemies.truncate(1);
        }),
        ("two enemies show up by turns", |s, o| {
            unseen(o, 0, (s % 8).saturating_sub(3));
            unseen(o, 1, ((s + 4) % 8).saturating_sub(3));
        }),
        ("two squads fight by turns", |s, o| {
            o.enemies.clear();
            o.own_squads[1].in_combat = s % 6 < 3;
            o.own_squads[2].in_combat = s % 6 >= 3;
        }),
        ("two squads as good as each other", |s, o| {
            o.enemies.clear();
            o.own_squads[1].in_combat = false;
            // They walk about: now the one is nearer, now the other.
            let step = if s % 20 < 10 { 4.0 } else { -4.0 };
            o.own_squads[1].z = -62.0 + step;
            o.own_squads[2].z = 62.0 + step;
        }),
    ];
    let mut obs = bare(Faction::Wehrmacht);
    let mut left = riflemen(10, -8.0, -62.0);
    left.in_combat = true;
    obs.own_squads = vec![
        squad(20, SquadRole::LightTank, 0.0, 0.0),
        left,
        riflemen(11, -8.0, 62.0),
    ];
    obs.enemies = vec![
        foe(900, SquadRole::LineInfantry, 12.0, 88.0),
        foe(901, SquadRole::LineInfantry, 12.0, -88.0),
    ];
    for (name, now) in scenes {
        for nose in [0.0, 1.6, 3.1] {
            let mut ai = level(10);
            let mut tank = Tank::new(nose);
            let mut o = obs.clone();
            o.m85.hulls = vec![hull(nose)];
            for secs in 0..60 {
                o.tick = obs.tick + secs * SEC;
                o.enemies.clone_from(&obs.enemies);
                now(secs, &mut o);
                tank.told(&drives(&mut ai, &o).0);
                tank.drives_a_second(&mut o);
            }
            let here = (o.own_squads[0].x, o.own_squads[0].z);
            assert!(
                here.1.abs() > 40.0,
                "{name}, nose {nose}: it got to {here:?} and turned {:.1} rad",
                tank.turned
            );
            assert!(
                tank.turned < 7.0,
                "{name}, nose {nose}: turned {:.1} rad",
                tank.turned
            );
        }
    }

    // Whatever it was told, it gets away from riflemen at once.
    let mut ai = level(10);
    let mut o = obs.clone();
    o.m85.hulls = vec![hull(3.1)];
    o.enemies.truncate(1);
    let (cmds, _) = drives(&mut ai, &o);
    assert!(sent_to(&cmds, 20).is_some_and(|to| to.1 > 20.0), "{cmds:?}");
    let mut o = later(&o, 2);
    o.own_squads[0].idle = false;
    o.enemies = vec![foe(902, SquadRole::LineInfantry, 0.0, 10.0)];
    let (cmds, _) = drives(&mut ai, &o);
    assert!(
        matches!(cmds[..], [SimCommand::ReverseMove { z, .. }] if z < -5.0),
        "{cmds:?}"
    );
}

/// It stays with the squad it followed until another is the better one by far, and turns right
/// round again only when it has had eight seconds for the last turn.
#[test]
fn bug602_a_vehicle_keeps_to_its_squad_and_to_its_turn() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![
        squad(20, SquadRole::LightTank, 0.0, 0.0),
        riflemen(10, -8.0, -62.0),
        riflemen(11, -8.0, 66.0),
    ];
    obs.m85.hulls = vec![hull(0.0)];
    // It sets out for the squad behind it. `secs` later: is it sent to the one before it, or to
    // the first again?
    let sent = |secs: u64, now: fn(&mut PlayerObservation)| {
        let mut ai = level(10);
        let (first, _) = drives(&mut ai, &obs);
        assert!(
            sent_to(&first, 20).is_some_and(|to| to.1 < -20.0),
            "{first:?}"
        );
        let mut o = later(&obs, secs);
        o.own_squads[0].idle = false;
        now(&mut o);
        sent_to(&drives(&mut ai, &o).0, 20).map(|to| to.1 > 0.0)
    };
    assert_eq!(sent(9, |o| o.own_squads[2].z = 52.0), Some(false));
    assert_eq!(sent(9, |o| o.own_squads[2].z = 40.0), Some(true));
    let shows_up = |o: &mut PlayerObservation| {
        o.enemies = vec![foe(900, SquadRole::LightTank, 0.0, 60.0)];
    };
    assert_eq!((sent(3, shows_up), sent(9, shows_up)), (None, Some(true)));
}

#[test]
fn bug546_light_hulls_leave_an_anti_tank_guns_reach() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(20, SquadRole::ScoutVehicle, 0.0, 0.0)];
    obs.enemies = vec![foe(900, SquadRole::AtGun, 50.0, 0.0)];
    let (cmds, _) = drives(&mut level(10), &obs);
    let [SimCommand::ReverseMove { x, z, .. }] = cmds[..] else {
        panic!("in reverse: {cmds:?}");
    };
    assert!(gap((x, z), (50.0, 0.0)) >= 60.0);
    // A tank takes the hit, unless it is a light one too.
    obs.own_squads[0].role = SquadRole::LightTank;
    let backs_off = |obs: &PlayerObservation| {
        matches!(
            drives(&mut level(10), obs).0[..],
            [SimCommand::ReverseMove { .. }]
        )
    };
    assert!(!backs_off(&obs));
    obs.m85.light_hulls = vec![20];
    assert!(backs_off(&obs));
}

#[test]
fn bug546_vehicles_fight_beside_the_infantry_and_never_alone() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.own_squads = vec![squad(20, SquadRole::LightTank, -60.0, 0.0)];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 30.0, 0.0)];
    let (cmds, handled) = drives(&mut level(10), &obs);
    assert_eq!((cmds, handled), (Vec::new(), vec![20]), "nobody is there");
    // Riflemen fight him: it drives up to their side and stands off.
    let mut line = riflemen(10, 0.0, 0.0);
    line.in_combat = true;
    obs.own_squads.push(line);
    let (cmds, _) = drives(&mut level(10), &obs);
    let to = sent_to(&cmds, 20).expect("into the fight");
    assert!(
        (VEHICLE_STAND_M - 2.0..=VEHICLE_STAND_M + 2.0).contains(&gap(to, (30.0, 0.0))),
        "{to:?}"
    );
    assert!(to.0 < 10.0, "on our side of him");
    // Nobody to fight: behind the squad that is furthest forward.
    obs.enemies.clear();
    let (cmds, _) = drives(&mut level(10), &obs);
    let to = sent_to(&cmds, 20).expect("after the infantry");
    assert!(gap(to, (0.0, 0.0)) < 16.0 && to.0 < 0.0, "{to:?}");
}

/// Level 15+: a heavy hit or a hull nearly gone, and it hides behind its smoke.
#[test]
fn bug546_smoke_covers_the_way_back_from_level_fifteen() {
    let smokes = |n: u8, hp: f32| {
        let mut obs = bare(Faction::Wehrmacht);
        let mut tank = squad(20, SquadRole::LightTank, 0.0, 0.0);
        tank.hp_ratio = hp;
        tank.in_combat = true;
        obs.own_squads = vec![tank];
        obs.enemies = vec![foe(900, SquadRole::AtGun, 45.0, 0.0)];
        drives(&mut level(n), &obs)
            .0
            .contains(&SimCommand::PopVehicleSmoke { squad_id: 20 })
    };
    assert!(smokes(15, 0.3) && smokes(20, 0.3));
    assert!(!smokes(15, 0.8) && !smokes(10, 0.3));
}

/// BUG-552: a push needs a vehicle and two to one, takes a vehicle along that only follows the
/// infantry, and waits no longer than a quarter of a minute for the last man.
#[test]
fn bug552_a_push_needs_armour_and_odds_and_does_not_wait_long() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![point(3, PointKind::Victory, 60.0, 0.0, Some(1))];
    obs.own_squads = vec![
        riflemen(1, -20.0, -6.0),
        riflemen(2, -20.0, 6.0),
        riflemen(3, -24.0, 0.0),
        riflemen(4, -26.0, 9.0),
    ];
    obs.enemies = vec![foe(900, SquadRole::LineInfantry, 64.0, 0.0)];
    let plan = |obs: &PlayerObservation| {
        let mut ai = level(15);
        ai.decide(obs);
        ai.active_push().map(|p| p.members.clone())
    };
    assert_eq!(plan(&obs), None, "riflemen go squad by squad");
    obs.own_squads
        .push(squad(20, SquadRole::LightTank, -30.0, 0.0));
    assert!(plan(&obs).is_some_and(|m| m.contains(&20)));
    let mut strong = obs.clone();
    strong
        .enemies
        .extend((1..4).map(|i| foe(900 + i, SquadRole::MachineGun, 60.0, 5.0 * i as f32)));
    assert_eq!(plan(&strong), None, "one to one");

    let mut ai = level(15);
    ai.decide(&obs);
    let phase = |ai: &mut TacticalAiController, secs: u64| {
        // Nobody gets anywhere near the meeting place.
        ai.decide(&later(&obs, secs));
        ai.active_push().map(|p| p.phase)
    };
    assert_eq!(phase(&mut ai, 10), Some(PushPhase::Staging));
    assert_eq!(phase(&mut ai, 17), Some(PushPhase::Assault));
}

// ---- BUG-550 and BUG-551: nobody dances --------------------------------------------------------

#[test]
fn bug550_men_who_crawl_keep_to_the_way_they_were_sent() {
    let mut obs = bare(Faction::Soviet);
    let mut sq = riflemen(10, 0.0, 0.0);
    sq.suppression = 0.4;
    sq.idle = false;
    obs.own_squads = vec![sq];
    let think = |m85: &mut AiM85, obs: &PlayerObservation, to: (f32, f32), free: bool| {
        let mut cmds = vec![go(10, to.0, to.1)];
        crawl_on(m85, obs, &mut cmds, |_| free);
        !cmds.is_empty()
    };
    let mut m85 = AiM85::default();
    assert!(think(&mut m85, &obs, (6.0, 0.0), false), "off it crawls");
    // Five metres and a second: it gets there first.
    for secs in 1..=5 {
        let mut o = later(&obs, secs);
        o.own_squads[0].x = 0.8 * secs as f32;
        assert!(!think(&mut m85, &o, (-6.0, 0.0), false), "after {secs} s");
        assert!(
            think(&mut m85.clone(), &o, (6.5, 0.5), false),
            "the same way"
        );
        assert!(
            think(&mut m85.clone(), &o, (-6.0, 0.0), true),
            "for its life"
        );
    }
    // There: now it may go elsewhere.
    let mut there = later(&obs, 6);
    there.own_squads[0].x = 5.0;
    assert!(think(&mut m85, &there, (-6.0, 0.0), false));

    // A far goal holds it for four seconds only.
    let mut m85 = AiM85::default();
    assert!(think(&mut m85, &obs, (40.0, 0.0), false));
    assert!(!think(&mut m85, &later(&obs, 3), (-6.0, 0.0), false));
    assert!(think(&mut m85, &later(&obs, 5), (-6.0, 0.0), false));

    // At suppression 0.17 the men are still down (they get up at 0.15), and the AI is told.
    let mut m85 = AiM85::default();
    think(&mut m85, &obs, (6.0, 0.0), false);
    let mut low = later(&obs, 1);
    low.own_squads[0].suppression = 0.17;
    assert!(
        think(&mut m85.clone(), &low, (-6.0, 0.0), false),
        "on its feet"
    );
    low.m85.crawling = vec![10];
    assert!(!think(&mut m85, &low, (-6.0, 0.0), false), "still down");

    // In a whole think: the machine gun's victims crawl on, whatever cover the next rule has.
    obs.enemies = vec![foe(900, SquadRole::MachineGun, 28.0, 0.0)];
    let thinks = |crawls: Option<((f32, f32), u64)>| {
        let mut ai = with_cover(level(10), &[(-6.0, 0.0, 2)]);
        ai.m85.crawls.extend(crawls.map(|c| (10, c)));
        sent_to(&ai.decide(&obs), 10)
    };
    assert!(
        thinks(None).is_some_and(|to| to.0 < 0.0),
        "{:?}",
        thinks(None)
    );
    assert_eq!(thinks(Some(((6.0, 0.0), obs.tick + 2 * SEC))), None);
}

/// Caught by fire a few steps before the cover it was sent to, a squad goes on there: the rule
/// for suppressed squads had other cover for it, back the way it came.
#[test]
fn bug550_a_squad_caught_on_its_way_into_cover_goes_on_there() {
    let mut obs = bare(Faction::British);
    let mut sq = riflemen(10, 0.0, 0.0);
    sq.idle = false;
    obs.own_squads = vec![sq];
    // Three seconds after `sent` the squad has made four metres and lies down; the next rule
    // sends it `back`.
    let goes_on = |sent: SimCommand| {
        let mut m85 = AiM85::default();
        m85.note(&obs, &[sent]);
        let mut caught = later(&obs, 3);
        caught.own_squads[0].x = 4.0;
        caught.own_squads[0].suppression = 0.4;
        let mut cmds = vec![go(10, 1.5, 0.0)];
        crawl_on(&mut m85, &caught, &mut cmds, |_| false);
        cmds.is_empty()
    };
    let cover = |x: f32| SimCommand::Move {
        squad_id: 10,
        x,
        z: 0.0,
        facing: Some(1.6),
    };
    assert!(goes_on(cover(12.0)), "eight metres more");
    assert!(!goes_on(cover(16.0)), "too far to crawl");
    assert!(!goes_on(cover(5.0)), "as good as there");
    assert!(!goes_on(go(10, 12.0, 0.0)), "no cover there");
}

/// The sim tells the AI which of its squads crawl, from its own suppression state.
#[test]
fn bug550_the_observation_lists_who_crawls() {
    let mut w = world(Faction::Soviet);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    for (level, down) in [(0.17, false), (0.22, true), (0.17, true), (0.14, false)] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.suppression = level;
        sq.refresh_suppression_status();
        let seen = w.observe(0).m85.crawling.contains(&id);
        assert_eq!(seen, down, "at {level}");
        assert_eq!(w.squads[&id].is_suppressed(), down, "at {level}");
    }
}

#[test]
fn bug551_no_two_rules_walk_a_squad_to_and_fro() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
    // Two rules want the squad to go east and west in turn, a second apart.
    let mut m85 = AiM85::default();
    let mut think = |secs: u64, x: f32, free: bool| {
        let o = later(&obs, secs);
        let mut cmds = vec![
            go(10, x, 0.0),
            SimCommand::Queued(Box::new(go(10, x, 10.0))),
        ];
        settle(&m85, &o, &mut cmds, |_| free);
        m85.note(&o, &cmds);
        !cmds.is_empty()
    };
    assert!(think(0, 20.0, false));
    assert!(think(1, -20.0, false), "round once");
    assert!(think(2, 20.0, false), "and back");
    assert!(!think(3, -20.0, false), "a third time: it carries on");
    assert!(think(4, 25.0, false), "the way it is going");
    assert!(!think(5, -20.0, false));
    assert!(think(6, -20.0, true), "for its life");
    assert!(!think(7, 20.0, false));
    assert!(think(15, 20.0, false), "eight seconds on it may");

    // In a whole think: a squad turned round twice of late goes on east, past the flag it
    // would take in the west.
    obs.points = vec![point(1, PointKind::Victory, -30.0, 0.0, None)];
    let takes = |turned: bool| {
        let mut ai = level(10);
        if turned {
            let turns = [Some(obs.tick - 3 * SEC), Some(obs.tick - SEC)];
            let way = (1.0, 0.0);
            ai.m85.headings.insert(
                10,
                Heading {
                    way,
                    turns,
                    cover: None,
                },
            );
        }
        ai.decide(&obs).contains(&SimCommand::Capture {
            squad_id: 10,
            point_id: 1,
        })
    };
    assert!(takes(false));
    assert!(!takes(true));
}

#[test]
fn bug622_a_way_round_once_taken_is_walked() {
    let mut obs = bare(Faction::Soviet);
    obs.own_squads = vec![riflemen(10, 0.0, 0.0)];
    obs.own_squads[0].idle = false;
    let round = |x: f32| {
        vec![
            go(10, -12.0, 0.0),
            SimCommand::Queued(Box::new(go(10, x, 0.0))),
        ]
    };
    let mut m85 = AiM85::default();
    let mut think = |secs: u64, at: f32, idle: bool, free: bool, cmds: &[SimCommand]| {
        let mut o = later(&obs, secs);
        o.own_squads[0].x = at;
        o.own_squads[0].idle = idle;
        let mut cmds = cmds.to_vec();
        keep_the_way_round(&mut m85, &o, &mut cmds, |_| free);
        cmds.len()
    };
    let straight = [go(10, 20.0, 0.0)];
    assert_eq!(think(0, 0.0, false, false, &straight), 1);
    assert_eq!(think(1, 0.0, false, false, &round(20.0)), 2, "round a gun");
    assert_eq!(think(2, -2.0, false, false, &straight), 0, "it goes on");
    assert_eq!(think(3, -4.0, false, false, &round(20.0)), 2);
    assert_eq!(think(8, -4.5, false, false, &straight), 0);
    assert_eq!(think(9, -4.5, false, false, &straight), 1, "no nearer");
    // One who has gone round, who has another goal, who stands about or runs for his life.
    for (at, idle, free, x) in [
        (-7.0, false, false, 20.0),
        (-2.0, false, false, 25.0),
        (-2.0, true, false, 20.0),
        (-2.0, false, true, 20.0),
    ] {
        assert_eq!(think(20, 0.0, false, false, &round(20.0)), 2);
        assert_eq!(think(21, at, idle, free, &[go(10, x, 0.0)]), 1, "{at} {x}");
        assert_eq!(think(22, -2.0, false, false, &straight), 1, "that is over");
    }

    // Past the point it was sent by, or sent at somebody meanwhile, it may turn round.
    think(40, 0.0, false, false, &round(20.0));
    assert_eq!(think(41, -11.0, false, false, &[]), 0, "past it");
    assert_eq!(think(44, 5.0, false, false, &straight), 1);
    think(50, 0.0, false, false, &round(20.0));
    let attack = SimCommand::AttackSquad {
        squad_id: 10,
        target_id: 20,
    };
    assert_eq!(think(51, -2.0, false, false, &[attack]), 1);
    assert_eq!(think(52, -2.0, false, false, &straight), 1);
    // An attack-move to the flag and the flag behind it are no way round.
    let both = [go(10, 20.0, 0.0), round(20.0)[1].clone()];
    assert_eq!(think(60, 0.0, false, false, &both), 2);
    assert_eq!(think(61, 0.0, false, false, &straight), 1);
    // They are the straight way, though, for one under way round something. What is done on
    // the way stays, and changes nothing.
    let oorah = SimCommand::ActivateOorah { squad_id: 10 };
    let mut with = round(20.0);
    with.insert(0, oorah.clone());
    assert_eq!(think(62, 0.0, false, false, &with), 3);
    assert_eq!(
        think(63, 0.0, false, false, std::slice::from_ref(&oorah)),
        1
    );
    assert_eq!(think(64, 0.0, false, false, &both), 0);
    assert_eq!(
        think(65, 0.0, false, false, &[oorah, straight[0].clone()]),
        1
    );
    assert_eq!(think(66, 0.0, false, false, &straight), 0);
    // Round a mine on the way round a gun: the goal is the last place of all, and it is not
    // round before it has passed the place before that.
    let mut twice = round(-30.0);
    twice.push(round(20.0)[1].clone());
    assert_eq!(think(70, 0.0, false, false, &twice), 3);
    assert_eq!(think(71, -12.0, false, false, &straight), 0);
    assert_eq!(think(72, -29.0, false, false, &straight), 1);
    // A long way round is left after fifteen seconds.
    assert_eq!(think(80, 45.0, false, false, &round(20.0)), 2);
    for (secs, left) in [(5, 0), (10, 0), (14, 0), (15, 1)] {
        let at = 45.0 - 3.0 * secs as f32;
        assert_eq!(think(80 + secs, at, false, false, &straight), left);
    }
    // One who fights somebody by now is not on that way.
    think(100, 0.0, false, false, &round(20.0));
    let mut o = later(&obs, 101);
    o.own_squads[0].order = OrderKind::AttackSquad(20);
    let mut cmds = straight.to_vec();
    keep_the_way_round(&mut m85, &o, &mut cmds, |_| false);
    assert_eq!(cmds.len(), 1);

    // In a whole think: men on their way under a machine gun's fire are ordered anew every
    // time, those under way round it are not when that is straight to the same place.
    obs.points = vec![point(1, PointKind::Victory, 30.0, 0.0, None)];
    obs.enemies = vec![foe(20, SquadRole::MachineGun, 34.0, 0.0)];
    obs.own_squads[0].suppression = 0.25;
    let sent = |round: Option<(f32, f32)>| {
        let mut ai = level(10);
        if let Some(goal) = round {
            let (via, at) = ((0.0, -40.0), obs.tick);
            let round = WayRound {
                goal,
                via,
                at,
                nearest: (40.0, at),
            };
            ai.m85.rounds.insert(10, round);
        }
        let cmds = ai.decide(&obs);
        let mut own = cmds.iter().filter(|c| c.squad_id() == Some(10));
        own.find_map(|c| crate::ai_snares_and_mines::walk_target(&obs, c))
    };
    let goal = sent(None);
    assert!(goal.is_some());
    assert_eq!(sent(goal), None);
    assert_eq!(sent(Some((-30.0, 30.0))), goal);
}

#[test]
fn bug622_who_has_gone_round_is_not_sent_back() {
    // A machine gun covers the straight way to the flag.
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![point(7, PointKind::Victory, 50.0, -40.0, None)];
    obs.own_squads = vec![riflemen(10, -50.0, -40.0)];
    obs.enemies = vec![foe(20, SquadRole::MachineGun, 0.0, 0.0)];
    let goal = (50.0, -40.0);
    let sent = |ai: &mut TacticalAiController, obs: &PlayerObservation| {
        let cmds = ai.decide(obs);
        cmds.iter().find_map(|c| match *c {
            SimCommand::Move {
                squad_id: 10, x, z, ..
            } => Some((x, z)),
            _ => None,
        })
    };
    let mut ai = level(10);
    let via = sent(&mut ai, &obs).expect("a way round");
    let r = ai.m85.rounds[&10];
    assert_eq!((r.via, r.goal), (via, goal));
    assert!(ai.m85.passed.is_empty());

    // Close to that place it has gone round: what stands beside it is no way round either.
    let mut there = later(&obs, 2);
    (there.own_squads[0].x, there.own_squads[0].z) = (via.0 + 4.0, via.1);
    there.own_squads[0].idle = false;
    let mut cmds = Vec::new();
    keep_the_way_round(&mut ai.m85, &there, &mut cmds, |_| false);
    assert!(ai.m85.rounds.is_empty());
    for (dx, x, gone) in [
        (0.0, 50.0, true),
        (8.0, 50.0, true),
        (20.0, 50.0, false),
        (0.0, 44.0, true),
        (0.0, 30.0, false),
    ] {
        let by = (via.0 + dx, via.1);
        assert_eq!(ai.m85.gone_round(10, by, (x, -40.0)), gone, "{dx} {x}");
    }

    // A mine on its way from there to the flag changes nothing about that.
    let mut cmds = vec![
        go(10, via.0 + 15.0, via.1),
        SimCommand::Queued(Box::new(go(10, goal.0, goal.1))),
    ];
    let o = later(&there, 1);
    keep_the_way_round(&mut ai.m85, &o, &mut cmds, |_| false);
    assert_eq!(cmds.len(), 2);
    assert!(ai.m85.rounds.contains_key(&10));
    assert!(ai.m85.gone_round(10, via, goal));
    // Its way home does.
    let mut home = later(&there, 2);
    home.own_squads[0].retreating = true;
    keep_the_way_round(&mut ai.m85, &home, &mut Vec::new(), |_| false);
    assert!(!ai.m85.gone_round(10, via, goal));

    // A place nobody can reach: it comes to nine metres of it and no nearer.
    let mut m85 = AiM85::default();
    for secs in 0..12 {
        let mut o = later(&obs, secs);
        let left = 9.0 + (4.0 - secs as f32).max(0.0) * 3.0;
        (o.own_squads[0].x, o.own_squads[0].z) = (via.0 - left, via.1);
        o.own_squads[0].idle = false;
        let mut cmds = vec![
            go(10, via.0, via.1),
            SimCommand::Queued(Box::new(go(10, goal.0, goal.1))),
        ];
        keep_the_way_round(&mut m85, &o, &mut cmds, |_| false);
        assert_eq!(m85.gone_round(10, via, goal), secs >= 10, "after {secs} s");
    }

    // A whole think: not sent there again for fifteen seconds, then it may be.
    let again = |secs: u64| {
        let mut ai = level(10);
        let at = obs.tick;
        let round = WayRound {
            goal,
            via,
            at,
            nearest: (4.0, at),
        };
        ai.m85.passed.insert(10, round);
        let o = later(&obs, secs);
        keep_the_way_round(&mut ai.m85, &o, &mut Vec::new(), |_| false);
        sent(&mut ai, &o)
    };
    assert_ne!(again(3), Some(via));
    assert_eq!(again(16), Some(via));
}

// ---- BUG-558: flamethrowers -------------------------------------------------------------------

/// An enemy squad in a house.
fn garrison(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedEnemy {
    ObservedEnemy {
        garrisoned: true,
        ..foe(id, role, x, z)
    }
}

#[test]
fn bug558_one_flamethrower_once_the_enemy_sits_in_a_house() {
    let mut obs = bare(Faction::Soviet);
    obs.resources.munitions = 200.0;
    obs.own_squads = vec![
        squad(20, SquadRole::Pioneer, -60.0, 0.0),
        squad(21, SquadRole::Pioneer, -100.0, 0.0),
    ];
    obs.m85.arms = vec![
        offer(20, SquadUpgrade::Flamethrower, 60.0),
        offer(21, SquadUpgrade::Flamethrower, 60.0),
    ];
    let bought = |obs: &PlayerObservation| match arm(&mut AiM85::default(), obs, 0) {
        Some(SimCommand::UpgradeSquad { squad_id, .. }) => Some(squad_id),
        _ => None,
    };
    obs.enemies = vec![foe(90, SquadRole::LineInfantry, 0.0, 0.0)];
    assert_eq!(bought(&obs), None, "nobody sits in a house");
    obs.enemies = vec![garrison(90, SquadRole::MachineGun, 0.0, 0.0)];
    assert_eq!(bought(&obs), None, "a machine gun cuts them down first");
    obs.enemies = vec![garrison(90, SquadRole::LineInfantry, 0.0, 0.0)];
    assert_eq!(bought(&obs), Some(20), "the squad nearest to the house");
    obs.enemies[0].ticks_since_seen = 1;
    assert_eq!(bought(&obs), None, "nobody sees him there now");
    obs.enemies[0].ticks_since_seen = 0;
    obs.m85.flamers = vec![21];
    assert_eq!(bought(&obs), None, "one is enough");
}

#[test]
fn bug558_the_flamethrower_goes_in_beside_two_rifle_squads() {
    let mut obs = bare(Faction::Soviet);
    obs.enemies = vec![garrison(90, SquadRole::LineInfantry, 0.0, 0.0)];
    obs.own_squads = vec![
        squad(20, SquadRole::Pioneer, -45.0, 0.0),
        riflemen(10, -28.0, 6.0),
        riflemen(11, -28.0, -6.0),
    ];
    obs.m85.flamers = vec![20];
    let sent = |obs: &PlayerObservation, holders: &[u32]| {
        let mut cmds = vec![go(20, -80.0, 0.0)];
        burn_them_out(obs, holders, &mut cmds);
        cmds
    };
    let attack = vec![SimCommand::AttackSquad {
        squad_id: 20,
        target_id: 90,
    }];
    let stays = vec![go(20, -80.0, 0.0)];
    assert_eq!(sent(&obs, &[]), attack);
    let cmds = level(10).decide(&obs);
    assert!(cmds.contains(&attack[0]), "in a whole think: {cmds:?}");
    assert_eq!(sent(&obs, &[20]), stays, "it holds a flag");
    // One rifle squad beside it is not enough to begin with, but enough to stay at it.
    let mut one = obs.clone();
    one.own_squads[2].x = -90.0;
    assert_eq!(sent(&one, &[]), stays);
    one.own_squads[0].order = OrderKind::AttackSquad(90);
    assert_eq!(sent(&one, &[]), vec![], "nothing calls it back");
    one.own_squads[0].hp_ratio = 0.4;
    assert_eq!(sent(&one, &[]), stays, "too few left");
    // Not at a machine gun, not across the map, not at somebody in the open, not crawling.
    for change in [
        |o: &mut PlayerObservation| o.enemies[0].role = SquadRole::MachineGun,
        |o: &mut PlayerObservation| o.own_squads[0].x = -90.0,
        |o: &mut PlayerObservation| o.enemies[0].garrisoned = false,
        |o: &mut PlayerObservation| o.own_squads[0].suppression = 0.3,
        |o: &mut PlayerObservation| o.own_squads[0].hp_ratio = 0.6,
    ] {
        let mut o = obs.clone();
        change(&mut o);
        assert_eq!(sent(&o, &[]), stays);
    }
}

// ---- BUG-553: the bank ------------------------------------------------------------------------

#[test]
fn bug553_every_order_of_a_think_is_billed() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.resources.manpower = 1000.0;
    obs.resources.munitions = 300.0;
    obs.resources.fuel = 200.0;
    obs.own_squads = vec![riflemen(10, -100.0, 0.0)];
    obs.m85.refills = vec![Refill {
        squad: 10,
        price: 30.0,
    }];
    obs.m85.arms = vec![offer(10, SquadUpgrade::Mg42Lmg, 60.0)];
    let army = Faction::Wehrmacht;
    let mut purse = Purse::new(&obs, army);
    let mut cmds = Vec::new();
    let mut bill = |cmd: SimCommand, (mp, mun, fuel): (f32, f32, f32)| {
        let was = purse.after(&cmds).resources.clone();
        cmds.push(cmd.clone());
        let now = purse.after(&cmds).resources.clone();
        let paid = (
            was.manpower - now.manpower,
            was.munitions - now.munitions,
            was.fuel - now.fuel,
        );
        assert!(
            (paid.0 - mp).abs() < 0.01
                && (paid.1 - mun).abs() < 0.01
                && (paid.2 - fuel).abs() < 0.01,
            "{cmd:?}: {paid:?}, not {:?}",
            (mp, mun, fuel)
        );
        // Looking twice does not cost twice.
        assert_eq!(purse.after(&cmds).resources.manpower, now.manpower);
    };
    bill(SimCommand::Reinforce { squad_id: 10 }, (30.0, 0.0, 0.0));
    let role = SquadRole::LineInfantry;
    bill(
        SimCommand::Produce { role },
        crate::ai::unit_cost(&obs, role),
    );
    let kind = BuildingKind::SupportDepot;
    let (mp, fuel) = crate::building_cost_for_faction(army, kind);
    let site = SimCommand::BuildStructure {
        kind,
        x: -90.0,
        z: 20.0,
    };
    bill(site, (mp, 0.0, fuel));
    let car = SimCommand::ProduceRetail {
        sbps: "scoutcar_sdkfz222_mp".to_string(),
    };
    bill(car, (200.0, 0.0, 30.0));
    let lmg = SimCommand::UpgradeSquad {
        squad_id: 10,
        upgrade: SquadUpgrade::Mg42Lmg,
    };
    bill(lmg, (0.0, 60.0, 0.0));
    bill(
        SimCommand::ThrowGrenade {
            squad_id: 10,
            x: 0.0,
            z: 0.0,
        },
        (0.0, 30.0, 0.0),
    );
    bill(go(10, 5.0, 5.0), (0.0, 0.0, 0.0));
    let left = purse.after(&cmds).resources.manpower;
    purse.keep(150.0);
    assert_eq!(purse.after(&cmds).resources.manpower, left - 150.0);
}

/// One light vehicle in seven was refused for the price of a soldier ordered a moment before,
/// and not ordered again for six minutes.
#[test]
fn bug553_no_vehicle_is_ordered_with_money_that_is_spent() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.built_structures = vec![BuildingKind::Barracks, BuildingKind::SupportDepot];
    obs.resources.fuel = 35.0;
    obs.own_squads = vec![squad(1, SquadRole::Pioneer, -60.0, 0.0)];
    for i in 0..3 {
        let mut sq = riflemen(10 + i, -100.0, 5.0 * i as f32);
        sq.models = 3;
        sq.hp_ratio = 0.75;
        obs.own_squads.push(sq);
        obs.m85.refills.push(Refill {
            squad: 10 + i,
            price: 30.0,
        });
    }
    let car = SimCommand::ProduceRetail {
        sbps: "scoutcar_sdkfz222_mp".to_string(),
    };
    let mut ai = level(10);
    obs.resources.manpower = 240.0;
    let cmds = ai.decide(&obs);
    let men = cmds
        .iter()
        .filter(|c| matches!(c, SimCommand::Reinforce { .. }))
        .count();
    assert_eq!(men, 3);
    assert!(!cmds.contains(&car), "with 150 left: {cmds:?}");
    // Two seconds later the money is there, and so is the order.
    let mut o = later(&obs, 2);
    o.m85.refills.clear();
    o.resources.manpower = 225.0;
    assert!(ai.decide(&o).contains(&car));
}

/// A Wehrmacht army whose last engineers had died founded a Motor Pool nobody could build,
/// was refused new Pioneers for want of that money, and began again every second.
#[test]
fn bug553_without_engineers_nothing_is_founded_and_engineers_are_trained() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.built_structures = vec![BuildingKind::Barracks];
    obs.faction_techs = vec![FactionTech::BattlePhase1];
    obs.resources.manpower = 260.0;
    obs.resources.fuel = 90.0;
    obs.own_squads = (0..3).map(|i| riflemen(10 + i, -40.0, 0.0)).collect();
    let founds = |cmds: &[SimCommand]| {
        cmds.iter()
            .any(|c| matches!(c, SimCommand::BuildStructure { .. }))
    };
    let cmds = level(10).decide(&obs);
    assert!(!founds(&cmds), "{cmds:?}");
    assert!(
        cmds.contains(&SimCommand::Produce {
            role: SquadRole::Pioneer
        }),
        "{cmds:?}"
    );
    obs.own_squads
        .push(squad(1, SquadRole::Pioneer, -90.0, 0.0));
    let cmds = level(10).decide(&obs);
    assert!(founds(&cmds), "with somebody to build it: {cmds:?}");
}

/// `refills` lists the squads the sim gives a man, at the price it asks, and no others.
#[test]
fn bug553_a_refill_on_the_list_is_one_the_sim_delivers() {
    for faction in FACTIONS {
        let mut w = world(faction);
        w.step();
        let hq = (w.players[0].hq_x, w.players[0].hq_z);
        w.players[0].popcap_max = 200;
        let mut ids = Vec::new();
        for (i, role) in [
            SquadRole::LineInfantry,
            SquadRole::Pioneer,
            SquadRole::MachineGun,
            SquadRole::LineInfantry,
            SquadRole::LineInfantry,
        ]
        .into_iter()
        .enumerate()
        {
            let id = w.spawn_squad(0, role).expect("a squad");
            // The last one is out in the field, the last but one is whole.
            let x = if i == 4 { 0.0 } else { hq.0 + 9.0 };
            gameplay_tests::place(&mut w, id, x, hq.1 + 5.0 * i as f32 - 8.0);
            if i != 3 {
                let sq = w.squads.get_mut(&id).unwrap();
                let dead = sq.models as usize - 1;
                sq.model_hps[dead] = 0.0;
                sq.models -= 1;
                sq.model_hps.truncate(dead);
            }
            ids.push(id);
        }
        let list = w.observe(0).m85.refills;
        let listed: Vec<SquadId> = list.iter().map(|r| r.squad).collect();
        assert_eq!(listed, ids[..3], "{faction:?}");
        for r in list {
            w.players[0].resources.manpower = 500.0;
            w.apply_commands(0, &[SimCommand::Reinforce { squad_id: r.squad }]);
            let paid = 500.0 - w.players[0].resources.manpower;
            assert!(
                (paid - r.price).abs() < 0.01 && paid > 0.0,
                "{faction:?}: {paid} for a man listed at {}",
                r.price
            );
        }
        // The men are on their way: nobody is asked for twice.
        assert_eq!(w.observe(0).m85.refills, [], "{faction:?}");
    }
}
