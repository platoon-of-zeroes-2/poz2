//! The rules of the honing round of December 2026, one by one, and the decision model. What
//! they are worth over whole matches, `examples/ai_discipline.rs` measures.
use super::ai_tactics_tests::{bare, field, foe, gap, playing, point, squad, think, world};
use crate::ai_battle_craft::{BorrowedGun, ForwardPoint, Infiltrator, LooseWeapon, WireAhead};
use crate::ai_decision_model::{DecisionWeights, LEANINGS, ONE, WEIGHTS, field_features, sector_features};
use crate::ai_ladder::{AiM86, Card, Posture, Rule, RuleSet, SEC};
use crate::ai_ladder_tactics::Desk;
use crate::ai_objectives::AiM85;
use crate::ai_observed_dangers::ArtilleryZone;
use crate::ai_observed_match::GrenadeThrow;
use crate::ai_tactics::CounterNeeds;
use crate::squad_kits::{AbilityArchetype as A, AbilityTargetMode as Aim};
use crate::{
    Faction, ObservedHazard, ObservedSalvage, PlayerController, PlayerObservation, PointKind,
    SimCommand, SquadRole as R, TacticalAiController,
};

fn shell(x: f32, secs_left: f32) -> ObservedHazard {
    ObservedHazard {
        x,
        z: 0.0,
        from_x: x,
        from_z: 80.0,
        radius: 5.0,
        secs_left,
        satchel: false,
        shell: true,
    }
}

// ---- machine guns -------------------------------------------------------------------

#[test]
fn the_infantry_joins_a_gun_that_stands_out_front_alone() {
    use crate::ai_objectives::Wishes;
    use crate::ai_observed_enemies::{KnownRetreatPoint, RetreatPointKind};
    use crate::ai_team_lanes::LanePlan;
    let mut obs = bare(Faction::Wehrmacht);
    let hq = KnownRetreatPoint {
        owner: 1,
        x: 110.0,
        z: 0.0,
        kind: RetreatPointKind::Hq,
    };
    obs.m68b.retreat_points = vec![hq];
    obs.points = vec![point(7, PointKind::Victory, 0.0, Some(0), 1.0)];
    field(&mut obs, squad(1, R::LineInfantry, -30.0, 0.0));
    field(&mut obs, squad(2, R::MachineGun, -8.0, 0.0));
    let goes = |obs: &PlayerObservation, screen: bool| {
        let mut m85 = AiM85::default();
        m85.guns_want_company = screen;
        m85.survey(obs);
        let sq = &obs.own_squads[0];
        m85.objective(obs, sq, Wishes::default(), &LanePlan::default())
            .map(|p| p.id)
    };
    assert_eq!(goes(&obs, true), Some(7));
    assert_eq!(goes(&obs, false), None, "the gun used to be enough");
    // In front of the own base a gun needs nobody, and one squad with it is enough.
    obs.hq = (-10.0, 0.0);
    assert_eq!(goes(&obs, true), None);
    obs.hq = (-110.0, 0.0);
    field(&mut obs, squad(3, R::LineInfantry, 4.0, 0.0));
    assert_eq!(goes(&obs, true), None);
}

// ---- the opening --------------------------------------------------------------------

/// Where a rifle squad at `x` goes, with so much of the opening left, taking ground on its way.
fn first_errand(obs: &PlayerObservation, opening: f32, in_passing: bool) -> Option<u32> {
    use crate::ai_objectives::Wishes;
    use crate::ai_team_lanes::LanePlan;
    let mut m85 = AiM85::default();
    m85.opening = opening;
    m85.in_passing = in_passing;
    m85.survey(obs);
    m85.objective(obs, &obs.own_squads[0], Wishes::default(), &LanePlan::default())
        .map(|p| p.id)
}

#[test]
fn the_opening_takes_fuel_before_a_second_squad_goes_to_a_flag() {
    assert_eq!(AiM85::opening_left(0), 1.0);
    assert!(AiM85::opening_left(120 * SEC) < 1.0);
    assert_eq!(AiM85::opening_left(20 * 60 * SEC), 0.0);
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![
        point(1, PointKind::Victory, 0.0, None, 0.0),
        point(2, PointKind::Fuel, -100.0, None, 0.0),
    ];
    field(&mut obs, squad(1, R::LineInfantry, -45.0, 0.0));
    // Somebody takes the flag already.
    field(&mut obs, squad(2, R::LineInfantry, 0.0, 0.0));
    assert_eq!(first_errand(&obs, 1.0, false), Some(2));
    assert_eq!(first_errand(&obs, 0.0, false), Some(1), "two on a flag is right later on");
}

