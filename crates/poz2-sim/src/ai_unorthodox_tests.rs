//! Tests of the tricks ([`crate::ai_unorthodox`] and its neighbours): what each one orders, that
//! it happens in the tactical lab, and (by hand) what it is worth there.

use super::ai_tactics_tests::{at_gun, bare, field, foe, gap, playing, point, squad, think, world};
use crate::ai_ladder::{AiM86, Card, Posture, RULES, Rule, RuleSet, SEC, SeenWork};
use crate::ai_ladder_tactics::press;
use crate::ai_late_game::SeenZone;
use crate::ai_objectives::AiM85;
use crate::ai_observed_team::TeamSeat;
use crate::ai_unorthodox::{Cloud, HouseDoor, SeenCover, Tube};
use crate::match_play::match_metrics::ai_with_terrain;
use crate::squad_kits::{AbilityArchetype as A, AbilityTargetMode as Aim};
use crate::tactical_lab::{
    ArmoredMicroReport, LabProbe, LabScenario, LabStage, LabUnit, SUBJECT, arena, scenarios_named,
};
use crate::{
    ArmyStatsDb, Faction, FieldDefenseKind, ObservedGarrisonSpot, PlayerController,
    PlayerObservation, PointKind, SimCommand, SimWorld, SquadRole, TacticalAiController,
};

// ---- helpers ------------------------------------------------------------------------

const EAST: f32 = std::f32::consts::FRAC_PI_2;

fn card(squad: u32, kind: A, reach: f32) -> Card {
    Card {
        squad,
        stem: format!("{kind:?}"),
        kind,
        aim: Aim::GroundPoint,
        reach,
        min: 0.0,
        munitions: 0.0,
        on: false,
    }
}

/// The own mortar `id` at `(x, 0)`, both barrages ready.
fn mortar(obs: &mut PlayerObservation, id: u32, x: f32) {
    field(obs, squad(id, SquadRole::Mortar, x, 0.0));
    obs.m60.ground_attackers.push((id, 80.0));
    obs.m85.m86.hand.push(card(id, A::BarrageSmoke, 80.0));
    obs.m85.m86.tricks.tubes.push(Tube {
        squad: id,
        barrage: None,
        fired: 0,
        at: (x, 0.0),
        ready_in: 0.0,
        range: 80.0,
        min: 10.0,
        munitions: 0.0,
        shell: None,
        reload: 8.0,
    });
}

fn seats(obs: &mut PlayerObservation) {
    let seat = |player: u8, x: f32| TeamSeat {
        player,
        team: player,
        x,
        z: 0.0,
    };
    obs.m71.seats = vec![seat(0, -110.0), seat(1, 110.0)];
}

fn wall(id: u32, x: f32, heavy: bool) -> SeenCover {
    SeenCover {
        id,
        x,
        z: 0.0,
        normal: (1.0, 0.0),
        heavy,
    }
}

/// The smoke barrage that was ordered, and where to.
fn smoke(cmds: &[SimCommand]) -> Option<(u32, (f32, f32))> {
    cmds.iter().find_map(|c| match c {
        SimCommand::ActivateSquadAbility {
            squad_id,
            ability_stem,
            target_x,
            target_z,
            ..
        } if ability_stem.contains("Smoke") => Some((*squad_id, (*target_x, *target_z))),
        _ => None,
    })
}

fn satchel(cmds: &[SimCommand]) -> Option<(u32, (f32, f32))> {
    cmds.iter().find_map(|c| match c {
        SimCommand::ActivateSquadAbility {
            squad_id,
            ability_stem,
            target_x,
            target_z,
            ..
        } if ability_stem == "Satchel" => Some((*squad_id, (*target_x, *target_z))),
        _ => None,
    })
}

fn shells(cmds: &[SimCommand]) -> Vec<(u32, (f32, f32))> {
    cmds.iter()
        .filter_map(|c| match c {
            SimCommand::Barrage { squad_id, x, z } => Some((*squad_id, (*x, *z))),
            _ => None,
        })
        .collect()
}

fn walks(cmds: &[SimCommand], id: u32) -> Option<(f32, f32)> {
    cmds.iter().find_map(|c| match c {
        SimCommand::Move { squad_id, x, z, .. } if *squad_id == id => Some((*x, *z)),
        _ => None,
    })
}

fn toggles(cmds: &[SimCommand], id: u32) -> usize {
    let toggle =
        |c: &&SimCommand| matches!(c, SimCommand::ToggleHoldFire { squad_id } if *squad_id == id);
    cmds.iter().filter(toggle).count()
}

fn wires(cmds: &[SimCommand]) -> Vec<(u32, (f32, f32))> {
    cmds.iter()
        .filter_map(|c| match c {
            SimCommand::BuildFieldDefense {
                squad_id,
                kind: FieldDefenseKind::BarbedWire,
                x,
                z,
                ..
            } => Some((*squad_id, (*x, *z))),
            _ => None,
        })
        .collect()
}

impl AiM86 {
    fn with_rule(mut self, rule: Rule) -> Self {
        self.rules = self.rules.with(rule);
        self
    }
}

fn acted(ai: &AiM86, rule: Rule) -> u32 {
    ai.acted.get(rule as usize).copied().unwrap_or(0)
}

