//! Milestone 86 tests: the named AI rules one by one. What each is worth over whole matches
//! is measured with `poz2 ai-rubric` (`docs/bug-log.md`).
use poz2_map::portable_math::PortableMath;
use crate::ai_ladder::{
    AiM86, Card, Posture, RULES, Rule, RuleSet, SEC, SeenWork, gun_too_many, slips_of,
};
use crate::ai_ladder_tactics::Desk;
use crate::ai_objectives::{AiM85, Clock};
use crate::ai_observed_match::{Battery, GunPose};
use crate::ai_spending::Refill;
use crate::ai_observed_enemies::{OwnKit, SeenEnemy, UnitTag};
use crate::squad_kits::{AbilityArchetype as A, AbilityTargetMode as Aim};
use crate::{
    ArmyStatsDb, CoverLevel, Faction, FieldDefenseKind, MatchSetup, ObservedEnemy, ObservedPoint,
    ObservedSalvage, ObservedSquad, OrderKind, PlayerController, PlayerObservation, PointKind,
    SimCommand, SimWorld, SquadRole, TacticalAiController, gameplay_tests,
};

// ---- helpers ------------------------------------------------------------------------

pub(super) fn world(players: Vec<(u8, Faction)>) -> SimWorld {
    SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 86, players },
    )
}

/// Minute eight, nobody and nothing about, the own HQ far to the west.
pub(super) fn bare(army: Faction) -> PlayerObservation {
    let mut obs = world(vec![(0, army), (1, Faction::Wehrmacht)]).observe(0);
    obs.own_squads.clear();
    obs.enemies.clear();
    obs.points.clear();
    obs.incoming_hazards.clear();
    obs.m85 = Default::default();
    obs.m68b.enemies.clear();
    obs.m68b.own.clear();
    obs.m60 = Default::default();
    obs.m66.anti_tank.clear();
    obs.tick = 480 * SEC;
    obs.hq = (-110.0, 0.0);
    obs.map_half_extent = (160.0, 160.0);
    obs.resources.manpower = 400.0;
    obs.resources.munitions = 200.0;
    obs
}

pub(super) fn squad(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedSquad {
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

/// Own squad `s` on the field, with a weapon that reaches 60 m.
pub(super) fn field(obs: &mut PlayerObservation, s: ObservedSquad) {
    obs.m68b.own.push(OwnKit {
        squad_id: s.id,
        tag: UnitTag::Other,
        vet_level: 0,
        grenade: None,
        barrage_cd: 0.0,
        can_crush: false,
        range: 60.0,
    });
    obs.own_squads.push(s);
}

/// An enemy in plain sight, driving or walking along `heading` at `speed`.
pub(super) fn foe(
    obs: &mut PlayerObservation,
    id: u32,
    role: SquadRole,
    at: (f32, f32),
    way: (f32, f32),
) {
    let (heading, speed) = way;
    obs.enemies.push(ObservedEnemy {
        squad_id: id,
        owner: 1,
        role,
        x: at.0,
        z: at.1,
        models: 4,
        ticks_since_seen: 0,
        garrisoned: false,
    });
    obs.m68b.enemies.push(SeenEnemy {
        squad_id: id,
        owner: 1,
        role,
        tag: UnitTag::Other,
        x: at.0,
        z: at.1,
        hp_ratio: 1.0,
        models: 4,
        max_models: 4,
        retreating: false,
        pinned: false,
        suppressed: false,
        set_up: true,
        speed,
        heading,
    });
}

fn forget_enemies(obs: &mut PlayerObservation) {
    obs.enemies.clear();
    obs.m68b.enemies.clear();
}

/// An anti-tank gun at `(x, 0)` looking east, dug in.
pub(super) fn at_gun(obs: &mut PlayerObservation, id: u32, x: f32) {
    field(obs, squad(id, SquadRole::AtGun, x, 0.0));
    obs.m85.guns.push(GunPose {
        squad: id,
        facing: std::f32::consts::FRAC_PI_2,
        half_arc: 0.6,
        setup: 1.0,
        retreats: false,
    });
    obs.m66.anti_tank.push(id);
    obs.m60.ground_attackers.push((id, 60.0));
}

pub(super) fn point(
    id: u32,
    kind: PointKind,
    x: f32,
    owner: Option<u8>,
    progress: f32,
) -> ObservedPoint {
    ObservedPoint {
        id,
        kind,
        x,
        z: 0.0,
        owner_team: owner,
        capture_progress: progress,
        sector_id: 0,
    }
}

fn card(squad: u32, kind: A, aim: Aim, reach: f32) -> Card {
    Card {
        squad,
        stem: format!("{kind:?}"),
        kind,
        aim,
        reach,
        min: 0.0,
        munitions: 0.0,
        on: false,
    }
}

pub(super) fn playing(rule: Rule) -> AiM86 {
    AiM86 {
        rules: RuleSet::default().with(rule),
        level: 20,
        ..AiM86::default()
    }
}

/// One think of `ai`: its orders, and the squads it took.
pub(super) fn think(ai: &mut AiM86, obs: &PlayerObservation) -> Vec<SimCommand> {
    let mut m85 = AiM85::default();
    ai.survey(obs);
    m85.survey(obs);
    let (mut cmds, mut handled, mut reserved) = (Vec::new(), Vec::new(), Vec::new());
    let mut desk = Desk {
        munitions: obs.resources.munitions,
        manpower: obs.resources.manpower,
        cmds: &mut cmds,
        handled: &mut handled,
        reserved: &mut reserved,
    };
    ai.tactics(obs, &mut m85, &mut desk);
    cmds
}

/// Where the button `stem` was aimed.
fn pressed(cmds: &[SimCommand], kind: A) -> Option<(u32, (f32, f32), Option<u32>)> {
    cmds.iter().find_map(|c| match c {
        SimCommand::ActivateSquadAbility {
            squad_id,
            ability_stem,
            target_x,
            target_z,
            target_squad,
            ..
        } if *ability_stem == format!("{kind:?}") => {
            Some((*squad_id, (*target_x, *target_z), *target_squad))
        }
        _ => None,
    })
}

pub(super) fn gap(a: (f32, f32), b: (f32, f32)) -> f32 {
    crate::dist_sq(a.0, a.1, b.0, b.1).sqrt()
}

// ---- the rule book ------------------------------------------------------------------

#[test]
fn the_rule_table_is_in_order_and_every_key_finds_its_rule() {
    for (i, r) in RULES.iter().enumerate() {
        assert_eq!(r.rule as usize, i, "{}", r.key);
        assert_eq!(RuleSet::find(r.key), Some(r.rule));
        let plays = r.from >= 1 && r.from <= r.to && r.to <= 20;
        assert!(plays || r.is_off(), "{}", r.key);
        assert_eq!(
            r.is_off(),
            !(1..=20).any(|l| RuleSet::for_level(l).has(r.rule))
        );
    }
    let beginner = RuleSet::for_level(1);
    assert!(beginner.has(Rule::Slips));
    assert!(!beginner.has(Rule::GunAmbush));
    let expert = RuleSet::for_level(20);
    assert!(!expert.has(Rule::Slips));
    assert!(expert.has(Rule::GunAmbush) && expert.has(Rule::CasOffset));
}

#[test]
fn slips_grow_rarer_with_every_level() {
    for level in 1..4 {
        let (now, next) = (slips_of(level), slips_of(level + 1));
        assert!(now.late_secs > next.late_secs);
        assert!(now.idle > next.idle && now.base > next.base && now.engineers > next.engineers);
    }
}

#[test]
fn a_beginner_notices_a_beaten_squad_late() {
    let mut obs = bare(Faction::Soviet);
    let mut ai = AiM86 {
        level: 1,
        ..playing(Rule::Slips)
    };
    assert!(ai.sees_too_late(&obs, 7, true));
    obs.tick += 4 * SEC;
    assert!(ai.sees_too_late(&obs, 7, true));
    obs.tick += 2 * SEC;
    assert!(!ai.sees_too_late(&obs, 7, true), "five seconds are over");
    // An expert sees it at once.
    assert!(!playing(Rule::Camo).sees_too_late(&obs, 7, true));
}

// ---- smoke and shells ---------------------------------------------------------------

#[test]
fn a_mortar_blinds_the_machine_gun_that_pins_a_squad() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::Mortar, -40.0, 0.0));
    let mut men = squad(2, SquadRole::LineInfantry, 0.0, 0.0);
    men.suppression = 0.8;
    field(&mut obs, men);
    foe(&mut obs, 90, SquadRole::MachineGun, (30.0, 0.0), (0.0, 0.0));
    let button = card(1, A::BarrageSmoke, Aim::GroundPoint, 85.0);
    obs.m85.m86.hand.push(button);
    let mut ai = playing(Rule::SmokeGun);
    let (gun, at, _) = pressed(&think(&mut ai, &obs), A::BarrageSmoke).expect("smoke");
    assert_eq!(gun, 1);
    assert!(
        gap(at, (30.0, 0.0)) <= 5.0 && at.0 < 30.0,
        "in front of the gun: {at:?}"
    );
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), [], "once is enough for a while");
    // Nobody is pinned: no smoke.
    obs.own_squads[1].suppression = 0.0;
    assert_eq!(think(&mut playing(Rule::SmokeGun), &obs), []);
}