#[test]
fn a_free_point_beside_the_way_is_taken_in_passing() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![
        point(1, PointKind::Victory, 60.0, None, 0.0),
        point(2, PointKind::Strategic, 0.0, None, 0.0),
    ];
    field(&mut obs, squad(1, R::LineInfantry, -30.0, 0.0));
    let mut detour = |x: f32, owner: Option<u8>| {
        obs.points[1] = point(2, PointKind::Strategic, x, owner, 1.0);
        first_errand(&obs, 0.0, true)
    };
    assert_eq!(detour(0.0, None), Some(2), "it lies on the way");
    assert_eq!(detour(0.0, Some(0)), Some(1), "it is ours");
    assert_eq!(detour(-80.0, None), Some(1), "it lies behind");
}

#[test]
fn the_new_rules_are_for_those_who_know_the_map() {
    for level in 1..=20 {
        let rules = RuleSet::for_level(level);
        assert_eq!(rules.has(Rule::GroundFirst), level >= 5, "{level}");
        assert_eq!(rules.has(Rule::OnTheWay), level >= 5, "{level}");
        assert_eq!(rules.has(Rule::LeanTech), level >= 10, "{level}");
        assert_eq!(rules.has(Rule::FreshBooks), level >= 10, "{level}");
        assert_eq!(rules.has(Rule::EarlyArmour), level >= 10, "{level}");
    }
}

/// Once its tank is out an army wants the victory points more, and fuel less, than before.
#[test]
fn an_army_with_armour_out_fights_for_the_victory_points() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![point(1, PointKind::Victory, 0.0, None, 0.0)];
    let want = |out: bool| {
        let mut m85 = AiM85::default();
        m85.armour_out = out;
        m85.survey(&obs);
        m85.want
    };
    assert!(want(true).victory > want(false).victory);
    assert!(want(true).fuel < want(false).fuel);
}

/// The British and the Soviets save for a light vehicle once two squads stand, not for the tier.
#[test]
fn the_british_and_the_soviets_have_a_light_vehicle_early() {
    use crate::ai_vehicle_tactics::{Light, early_light};
    use crate::{BuildingKind as B, BuildingTech};
    let plan = |army: Faction, building: B, squads: u32, techs: &[BuildingTech]| {
        let mut obs = bare(army);
        obs.built_structures = vec![building];
        obs.building_techs = techs.to_vec();
        for id in 1..=squads {
            field(&mut obs, squad(id, R::LineInfantry, -90.0, 6.0 * id as f32));
        }
        (obs.resources.manpower, obs.resources.fuel) = (600.0, 150.0);
        let mut m85 = AiM85::default();
        m85.light = early_light(&obs, army);
        m85.light_vehicle(&obs, army)
    };
    let tech = BuildingTech::BritishAecRequisition;
    let research = Some(Light::Order(SimCommand::ResearchBuildingTech { tech }));
    assert_eq!(plan(Faction::British, B::Barracks, 2, &[]), research);
    assert_eq!(plan(Faction::British, B::Barracks, 1, &[]), None, "nobody to go with it");
    let car = Some(Light::Order(SimCommand::Produce { role: R::AssaultGun }));
    assert_eq!(plan(Faction::British, B::Barracks, 2, &[tech]), car);
    let variant = crate::UnitVariant::T70;
    let tank = Some(Light::Order(SimCommand::ProduceVariant { variant }));
    assert_eq!(plan(Faction::Soviet, B::MotorPool, 2, &[]), tank);
    assert_eq!(plan(Faction::Soviet, B::SupportDepot, 2, &[]), None);
    assert!(early_light(&bare(Faction::Okw), Faction::Okw).is_none());
}