// ---- the mortar ---------------------------------------------------------------------

/// A rifle squad before a machine gun 45 m from our tube.
fn before_a_gun() -> PlayerObservation {
    let mut obs = bare(Faction::Soviet);
    mortar(&mut obs, 1, 0.0);
    let mut men = squad(2, SquadRole::LineInfantry, 22.0, 0.0);
    men.in_combat = true;
    men.idle = false;
    field(&mut obs, men);
    foe(
        &mut obs,
        9,
        SquadRole::MachineGun,
        (45.0, 0.0),
        (-EAST, 0.0),
    );
    obs
}

#[test]
fn one_shell_of_smoke_then_explosives_on_the_blind_gun() {
    let mut obs = before_a_gun();
    let mut ai = playing(Rule::SmokeCancel);
    let (tube, at) = smoke(&think(&mut ai, &obs)).expect("smoke first");
    assert_eq!(tube, 1);
    assert!(gap(at, (45.0, 0.0)) < 1.0);

    // Laying the tube: the smoke has not left yet.
    obs.tick += 4;
    obs.m85.m86.tricks.tubes[0].barrage = Some(A::BarrageSmoke);
    assert!(shells(&think(&mut ai, &obs)).is_empty());

    // The first shell is in the air.
    obs.tick += 4;
    obs.m85.m86.tricks.tubes[0].fired = 1;
    let he = shells(&think(&mut ai, &obs));
    assert_eq!(he.len(), 1);
    assert_eq!(he[0].0, 1);
    assert!(gap(he[0].1, (45.0, 0.0)) < 1.0);
    assert_eq!(acted(&ai, Rule::SmokeCancel), 1);

    // Once: the gun is left alone for a while.
    obs.tick += 4;
    let more = think(&mut ai, &obs);
    assert!(shells(&more).is_empty() && smoke(&more).is_none());
}

#[test]
fn smoke_is_not_followed_by_shells_on_our_own_men() {
    let mut obs = before_a_gun();
    let mut ai = playing(Rule::SmokeCancel);
    assert!(smoke(&think(&mut ai, &obs)).is_some());
    obs.tick += 8;
    let tube = &mut obs.m85.m86.tricks.tubes[0];
    (tube.barrage, tube.fired) = (Some(A::BarrageSmoke), 1);
    obs.own_squads[1].x = 38.0;
    assert!(shells(&think(&mut ai, &obs)).is_empty());
}

#[test]
fn no_smoke_to_swap_without_the_explosives_or_the_rule() {
    let mut obs = before_a_gun();
    assert!(smoke(&think(&mut playing(Rule::SmokeCap), &obs)).is_none());
    obs.m85.m86.tricks.tubes[0].ready_in = 20.0;
    assert!(smoke(&think(&mut playing(Rule::SmokeCancel), &obs)).is_none());
}

#[test]
fn smoke_falls_until_the_explosives_are_ready() {
    let mut obs = before_a_gun();
    let mut ai = playing(Rule::SmokeCancel);
    obs.m85.m86.tricks.tubes[0].ready_in = 5.0;
    assert!(smoke(&think(&mut ai, &obs)).is_some());

    obs.tick += 2 * SEC;
    let tube = &mut obs.m85.m86.tricks.tubes[0];
    (tube.barrage, tube.fired, tube.ready_in) = (Some(A::BarrageSmoke), 1, 3.0);
    assert!(shells(&think(&mut ai, &obs)).is_empty());

    // The smoke has been fired off, but it still hangs over the gun.
    obs.tick += 4 * SEC;
    let tube = &mut obs.m85.m86.tricks.tubes[0];
    (tube.barrage, tube.fired, tube.ready_in) = (None, 0, 0.0);
    assert_eq!(shells(&think(&mut ai, &obs)).len(), 1);
}

/// The sim lets it happen: the barrage of smoke ends with the shell that is in the air, and
/// the explosive one begins although the smoke has not come down yet.
#[test]
fn the_smoke_barrage_stops_after_its_first_shell() {
    let unit = LabUnit::new;
    let lab = LabScenario::new(
        LabStage::Mid,
        "swap",
        "one_tube",
        60,
        (
            Faction::Soviet,
            vec![unit("pm-82_41_mortar_squad_mp", 40.0, 0.0)],
        ),
        (
            Faction::Wehrmacht,
            vec![unit("mg42_heavy_machine_gun_squad_mp", 12.0, 0.0)],
        ),
    );
    let mut w = lab.open(&ArmyStatsDb::defaults(), 3).unwrap();
    let (tube, gun) = {
        let of = |p: u8| w.squads.values().find(|s| s.owner == p).unwrap();
        (of(0).id, (of(1).x, of(1).z))
    };
    let hand = w.observe(0).m85.m86.hand;
    let c = hand.iter().find(|c| c.kind == A::BarrageSmoke).unwrap();
    assert_eq!(c.squad, tube);
    w.apply_commands(0, &[press(c, gun, None, None)]);
    let running = |w: &SimWorld| {
        let t = w.observe(0).m85.m86.tricks.tubes[0];
        (t.barrage, t.fired)
    };
    let mut secs = 0;
    while running(&w) != (Some(A::BarrageSmoke), 1) {
        w.step();
        secs += 1;
        assert!(secs < 15 * SEC, "no smoke: {:?}", running(&w));
    }
    let (x, z) = gun;
    let he = SimCommand::Barrage {
        squad_id: tube,
        x,
        z,
    };
    w.apply_commands(0, &[he]);
    let (mut clouds, mut shells, mut first) = (0, 0, None);
    for t in 0..25 * SEC {
        w.step();
        clouds = clouds.max(w.smoke_clouds.len());
        match running(&w) {
            (Some(A::BarrageHe), n) if n > shells => {
                first.get_or_insert(t / SEC);
                shells = n;
            }
            (kind, _) => assert_ne!(kind, Some(A::BarrageSmoke)),
        }
    }
    assert_eq!(clouds, 1, "one shell of smoke");
    assert!(shells >= 2, "{shells} shells after it");
    assert!(first.is_some_and(|t| t <= 6), "after {first:?} s");
}