#[test]
fn a_flag_that_moves_with_nobody_in_sight_is_shelled() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::Mortar, -40.0, 0.0));
    obs.m85.batteries.push(Battery {
        squad: 1,
        range: 85.0,
        min: 10.0,
        munitions: 0.0,
    });
    obs.points
        .push(point(3, PointKind::Victory, 20.0, Some(0), 1.0));
    let mut ai = playing(Rule::CircleShell);
    assert_eq!(think(&mut ai, &obs), [], "a quiet flag");
    let mut shells = Vec::new();
    for progress in [0.95, 0.9, 0.85, 0.8] {
        obs.tick += SEC / 2;
        obs.points[0].capture_progress = progress;
        shells.extend(think(&mut ai, &obs));
    }
    assert!(
        matches!(shells[..], [SimCommand::Barrage { squad_id: 1, x, .. }] if x == 20.0),
        "{shells:?}"
    );
    // Own men in the circle: no shells.
    field(&mut obs, squad(2, SquadRole::LineInfantry, 18.0, 0.0));
    obs.tick += 20 * SEC;
    obs.points[0].capture_progress = 0.5;
    assert_eq!(think(&mut ai, &obs), []);
}

#[test]
fn the_priest_creeps_while_its_barrage_recharges() {
    let mut obs = bare(Faction::UsForces);
    field(&mut obs, squad(1, SquadRole::RocketArtillery, -80.0, 0.0));
    foe(&mut obs, 90, SquadRole::MachineGun, (30.0, 0.0), (0.0, 0.0));
    foe(&mut obs, 91, SquadRole::AtGun, (33.0, 2.0), (0.0, 0.0));
    let button = card(1, A::BarrageCreeping, Aim::DirectionalLine, 140.0);
    obs.m85.m86.hand.push(button);
    let run = |obs: &mut PlayerObservation| {
        // They have to stand for a while to be worth shells.
        let (mut ai, mut m85) = (playing(Rule::SecondBarrage), AiM85::default());
        let mut cmds = Vec::new();
        for _ in 0..5 {
            obs.tick += SEC;
            ai.survey(obs);
            m85.survey(obs);
            let mut desk = Desk {
                cmds: &mut cmds,
                handled: &mut Vec::new(),
                reserved: &mut Vec::new(),
                munitions: 200.0,
                manpower: 0.0,
            };
            ai.tactics(obs, &mut m85, &mut desk);
        }
        cmds
    };
    assert_eq!(run(&mut obs), [], "its own barrage is ready");
    obs.m68b.own[0].barrage_cd = 30.0;
    let (gun, at, _) = pressed(&run(&mut obs), A::BarrageCreeping).expect("the creeping barrage");
    assert_eq!(gun, 1);
    assert!(at.0 < 33.0, "it begins before them: {at:?}");
}