/// With a tank about and no gun against it the bank is for the gun, however much the model
/// wants riflemen.
#[test]
fn the_model_leaves_the_money_for_an_anti_tank_gun() {
    let mut obs = bare(Faction::Wehrmacht);
    obs.built_structures = vec![crate::BuildingKind::Barracks];
    for id in 1..=3 {
        field(&mut obs, squad(id, R::LineInfantry, -90.0, 6.0 * id as f32));
    }
    let buys = |obs: &PlayerObservation, tanks: usize| {
        let needs = CounterNeeds {
            tanks,
            ..Default::default()
        };
        let mut ai = playing(Rule::DecisionModel);
        ai.brain.advice.leanings[0] = ONE;
        ai.mix(obs, Faction::Wehrmacht, needs, None, false, 0.0)
    };
    let rifles = Some(SimCommand::Produce {
        role: R::LineInfantry,
    });
    assert_eq!(buys(&obs, 0), rifles);
    assert_eq!(buys(&obs, 1), None, "it saves for the gun");
    field(&mut obs, squad(4, R::AtGun, -90.0, 0.0));
    assert_eq!(buys(&obs, 1), rifles, "it has one");
}

/// The model learned on small teams, and leaves bigger ones to the rules.
#[test]
fn the_model_leads_no_army_of_a_big_team() {
    let advice = |mates: usize| {
        let mut obs = bare(Faction::Soviet);
        obs.points = vec![point(1, PointKind::Victory, 0.0, None, 0.0)];
        obs.m85.m86.roster = (0..2 * mates as u8)
            .map(|player| crate::ai_ladder::RosterSeat {
                player,
                team: player % 2,
                army: Faction::Soviet,
            })
            .collect();
        let mut ai = playing(Rule::DecisionModel);
        ai.brain.weights = Some(std::sync::Arc::new(some_weights()));
        ai.think_it_over(&obs);
        ai.brain.advice.sectors.len()
    };
    assert_eq!([advice(1), advice(2), advice(3), advice(4)], [1, 1, 0, 0]);
}

/// The Oberkommando West's lean path leaves nothing out, and no other army has one.
#[test]
fn the_lean_path_goes_for_the_armour_and_leaves_nothing_out() {
    use crate::BuildingKind as B;
    use crate::ai::TechStep;
    use crate::ai_spending::{lean_path, own_path};
    let lean = lean_path(Faction::Okw).unwrap();
    assert_eq!(lean[1], TechStep::Build(B::MotorPool));
    let own = own_path(Faction::Okw);
    assert!(lean.len() == own.len() && own.iter().all(|step| lean.contains(step)));
    let others = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::British];
    assert!(others.into_iter().all(|army| lean_path(army).is_none()));
}

/// Every step of every path the computer follows is one the match lets it take, in that order.
/// (A Tank Depot asked for before its Motor Pool kept the Soviets without a vehicle all match.)
#[test]
fn no_tech_path_asks_for_a_building_the_match_refuses() {
    use crate::ai::TechStep;
    for army in [Faction::Soviet, Faction::Okw] {
        for strategy in crate::ai::ai_elite::strategies_for(army) {
            for lean in [false, true] {
                let mut w = world(vec![(0, army), (1, Faction::UsForces)]);
                let mut obs = w.observe(0);
                let rifles = squad(900, R::LineInfantry, obs.hq.0, obs.hq.1);
                obs.own_squads = (0..5).map(|n| crate::ObservedSquad { id: 900 + n, ..rifles.clone() }).collect();
                let mut ai = TacticalAiController::new_with_level(0, 20).with_strategy_seed(3);
                ai.m86.strategy = Some(strategy.key);
                let rules = ai.m86.rules;
                ai.m86.rules = if lean {
                    rules.with(Rule::LeanTech)
                } else {
                    rules.without(Rule::LeanTech)
                };
                ai.decide(&obs);
                for step in ai.elite_path(&obs, army).unwrap() {
                    let TechStep::Build(kind) = step else { continue };
                    assert!(w.building_unlocked(0, kind), "{army:?} {}: {kind:?}", strategy.key);
                    let mut b = w.buildings[0].clone();
                    (b.id, b.owner, b.kind) = (b.id + 500 + kind as u32, 0, kind);
                    w.buildings.push(b);
                    assert!(w.has_building(0, kind), "{kind:?} stands");
                }
            }
        }
    }
}

// ---- fair ears ----------------------------------------------------------------------