/// An enemy squad on a neutral victory point, with two more behind it.
fn a_point_too_strong() -> PlayerObservation {
    let mut obs = bare(Faction::Wehrmacht);
    mortar(&mut obs, 1, -20.0);
    field(&mut obs, squad(2, SquadRole::LineInfantry, 14.0, 0.0));
    obs.points
        .push(point(5, PointKind::Victory, 40.0, None, 0.4));
    for (id, x) in [(9, 42.0), (10, 48.0), (11, 52.0)] {
        foe(
            &mut obs,
            id,
            SquadRole::LineInfantry,
            (x, 0.0),
            (-EAST, 0.0),
        );
    }
    obs
}

#[test]
fn a_point_that_cannot_be_won_is_held_from_the_smoke() {
    let mut obs = a_point_too_strong();
    let mut ai = playing(Rule::SmokeCap);
    let cmds = think(&mut ai, &obs);
    let (_, at) = smoke(&cmds).expect("smoke on the point");
    assert!(gap(at, (40.0, 0.0)) < 1.0);
    let to = walks(&cmds, 2).expect("one squad goes in");
    assert!(gap(to, (40.0, 0.0)) <= 7.0, "{to:?}");
    assert_eq!(acted(&ai, Rule::SmokeCap), 1);

    // It stays there, whatever else is wanted of it.
    obs.tick += 5 * SEC;
    (obs.own_squads[1].x, obs.own_squads[1].z) = to;
    let mut m85 = AiM85::default();
    m85.survey(&obs);
    let (mut cmds, mut handled, mut reserved) = (Vec::new(), Vec::new(), Vec::new());
    let mut desk = crate::ai_ladder_tactics::Desk {
        munitions: 200.0,
        manpower: 400.0,
        cmds: &mut cmds,
        handled: &mut handled,
        reserved: &mut reserved,
    };
    ai.hold_jams(&obs, &mut desk);
    assert!(cmds.is_empty() && handled.contains(&2));

    // Forty seconds after the first shell it is over.
    obs.tick += 36 * SEC;
    think(&mut ai, &obs);
    assert!(ai.tricks.jams.is_empty());
}

#[test]
fn whoever_is_stronger_at_a_point_needs_no_smoke() {
    let mut obs = a_point_too_strong();
    obs.enemies.truncate(1);
    obs.m68b.enemies.truncate(1);
    field(&mut obs, squad(3, SquadRole::LineInfantry, 14.0, 8.0));
    assert!(smoke(&think(&mut playing(Rule::SmokeCap), &obs)).is_none());
}

#[test]
fn a_barrage_leaves_with_the_shell_the_tube_aimed_itself() {
    let mut obs = before_a_gun();
    obs.own_squads[0].in_combat = true;
    let ai = playing(Rule::DoubleShell);
    let tube = obs.own_squads[0].clone();
    let gun = (45.0, 0.0);
    // Eight seconds until the next one: nobody waits that long.
    assert!(!ai.waits_for_own_shell(&obs, &tube, gun));
    obs.m85.m86.tricks.tubes[0].reload = 1.0;
    assert!(ai.waits_for_own_shell(&obs, &tube, gun));
    assert_eq!(ai.follows_own_shell(&obs, &tube), None);
    // It is in the air: the barrage goes to the same crew.
    let t = &mut obs.m85.m86.tricks.tubes[0];
    (t.shell, t.reload) = (Some((0.25, (46.0, 1.0))), 11.0);
    assert!(!ai.waits_for_own_shell(&obs, &tube, gun));
    assert_eq!(ai.follows_own_shell(&obs, &tube), Some(gun));
    // A shell that is about to land comes too early for a second one.
    obs.m85.m86.tricks.tubes[0].shell = Some((3.0, (46.0, 1.0)));
    assert_eq!(ai.follows_own_shell(&obs, &tube), None);
    // Riflemen run before the second shell: no waiting for them.
    let t = &mut obs.m85.m86.tricks.tubes[0];
    (t.shell, t.reload) = (Some((0.25, (46.0, 1.0))), 1.0);
    obs.enemies[0].role = SquadRole::LineInfantry;
    assert!(!ai.waits_for_own_shell(&obs, &tube, gun));
    assert_eq!(ai.follows_own_shell(&obs, &tube), None);
}