#[test]
fn a_mortar_waits_for_a_second_one_only_when_that_is_almost_ready() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::Mortar, -40.0, 0.0));
    field(&mut obs, squad(2, SquadRole::Mortar, -42.0, 6.0));
    let ai = playing(Rule::TimeOnTarget);
    let waits = |obs: &PlayerObservation, at| ai.waits_for_partner(obs, &obs.own_squads[0], at);
    let at = (20.0, 0.0);
    assert!(!waits(&obs, at), "both are ready");
    obs.m68b.own[1].barrage_cd = 3.0;
    assert!(waits(&obs, at));
    assert!(!waits(&obs, (60.0, 0.0)), "out of the other one's reach");
    obs.m68b.own[1].barrage_cd = 20.0;
    assert!(!waits(&obs, at), "too long to wait for");
}

// ---- guns ---------------------------------------------------------------------------

const WEST: f32 = -std::f32::consts::FRAC_PI_2;

#[test]
fn two_guns_let_a_tank_come_and_open_up_together() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    at_gun(&mut obs, 2, 2.0);
    let mut ai = playing(Rule::GunAmbush);
    foe(&mut obs, 90, SquadRole::LightTank, (56.0, 0.0), (WEST, 5.0));
    let cmds = think(&mut ai, &obs);
    assert_eq!(
        cmds,
        [
            SimCommand::ToggleHoldFire { squad_id: 1 },
            SimCommand::ToggleHoldFire { squad_id: 2 }
        ]
    );
    obs.m85.m86.postures = [1, 2]
        .map(|squad| Posture {
            squad,
            holds_fire: true,
            hidden: false,
        })
        .to_vec();
    forget_enemies(&mut obs);
    obs.tick += 3 * SEC;
    foe(&mut obs, 90, SquadRole::LightTank, (45.0, 0.0), (WEST, 5.0));
    assert_eq!(think(&mut ai, &obs), [], "not yet");
    forget_enemies(&mut obs);
    obs.tick += 2 * SEC;
    foe(&mut obs, 90, SquadRole::LightTank, (36.0, 0.0), (WEST, 5.0));
    let cmds = think(&mut ai, &obs);
    // Both shoot at will. With an attack order they would pack up and follow a tank that
    // backs out of their reach.
    let release = [1, 2].map(|squad_id| SimCommand::ToggleHoldFire { squad_id });
    assert_eq!(cmds, release);
}

#[test]
fn a_gun_does_not_wait_while_a_tank_shoots_at_a_friend_or_drives_off() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    foe(
        &mut obs,
        90,
        SquadRole::LightTank,
        (56.0, 0.0),
        (-WEST, 5.0),
    );
    assert_eq!(
        think(&mut playing(Rule::GunAmbush), &obs),
        [],
        "it drives off"
    );
    forget_enemies(&mut obs);
    foe(&mut obs, 90, SquadRole::LightTank, (56.0, 0.0), (WEST, 5.0));
    let mut men = squad(2, SquadRole::LineInfantry, 35.0, 5.0);
    men.in_combat = true;
    field(&mut obs, men);
    assert_eq!(think(&mut playing(Rule::GunAmbush), &obs), []);
}

#[test]
fn a_gun_that_holds_its_fire_gets_it_back_when_the_tank_is_gone() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    let mut ai = playing(Rule::GunAmbush);
    foe(&mut obs, 90, SquadRole::LightTank, (56.0, 0.0), (WEST, 5.0));
    assert_eq!(think(&mut ai, &obs).len(), 1);
    obs.m85.m86.postures.push(Posture {
        squad: 1,
        holds_fire: true,
        hidden: false,
    });
    forget_enemies(&mut obs);
    obs.tick += SEC;
    let release = [SimCommand::ToggleHoldFire { squad_id: 1 }];
    assert_eq!(think(&mut ai, &obs), release);
    // BUG-632: a later rule dropped the order, and the gun is still silent.
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), release, "told again");
    obs.m85.m86.postures[0].holds_fire = false;
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), [], "it shoots at will");
    // Later it is forgotten: a gun somebody else told to wait is left alone.
    obs.tick += 3 * SEC;
    assert_eq!(think(&mut ai, &obs), []);
    obs.m85.m86.postures[0].holds_fire = true;
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), []);
}

#[test]
fn a_gun_that_opens_up_is_not_turned_round_first() {
    // Level 20: a rule for guns that face the wrong way saw one that had not shot yet.
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    let mut ai = TacticalAiController::new_with_level(0, 20);
    let mut gave = Vec::new();
    // 20 degrees off the axis, straight at the gun.
    let (sin, cos) = 20f32.to_radians().psin_cos();
    let heading = (-cos).patan2(-sin);
    let mut opened = false;
    for step in 0..60 {
        let away = 60.0 - 0.75 * step as f32;
        forget_enemies(&mut obs);
        let at = (away * cos, away * sin);
        foe(&mut obs, 90, SquadRole::LightTank, at, (heading, 5.0));
        obs.tick += 3;
        let cmds = ai.decide(&obs);
        let toggles = cmds.contains(&SimCommand::ToggleHoldFire { squad_id: 1 });
        if toggles {
            let held = obs.m85.m86.postures.iter().any(|p| p.holds_fire);
            opened |= held;
            obs.m85.m86.postures = vec![Posture {
                squad: 1,
                holds_fire: !held,
                hidden: false,
            }];
        }
        if opened && gave.len() < 6 {
            gave.push(cmds);
        }
    }
    assert!(opened);
    let turns = |c: &SimCommand| matches!(c, SimCommand::Move { squad_id: 1, .. });
    assert!(!gave.iter().flatten().any(turns), "{gave:?}");
}