#[test]
fn only_masters_hear_where_a_shell_will_land() {
    for level in 1..=20 {
        assert_eq!(
            RuleSet::for_level(level).has(Rule::FairEars),
            level < 18,
            "{level}"
        );
    }
    let mut ai = playing(Rule::FairEars);
    let mut obs = bare(Faction::Soviet);
    obs.incoming_hazards = vec![shell(0.0, 1.0)];
    let seen = ai
        .without_unheard(&obs)
        .expect("the first shell comes unheard");
    assert!(seen.incoming_hazards.is_empty());
    // It has burst: the next one beside it is no surprise, one far off is.
    obs.tick += 2 * SEC;
    obs.incoming_hazards = vec![shell(6.0, 1.0)];
    assert!(ai.without_unheard(&obs).is_none());
    obs.incoming_hazards = vec![shell(60.0, 1.0)];
    assert!(
        ai.without_unheard(&obs)
            .unwrap()
            .incoming_hazards
            .is_empty()
    );
    // A grenade is seen as it is thrown.
    obs.incoming_hazards = vec![ObservedHazard {
        shell: false,
        ..shell(60.0, 1.0)
    }];
    assert!(ai.without_unheard(&obs).is_none());
}

#[test]
fn a_barrage_shows_with_its_first_round_and_a_marked_one_at_once() {
    let zone = |unmarked| ArtilleryZone {
        x: 0.0,
        z: 0.0,
        radius: 12.0,
        secs_left: 9.0,
        unmarked,
    };
    let mut ai = playing(Rule::FairEars);
    let mut obs = bare(Faction::Soviet);
    obs.m66.artillery = vec![zone(Some(3.0))];
    assert!(ai.without_unheard(&obs).unwrap().m66.artillery.is_empty());
    obs.tick += 2 * SEC;
    obs.m66.artillery = vec![zone(Some(1.0))];
    assert!(ai.without_unheard(&obs).unwrap().m66.artillery.is_empty());
    obs.tick += SEC;
    obs.m66.artillery = vec![zone(Some(1.5))];
    assert!(
        ai.without_unheard(&obs).is_none(),
        "the first round is down"
    );
    let mut ai = playing(Rule::FairEars);
    obs.m66.artillery = vec![zone(None)];
    assert!(ai.without_unheard(&obs).is_none(), "smoke marks it");
}

// ---- flares -------------------------------------------------------------------------

fn flare(squad: u32, munitions: f32) -> Card {
    Card {
        squad,
        stem: "flares".into(),
        kind: A::BarrageFlare,
        aim: Aim::GroundPoint,
        reach: 90.0,
        min: 10.0,
        munitions,
        on: false,
    }
}

