//! What the AI does with its armor ([`crate::ai_armor`]) and in the late game
//! ([`crate::ai_late_game`]). What each rule is worth over whole fights is measured in the
//! tactical lab (`tests/tactical_lab.rs`, `docs/bug-log.md`).
use super::ai_tactics_tests::{bare, field, foe, gap, point, squad};
use crate::ai_armor::{Hull, HullClass, Post, Withdraws, second_welder};
use crate::ai_ladder::{Rule, RuleSet, SEC};
use crate::ai_late_game::{Digger, SeenZone, finish_decaps};
use crate::ai_observed_enemies::{KnownRetreatPoint, RetreatPointKind};
use crate::{
    Faction, ObservedHazard, PlayerObservation, PointKind, SimCommand, SquadRole,
    TacticalAiController,
};

type At = (f32, f32);

/// The enemy's headquarters are 220 m to the east of ours.
fn ground(army: Faction) -> PlayerObservation {
    let mut obs = bare(army);
    obs.m68b.retreat_points = vec![KnownRetreatPoint {
        owner: 1,
        x: 110.0,
        z: 0.0,
        kind: RetreatPointKind::Hq,
    }];
    obs
}

/// An AI that plays `rules` and no other.
fn playing(rules: &[Rule]) -> TacticalAiController {
    let mut ai = TacticalAiController::new_with_level(0, 20);
    ai.m86.rules = rules.iter().fold(RuleSet::default(), |set, r| set.with(*r));
    ai
}

/// A medium tank: 640 hit points, 40 m, a turret.
fn hull(id: u32, class: HullClass) -> Hull {
    Hull {
        squad: id,
        class,
        hp: 640.0,
        max_hp: 640.0,
        front: 160.0,
        size: 22.0,
        range: 40.0,
        damage: 160.0,
        pen: 120.0,
        accuracy: 0.03,
        rounds: 0.2,
        half_arc: None,
        vehicles_only: None,
    }
}

/// An own vehicle at `at`.
fn own(obs: &mut PlayerObservation, h: Hull, role: SquadRole, at: At) {
    let mut s = squad(h.squad, role, at.0, at.1);
    s.hp_ratio = h.hp / h.max_hp;
    field(obs, s);
    obs.m85.m86.armor.own.push(h);
}

/// An enemy vehicle or gun at `at`, in sight.
fn enemy(obs: &mut PlayerObservation, h: Hull, role: SquadRole, at: At) {
    foe(obs, h.squad, role, at, (0.0, 0.0));
    obs.m85.m86.armor.foes.push(h);
}

fn hunter(id: u32) -> Hull {
    Hull {
        range: 60.0,
        ..hull(id, HullClass::Hunter)
    }
}

fn post(ai: &mut TacticalAiController, obs: &PlayerObservation, id: u32) -> Option<Post> {
    let sq = obs.own_squads.iter().find(|s| s.id == id).unwrap().clone();
    ai.late_post(obs, &sq).or_else(|| ai.armor_post(obs, &sq))
}

fn driven(post: Option<Post>) -> (At, bool) {
    match post {
        Some(Post::Drive { to, back, .. }) => (to, back),
        other => panic!("it stands: {other:?}"),
    }
}

// ---- tank destroyers ----------------------------------------------------------------

#[test]
fn a_tank_destroyer_waits_behind_the_foremost_squad() {
    let mut obs = ground(Faction::Soviet);
    own(&mut obs, hunter(1), SquadRole::TankDestroyer, (30.0, 0.0));
    field(&mut obs, squad(2, SquadRole::LineInfantry, 20.0, 0.0));
    let mut ai = playing(&[Rule::TankReserve]);
    let (to, back) = driven(post(&mut ai, &obs, 1));
    assert!(
        (0.0..=6.0).contains(&to.0),
        "behind the squad at 20: {to:?}"
    );
    assert!(back, "its nose stays towards the enemy");
    // Without the rule it is nobody's business.
    assert_eq!(post(&mut playing(&[]), &obs, 1), None);
}