// ---- the ground ---------------------------------------------------------------------

#[test]
fn guns_and_satchels_take_down_the_wall_he_shoots_from() {
    let mut obs = bare(Faction::Soviet);
    seats(&mut obs);
    obs.points
        .push(point(5, PointKind::Victory, 0.0, None, 0.0));
    at_gun(&mut obs, 1, -38.0);
    field(&mut obs, squad(2, SquadRole::LineInfantry, -8.0, 12.0));
    obs.m85.m86.tricks.throws.push(card(2, A::Satchel, 20.0));
    obs.m85.m86.tricks.cover = vec![wall(70, 8.0, true), wall(71, -12.0, true)];
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (9.5, 0.0),
        (-EAST, 0.0),
    );
    let mut ai = playing(Rule::CoverBreach);
    let cmds = think(&mut ai, &obs);
    // Not the wall on our side of the point.
    let shot = cmds.iter().find_map(|c| match c {
        SimCommand::AttackGround { squad_id, x, z } => Some((*squad_id, (*x, *z))),
        _ => None,
    });
    assert!(
        shot.is_none(),
        "an enemy is too near to waste a shell on a wall"
    );
    obs.own_squads[0].x = -46.0;
    let cmds = think(&mut ai, &obs);
    let shot = cmds.iter().find_map(|c| match c {
        SimCommand::AttackGround { squad_id, x, z } => Some((*squad_id, (*x, *z))),
        _ => None,
    });
    let (gun, at) = shot.expect("the gun works on the wall");
    assert_eq!(gun, 1);
    assert!(gap(at, (8.0, 0.0)) < 1.0);

    // The satchel goes in once nobody watches the ground before the wall.
    obs.enemies.clear();
    obs.m68b.enemies.clear();
    obs.m85.m86.tricks.cover = vec![wall(70, 10.0, true)];
    foe(
        &mut obs,
        10,
        SquadRole::LineInfantry,
        (40.0, 0.0),
        (-EAST, 0.0),
    );
    let (men, at) = satchel(&think(&mut playing(Rule::CoverBreach), &obs)).expect("a satchel");
    assert_eq!(men, 2);
    assert!(gap(at, (10.0, 0.0)) < 1.0);
}

#[test]
fn an_emplacement_under_smoke_is_not_forgotten() {
    let mut obs = bare(Faction::Wehrmacht);
    field(&mut obs, squad(1, SquadRole::Pioneer, 0.0, 0.0));
    obs.m85.m86.tricks.throws.push(card(1, A::Satchel, 15.0));
    let nest = SeenWork {
        id: 40,
        kind: FieldDefenseKind::Bofors,
        x: 22.0,
        z: 0.0,
    };
    obs.m85.m86.works.push(nest);
    let mut ai = playing(Rule::SmokeAssault).with_rule(Rule::Breach);
    // It sees, and shoots: nobody walks up to it.
    assert!(satchel(&think(&mut ai, &obs)).is_none());

    obs.tick += SEC;
    obs.m85.m86.works.clear();
    obs.m85.m86.tricks.smoke.push(Cloud {
        x: 21.0,
        z: 0.0,
        radius: 10.0,
        left: 12.0,
    });
    let (men, at) = satchel(&think(&mut ai, &obs)).expect("while it is blind");
    assert_eq!(men, 1);
    assert!(gap(at, (22.0, 0.0)) < 1.0);
    assert!(acted(&ai, Rule::SmokeAssault) >= 1);

    // The smoke is gone and it is not there any more: it was blown up.
    obs.tick += 20 * SEC;
    obs.m85.m86.tricks.smoke.clear();
    assert!(satchel(&think(&mut ai, &obs)).is_none());
    assert!(ai.tricks.nests.is_empty());
}

/// Engineers on a victory point their side holds.
fn engineers_at_home() -> PlayerObservation {
    let mut obs = bare(Faction::Soviet);
    seats(&mut obs);
    obs.points
        .push(point(5, PointKind::Victory, 0.0, Some(obs.team), 1.0));
    field(&mut obs, squad(1, SquadRole::Pioneer, -6.0, 3.0));
    obs.m60.wire_builders.push(1);
    obs
}

#[test]
fn wire_goes_on_his_side_of_the_wall() {
    let mut obs = engineers_at_home();
    obs.m85.m86.tricks.cover = vec![wall(70, 7.0, true), wall(71, -7.0, true)];
    let mut ai = playing(Rule::WireTraps);
    let laid = wires(&think(&mut ai, &obs));
    assert_eq!(laid.len(), 1);
    let at = laid[0].1;
    assert!((8.0..=9.5).contains(&at.0) && at.1.abs() < 0.1, "{at:?}");
    // Not while he is there.
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (30.0, 0.0),
        (-EAST, 1.0),
    );
    assert!(wires(&think(&mut playing(Rule::WireTraps), &obs)).is_empty());
}