/// One think with squad 1 on its way to point 7.
fn bound_for(ai: &mut AiM86, obs: &PlayerObservation, errand: Option<u32>) -> Vec<SimCommand> {
    let mut m85 = AiM85::default();
    ai.survey(obs);
    m85.survey(obs);
    m85.errands.extend(errand.map(|p| (1, (p, obs.tick))));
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

#[test]
fn a_flare_goes_over_the_dark_point_before_the_men_do() {
    let field_of = || {
        let mut obs = bare(Faction::Soviet);
        obs.points = vec![point(7, PointKind::Victory, 40.0, Some(1), 1.0)];
        field(&mut obs, squad(1, R::LineInfantry, -10.0, 0.0));
        field(&mut obs, squad(2, R::Mortar, -30.0, 0.0));
        obs.m85.m86.hand = vec![flare(2, 25.0)];
        obs
    };
    let lit = |cmds: &[SimCommand]| {
        cmds.iter().find_map(|c| match c {
            SimCommand::ActivateSquadAbility {
                squad_id: 2,
                target_x,
                target_z,
                ..
            } => Some((*target_x, *target_z)),
            _ => None,
        })
    };
    let obs = field_of();
    let at = lit(&bound_for(&mut playing(Rule::ProbeFlares), &obs, Some(7))).expect("a flare");
    assert!(gap(at, (40.0, 0.0)) < 10.0, "{at:?}");
    // Nobody goes there; it is not dark; it is ours; the mortar is busy; no money.
    let none = |obs: &PlayerObservation, errand| {
        assert_eq!(
            lit(&bound_for(&mut playing(Rule::ProbeFlares), obs, errand)),
            None
        );
    };
    none(&obs, None);
    let mut seen = field_of();
    foe(&mut seen, 9, R::MachineGun, (45.0, 0.0), (0.0, 0.0));
    none(&seen, Some(7));
    let mut ours = field_of();
    ours.points[0].owner_team = Some(0);
    none(&ours, Some(7));
    let mut busy = field_of();
    busy.m85.m86.craft.barraging = vec![2];
    none(&busy, Some(7));
    let mut poor = field_of();
    poor.resources.munitions = 30.0;
    none(&poor, Some(7));
}

// ---- raids --------------------------------------------------------------------------

/// Stormtroopers (squad 1) in a crater, a set-up machine gun (squad 9) 24 m off.
fn hideout() -> PlayerObservation {
    let mut obs = bare(Faction::Wehrmacht);
    field(&mut obs, squad(1, R::EliteInfantry, 0.0, 0.0));
    obs.own_squads[0].models = 5;
    obs.own_squads[0].max_models = 5;
    foe(&mut obs, 9, R::MachineGun, (24.0, 0.0), (0.0, 0.0));
    obs.m85.m86.craft.infiltrators = vec![Infiltrator {
        squad: 1,
        vet: 1,
        smoke: None,
    }];
    obs.m85.m86.postures = vec![Posture {
        squad: 1,
        holds_fire: false,
        hidden: true,
    }];
    obs.m85.throws = vec![GrenadeThrow {
        squad: 1,
        reach: 15.0,
        min: 0.0,
        munitions: 30.0,
    }];
    obs
}

fn toggles(cmds: &[SimCommand]) -> usize {
    cmds.iter()
        .filter(|c| matches!(c, SimCommand::ToggleHoldFire { squad_id: 1 }))
        .count()
}

#[test]
fn raiders_stalk_throw_burst_and_take_the_gun() {
    let mut ai = playing(Rule::AmbushSteal);
    let mut obs = hideout();
    let cmds = think(&mut ai, &obs);
    assert_eq!(toggles(&cmds), 1, "they hold their fire: {cmds:?}");
    let to = cmds.iter().find_map(|c| match c {
        SimCommand::Move { squad_id: 1, x, .. } => Some(*x),
        _ => None,
    });
    assert!(
        (9.0..=12.0).contains(&to.expect("they come nearer")),
        "{to:?}"
    );
    // In reach: the grenade, still unseen.
    obs.tick += 4 * SEC;
    obs.own_squads[0].x = 11.0;
    obs.m85.m86.postures[0].holds_fire = true;
    let cmds = think(&mut ai, &obs);
    let thrown =
        |c: &SimCommand| matches!(c, SimCommand::ThrowGrenade { squad_id: 1, x, .. } if *x == 24.0);
    assert!(cmds.iter().any(thrown), "{cmds:?}");
    assert_eq!(toggles(&cmds), 0);
    // It lands: all guns at once.
    obs.tick += 2 * SEC;
    let cmds = think(&mut ai, &obs);
    assert_eq!(toggles(&cmds), 1, "{cmds:?}");
    let at_it = |c: &SimCommand| {
        matches!(
            c,
            SimCommand::AttackSquad {
                squad_id: 1,
                target_id: 9
            }
        )
    };
    assert!(cmds.iter().any(at_it), "{cmds:?}");
    // The crew is dead, its gun lies there.
    obs.tick += 2 * SEC;
    obs.enemies.clear();
    obs.m68b.enemies.clear();
    obs.m85.m86.postures[0] = Posture {
        squad: 1,
        holds_fire: false,
        hidden: false,
    };
    obs.abandoned_weapons = vec![ObservedSalvage {
        id: 5,
        role: R::MachineGun,
        x: 24.0,
        z: 0.0,
        age_ticks: 80,
    }];
    let cmds = think(&mut ai, &obs);
    let manned = |c: &SimCommand| {
        matches!(
            c,
            SimCommand::RecrewWeapon {
                squad_id: 1,
                drop_id: 5
            }
        )
    };
    assert!(cmds.iter().any(manned), "{cmds:?}");
}

#[test]
fn raiders_stay_put_when_seen_or_outnumbered() {
    let mut seen = hideout();
    seen.m85.m86.postures[0].hidden = false;
    assert!(think(&mut playing(Rule::AmbushSteal), &seen).is_empty());
    let mut many = hideout();
    for id in 10..14 {
        foe(
            &mut many,
            id,
            R::LineInfantry,
            (28.0, id as f32 - 12.0),
            (0.0, 0.0),
        );
    }
    assert!(think(&mut playing(Rule::AmbushSteal), &many).is_empty());
}

#[test]
fn a_veteran_raider_leaves_smoke_behind_when_it_runs() {
    let mut obs = hideout();
    obs.m85.m86.craft.infiltrators[0].smoke = Some("smoke".into());
    let (mut ai, mut cmds) = (playing(Rule::AmbushSteal), Vec::new());
    let sq = obs.own_squads[0].clone();
    assert!(ai.smokes_its_way_out(&obs, &sq, &mut cmds));
    assert!(
        matches!(
            &cmds[..],
            [SimCommand::ActivateSquadAbility { squad_id: 1, .. }]
        ),
        "{cmds:?}"
    );
    obs.m85.m86.craft.infiltrators[0].vet = 0;
    assert!(!playing(Rule::AmbushSteal).smokes_its_way_out(&obs, &sq, &mut Vec::new()));
}

#[test]
fn a_commander_sends_raiders_once_the_line_stands() {
    let ai = playing(Rule::AmbushSteal);
    let storm = ["attrib/sbps/races/german/soldiers/stormtrooper_squad/stormtrooper_squad_mp.rgd"];
    let mut obs = bare(Faction::Wehrmacht);
    assert!(!ai.wants_raiders(&obs, &storm));
    for id in 1..=3 {
        field(&mut obs, squad(id, R::LineInfantry, 0.0, 0.0));
    }
    assert!(ai.wants_raiders(&obs, &storm));
    assert!(!ai.wants_raiders(
        &obs,
        &["attrib/sbps/races/german/vehicles/tiger_squad_mp.rgd"]
    ));
    let raider = |squad| Infiltrator {
        squad,
        vet: 0,
        smoke: None,
    };
    obs.m85.m86.craft.infiltrators = vec![raider(4), raider(5)];
    assert!(!ai.wants_raiders(&obs, &storm), "two are enough");
}

// ---- salvage ------------------------------------------------------------------------

#[test]
fn a_free_hand_picks_up_the_weapon_beside_it() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, R::LineInfantry, 0.0, 0.0));
    field(&mut obs, squad(2, R::LineInfantry, 5.0, 0.0));
    let loose = LooseWeapon {
        id: 3,
        x: 12.0,
        z: 0.0,
        anti_tank: true,
        takers: vec![1],
    };
    obs.m85.m86.craft.loose = vec![loose];
    let picks = |obs: &PlayerObservation| {
        let cmds = think(&mut playing(Rule::GrabWeapons), obs);
        cmds.contains(&SimCommand::PickupSlotItem {
            squad_id: 1,
            item_id: 3,
        })
    };
    assert!(picks(&obs));
    foe(&mut obs, 9, R::LineInfantry, (20.0, 0.0), (0.0, 0.0));
    assert!(!picks(&obs), "not under the enemy's nose");
}