#[test]
fn a_persons_guns_never_hold_their_fire_for_the_ai() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    foe(&mut obs, 90, SquadRole::LightTank, (56.0, 0.0), (WEST, 5.0));
    obs.m80.ai_takeover = true;
    assert_eq!(think(&mut playing(Rule::GunAmbush), &obs), []);
}

#[test]
fn a_later_order_leaves_hold_fire_and_the_nets_alone() {
    let press = |kind: A, target: Option<u32>| SimCommand::ActivateSquadAbility {
        squad_id: 1,
        ability_stem: format!("{kind:?}"),
        target_x: 0.0,
        target_z: 0.0,
        target_squad: target,
        end_x: None,
        end_z: None,
    };
    let hold = SimCommand::ToggleHoldFire { squad_id: 1 };
    let mut cmds = vec![
        hold.clone(),
        SimCommand::Stop { squad_id: 1 },
        press(A::Camouflage, None),
        press(A::Ram, Some(90)),
    ];
    crate::ai_snares_and_mines::clear_orders(&mut cmds, 1);
    assert_eq!(cmds, [hold, press(A::Camouflage, None)]);
}

#[test]
fn camouflage_goes_on_once() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    obs.m85
        .m86
        .hand
        .push(card(1, A::Camouflage, Aim::Toggle, 0.0));
    let mut ai = playing(Rule::Camo);
    assert!(pressed(&think(&mut ai, &obs), A::Camouflage).is_some());
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), [], "the order is on its way");
    obs.tick += 30 * SEC;
    assert!(
        pressed(&think(&mut ai, &obs), A::Camouflage).is_some(),
        "it was lost"
    );
    obs.tick += 30 * SEC;
    obs.m85.m86.hand[0].on = true;
    assert_eq!(think(&mut ai, &obs), [], "a second press would take it off");
}

#[test]
fn guns_shoot_after_a_hurt_tank_that_drove_out_of_sight_and_stop() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    foe(
        &mut obs,
        90,
        SquadRole::LightTank,
        (45.0, 0.0),
        (-WEST, 5.0),
    );
    obs.m68b.enemies[0].hp_ratio = 0.3;
    let mut ai = playing(Rule::VanishFire);
    assert_eq!(think(&mut ai, &obs), []);
    forget_enemies(&mut obs);
    obs.tick += SEC;
    let cmds = think(&mut ai, &obs);
    let [SimCommand::AttackGround { squad_id: 1, x, .. }] = cmds[..] else {
        panic!("{cmds:?}");
    };
    assert!(x > 48.0, "where it has got to by now: {x}");
    // Another rule sent the gun away meanwhile: that order stands.
    let mut left = ai.clone();
    obs.own_squads[0].order = OrderKind::AttackMove { x: 0.0, z: 0.0 };
    obs.tick += 4 * SEC;
    assert_eq!(think(&mut left, &obs), []);
    obs.own_squads[0].order = OrderKind::AttackGround { x, z: 0.0 };
    let stop = [SimCommand::Stop { squad_id: 1 }];
    assert_eq!(think(&mut ai, &obs), stop);
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), stop, "the first one was lost");
    obs.own_squads[0].order = OrderKind::None;
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), []);
}

#[test]
fn nobody_shoots_after_a_tank_whose_wreck_lies_there() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    let at = (45.0, 0.0);
    foe(&mut obs, 90, SquadRole::LightTank, at, (-WEST, 5.0));
    obs.m68b.enemies[0].hp_ratio = 0.3;
    let mut ai = playing(Rule::VanishFire);
    assert_eq!(think(&mut ai, &obs), []);
    forget_enemies(&mut obs);
    obs.tick += SEC;
    obs.wrecks.push(ObservedSalvage {
        id: 7,
        role: SquadRole::LightTank,
        x: 48.0,
        z: 0.0,
        age_ticks: u32::MAX,
    });
    assert_eq!(think(&mut ai, &obs), []);
}

#[test]
fn an_abandoned_gun_the_enemy_is_nearer_to_is_shot() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::LightTank, 0.0, 0.0));
    foe(
        &mut obs,
        90,
        SquadRole::LineInfantry,
        (45.0, 0.0),
        (0.0, 0.0),
    );
    obs.abandoned_weapons.push(ObservedSalvage {
        id: 5,
        role: SquadRole::MachineGun,
        x: 30.0,
        z: 0.0,
        age_ticks: 5 * crate::SIM_TICK_HZ,
    });
    assert_eq!(
        think(&mut playing(Rule::DenyWeapon), &obs),
        [SimCommand::AttackAbandonedWeapon {
            squad_id: 1,
            weapon_id: 5
        }]
    );
    // A squad of ours beside it takes it instead.
    field(&mut obs, squad(2, SquadRole::LineInfantry, 27.0, 0.0));
    assert_eq!(think(&mut playing(Rule::DenyWeapon), &obs), []);
    // PT-20: a machine gun has men to shoot at, not a gun that nobody mans.
    obs.own_squads.clear();
    field(&mut obs, squad(3, SquadRole::MachineGun, 0.0, 0.0));
    assert_eq!(think(&mut playing(Rule::DenyWeapon), &obs), []);
}