#[test]
fn a_tank_destroyer_keeps_the_distance_its_gun_allows() {
    let mut obs = ground(Faction::Soviet);
    own(&mut obs, hunter(1), SquadRole::TankDestroyer, (0.0, 0.0));
    field(&mut obs, squad(2, SquadRole::LineInfantry, 15.0, 0.0));
    let tank = hull(90, HullClass::Tank);
    enemy(&mut obs, tank, SquadRole::LightTank, (52.0, 0.0));
    let mut ai = playing(&[Rule::TankReserve]);
    assert_eq!(
        post(&mut ai, &obs, 1),
        Some(Post::Stand),
        "in its reach, out of his"
    );
    // He comes to where he can shoot: it goes back by as much.
    obs.enemies[0].x = 38.0;
    let (to, back) = driven(post(&mut ai, &obs, 1));
    assert!(back && to.0 < -5.0, "{to:?}");
    // Infantry is worse than any tank.
    foe(
        &mut obs,
        91,
        SquadRole::LineInfantry,
        (20.0, 4.0),
        (0.0, 0.0),
    );
    let (to, back) = driven(post(&mut ai, &obs, 1));
    assert!(back && gap(to, (20.0, 4.0)) >= 28.0, "{to:?}");
}

#[test]
fn a_gun_for_armor_waits_for_armor_only_while_there_is_some() {
    let press = |cmds: &[SimCommand]| {
        matches!(cmds, [SimCommand::TogglePrioritizeVehicles { squad_id: 1 }])
    };
    let mut obs = ground(Faction::Soviet);
    let me = Hull {
        vehicles_only: Some(false),
        ..hunter(1)
    };
    own(&mut obs, me, SquadRole::TankDestroyer, (0.0, 0.0));
    foe(
        &mut obs,
        91,
        SquadRole::LineInfantry,
        (40.0, 0.0),
        (0.0, 0.0),
    );
    let mut ai = playing(&[Rule::ArmorFirst]);
    let mut cmds = Vec::new();
    ai.armor_first(&obs, &mut cmds);
    assert!(cmds.is_empty(), "infantry only: it shoots at that");
    enemy(
        &mut obs,
        hull(90, HullClass::Tank),
        SquadRole::LightTank,
        (70.0, 0.0),
    );
    ai.armor_first(&obs, &mut cmds);
    assert!(press(&cmds), "{cmds:?}");
    // The tank is gone: off again, but not at once.
    obs.m85.m86.armor.own[0].vehicles_only = Some(true);
    obs.enemies.pop();
    cmds.clear();
    ai.armor_first(&obs, &mut cmds);
    assert!(cmds.is_empty());
    obs.tick += 4 * SEC;
    ai.armor_first(&obs, &mut cmds);
    assert!(press(&cmds), "{cmds:?}");
}

// ---- light vehicles -----------------------------------------------------------------

fn armored_car(id: u32) -> Hull {
    Hull {
        hp: 320.0,
        max_hp: 320.0,
        front: 25.0,
        ..hull(id, HullClass::LightGun)
    }
}

/// A Luchs: a machine cannon that is no match for a real gun.
fn luchs(id: u32) -> Hull {
    Hull {
        class: HullClass::Light,
        damage: 20.0,
        pen: 25.0,
        rounds: 1.0,
        ..armored_car(id)
    }
}

#[test]
fn an_armored_car_goes_after_the_light_vehicle_it_beats() {
    let mut obs = ground(Faction::British);
    own(&mut obs, armored_car(1), SquadRole::AssaultGun, (0.0, 0.0));
    enemy(&mut obs, luchs(90), SquadRole::ScoutVehicle, (75.0, 0.0));
    let mut ai = playing(&[Rule::LightHunt]);
    let (to, _) = driven(post(&mut ai, &obs, 1));
    assert!(gap(to, (75.0, 0.0)) <= 40.0, "into its own reach: {to:?}");
    // Not under the barrel of an anti-tank gun: from another side, or not at all.
    let pak = hull(91, HullClass::Gun);
    enemy(&mut obs, pak, SquadRole::AtGun, (85.0, 0.0));
    match post(&mut ai, &obs, 1) {
        Some(Post::Drive { to, .. }) => assert!(gap(to, (85.0, 0.0)) >= 45.0, "{to:?}"),
        other => assert!(matches!(other, None | Some(Post::Stand)), "{other:?}"),
    }
    // A medium tank is no prey.
    let mut big = ground(Faction::British);
    own(&mut big, armored_car(1), SquadRole::AssaultGun, (0.0, 0.0));
    enemy(
        &mut big,
        hull(90, HullClass::Tank),
        SquadRole::LightTank,
        (75.0, 0.0),
    );
    assert_eq!(post(&mut ai, &big, 1), None);
}

// ---- repairs ------------------------------------------------------------------------