#[test]
fn both_doors_of_the_house_are_wired_and_nobody_of_ours_goes_in() {
    let mut obs = engineers_at_home();
    obs.garrison_spots.push(ObservedGarrisonSpot {
        building_id: 3,
        x: 10.0,
        z: 0.0,
        radius: 5.0,
        squad_slots: 1,
        occupied: false,
        friendly: false,
    });
    let door = |z: f32, wired| HouseDoor {
        house: 3,
        door: (10.0, z),
        step: (10.0, z * 1.4),
        wired,
    };
    obs.m85.m86.tricks.doors = vec![door(5.0, false), door(-5.0, false)];
    let mut ai = playing(Rule::WireTraps);
    let first = wires(&think(&mut ai, &obs));
    assert_eq!(first.len(), 1);
    assert!(!ai.sealed(3));
    obs.tick += 45 * SEC;
    obs.m85.m86.tricks.doors[0].wired = true;
    let second = wires(&think(&mut ai, &obs));
    assert_eq!(second.len(), 1);
    assert!(gap(first[0].1, second[0].1) > 10.0);
    obs.m85.m86.tricks.doors[1].wired = true;
    think(&mut ai, &obs);
    assert!(ai.sealed(3));
}

#[test]
fn wire_on_both_sides_of_a_mine_leaves_the_way_over_it() {
    let mut obs = engineers_at_home();
    obs.m71.team_mines.push((12.0, -4.0));
    let mut ai = playing(Rule::WireTraps);
    let mut laid = Vec::new();
    for _ in 0..3 {
        for w in wires(&think(&mut ai, &obs)) {
            obs.m60.team_wire.push(w.1);
            laid.push(w.1);
        }
        obs.tick += 30 * SEC;
    }
    assert_eq!(laid.len(), 2, "{laid:?}");
    assert!(
        laid.iter()
            .all(|w| (gap(*w, (12.0, -4.0)) - 4.0).abs() < 0.2)
    );
    assert!((gap(laid[0], laid[1]) - 8.0).abs() < 0.2);
}

// ---- ambushes -----------------------------------------------------------------------

fn hide(obs: &mut PlayerObservation, id: u32, holds_fire: bool) {
    obs.m85.m86.postures.retain(|p| p.squad != id);
    obs.m85.m86.postures.push(Posture {
        squad: id,
        holds_fire,
        hidden: true,
    });
}

#[test]
fn a_hidden_squad_springs_its_ambush_at_its_own_distance() {
    let mut obs = bare(Faction::British);
    field(&mut obs, squad(1, SquadRole::EliteInfantry, 0.0, 0.0));
    hide(&mut obs, 1, false);
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (36.0, 0.0),
        (-EAST, 3.0),
    );
    let mut ai = playing(Rule::Ambush);
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 1, "it keeps quiet");

    obs.tick += 4;
    hide(&mut obs, 1, true);
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 0);

    // Near enough for a rifle; a squad with submachine guns waits on.
    (obs.enemies[0].x, obs.m68b.enemies[0].x) = (18.0, 18.0);
    obs.tick += 4;
    let mut guns = AiM86 { ..ai.clone() };
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 1, "now");
    obs.m60.close_range.push((1, 5.0));
    assert_eq!(toggles(&think(&mut guns, &obs), 1), 0);
    (obs.enemies[0].x, obs.m68b.enemies[0].x) = (11.0, 11.0);
    obs.tick += 4;
    assert_eq!(toggles(&think(&mut guns, &obs), 1), 1);
}

#[test]
fn an_ambush_does_not_watch_a_friend_die() {
    let mut obs = bare(Faction::British);
    field(&mut obs, squad(1, SquadRole::EliteInfantry, 0.0, 0.0));
    hide(&mut obs, 1, false);
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (36.0, 0.0),
        (-EAST, 3.0),
    );
    let mut friend = squad(2, SquadRole::LineInfantry, 10.0, 10.0);
    friend.in_combat = true;
    field(&mut obs, friend);
    assert_eq!(toggles(&think(&mut playing(Rule::Ambush), &obs), 1), 0);
}

#[test]
fn a_sniper_stays_quiet_until_the_other_one_shows_himself() {
    let mut obs = bare(Faction::Wehrmacht);
    field(&mut obs, squad(1, SquadRole::Sniper, 0.0, 0.0));
    hide(&mut obs, 1, false);
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (40.0, 0.0),
        (0.0, 0.0),
    );
    // No sniper was about: he shoots.
    assert_eq!(toggles(&think(&mut playing(Rule::Ambush), &obs), 1), 0);
    let mut ai = playing(Rule::Ambush);
    ai.tricks.sniper_seen = Some((obs.tick - 3 * SEC, (44.0, 6.0)));
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 1);
    hide(&mut obs, 1, true);
    obs.tick += 4;
    foe(&mut obs, 10, SquadRole::Sniper, (44.0, 6.0), (0.0, 0.0));
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 1, "there he is");
    assert!(ai.holds[&1].over.is_some());
}