#[test]
fn a_dying_t34_rams_the_tank_the_guns_can_reach() {
    let mut obs = bare(Faction::Soviet);
    let mut tank = squad(1, SquadRole::LightTank, 0.0, 0.0);
    tank.hp_ratio = 0.3;
    field(&mut obs, tank);
    foe(
        &mut obs,
        90,
        SquadRole::TankDestroyer,
        (25.0, 0.0),
        (0.0, 0.0),
    );
    let button = card(1, A::Ram, Aim::EnemyVehicle, 35.0);
    obs.m85.m86.hand.push(button);
    assert_eq!(think(&mut playing(Rule::Ram), &obs), [], "for nothing");
    at_gun(&mut obs, 2, -10.0);
    let mut ai = playing(Rule::Ram);
    let (_, _, target) = pressed(&think(&mut ai, &obs), A::Ram).expect("a ram");
    assert_eq!(target, Some(90));
    // Nobody calls it back on the way.
    obs.own_squads[0].idle = false;
    obs.tick += 4 * SEC;
    assert_eq!(ai.ramming(&obs), [1]);
    obs.own_squads[0].idle = true;
    assert!(ai.ramming(&obs).is_empty(), "it has hit");
}

// ---- works --------------------------------------------------------------------------

fn work(id: u32, kind: FieldDefenseKind, x: f32) -> SeenWork {
    SeenWork {
        id,
        kind,
        x,
        z: 0.0,
    }
}

#[test]
fn an_emplacement_is_smoked_and_shelled() {
    let mut obs = bare(Faction::Wehrmacht);
    let bofors = work(4, FieldDefenseKind::Bofors, 30.0);
    obs.m85.m86.works.push(bofors);
    for (id, z) in [(1, 0.0), (2, 8.0)] {
        field(&mut obs, squad(id, SquadRole::Mortar, -40.0, z));
        obs.m85.batteries.push(Battery {
            squad: id,
            range: 85.0,
            min: 10.0,
            munitions: 0.0,
        });
    }
    for (id, z) in [(3, 5.0), (5, -5.0), (6, 12.0)] {
        field(&mut obs, squad(id, SquadRole::LineInfantry, -15.0, z));
    }
    let button = card(1, A::BarrageSmoke, Aim::GroundPoint, 85.0);
    obs.m85.m86.hand.push(button);
    let cmds = think(&mut playing(Rule::Breach), &obs);
    assert_eq!(pressed(&cmds, A::BarrageSmoke).map(|p| p.0), Some(1));
    let shells =
        |c: &SimCommand| matches!(c, SimCommand::Barrage { squad_id: 2, x, .. } if *x == 30.0);
    assert!(cmds.iter().any(shells), "{cmds:?}");
}

#[test]
fn flamethrowers_walk_up_to_a_blind_emplacement() {
    let mut obs = bare(Faction::Wehrmacht);
    let bofors = work(4, FieldDefenseKind::Bofors, 30.0);
    obs.m85.m86.works.push(bofors);
    field(&mut obs, squad(1, SquadRole::Pioneer, -5.0, 0.0));
    obs.m85.flamers.push(1);
    let mut ai = playing(Rule::Breach);
    ai.smoked.insert(4, obs.tick - 5 * SEC);
    let cmds = think(&mut ai, &obs);
    let [SimCommand::Move { squad_id: 1, x, .. }] = cmds[..] else {
        panic!("{cmds:?}");
    };
    assert!((15.0..=20.0).contains(&x), "into reach: {x}");
    obs.own_squads[0].x = x;
    obs.tick += 4 * SEC;
    let cmds = think(&mut ai, &obs);
    assert!(
        matches!(cmds[..], [SimCommand::AttackGround { squad_id: 1, .. }]),
        "{cmds:?}"
    );
}

#[test]
fn a_mortar_that_is_firing_is_not_asked_for_smoke() {
    let mut obs = bare(Faction::Soviet);
    let mut mortar = squad(1, SquadRole::Mortar, -40.0, 0.0);
    mortar.idle = false;
    field(&mut obs, mortar);
    let mut men = squad(2, SquadRole::LineInfantry, 0.0, 0.0);
    men.suppression = 0.8;
    field(&mut obs, men);
    foe(&mut obs, 90, SquadRole::MachineGun, (30.0, 0.0), (0.0, 0.0));
    let button = card(1, A::BarrageSmoke, Aim::GroundPoint, 85.0);
    obs.m85.m86.hand.push(button);
    assert_eq!(think(&mut playing(Rule::SmokeGun), &obs), []);
}

#[test]
fn a_tank_that_popped_its_free_smoke_does_not_pay_for_a_second_cloud() {
    let mut obs = bare(Faction::Wehrmacht);
    let mut tank = squad(1, SquadRole::LightTank, 0.0, 0.0);
    (tank.in_combat, tank.hp_ratio) = (true, 0.4);
    field(&mut obs, tank);
    let button = card(1, A::VehicleSmoke, Aim::Instant, 0.0);
    obs.m85.m86.hand.push(button);
    let mut ai = playing(Rule::FieldCare);
    assert!(pressed(&think(&mut ai.clone(), &obs), A::VehicleSmoke).is_some());
    let mut cmds = vec![SimCommand::PopVehicleSmoke { squad_id: 1 }];
    let mut desk = Desk {
        munitions: 200.0,
        manpower: 0.0,
        cmds: &mut cmds,
        handled: &mut Vec::new(),
        reserved: &mut Vec::new(),
    };
    ai.tactics(&obs, &mut AiM85::default(), &mut desk);
    assert_eq!(cmds.len(), 1);
    obs.tick += 7 * SEC;
    assert_eq!(think(&mut ai, &obs), [], "it stands in the first one");
}