#[test]
fn a_borrowed_gun_keeps_its_small_crew_until_it_is_a_veteran() {
    let kept = |role, vet| {
        let mut obs = bare(Faction::Soviet);
        field(&mut obs, squad(1, role, 0.0, 0.0));
        obs.own_squads[0].models = 2;
        obs.own_squads[0].max_models = 6;
        obs.m85.m86.craft.borrowed = vec![BorrowedGun { squad: 1, vet }];
        let mut cmds = vec![SimCommand::Reinforce { squad_id: 1 }];
        playing(Rule::SkeletonCrew).keep_crews_small(&obs, &mut cmds);
        cmds.is_empty()
    };
    assert!(kept(R::MachineGun, 0) && kept(R::Mortar, 0));
    assert!(!kept(R::MachineGun, 1), "a veteran is worth its men");
    assert!(!kept(R::AtGun, 0), "it cannot run");
}

#[test]
fn late_conscripts_fill_up_the_dear_squads() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, R::LineInfantry, 0.0, 0.0));
    field(&mut obs, squad(2, R::EliteInfantry, 12.0, 0.0));
    obs.own_squads[1].models = 2;
    obs.own_squads[1].max_models = 6;
    obs.m85.m86.craft.conscripts = vec![1];
    let merge = SimCommand::Merge {
        squad_id: 1,
        target_squad_id: 2,
    };
    assert!(
        !think(&mut playing(Rule::LateMerge), &obs).contains(&merge),
        "minute eight"
    );
    obs.tick = 700 * SEC;
    assert!(think(&mut playing(Rule::LateMerge), &obs).contains(&merge));
}

// ---- forward ground -----------------------------------------------------------------