#[test]
fn a_hidden_spotter_keeps_quiet_for_the_mortar() {
    let mut obs = bare(Faction::Soviet);
    mortar(&mut obs, 1, -40.0);
    field(&mut obs, squad(2, SquadRole::EliteInfantry, 0.0, 0.0));
    hide(&mut obs, 2, false);
    foe(
        &mut obs,
        9,
        SquadRole::MachineGun,
        (34.0, 0.0),
        (-EAST, 0.0),
    );
    assert_eq!(
        toggles(&think(&mut playing(Rule::SpotterFlares), &obs), 2),
        1
    );
    // A sniper only while the shells fall.
    obs.own_squads[1].role = SquadRole::Sniper;
    assert_eq!(
        toggles(&think(&mut playing(Rule::SpotterFlares), &obs), 2),
        0
    );
    let mut falls = obs.clone();
    let tube = &mut falls.m85.m86.tricks.tubes[0];
    (tube.barrage, tube.at) = (Some(A::BarrageHe), (34.0, 2.0));
    assert_eq!(
        toggles(&think(&mut playing(Rule::SpotterFlares), &falls), 2),
        1
    );
    obs.own_squads[1].role = SquadRole::EliteInfantry;
    // Nothing to spot for.
    obs.m85.m86.tricks.tubes[0].ready_in = 20.0;
    assert_eq!(
        toggles(&think(&mut playing(Rule::SpotterFlares), &obs), 2),
        0
    );
}

#[test]
fn a_flare_goes_up_over_the_tank_the_guns_lost() {
    let mut obs = bare(Faction::Wehrmacht);
    at_gun(&mut obs, 1, 0.0);
    field(&mut obs, squad(2, SquadRole::Mortar, -20.0, 0.0));
    obs.m85.m86.hand.push(card(2, A::BarrageFlare, 90.0));
    foe(&mut obs, 9, SquadRole::LightTank, (40.0, 0.0), (EAST, 3.0));
    obs.m68b.enemies[0].hp_ratio = 0.5;
    let mut ai = playing(Rule::SpotterFlares);
    let flare = |cmds: &[SimCommand]| {
        cmds.iter().any(|c| {
            matches!(c, SimCommand::ActivateSquadAbility { ability_stem, .. }
                if ability_stem == "BarrageFlare")
        })
    };
    assert!(!flare(&think(&mut ai, &obs)), "it is in sight");
    obs.enemies.clear();
    obs.m68b.enemies.clear();
    obs.tick += 2 * SEC;
    assert!(flare(&think(&mut ai, &obs)));
    obs.tick += 2 * SEC;
    assert!(!flare(&think(&mut ai, &obs)), "one is enough");
}

/// Two guns side by side, `behind` metres one behind the other, and a tank that comes.
fn two_guns(behind: f32, tank: f32) -> PlayerObservation {
    let mut obs = bare(Faction::Soviet);
    at_gun(&mut obs, 1, 0.0);
    at_gun(&mut obs, 2, -behind);
    foe(&mut obs, 9, SquadRole::LightTank, (tank, 0.0), (-EAST, 4.0));
    obs
}

#[test]
fn two_guns_shoot_at_the_tank_together() {
    // Deep in the reach of the first, at the edge of that of the second.
    let obs = two_guns(22.0, 36.0);
    let alone = playing(Rule::GunAmbush);
    assert_eq!(toggles(&think(&mut alone.clone(), &obs), 1), 0);
    let mut both = alone.with_rule(Rule::GunVolley);
    assert_eq!(toggles(&think(&mut both, &obs), 1), 1);
    assert_eq!(acted(&both, Rule::GunVolley), 1);

    // Both reach it well: both fire in the same breath.
    let mut obs = two_guns(22.0, 24.0);
    obs.tick += 4;
    for id in [1, 2] {
        obs.m85.m86.postures.push(Posture {
            squad: id,
            holds_fire: true,
            hidden: false,
        });
    }
    let cmds = think(&mut both, &obs);
    assert_eq!((toggles(&cmds, 1), toggles(&cmds, 2)), (1, 1), "{cmds:?}");
}

#[test]
fn a_gun_waits_until_the_second_one_is_laid() {
    let mut obs = two_guns(4.0, 34.0);
    obs.m68b.enemies[0].speed = 0.0;
    obs.m85.guns[1].setup = 0.6;
    let mut ai = playing(Rule::GunAmbush).with_rule(Rule::GunVolley);
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 1);
    obs.tick += SEC;
    obs.m85.guns[1].setup = 1.0;
    obs.m85.m86.postures.push(Posture {
        squad: 1,
        holds_fire: true,
        hidden: false,
    });
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 1, "now both shoot");
    // It has only just begun: that takes too long.
    let mut obs = two_guns(4.0, 34.0);
    obs.m68b.enemies[0].speed = 0.0;
    obs.m85.guns[1].setup = 0.1;
    let mut ai = playing(Rule::GunAmbush).with_rule(Rule::GunVolley);
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 0);
}

#[test]
fn a_gun_does_not_wait_with_the_tank_at_its_throat() {
    let obs = two_guns(40.0, 20.0);
    let mut ai = playing(Rule::GunAmbush).with_rule(Rule::GunVolley);
    assert_eq!(toggles(&think(&mut ai, &obs), 1), 0);
}

// ---- the whole field ----------------------------------------------------------------