#[test]
fn an_idle_tank_shoots_the_sandbags_of_the_enemy_away() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::LightTank, 0.0, 0.0));
    obs.m60.ground_attackers.push((1, 40.0));
    let bags = work(4, FieldDefenseKind::Sandbags, 30.0);
    obs.m85.m86.works.push(bags);
    assert!(matches!(
        think(&mut playing(Rule::CoverDenial), &obs)[..],
        [SimCommand::AttackGround { squad_id: 1, .. }]
    ));
    // Not with the enemy about.
    foe(
        &mut obs,
        90,
        SquadRole::LineInfantry,
        (35.0, 0.0),
        (0.0, 0.0),
    );
    assert_eq!(think(&mut playing(Rule::CoverDenial), &obs), []);
}

// ---- replacements -------------------------------------------------------------------

#[test]
fn a_squad_takes_its_replacements_in_the_field() {
    let mut obs = bare(Faction::UsForces);
    // Two against two: alone he keeps the money for the next squad.
    obs.m85.m86.roster = (0..4)
        .map(|p| crate::ai_ladder::RosterSeat {
            player: p,
            team: p / 2,
            army: Faction::Soviet,
        })
        .collect();
    let mut men = squad(1, SquadRole::LineInfantry, 0.0, 0.0);
    men.models = 2;
    field(&mut obs, men);
    obs.m85.refills.push(Refill {
        squad: 1,
        price: 28.0,
    });
    assert_eq!(
        think(&mut playing(Rule::FieldRefill), &obs),
        [SimCommand::Reinforce { squad_id: 1 }]
    );
    foe(
        &mut obs,
        90,
        SquadRole::LineInfantry,
        (20.0, 0.0),
        (0.0, 0.0),
    );
    assert_eq!(
        think(&mut playing(Rule::FieldRefill), &obs),
        [],
        "not under fire"
    );
}

#[test]
fn a_call_in_brings_no_third_gun() {
    let mut obs = bare(Faction::UsForces);
    let gun = ["sbps/races/aef/soldiers/m2hb_50cal_hmg_squad_mp"];
    assert!(!gun_too_many(&obs, &gun));
    field(&mut obs, squad(1, SquadRole::MachineGun, 0.0, 0.0));
    obs.queued_roles.push(SquadRole::MachineGun);
    assert!(
        gun_too_many(&obs, &gun),
        "one in the field and one on its way"
    );
    let men = ["sbps/races/aef/soldiers/ranger_squad_mp"];
    assert!(!gun_too_many(&obs, &men), "men are always welcome");
}

#[test]
fn an_anti_tank_gun_is_called_in_for_a_tank() {
    let mut obs = bare(Faction::UsForces);
    let gun = ["m1_57mm_at_gun_squad_mp"];
    field(&mut obs, squad(1, SquadRole::AtGun, 0.0, 0.0));
    assert!(gun_too_many(&obs, &gun), "one watches the road already");
    foe(&mut obs, 90, SquadRole::LightTank, (80.0, 0.0), (0.0, 0.0));
    assert!(!gun_too_many(&obs, &gun));
}

#[test]
fn special_rounds_are_bought_with_spare_munitions() {
    let mut obs = bare(Faction::Wehrmacht);
    let mut gun = squad(1, SquadRole::MachineGun, 0.0, 0.0);
    gun.in_combat = true;
    field(&mut obs, gun);
    foe(
        &mut obs,
        90,
        SquadRole::LineInfantry,
        (25.0, 0.0),
        (0.0, 0.0),
    );
    foe(
        &mut obs,
        91,
        SquadRole::LineInfantry,
        (28.0, 6.0),
        (0.0, 0.0),
    );
    let mut c = card(1, A::SpecialRoundsAntiInfantry, Aim::Instant, 0.0);
    c.munitions = 30.0;
    obs.m85.m86.hand.push(c);
    let kind = A::SpecialRoundsAntiInfantry;
    assert!(pressed(&think(&mut playing(Rule::SpecialRounds), &obs), kind).is_some());
    assert_eq!(
        think(&mut playing(Rule::FieldCare), &obs),
        [],
        "another rule"
    );
    obs.resources.munitions = 90.0;
    assert_eq!(
        think(&mut playing(Rule::SpecialRounds), &obs),
        [],
        "the racks come first"
    );
}

#[test]
fn a_squad_with_a_snare_walks_beside_the_sniper() {
    let mut obs = bare(Faction::Wehrmacht);
    field(&mut obs, squad(1, SquadRole::Sniper, 0.0, 0.0));
    let mut men = squad(2, SquadRole::LineInfantry, -30.0, 0.0);
    men.can_snare = true;
    field(&mut obs, men);
    assert_eq!(
        think(&mut playing(Rule::SniperEscort), &obs),
        [],
        "nothing hunts him"
    );
    foe(
        &mut obs,
        90,
        SquadRole::ScoutVehicle,
        (60.0, 0.0),
        (0.0, 5.0),
    );
    let cmds = think(&mut playing(Rule::SniperEscort), &obs);
    let [
        SimCommand::Move {
            squad_id: 2, x, z, ..
        },
    ] = cmds[..]
    else {
        panic!("{cmds:?}");
    };
    assert!(gap((x, z), (0.0, 0.0)) <= 8.0);
}

#[test]
fn wire_goes_before_a_quiet_victory_point_once() {
    let mut obs = bare(Faction::Soviet);
    obs.points
        .push(point(7, PointKind::Victory, 0.0, Some(0), 1.0));
    field(&mut obs, squad(1, SquadRole::Pioneer, -10.0, 0.0));
    obs.m60.wire_builders.push(1);
    let base = obs
        .m71
        .seats
        .iter()
        .find(|s| s.team == 1)
        .map(|s| (s.x, s.z));
    let base = base.expect("an enemy base");
    let mut ai = playing(Rule::Wire);
    let cmds = think(&mut ai, &obs);
    let [
        SimCommand::BuildFieldDefense {
            squad_id: 1,
            kind,
            x,
            z,
            ..
        },
    ] = cmds[..]
    else {
        panic!("{cmds:?}");
    };
    assert_eq!(kind, FieldDefenseKind::BarbedWire);
    assert!(
        gap((x, z), base) < gap((0.0, 0.0), base) - 10.0,
        "on their side"
    );
    obs.tick += SEC;
    assert_eq!(think(&mut ai, &obs), []);
}