#[test]
fn a_hurt_tank_is_mended_behind_the_line_when_nobody_is_about() {
    let mut obs = ground(Faction::Soviet);
    let hurt = Hull {
        hp: 200.0,
        ..hull(1, HullClass::Tank)
    };
    own(&mut obs, hurt, SquadRole::LightTank, (-20.0, 0.0));
    field(&mut obs, squad(2, SquadRole::LineInfantry, 10.0, 0.0));
    field(&mut obs, squad(3, SquadRole::Pioneer, -40.0, 0.0));
    let ai = playing(&[Rule::ForwardRepair]);
    let waits = |obs: &PlayerObservation| ai.withdraws(obs, &obs.own_squads[0]);
    assert_eq!(waits(&obs), Withdraws::Waits);
    foe(&mut obs, 90, SquadRole::LightTank, (40.0, 0.0), (0.0, 0.0));
    assert_eq!(waits(&obs), Withdraws::On, "a tank 60 m away");
    obs.enemies.clear();
    obs.own_squads.pop();
    assert_eq!(waits(&obs), Withdraws::On, "nobody there who could mend it");
}

/// Who is sent to which vehicle.
fn welds(cmds: &[SimCommand]) -> Vec<(u32, u32)> {
    cmds.iter()
        .filter_map(|c| match c {
            SimCommand::RepairVehicle {
                squad_id,
                target_squad_id,
            } => Some((*squad_id, *target_squad_id)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_weld_that_saves_the_tank_one_more_shell_is_made_at_the_front() {
    let sent = |hp: f32, foe_at: Option<At>| {
        let mut obs = ground(Faction::Soviet);
        let tank = Hull {
            hp,
            ..hull(1, HullClass::Tank)
        };
        own(&mut obs, tank, SquadRole::LightTank, (0.0, 0.0));
        field(&mut obs, squad(2, SquadRole::Pioneer, -20.0, 0.0));
        if let Some(at) = foe_at {
            foe(&mut obs, 90, SquadRole::LineInfantry, at, (0.0, 0.0));
        }
        let (mut pool, mut cmds, mut reserved) = (vec![1], Vec::new(), Vec::new());
        playing(&[Rule::TouchRepair]).touch_repair(&obs, &mut pool, &[0], &mut cmds, &mut reserved);
        welds(&cmds)
    };
    // 480 hit points are three shells of 160, 490 are four.
    assert_eq!(sent(480.0, None), [(2, 1)]);
    assert_eq!(sent(470.0, None), [(2, 1)]);
    assert_eq!(sent(560.0, None), [], "a weld changes nothing");
    assert_eq!(sent(640.0, None), [], "it is whole");
    assert_eq!(sent(480.0, Some((30.0, 0.0))), [], "under fire");
}

#[test]
fn two_squads_mend_one_tank() {
    let mut obs = ground(Faction::Soviet);
    own(
        &mut obs,
        hull(1, HullClass::Tank),
        SquadRole::LightTank,
        (-60.0, 0.0),
    );
    for (id, x) in [(2, -70.0), (3, -80.0), (4, -90.0)] {
        field(&mut obs, squad(id, SquadRole::Pioneer, x, 0.0));
    }
    let mut cmds = vec![SimCommand::RepairVehicle {
        squad_id: 2,
        target_squad_id: 1,
    }];
    let (mut idle, mut reserved) = (vec![2, 3], Vec::new());
    second_welder(&obs, &mut idle, &[0], &mut cmds, &mut reserved);
    assert_eq!(welds(&cmds), [(2, 1), (3, 1)], "the nearer one helps");
    second_welder(&obs, &mut idle, &[0], &mut cmds, &mut reserved);
    assert_eq!(welds(&cmds).len(), 2, "two are enough");
}

// ---- command tanks and hull down ----------------------------------------------------

#[test]
fn a_command_tank_stays_behind_the_tank_it_helps() {
    let mut obs = ground(Faction::Wehrmacht);
    own(
        &mut obs,
        hull(1, HullClass::Command),
        SquadRole::LightTank,
        (30.0, 0.0),
    );
    own(
        &mut obs,
        hull(2, HullClass::Tank),
        SquadRole::LightTank,
        (10.0, 0.0),
    );
    let mut ai = playing(&[Rule::CommandEscort]);
    let (to, back) = driven(post(&mut ai, &obs, 1));
    assert!(back && (to.0 + 12.0).abs() <= 2.0, "22 m behind: {to:?}");
    obs.own_squads[0].x = -12.0;
    assert_eq!(post(&mut ai, &obs, 1), Some(Post::Stand));
}

#[test]
fn a_heavy_hunter_digs_in_for_tanks_and_gets_out_for_infantry() {
    let mut obs = ground(Faction::Wehrmacht);
    let elefant = Hull {
        front: 400.0,
        range: 70.0,
        ..hunter(1)
    };
    own(&mut obs, elefant, SquadRole::TankDestroyer, (0.0, 0.0));
    field(&mut obs, squad(2, SquadRole::LineInfantry, 15.0, 0.0));
    obs.m85.m86.late.diggers.push(Digger {
        squad: 1,
        stem: "german_hulldown_tanks_mp".into(),
        on: false,
        heading: std::f32::consts::FRAC_PI_2,
    });
    enemy(
        &mut obs,
        hull(90, HullClass::Tank),
        SquadRole::LightTank,
        (80.0, 0.0),
    );
    let mut ai = playing(&[Rule::HullDown]);
    assert_eq!(post(&mut ai, &obs, 1), None, "it has just arrived");
    obs.tick += 3 * SEC;
    assert_eq!(post(&mut ai, &obs, 1), Some(Post::DigIn));
    obs.m85.m86.late.diggers[0].on = true;
    obs.tick += SEC;
    assert_eq!(post(&mut ai, &obs, 1), Some(Post::Hold));
    foe(
        &mut obs,
        91,
        SquadRole::LineInfantry,
        (24.0, 0.0),
        (0.0, 0.0),
    );
    assert_eq!(
        post(&mut ai, &obs, 1),
        Some(Post::DigIn),
        "out before the snare flies"
    );
    // A thin-skinned one never digs in.
    obs.enemies.pop();
    obs.m85.m86.late.diggers[0].on = false;
    obs.m85.m86.armor.own[0].front = 140.0;
    obs.tick += 60 * SEC;
    assert_eq!(post(&mut ai, &obs, 1), None);
}

// ---- overwatch strikes --------------------------------------------------------------

#[test]
fn anti_tank_overwatch_waits_for_armor_that_cannot_get_away() {
    let mut obs = ground(Faction::Soviet);
    let ai = playing(&[Rule::AtOverwatch]);
    enemy(
        &mut obs,
        hull(90, HullClass::Tank),
        SquadRole::LightTank,
        (40.0, 0.0),
    );
    assert_eq!(ai.overwatch_spot(&obs), None, "one tank drives out of it");
    obs.m85.m86.late.lame = vec![90];
    assert_eq!(
        ai.overwatch_spot(&obs),
        Some((40.0, 0.0)),
        "not on a dead engine"
    );
    obs.m85.m86.late.lame.clear();
    let elefant = Hull {
        hp: 1280.0,
        max_hp: 1280.0,
        ..hull(91, HullClass::Hunter)
    };
    enemy(&mut obs, elefant, SquadRole::TankDestroyer, (60.0, 20.0));
    assert!(ai.overwatch_spot(&obs).is_some(), "a slow heavy one");
}

fn circle(ours: bool, x: f32) -> SeenZone {
    SeenZone {
        ours,
        x,
        z: 0.0,
        radius: 30.0,
        vehicles_only: true,
        left: 20.0,
    }
}

#[test]
fn vehicles_leave_the_enemys_circle_and_stay_out_of_it() {
    let mut obs = ground(Faction::Soviet);
    own(
        &mut obs,
        hull(1, HullClass::Tank),
        SquadRole::LightTank,
        (0.0, 0.0),
    );
    field(&mut obs, squad(2, SquadRole::LineInfantry, 5.0, 0.0));
    obs.m85.m86.late.zones.push(circle(false, 10.0));
    let mut ai = playing(&[Rule::LeaveOverwatch]);
    let (mut cmds, mut handled) = (Vec::new(), Vec::new());
    ai.leave_overwatch(&obs, &mut cmds, &mut handled);
    assert_eq!(handled, [1], "the guns fire at vehicles: the men stay");
    let to = cmds
        .iter()
        .find_map(|c| match *c {
            SimCommand::Move { x, z, .. } | SimCommand::ReverseMove { x, z, .. } => Some((x, z)),
            _ => None,
        })
        .expect("it drives");
    assert!(gap(to, (10.0, 0.0)) > 31.0, "{to:?}");
    // 26 m through the open under those guns: in smoke.
    assert!(
        cmds.iter()
            .any(|c| matches!(c, SimCommand::PopVehicleSmoke { squad_id: 1 })),
        "{cmds:?}"
    );
    let drive = |id, x| SimCommand::Move {
        squad_id: id,
        x,
        z: 0.0,
        facing: None,
    };
    let mut plans = vec![drive(1, 15.0), drive(1, 60.0), drive(2, 15.0)];
    ai.keep_out_of_overwatch(&obs, &mut plans);
    assert_eq!(plans, [drive(1, 60.0), drive(2, 15.0)]);
    // Their own circle is no reason to go.
    obs.m85.m86.late.zones[0].ours = true;
    let (mut cmds, mut handled) = (Vec::new(), Vec::new());
    ai.leave_overwatch(&obs, &mut cmds, &mut handled);
    assert!(cmds.is_empty() && handled.is_empty());
}

// ---- batteries, points --------------------------------------------------------------

#[test]
fn a_rocket_truck_drives_off_before_somebody_is_on_top_of_it() {
    let mut obs = ground(Faction::Soviet);
    let truck = hull(1, HullClass::Battery);
    own(&mut obs, truck, SquadRole::RocketArtillery, (0.0, 0.0));
    let mut ai = playing(&[Rule::BatteryGuard]);
    let mut run = |obs: &PlayerObservation| {
        let (mut cmds, mut handled) = (Vec::new(), Vec::new());
        ai.guard_batteries(obs, &mut cmds, &mut handled);
        handled
    };
    foe(
        &mut obs,
        90,
        SquadRole::LineInfantry,
        (60.0, 0.0),
        (0.0, 0.0),
    );
    assert!(run(&obs).is_empty(), "far enough away");
    obs.enemies[0].x = 35.0;
    assert_eq!(run(&obs), [1]);
}

#[test]
fn an_idle_crew_takes_the_empty_point_behind_the_front() {
    let mut obs = ground(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::Mortar, -60.0, 0.0));
    obs.points
        .push(point(3, PointKind::Strategic, -40.0, None, 0.0));
    obs.points.push(point(4, PointKind::Fuel, 40.0, None, 0.0));
    let mut ai = playing(&[Rule::IdleRecap]);
    let mut go = |obs: &PlayerObservation, mut claimed: Vec<u32>| {
        ai.idle_recap(obs, &obs.own_squads[0].clone(), &mut claimed)
    };
    let takes = Some(SimCommand::Capture {
        squad_id: 1,
        point_id: 3,
    });
    assert_eq!(go(&obs, vec![]), takes);
    assert_eq!(go(&obs, vec![3]), None, "somebody is on his way");
    foe(
        &mut obs,
        90,
        SquadRole::LineInfantry,
        (10.0, 0.0),
        (0.0, 0.0),
    );
    assert_eq!(go(&obs, vec![]), None, "an enemy 50 m from it");
}

#[test]
fn the_last_seconds_of_a_decap_are_stood_through() {
    let run = SimCommand::Retreat { squad_id: 1 };
    let mut obs = ground(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::LineInfantry, 0.0, 0.0));
    // A tenth of twenty seconds is left on the enemy's flag.
    obs.points
        .push(point(3, PointKind::Fuel, 0.0, Some(1), 0.1));
    obs.m80
        .capturing
        .push(crate::ai_observed_captures::Capturing { squad: 1, point: 3 });
    let ai = playing(&[Rule::FinishDecap]);
    let stays = |obs: &PlayerObservation| {
        let mut cmds = vec![run.clone()];
        let held = finish_decaps(&ai, obs, &mut cmds);
        assert_eq!(held.is_empty(), !cmds.is_empty());
        cmds.is_empty()
    };
    assert!(stays(&obs));
    let shell = ObservedHazard {
        x: 2.0,
        z: 0.0,
        from_x: 60.0,
        from_z: 0.0,
        radius: 6.0,
        secs_left: 1.5,
        satchel: false,
            shell: false,
    };
    obs.incoming_hazards.push(shell);
    assert!(!stays(&obs), "not under a shell");
    obs.incoming_hazards.clear();
    obs.own_squads[0].models = 1;
    assert!(!stays(&obs), "not the last man");
    obs.own_squads[0].models = 4;
    obs.points[0].capture_progress = 0.5;
    assert!(!stays(&obs), "ten seconds are too many");
}