#[test]
fn an_army_in_one_place_is_noticed_after_a_while() {
    let mut obs = bare(Faction::Okw);
    for (id, z) in [(9, 0.0), (10, 10.0), (11, -12.0), (12, 20.0), (13, 6.0)] {
        foe(&mut obs, id, SquadRole::LineInfantry, (30.0, z), (0.0, 0.0));
    }
    let mut ai = playing(Rule::Pincer);
    // Nobody stands before him: every squad is needed there.
    think(&mut ai, &obs);
    obs.tick += 5 * SEC;
    think(&mut ai, &obs);
    assert_eq!(ai.overcommitted(&obs), None);
    for id in 1..=5 {
        let z = id as f32 * 8.0 - 24.0;
        field(&mut obs, squad(id, SquadRole::LineInfantry, -5.0, z));
    }
    think(&mut ai, &obs);
    assert_eq!(ai.overcommitted(&obs), None);
    obs.tick += 5 * SEC;
    think(&mut ai, &obs);
    let at = ai.overcommitted(&obs).expect("he is all there");
    assert!((at.0 - 30.0).abs() < 1.0);
    // Two of them went elsewhere, with a tank.
    for (i, z) in [(0, -110.0), (1, -115.0)] {
        obs.enemies[i].z = z;
    }
    foe(
        &mut obs,
        14,
        SquadRole::LightTank,
        (30.0, -120.0),
        (0.0, 0.0),
    );
    obs.tick += 5 * SEC;
    think(&mut ai, &obs);
    assert_eq!(ai.overcommitted(&obs), None);
}

#[test]
fn a_panther_for_the_hedges_and_an_elefant_for_the_plain() {
    let mut obs = bare(Faction::Wehrmacht);
    let ai = playing(Rule::HeavyPick);
    let key = crate::ai_unorthodox::ELEFANT_CARD;
    obs.m85.m86.tricks.openness = Some(0.4);
    assert!(ai.leaves_heavy(&obs, key) && !ai.saves_for_heavy(&obs));
    assert!(!ai.leaves_heavy(&obs, "tiger_unlock"));
    obs.m85.m86.tricks.openness = Some(0.8);
    assert!(!ai.leaves_heavy(&obs, key) && ai.saves_for_heavy(&obs));
    // Too early to save for it: nobody looks at the map yet.
    obs.m85.m86.tricks.openness = None;
    assert!(!ai.saves_for_heavy(&obs) && !ai.leaves_heavy(&obs, key));
}

#[test]
fn whoever_looks_into_the_overwatch_circle_is_chased_off() {
    let mut obs = bare(Faction::Soviet);
    mortar(&mut obs, 1, -30.0);
    field(&mut obs, squad(2, SquadRole::LineInfantry, 5.0, 4.0));
    field(&mut obs, squad(3, SquadRole::LightTank, 0.0, 0.0));
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (32.0, 0.0),
        (0.0, 0.0),
    );
    let mut ai = playing(Rule::BlindOverwatch);
    assert!(think(&mut ai, &obs).is_empty(), "no circle");
    obs.m85.m86.late.zones.push(SeenZone {
        ours: false,
        x: 12.0,
        z: 0.0,
        radius: 20.0,
        vehicles_only: true,
        left: 20.0,
    });
    let cmds = think(&mut ai, &obs);
    let (_, at) = smoke(&cmds).expect("smoke on the spotter");
    assert!(gap(at, (32.0, 0.0)) <= 6.0);
    assert!(cmds.iter().any(|c| matches!(
        c,
        SimCommand::AttackSquad {
            squad_id: 2,
            target_id: 9
        }
    )));
}

#[test]
fn openness_tells_a_steppe_from_a_town() {
    let open = world(vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)]).openness();
    let lab = SimWorld::from_map(arena(), 1).openness();
    assert!((0.0..=1.0).contains(&open) && (0.0..=1.0).contains(&lab));
    assert!(lab > 0.65, "flat ground with four houses: {lab}");
}

// ---- the lab ------------------------------------------------------------------------

/// The tricks, and the preset where each has a reason to be played.
const TRICKS: [(Rule, &str); 11] = [
    (Rule::SmokeCancel, "mortar_smoke_swap"),
    (Rule::SmokeCap, "smoke_on_the_point"),
    (Rule::DoubleShell, "mortar_volley"),
    (Rule::CoverBreach, "doomed_wall"),
    (Rule::WireTraps, "wire_on_the_point"),
    (Rule::Ambush, "hidden_squads"),
    (Rule::SpotterFlares, "hidden_squads"),
    (Rule::GunVolley, "two_gun_volley"),
    (Rule::SmokeAssault, "nest_storm"),
    (Rule::Pincer, "army_in_one_lane"),
    (Rule::BlindOverwatch, "overwatch_eyes"),
];

/// What level 20 played before the tricks.
fn before() -> RuleSet {
    let first = Rule::CoverBreach as usize;
    RULES[first..]
        .iter()
        .fold(RuleSet::for_level(20), |set, r| set.without(r.rule))
}