#[test]
fn a_flare_looks_for_what_the_guns_have_lost() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::Mortar, 0.0, 0.0));
    obs.m85.batteries.push(Battery {
        squad: 1,
        range: 80.0,
        min: 10.0,
        munitions: 0.0,
    });
    obs.m85
        .m86
        .hand
        .push(card(1, A::BarrageFlare, Aim::GroundPoint, 80.0));
    for (id, z) in [(90, 0.0), (91, 6.0)] {
        foe(&mut obs, id, SquadRole::MachineGun, (55.0, z), (0.0, 0.0));
    }
    assert_eq!(
        think(&mut playing(Rule::Flares), &obs),
        [],
        "in plain sight"
    );
    obs.m68b.enemies.clear();
    for e in &mut obs.enemies {
        e.ticks_since_seen = 6 * SEC;
    }
    let cmds = think(&mut playing(Rule::Flares), &obs);
    let (_, at, _) = pressed(&cmds, A::BarrageFlare).expect("a flare");
    assert!(gap(at, (55.0, 3.0)) <= 6.0);
}

#[test]
fn who_ran_home_holds_no_ground_for_half_a_minute() {
    let mut obs = bare(Faction::Soviet);
    foe(
        &mut obs,
        90,
        SquadRole::LineInfantry,
        (20.0, 0.0),
        (0.0, 6.0),
    );
    let mut ai = playing(Rule::Window);
    ai.survey(&obs);
    assert!(ai.gone_home().is_empty());
    obs.m68b.enemies[0].retreating = true;
    ai.survey(&obs);
    assert_eq!(ai.gone_home(), [90]);
    forget_enemies(&mut obs);
    obs.tick += 20 * SEC;
    ai.survey(&obs);
    assert_eq!(ai.gone_home(), [90], "he is still on his way back");
    obs.tick += 11 * SEC;
    ai.survey(&obs);
    assert!(ai.gone_home().is_empty());
}

#[test]
fn the_clock_guards_a_lead_and_gambles_at_the_end() {
    let mut obs = bare(Faction::Soviet);
    for (id, owner) in [(1, 0), (2, 0), (3, 1)] {
        obs.points
            .push(point(id, PointKind::Victory, 0.0, Some(owner), 1.0));
    }
    let ai = playing(Rule::VpClock);
    (obs.own_vp, obs.enemy_vp) = (400, 300);
    let ahead = ai.clock(&obs);
    assert!(
        ahead.guard > 1.0 && ahead.take <= 1.0,
        "two points are enough"
    );
    obs.points[0].owner_team = Some(1);
    (obs.own_vp, obs.enemy_vp) = (90, 300);
    assert!(ai.clock(&obs).take > 1.0, "now or never");
    assert_eq!(playing(Rule::Window).clock(&obs), Clock::default());
}

/// #140: with the enemy nearly out of tickets, or far behind, the last point ends the match.
#[test]
fn a_nearly_won_match_is_closed_out() {
    let mut obs = bare(Faction::Soviet);
    for (id, owner) in [(1, Some(0)), (2, Some(0)), (3, None)] {
        obs.points
            .push(point(id, PointKind::Victory, 0.0, owner, 1.0));
    }
    let mut ai = playing(Rule::VpClock);
    ai.rules = ai.rules.with(Rule::CloseOut);
    for (own, enemy, close) in [(300, 120, true), (130, 120, true), (480, 300, true), (400, 300, false)] {
        (obs.own_vp, obs.enemy_vp) = (own, enemy);
        let clock = ai.clock(&obs);
        assert_eq!(clock.close, close, "{own} to {enemy}");
        assert!(clock.take <= 1.5, "no last stand: {clock:?}");
    }
}

#[test]
fn us_officers_count_when_the_army_wants_an_ambulance() {
    let mut obs = bare(Faction::UsForces);
    for id in [1, 2] {
        field(&mut obs, squad(id, SquadRole::LineInfantry, 0.0, 0.0));
    }
    field(&mut obs, squad(3, SquadRole::EliteInfantry, 0.0, 0.0));
    obs.m85.aid.site = Some((-100.0, 0.0, 0.0));
    obs.resources.fuel = 60.0;
    let wants = |officers| {
        let mut m85 = AiM85::default();
        m85.officers = officers;
        m85.healing(&obs, Faction::UsForces).is_some()
    };
    assert!(wants(true));
    assert!(!wants(false), "as it was: two rifle squads never got one");
}

#[test]
fn a_us_captain_opens_the_weapon_racks_as_well_as_a_lieutenant() {
    use crate::BuildingTech as T;
    let mut obs = bare(Faction::UsForces);
    for id in [1, 2] {
        field(&mut obs, squad(id, SquadRole::LineInfantry, 0.0, 0.0));
    }
    field(&mut obs, squad(3, SquadRole::EliteInfantry, 0.0, 0.0));
    obs.built_structures = vec![crate::BuildingKind::SupportDepot];
    obs.building_techs_available = vec![T::UsfWeaponRacks];
    (obs.resources.manpower, obs.resources.fuel) = (400.0, 60.0);
    let racks = |officers| {
        let mut m85 = AiM85::default();
        m85.officers = officers;
        m85.side_tech(&obs, Faction::UsForces)
    };
    let tech = T::UsfWeaponRacks;
    assert_eq!(racks(true), Some(SimCommand::ResearchBuildingTech { tech }));
    assert_eq!(
        racks(false),
        None,
        "as it was: 200 munitions and nothing to buy"
    );
}