#[test]
fn nobody_runs_to_a_forward_point_with_the_enemy_at_its_door() {
    let mut obs = bare(Faction::Okw);
    obs.m85.m86.craft.forward = Some(ForwardPoint {
        on: true,
        at: vec![(0.0, 0.0)],
    });
    let mut ai = playing(Rule::ForwardRetreat);
    assert!(think(&mut ai, &obs).is_empty());
    foe(&mut obs, 9, R::LineInfantry, (20.0, 0.0), (0.0, 0.0));
    assert_eq!(
        think(&mut ai, &obs),
        [SimCommand::SetForwardRetreat { enabled: false }]
    );
    // He is gone: on again, but not at once.
    obs.enemies.clear();
    obs.m85.m86.craft.forward.as_mut().unwrap().on = false;
    obs.tick += 2 * SEC;
    assert!(think(&mut ai, &obs).is_empty());
    obs.tick += 20 * SEC;
    assert_eq!(
        think(&mut ai, &obs),
        [SimCommand::SetForwardRetreat { enabled: true }]
    );
}

#[test]
fn engineers_cut_the_wire_round_a_point_that_is_fought_for() {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![point(7, PointKind::Victory, 20.0, None, 0.0)];
    field(&mut obs, squad(1, R::Pioneer, 5.0, 0.0));
    let wire = |prop_id, x| WireAhead {
        squad: 1,
        prop_id,
        x,
        z: 0.0,
    };
    obs.m85.m86.craft.wire = vec![wire(40, -20.0), wire(41, 12.0)];
    let cmds = think(&mut playing(Rule::WireCut), &obs);
    assert_eq!(
        cmds,
        [SimCommand::CutMapWire {
            squad_id: 1,
            prop_id: 41
        }]
    );
}

// ---- the army -----------------------------------------------------------------------

#[test]
fn two_enemy_tanks_call_for_a_second_gun() {
    let mut obs = world(vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)]).observe(0);
    obs.own_squads.clear();
    for id in 1..=3 {
        field(&mut obs, squad(id, R::LineInfantry, 0.0, 0.0));
    }
    field(&mut obs, squad(4, R::AtGun, 0.0, 0.0));
    obs.built_structures = vec![
        crate::BuildingKind::Barracks,
        crate::BuildingKind::SupportDepot,
        crate::BuildingKind::MotorPool,
    ];
    obs.resources.manpower = 600.0;
    let needs = CounterNeeds {
        tanks: 2,
        ..Default::default()
    };
    let rifles = Some(SimCommand::Produce {
        role: R::LineInfantry,
    });
    let mix = |rule, needs| {
        playing(rule).mix(&obs, Faction::Wehrmacht, needs, rifles.clone(), false, 0.0)
    };
    let gun = Some(SimCommand::Produce { role: R::AtGun });
    assert_eq!(mix(Rule::GunAnswer, needs), gun);
    assert_eq!(mix(Rule::GunAnswer, CounterNeeds::default()), rifles);
    assert_eq!(mix(Rule::WireCut, needs), rifles);
}

// ---- the decision model -------------------------------------------------------------

/// A field with a bit of everything.
fn busy_field() -> PlayerObservation {
    let mut obs = bare(Faction::Soviet);
    obs.points = vec![
        point(1, PointKind::Victory, 0.0, Some(1), 1.0),
        point(2, PointKind::Fuel, 60.0, None, 0.3),
        point(3, PointKind::Munition, -60.0, Some(0), 1.0),
    ];
    field(&mut obs, squad(1, R::LineInfantry, -20.0, 3.0));
    field(&mut obs, squad(2, R::AtGun, -30.0, -4.0));
    foe(&mut obs, 9, R::MachineGun, (10.0, 0.0), (0.0, 0.0));
    foe(&mut obs, 10, R::LightTank, (35.0, 9.0), (0.0, 0.0));
    obs
}

/// Weights with every number set, the same in every run.
fn some_weights() -> DecisionWeights {
    let mut n = 7u32;
    let mut next = || {
        n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((n >> 16) % 1500) as i16 - 750
    };
    DecisionWeights((0..WEIGHTS).map(|_| next()).collect())
}

#[test]
fn the_model_gives_the_same_bits_every_time() {
    let (obs, w) = (busy_field(), some_weights());
    let first = w.advise(&obs);
    let bits = |a: &crate::ai_decision_model::Advice| {
        (
            a.sectors.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
            a.leanings,
        )
    };
    for _ in 0..1000 {
        assert_eq!(bits(&w.advise(&obs)), bits(&first));
    }
    // Written down once: another machine or compiler has to come to the same.
    assert_eq!(bits(&first), (GOLDEN_SECTORS.to_vec(), GOLDEN_LEANINGS));
    assert!(first.sectors.iter().all(|s| (0.4..=2.5).contains(s)));
}