/// One run of `scenario`, with `extra` for the measured side only: the report, and how often
/// each rule acted. It ends early once `until` did.
fn play(
    scenario: &LabScenario,
    stats: &ArmyStatsDb,
    seed: u64,
    extra: &[Rule],
    until: Option<Rule>,
) -> (ArmoredMicroReport, Vec<u32>) {
    let mut world = scenario.open(stats, seed).expect("the preset stands up");
    let mut ais: Vec<TacticalAiController> = (0..2u8)
        .map(|p| {
            let mut ai = ai_with_terrain(TacticalAiController::new_with_level(p, 20), &world);
            ai.m86.rules = before();
            if p == SUBJECT {
                ai.m86.rules = extra.iter().fold(before(), |set, r| set.with(*r));
            }
            ai
        })
        .collect();
    let mut probe = LabProbe::new(&world, SUBJECT);
    for _ in 0..u64::from(scenario.secs) * SEC {
        let given: Vec<(u8, Vec<SimCommand>)> = (0u8..)
            .zip(&mut ais)
            .filter(|(_, ai)| ai.thinks_at(world.tick))
            .map(|(p, ai)| (p, ai.decide(&world.observe(p))))
            .collect();
        for (p, cmds) in given {
            world.apply_commands(p, &cmds);
        }
        world.step();
        probe.on_tick(&world);
        if until.is_some_and(|r| acted(&ais[0].m86, r) > 0) {
            break;
        }
    }
    (probe.finish(&world), ais[0].m86.acted.clone())
}

/// Each trick is played by the real AI in the real sim. The rarest, an ambush, comes up in one
/// run of thirty, so there are that many seeds to find it in.
#[test]
fn every_trick_happens_in_its_preset() {
    let stats = ArmyStatsDb::defaults();
    std::thread::scope(|threads| {
        for (rule, key) in TRICKS {
            let stats = &stats;
            threads.spawn(move || {
                let presets = scenarios_named(key);
                let done = (1..=32u64).any(|seed| {
                    presets.iter().any(|s| {
                        let (_, acts) = play(s, stats, seed, &[rule], Some(rule));
                        acts.get(rule as usize).is_some_and(|n| *n > 0)
                    })
                });
                assert!(done, "{rule:?} never acted in {key}");
            });
        }
    });
}

/// What each trick is worth in its preset, against the same army without it.
/// `cargo test --release -p poz2-sim --lib what_each_trick -- --ignored --nocapture`,
/// `TRICK_SEEDS=<n>`, `TRICK_ONLY=<text>`.
#[test]
#[ignore = "a measurement, not a check"]
fn what_each_trick_is_worth_in_the_lab() {
    let setting = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let seeds = setting("TRICK_SEEDS").map_or(16, |n| n.parse().expect("a number"));
    let only = setting("TRICK_ONLY").unwrap_or_default();
    let stats = ArmyStatsDb::defaults();
    println!(
        "{:<16} {:<20} {:>5} {:>6} | {:>13} | {:>13} | {:>13} | {:>13}",
        "rule", "preset", "runs", "acts", "trade", "value added", "foot alive %", "tickets added"
    );
    for (rule, key) in TRICKS {
        if !format!("{rule:?} {key}").contains(&only) {
            continue;
        }
        let jobs: Vec<(LabScenario, u64, bool)> = scenarios_named(key)
            .into_iter()
            .flat_map(|s| {
                (1..=seeds).flat_map(move |seed| [false, true].map(|on| (s.clone(), seed, on)))
            })
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let sums = std::sync::Mutex::new([[0.0f64; 6]; 2]);
        let done = std::sync::Mutex::new(std::collections::BTreeMap::new());
        std::thread::scope(|threads| {
            for _ in 0..12 {
                threads.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((s, seed, on)) = jobs.get(i) else {
                            break;
                        };
                        let extra: &[Rule] = if *on { &[rule] } else { &[] };
                        let (r, acts) = play(s, &stats, *seed, extra, None);
                        let mut sums = sums.lock().unwrap();
                        let row = &mut sums[usize::from(*on)];
                        let add = [
                            r.value_trade.part,
                            r.value_trade.whole,
                            r.foot_survival.part,
                            r.foot_survival.whole,
                            r.ticket_swing.part,
                            f64::from(acts.get(rule as usize).copied().unwrap_or(0)),
                        ];
                        for (sum, n) in row.iter_mut().zip(add) {
                            *sum += n;
                        }
                        let value = r.value_trade.part - r.value_trade.whole;
                        done.lock().unwrap().insert(i, [value, r.ticket_swing.part]);
                    }
                });
            }
        });
        let done = done.into_inner().unwrap();
        let n = jobs.len() as f64 / 2.0;
        // What the trick adds to one run, with its standard error.
        let adds = |k: usize| {
            let diffs: Vec<f64> = (0..jobs.len() / 2)
                .map(|pair| done[&(pair * 2 + 1)][k] - done[&(pair * 2)][k])
                .collect();
            let mean = diffs.iter().sum::<f64>() / n;
            let var = diffs.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
            format!("{mean:+.0} +-{:.0}", (var / n).sqrt())
        };
        let sums = sums.into_inner().unwrap();
        let of = |f: &dyn Fn(&[f64; 6]) -> f64, places: usize| {
            format!("{:.places$} > {:.places$}", f(&sums[0]), f(&sums[1]))
        };
        println!(
            "{:<16} {:<20} {:>5} {:>6.2} | {:>13} | {:>13} | {:>13} | {:>13}",
            RULES[rule as usize].key,
            key,
            n,
            sums[1][5] / n,
            of(&|s| s[0] / s[1].max(1.0), 2),
            adds(0),
            of(&|s| 100.0 * s[2] / s[3].max(1.0), 0),
            adds(1),
        );
    }
}