#[test]
fn the_strafe_comes_from_the_side_and_the_plane_looks_from_beside() {
    let mut obs = bare(Faction::Wehrmacht);
    // A Katyusha near the eastern edge that points north.
    foe(
        &mut obs,
        90,
        SquadRole::RocketArtillery,
        (100.0, 40.0),
        (0.0, 0.0),
    );
    let (beside, heading) = crate::ai_elite_micro::cas_lines(&obs, &obs.m68b.enemies[0]);
    let off = gap(beside, (100.0, 40.0));
    assert!(
        (15.0..=30.0).contains(&off),
        "recon {off} m beside the target"
    );
    assert!(heading.psin().abs() < 0.1, "along the hull: {heading}");
    assert!(
        heading.pcos() < 0.0,
        "in from the northern edge, which is nearer: {heading}"
    );
}

// ---- the match ----------------------------------------------------------------------

#[test]
fn an_ai_brings_its_own_commanders_and_a_player_keeps_his() {
    for army in [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::Okw,
        Faction::UsForces,
        Faction::British,
    ] {
        let mut w = world(vec![(0, army), (1, Faction::Wehrmacht)]);
        let mut ai = TacticalAiController::new_with_level(0, 20);
        let cmds = ai.decide(&w.observe(0));
        let brought = cmds
            .iter()
            .filter(|c| matches!(c, SimCommand::SetRetailLoadout { .. }));
        assert_eq!(brought.count(), 1, "{army:?}");
        w.apply_commands(0, &cmds);
        assert!(w.players[0].retail_commanders.iter().all(Option::is_some));
    }
    let mut w = world(vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)]);
    let own = Faction::Soviet.commander_roster()[5].server_id;
    w.set_player_retail_commanders(0, [Some(own), None, None]);
    let mut ai = TacticalAiController::new_with_level(0, 20);
    // It adds bulletins to the commander it was given, and keeps bulletins it was given.
    let cmds = ai.decide(&w.observe(0));
    w.apply_commands(0, &cmds);
    assert_eq!(w.players[0].retail_commanders, [Some(own), None, None]);
    assert!(w.players[0].retail_bulletins.iter().all(Option::is_some));
    let mut w = world(vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)]);
    w.set_player_retail_commanders(0, [Some(own), None, None]);
    w.set_player_retail_bulletins(0, [Some(5829), None, None]);
    let mut ai = TacticalAiController::new_with_level(0, 20);
    let cmds = ai.decide(&w.observe(0));
    let brings = |c: &SimCommand| matches!(c, SimCommand::SetRetailLoadout { .. });
    assert!(!cmds.iter().any(brings));
}

#[test]
fn every_ai_gets_the_commander_it_asks_for() {
    // BUG-631: levels 1 to 15 asked for one of the loadout they had just replaced. The sim
    // refused it, and whole armies played without a commander.
    let armies = [
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
        (Faction::British, Faction::Wehrmacht),
    ];
    for level in [1, 4, 5, 10, 15, 16, 20] {
        for side in 1..=4 {
            for (allies, axis) in armies {
                let seats = (0..side * 2).map(|p| match p % 2 {
                    0 => (0, allies),
                    _ => (1, axis),
                });
                let mut w = world(seats.collect());
                let mut ais: Vec<_> = (0..side * 2)
                    .map(|p| {
                        let mut ai = TacticalAiController::new_with_level(p, level);
                        ai.set_strategy_seed(u64::from(p));
                        ai
                    })
                    .collect();
                for _ in 0..5 * SEC {
                    for (p, ai) in (0u8..).zip(&mut ais) {
                        if ai.thinks_at(w.tick) {
                            let cmds = ai.decide(&w.observe(p));
                            w.apply_commands(p, &cmds);
                        }
                    }
                    w.step();
                }
                for p in &w.players {
                    let who = format!("level {level}, {side} a side, {:?} {}", p.faction, p.id);
                    let brought = p.retail_commanders;
                    assert!(brought[0].is_some(), "{who}");
                    let plays = p.active_retail_commander;
                    if RuleSet::for_level(level).has(Rule::CounterCommander) {
                        // The one that answers what the enemy brought.
                        assert!(plays.is_some() && brought.contains(&plays), "{who}");
                    } else {
                        assert_eq!(plays, brought[0], "{who}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_refused_commander_is_asked_for_again() {
    let mut w = world(vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)]);
    let mut ai = TacticalAiController::new_with_level(0, 10);
    let asks = |c: &SimCommand| matches!(c, SimCommand::SelectRetailCommander { .. });
    let mut asked = 0;
    for _ in 0..15 * SEC {
        if ai.thinks_at(w.tick) {
            // Nobody listens.
            let cmds = ai.decide(&w.observe(0));
            asked += cmds.iter().filter(|c| asks(c)).count();
        }
        w.step();
    }
    assert_eq!(asked, 2);
}

#[test]
fn the_same_view_gives_the_same_orders() {
    let mut w = world(vec![(0, Faction::UsForces), (1, Faction::Okw)]);
    let mut pair = [0, 0].map(|p| TacticalAiController::new_with_level(p, 20));
    let mut other = TacticalAiController::new_with_level(1, 20);
    for _ in 0..90 * SEC {
        let view = w.observe(0);
        let [a, b] = &mut pair;
        let cmds = a.decide(&view);
        assert_eq!(cmds, b.decide(&view));
        w.apply_commands(0, &cmds);
        let theirs = other.decide(&w.observe(1));
        w.apply_commands(1, &theirs);
        w.step();
    }
}