const GOLDEN_SECTORS: [u32; 3] = [1_053_609_165, 1_053_609_165, 1_063_928_877];
const GOLDEN_LEANINGS: [i32; LEANINGS] = [
    569, -1897, -1134, -1079, -2263, 1099, -1093, 363, 1079, -1532, -1851, -599, -165,
];

#[test]
fn the_model_without_an_opinion_changes_nothing() {
    for w in [DecisionWeights::zero(), DecisionWeights::untaught()] {
        let a = w.advise(&busy_field());
        assert!(a.sectors.iter().all(|s| *s == 1.0), "{a:?}");
        assert_eq!(a.leanings, [0; LEANINGS]);
        assert_eq!(a.posture, crate::ai_decision_model::Posture::default());
    }
}

#[test]
fn the_model_knows_nothing_the_player_does_not() {
    let mut w = world(vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)]);
    w.step();
    let look = |w: &crate::SimWorld| {
        let obs = w.observe(0);
        let axis = crate::ai_team_lanes::FrontAxis::of(&obs);
        let sectors: Vec<_> = obs
            .points
            .iter()
            .map(|p| sector_features(&obs, axis.as_ref(), p))
            .collect();
        (field_features(&obs), sectors)
    };
    let before = look(&w);
    // A tank, a gun and a bank the player has not seen.
    let hq = (w.players[1].hq_x, w.players[1].hq_z);
    for role in [R::LightTank, R::AtGun, R::LineInfantry] {
        let id = w.spawn_squad(1, role).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = hq;
        assert!(
            !w.is_squad_visible_to_team(id, w.players[0].team),
            "it stands in the fog"
        );
    }
    w.players[1].resources.fuel += 500.0;
    w.players[1].command_points += 9;
    assert_eq!(look(&w), before);
}

#[test]
fn the_model_is_small_and_quick() {
    let bytes = WEIGHTS * std::mem::size_of::<i16>();
    assert!(bytes < 16 * 1024, "{bytes} bytes");
    assert_eq!(DecisionWeights::default().0.len(), WEIGHTS);
    let mut obs = busy_field();
    // A map with many points and a full eight-player field.
    for id in 0..30 {
        obs.points.push(point(
            100 + id,
            PointKind::Strategic,
            id as f32 * 9.0 - 130.0,
            None,
            0.0,
        ));
        foe(
            &mut obs,
            200 + id,
            R::LineInfantry,
            (id as f32 * 5.0, 0.0),
            (0.0, 0.0),
        );
        field(
            &mut obs,
            squad(300 + id, R::LineInfantry, id as f32 * -5.0, 0.0),
        );
    }
    let w = some_weights();
    let mut quickest = std::time::Duration::MAX;
    for _ in 0..200 {
        let start = std::time::Instant::now();
        std::hint::black_box(w.advise(std::hint::black_box(&obs)));
        quickest = quickest.min(start.elapsed());
    }
    // The limit is 0.3 ms for a release build; one without optimisation gets ten times that.
    let limit = if cfg!(debug_assertions) { 3000 } else { 300 };
    println!("decision model: {bytes} bytes, {quickest:?} a thought");
    assert!(quickest.as_micros() < limit, "{quickest:?}");
}

#[test]
fn an_ai_with_the_model_plays_the_same_match_twice() {
    let play = || {
        let mut w = world(vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)]);
        let mut ais: Vec<TacticalAiController> = (0..2u8)
            .map(|p| {
                let mut ai = TacticalAiController::new_with_level(p, 18).with_strategy_seed(5);
                ai.m86.rules = ai.m86.rules.with(Rule::DecisionModel);
                ai.m86.brain.weights = Some(std::sync::Arc::new(some_weights()));
                ai
            })
            .collect();
        for _ in 0..(90 * SEC) {
            for (pid, ai) in ais.iter_mut().enumerate() {
                if ai.thinks_at(w.tick) {
                    let cmds = ai.decide(&w.observe(pid as u8));
                    w.apply_commands(pid as u8, &cmds);
                }
            }
            w.step();
        }
        assert!(
            ais[0]
                .m86
                .brain
                .advice
                .leanings
                .iter()
                .any(|l| l.abs() <= 4 * ONE)
        );
        assert!(!ais[0].m86.brain.advice.sectors.is_empty());
        w.state_hash()
    };
    assert_eq!(play(), play());
}
