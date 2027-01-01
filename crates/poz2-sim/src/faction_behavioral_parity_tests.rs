//! What the five armies' own units do, each run in a live [`SimWorld`]:
//!
//! 1. the two playtest mysteries: the Jagdpanzer IV that lost to an SU-76, the British officer
//!    nobody could train;
//! 2. every tier of every army raised by its own orders, and every unit its cards then offer
//!    trained, stood up and made to shoot;
//! 3. the abilities players lean on, pressed, and what they changed read off the world;
//! 4. a bench of twenty-seed duels with the outcomes the retail numbers ask for.
//!
//! The rules all armies share are in `laws_of_physics_tests`. Tests named `live_` read the
//! installed game and return early without it; the others run on the built-in stats.
//! `cargo test -p poz2-sim --lib report_duel_bench -- --ignored --nocapture` prints the bench.
use crate::abilities::ability_effects_tests::use_ability;
use crate::abilities::execution_audit_tests::{army_of, grant, put, raise, range_world, spawn};
use crate::base::british_company_tanks::{BRITISH_MEDICS, BRITISH_OFFICER, BRITISH_SPEC_ROSTER};
use crate::base::commander_roster::COMMANDER_BUILDS;
use crate::combat::at_guns_and_beacons_tests::finished_defense;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::commanders::commander_cards_tests::each;
use crate::squads::soviet_army_rules::{commander_t4_unlock, COMMANDER_T4_ROSTER};
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::PI;

const ARMIES: [Faction; 5] =
    [Faction::British, Faction::Okw, Faction::Wehrmacht, Faction::Soviet, Faction::UsForces];

const JAGDPANZER: &str = "jagdpanzer_tank_destroyer_squad_mp";
const SU_76: &str = "su-76m_mp";
const CHURCHILL: &str = "churchill_default_squad_mp";

fn secs(w: &mut SimWorld, s: f32) {
    for _ in 0..(s * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// The flat range with two rich players and no squads.
fn field(db: &ArmyStatsDb, army: Faction, seed: u64) -> SimWorld {
    let mut w = range_world(db, army, seed);
    w.continue_after_victory = true;
    w
}

fn rich(w: &mut SimWorld) {
    let r = &mut w.players[0].resources;
    (r.manpower, r.munitions, r.fuel) = (9000.0, 9000.0, 9000.0);
}

fn out_of_action(w: &SimWorld, id: SquadId) -> bool {
    w.squads.get(&id).is_none_or(|s| s.models == 0 || s.abandoned_vehicle || s.retreating)
}

/// Fit kit upgrade `up` at once.
fn fit(w: &mut SimWorld, id: SquadId, up: &str) {
    let spec = w.squad_kit(&w.squads[&id]).and_then(|k| k.upgrades.iter().find(|u| u.stem == up)).cloned();
    w.install_kit_upgrade(id, &spec.unwrap_or_else(|| panic!("no such upgrade: {up}")));
}

/// Whether the squad carries anything that hurts.
fn armed(s: &Squad) -> bool {
    s.weapon.damage > 0.0
        || s.secondary_weapons.iter().any(|g| g.weapon.damage > 0.0)
        || s.slot_weapons.iter().any(|g| g.weapon.damage > 0.0)
}

// ---- 1. the two mysteries --------------------------------------------------------------------

/// Health, front and rear armor, target size, sight, damage, range, and accuracy and
/// penetration near, mid and far, as `AttribArchive.sga` has them.
type Card = ([f32; 7], [f32; 3], [f32; 3]);
const RETAIL_CARDS: [(&str, Card); 2] = [
    (JAGDPANZER, ([640.0, 230.0, 80.0, 17.0, 45.0, 160.0, 60.0], [0.06, 0.05, 0.04], [200.0, 185.0, 170.0])),
    (SU_76, ([400.0, 70.0, 35.0, 20.0, 35.0, 120.0, 60.0], [0.05, 0.04, 0.0375], [180.0, 170.0, 160.0])),
];

/// A unit's own row: what its army trains, installed game or not.
fn row(db: &ArmyStatsDb, stem: &str) -> UnitBlueprintStats {
    db.retail_unit_blueprint(stem).cloned().unwrap_or_else(|| {
        db.roster_blueprint(roster_unit(stem).unwrap_or_else(|| panic!("no such unit: {stem}")))
    })
}

fn holds_its_card(db: &ArmyStatsDb, stem: &str, card: &Card) {
    let b = row(db, stem);
    let g = &b.weapon;
    let hull = [b.hp_per_model, b.armor_front, b.armor_rear, b.target_size, b.vision_radius, g.damage, g.range_far];
    let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
    assert!(near(&hull, &card.0), "{stem}: {hull:?}, retail {:?}", card.0);
    let (acc, pen) = ([g.acc_near, g.acc_mid, g.acc_far], [g.pen_near, g.pen_mid, g.pen_far]);
    assert!(near(&acc, &card.1), "{stem}: accuracy {acc:?}, retail {:?}", card.1);
    assert!(near(&pen, &card.2), "{stem}: penetration {pen:?}, retail {:?}", card.2);
}

/// The Jagdpanzer IV's built-in row was a guess: 140 front armor, 120 damage, target size 20.
#[test]
fn the_jagdpanzer_carries_its_retail_card() {
    let (stem, card) = &RETAIL_CARDS[0];
    holds_its_card(&ArmyStatsDb::defaults(), stem, card);
}

#[test]
fn live_both_tank_destroyers_carry_their_retail_cards() {
    let Some(l) = live() else { return };
    for (stem, card) in &RETAIL_CARDS {
        holds_its_card(&l.db, stem, card);
    }
}

/// Head on, near and far, the Jagdpanzer IV wins.
#[test]
fn the_jagdpanzer_beats_the_su_76() {
    for dist in [20.0, 35.0, 50.0] {
        let s = fight(&ArmyStatsDb::defaults(), &bout(JAGDPANZER, SU_76, dist, Ground::Open));
        assert!(s.a >= 19, "at {dist} m: {s:?}");
    }
}

/// Fights a Jagdpanzer IV wins of twenty against an SU-76 38 m in front of it after an attack
/// order on a Conscript squad, which stays in sight or slips into the fog.
fn wins_under_orders(l: &Live, lost: bool) -> usize {
    let won = each(&(0..20u64).collect::<Vec<_>>(), |&seed| {
        let mut w = field(&l.db, Faction::Okw, seed);
        let jp = spawn(&mut w, l, 0, JAGDPANZER, 0.0, -19.0, 0.0).unwrap();
        let men = spawn(&mut w, l, 1, "conscript_squad_mp", 6.0, 0.0, PI).unwrap();
        w.update_team_intel();
        w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: jp, target_id: men }]);
        secs(&mut w, 2.0);
        if lost {
            put(&mut w, men, 90.0, 90.0, 0.0);
            w.squads.get_mut(&men).unwrap().firing_reveal_ticks = 0;
        }
        let (x, z) = (w.squads[&jp].x, w.squads[&jp].z);
        let su = spawn(&mut w, l, 1, SU_76, x, z + 38.0, PI).unwrap();
        w.squads.get_mut(&su).unwrap().vision_radius = 60.0;
        for _ in 0..120 * SIM_TICK_HZ {
            w.step();
            if out_of_action(&w, jp) || out_of_action(&w, su) {
                break;
            }
        }
        out_of_action(&w, su)
    });
    won.into_iter().filter(|w| *w).count()
}

/// The one fight the Jagdpanzer loses is the one its player tells it to: an attack order on
/// infantry holds the gun on them while an SU-76 fires. Once they are out of sight it turns on
/// the SU-76 and wins.
#[test]
fn live_a_jagdpanzer_whose_target_is_lost_beats_the_su_76() {
    let Some(l) = live() else { return };
    let wins = wins_under_orders(&l, true);
    assert!(wins >= 18, "{wins} of 20");
}

/// The British officer stood on no card. The Platoon Command Post trains him, one at a time,
/// and another once he has fallen.
#[test]
fn the_platoon_post_trains_one_british_officer() {
    let mut w = field(&ArmyStatsDb::defaults(), Faction::British, 3);
    let button = Order::Retail(BRITISH_OFFICER);
    assert!(!offered(&w).contains(&button), "not before the Platoon Command Post");
    climb(&mut w, Step::Research(BuildingTech::BritishPlatoonPost));
    assert!(offered(&w).contains(&button));
    let before = w.players[0].resources.manpower.max(9000.0);
    let call = SimCommand::ProduceRetail { sbps: BRITISH_OFFICER.into() };
    rich(&mut w);
    w.apply_commands(0, &[call.clone(), call.clone()]);
    assert_eq!(before - w.players[0].resources.manpower, 300.0, "one is paid for");
    secs(&mut w, 45.0);
    let officers = |w: &SimWorld| -> Vec<SquadId> {
        w.squads.values().filter(|s| s.retail_squad == BRITISH_OFFICER).map(|s| s.id).collect()
    };
    let [id] = officers(&w)[..] else { panic!("{:?}", officers(&w)) };
    assert_eq!((w.squads[&id].models, w.squads[&id].popcap), (4, 8));
    w.apply_commands(0, std::slice::from_ref(&call));
    secs(&mut w, 45.0);
    assert_eq!(officers(&w), [id], "one in the field");
    w.squads.remove(&id);
    w.apply_commands(0, &[call]);
    secs(&mut w, 45.0);
    assert_eq!(officers(&w).len(), 1, "a fallen officer is replaced");
}

// ---- 2. tiers and rosters --------------------------------------------------------------------

/// One step up the tech tree, as the player orders it.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// Engineers raise it.
    Build(BuildingKind),
    Research(BuildingTech),
    Phase(FactionTech),
    /// A supply truck sets it up.
    Truck(BuildingKind),
}

fn way_up(army: Faction) -> &'static [Step] {
    use BuildingKind as B;
    use BuildingTech as T;
    use Step::*;
    match army {
        Faction::Soviet => {
            &[Build(B::Barracks), Build(B::SupportDepot), Build(B::MotorPool), Build(B::TankDepot)]
        }
        Faction::Wehrmacht => &[
            Build(B::Barracks),
            Phase(FactionTech::BattlePhase1),
            Build(B::SupportDepot),
            Phase(FactionTech::BattlePhase2),
            Build(B::MotorPool),
            Phase(FactionTech::BattlePhase3),
            Build(B::TankDepot),
        ],
        Faction::Okw => {
            &[Truck(B::Barracks), Research(T::OkwBattlegroupMechanized), Truck(B::SupportDepot), Truck(B::MotorPool), Research(T::OkwPanzerAuthorization)]
        }
        Faction::UsForces => {
            &[
                Research(T::UsfActivatePlatoon),
                Research(T::UsfMechanizedPlatoon),
                Research(T::UsfActivateCompany),
                Research(T::UsfMechanizedCompany),
                Research(T::UsfActivateBattalion),
            ]
        }
        Faction::British => &[
            Research(T::BritishPlatoonPost),
            Research(T::BritishAecRequisition),
            Research(T::BritishCompanyPost),
            Research(T::BritishHammerSpec),
        ],
    }
}

/// Give the order and run the match until it is carried out.
fn climb(w: &mut SimWorld, step: Step) {
    rich(w);
    let done = |w: &SimWorld| match step {
        Step::Build(kind) | Step::Truck(kind) => w.has_building(0, kind),
        Step::Research(t) => w.has_building_tech(0, t),
        Step::Phase(t) => w.has_faction_tech(0, t),
    };
    match step {
        Step::Build(kind) => {
            let (x, z) = base::base_territory::base_site(w, 0, kind);
            let men = w.spawn_squad(0, SquadRole::Pioneer).expect("engineers");
            put(w, men, x, z - 8.0, 0.0);
            w.apply_commands(0, &[SimCommand::BuildStructure { kind, x, z }]);
            let id = w.buildings.iter().find(|b| b.owner == 0 && b.kind == kind).expect("a site").id;
            w.apply_commands(0, &[SimCommand::ConstructBuilding { squad_id: men, building_id: id }]);
        }
        Step::Truck(kind) => {
            let truck = train(w, &Order::Retail("sws_halftrack_squad_mp")).expect("a supply truck");
            let (x, z) = base::base_territory::base_site(w, 0, kind);
            w.apply_commands(0, &[SimCommand::SendSwsTruck { squad_id: truck, kind, x, z, yaw: 0.0 }]);
            assert!(!w.sws_dispatches().is_empty(), "{kind:?}: the truck is on its way");
        }
        Step::Research(tech) => w.apply_commands(0, &[SimCommand::ResearchBuildingTech { tech }]),
        Step::Phase(tech) => w.apply_commands(0, &[SimCommand::ResearchFactionTech { tech }]),
    }
    for _ in 0..240 * SIM_TICK_HZ {
        if done(w) {
            w.squads.clear();
            return;
        }
        w.step();
    }
    panic!("{step:?} is never done");
}

/// A button on a building's card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    Role(SquadRole),
    Variant(UnitVariant),
    Retail(&'static str),
}

const ROLES: [SquadRole; 13] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::EliteInfantry,
    SquadRole::Sniper,
    SquadRole::ScoutVehicle,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::Mortar,
    SquadRole::Halftrack,
    SquadRole::AssaultGun,
    SquadRole::LightTank,
    SquadRole::TankDestroyer,
    SquadRole::RocketArtillery,
];

/// Everything player 0's cards offer now.
fn offered(w: &SimWorld) -> Vec<Order> {
    let army = w.players[0].faction;
    let retail = RETAIL_ROSTER.iter().filter(|u| u.faction == army);
    let mut out: Vec<Order> = retail
        .filter(|u| w.roster_unit_unlocked(0, u))
        .map(|u| Order::Retail(u.sbps))
        .collect();
    if army == Faction::British {
        out.extend(w.british_company_post_spec_units(0).into_iter().map(|u| Order::Retail(u.sbps)));
    }
    if matches!(army, Faction::Soviet | Faction::British) {
        out.extend(ROLES.into_iter().filter(|&r| w.role_unlocked(0, r)).map(Order::Role));
    }
    if army == Faction::Soviet && w.has_building(0, UnitVariant::T70.building()) {
        out.push(Order::Variant(UnitVariant::T70));
    }
    out
}

/// Press the button and wait for the squad to report.
fn train(w: &mut SimWorld, order: &Order) -> Option<SquadId> {
    let old: BTreeSet<SquadId> = w.squads.keys().copied().collect();
    let cmd = match *order {
        Order::Role(role) => SimCommand::Produce { role },
        Order::Variant(variant) => SimCommand::ProduceVariant { variant },
        Order::Retail(sbps) => SimCommand::ProduceRetail { sbps: sbps.into() },
    };
    rich(w);
    w.apply_commands(0, &[cmd]);
    for _ in 0..150 * SIM_TICK_HZ {
        w.step();
        let new = w.squads.values().filter(|s| s.owner == 0 && !old.contains(&s.id)).map(|s| s.id).min();
        if let Some(id) = new {
            // Out of the door first.
            for _ in 0..60 * SIM_TICK_HZ {
                let s = &w.squads[&id];
                if s.target_pos.is_none() && s.waypoints.is_empty() {
                    break;
                }
                w.step();
            }
            return new;
        }
    }
    None
}

/// What is wrong with a squad that just reported: no health, no population, or a gun that
/// harms neither the infantry nor the vehicle in front of it.
fn unfit(w: &mut SimWorld, id: SquadId) -> Option<String> {
    let s = &w.squads[&id];
    let (name, pop, hp) = (s.display_name.clone(), s.popcap, s.total_hp());
    if UNARMED.contains(&s.retail_squad.as_str()) {
        return (hp < 100.0 || armed(s)).then(|| format!("{name}: {hp} health, armed {}", armed(s)));
    }
    if hp < 40.0 || s.models == 0 || pop == 0 {
        return Some(format!("{name}: {} models, {hp} health, population {pop}", s.models));
    }
    if !armed(s) {
        return Some(format!("{name}: unarmed"));
    }
    let (role, wheels) = (s.role, s.role.is_vehicle());
    // The last one is for mortars and rockets, which reach no nearer than their minimum range.
    for (mark, d) in [
        (SquadRole::LineInfantry, 14.0),
        (SquadRole::ScoutVehicle, 20.0),
        (SquadRole::LineInfantry, 55.0),
    ] {
        put(w, id, 60.0, -40.0, 0.0);
        {
            let s = w.squads.get_mut(&id).unwrap();
            s.vision_radius = s.vision_radius.max(80.0);
            (s.prioritize_vehicles, s.hold_fire, s.setup_progress) = (false, false, 1.0);
        }
        let foe = w.spawn_squad(1, mark).expect("a mark");
        put(w, foe, 60.0, -40.0 + d, PI);
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        let full = w.squads[&foe].total_hp();
        w.update_team_intel();
        let mut hurt = false;
        for t in 0..30 * SIM_TICK_HZ {
            w.step();
            hurt |= w.squads.get(&foe).is_none_or(|f| f.total_hp() < full);
            if hurt {
                break;
            }
            // Guns that fire on orders alone.
            if t == 5 * SIM_TICK_HZ && (wheels || role == SquadRole::Mortar) {
                w.apply_commands(0, &[SimCommand::Barrage { squad_id: id, x: 60.0, z: -40.0 + d }]);
            }
        }
        w.squads.remove(&foe);
        if hurt || !w.squads.contains_key(&id) {
            return None;
        }
    }
    Some(format!("{name}: harms nobody"))
}

/// Raise every tier of player 0's army by its own orders and train everything each tier adds to
/// the cards. What was trained, by army and tier, and every fault.
fn walk(db: &ArmyStatsDb, army: Faction) -> (Vec<Vec<Order>>, Vec<String>) {
    let mut w = field(db, army, 3);
    let (mut tiers, mut faults) = (Vec::new(), Vec::new());
    let mut seen: Vec<Order> = Vec::new();
    for step in std::iter::once(None).chain(way_up(army).iter().copied().map(Some)) {
        if let Some(step) = step {
            climb(&mut w, step);
        }
        let new: Vec<Order> = offered(&w).into_iter().filter(|o| !seen.contains(o)).collect();
        for o in &new {
            match train(&mut w, o) {
                Some(id) => faults.extend(unfit(&mut w, id).map(|f| format!("{army:?} {f}"))),
                None => faults.push(format!("{army:?} {o:?}: never reports")),
            }
            w.squads.clear();
        }
        seen.extend(&new);
        tiers.push(new);
    }
    (tiers, faults)
}

/// A match in which player 0 has locked in the commander that carries card `key`, has all the
/// Command Points and every tier.
fn commanded(db: &ArmyStatsDb, army: Faction, key: &str) -> (SimWorld, u8) {
    let card = RETAIL_COMMANDERS
        .iter()
        .find(|c| c.faction == army && c.doctrine().iter().any(|d| d.key() == key))
        .unwrap_or_else(|| panic!("no {army:?} commander carries {key}"));
    let mut w = field(db, army, 3);
    for kind in [BuildingKind::Barracks, BuildingKind::SupportDepot, BuildingKind::MotorPool, BuildingKind::TankDepot] {
        raise(&mut w, kind);
    }
    grant(&mut w, 0, &[]);
    w.m69.sws_called.insert(0);
    w.players[0].command_points = 30;
    w.set_player_retail_commanders(0, [Some(card.server_id), None, None]);
    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: card.server_id }]);
    let slot = card.doctrine().iter().position(|d| d.key() == key).unwrap();
    (w, slot as u8)
}

/// Units that carry no gun of their own: supply trucks and the ambulance.
const UNARMED: [&str; 6] = [
    "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
    "sws_halftrack_squad_mp",
    "dodge_wc51_ambulance_squad_mp",
    "opel_blitz_squad_mp",
    "opel_blitz_supply_squad",
    "zis_6_supply_truck_mp",
];

/// Every army climbs its whole tech tree by its own orders, and every unit each tier adds to
/// the cards trains, has health and population, and harms what it is pointed at.
fn every_tier_fields_what_its_cards_show(db: &ArmyStatsDb) {
    // Units new at the start and after each step of `way_up`.
    let grown: [&[usize]; 5] = [
        &[3, 5, 1, 3, 1],
        &[5, 2, 2, 3, 2, 3],
        &[2, 3, 1, 3, 0, 3, 0, 3],
        &[2, 3, 3, 3, 3],
        &[4, 2, 2, 2, 2, 4],
    ];
    for (army, grown) in ARMIES.into_iter().zip(grown) {
        let (tiers, faults) = walk(db, army);
        assert!(faults.is_empty(), "{faults:#?}");
        assert_eq!(tiers.iter().map(Vec::len).collect::<Vec<_>>(), grown, "{army:?}: {tiers:#?}");
        let all: Vec<Order> = tiers.concat();
        let missing: Vec<&str> = RETAIL_ROSTER
            .iter()
            .chain(BRITISH_SPEC_ROSTER)
            .filter(|u| u.faction == army && !all.contains(&Order::Retail(u.sbps)))
            .map(|u| u.sbps)
            .collect();
        // Hammer shuts out the Churchill; `anvil_brings_the_churchill` trains it.
        let shut: &[&str] = if army == Faction::British { &[CHURCHILL] } else { &[] };
        assert_eq!(missing, shut, "{army:?} never offers");
    }
}

#[test]
fn every_tier_fields_what_its_cards_show_offline() {
    every_tier_fields_what_its_cards_show(&ArmyStatsDb::defaults());
}

#[test]
fn live_every_tier_fields_what_its_cards_show() {
    let Some(l) = live() else { return };
    every_tier_fields_what_its_cards_show(&l.db);
}

/// The two British specializations exclude each other: Anvil trains the Churchill, not the Comet.
#[test]
fn anvil_brings_the_churchill() {
    let mut w = field(&ArmyStatsDb::defaults(), Faction::British, 3);
    for tech in [BuildingTech::BritishPlatoonPost, BuildingTech::BritishCompanyPost, BuildingTech::BritishAnvilSpec] {
        climb(&mut w, Step::Research(tech));
    }
    w.apply_commands(0, &[SimCommand::ResearchBuildingTech { tech: BuildingTech::BritishHammerSpec }]);
    secs(&mut w, 60.0);
    assert!(!w.has_building_tech(0, BuildingTech::BritishHammerSpec), "one specialization");
    let now = offered(&w);
    assert!(now.contains(&Order::Retail(CHURCHILL)) && !now.contains(&Order::Retail("comet_tank_squad_mp")));
    let id = train(&mut w, &Order::Retail(CHURCHILL)).expect("a Churchill");
    assert_eq!(unfit(&mut w, id), None);
}

/// Every unit a commander adds to a base building's card trains there and fights.
#[test]
fn live_every_commander_unit_trains_and_fights() {
    let Some(l) = live() else { return };
    let heavies = COMMANDER_T4_ROSTER.iter().map(|u| (*u, commander_t4_unlock(u.sbps).expect("its card")));
    let units: Vec<_> = COMMANDER_BUILDS.iter().map(|b| (b.unit, b.unlocks[0])).chain(heavies).collect();
    assert!(units.len() >= 20, "{}", units.len());
    let faults: Vec<String> = each(&units, |(u, card)| {
        let (mut w, _) = commanded(&l.db, u.faction, card);
        let Some(id) = train(&mut w, &Order::Retail(u.sbps)) else {
            return Some(format!("{}: never reports", u.sbps));
        };
        // A Goliath has no gun, only its charge, and takes no population.
        unfit(&mut w, id).filter(|_| u.sbps != "goliath_mp")
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(faults.is_empty(), "{faults:#?}");
}

/// Every call-in card brings its squads, and they fight.
#[test]
fn live_every_call_in_arrives_and_fights() {
    let Some(l) = live() else { return };
    let mut cards: Vec<(Faction, &str)> = RETAIL_COMMANDERS
        .iter()
        .flat_map(|c| c.doctrine().into_iter().map(move |d| (c.faction, d)))
        .filter(|(_, d)| matches!(d.effect(), crate::doctrine::DoctrineEffect::CallIn { .. }))
        .map(|(f, d)| (f, d.key()))
        .collect();
    cards.sort_by_key(|(f, k)| (f.code(), *k));
    cards.dedup();
    assert!(cards.len() >= 60, "{}", cards.len());
    let faults: Vec<String> = each(&cards, |&(army, key)| {
        let (mut w, slot) = commanded(&l.db, army, key);
        // The first call of some waits a recharge from the start of the match.
        secs(&mut w, 60.0);
        w.apply_commands(0, &[SimCommand::UseRetailCommanderAbility { slot, x: -50.0, z: 0.0 }]);
        secs(&mut w, 45.0);
        let ids: Vec<SquadId> = w.squads.values().filter(|s| s.owner == 0).map(|s| s.id).collect();
        // Two US cards drop a gun without a crew.
        if ids.is_empty() && w.dropped_weapons.is_empty() {
            return vec![format!("{army:?} {key}: nobody comes")];
        }
        ids.into_iter().filter_map(|id| unfit(&mut w, id)).map(|f| format!("{army:?} {key}: {f}")).collect()
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(faults.is_empty(), "{faults:#?}");
}

/// Emplacements finished on open ground shoot at what stands in front of them.
#[test]
fn emplacements_open_fire() {
    use FieldDefenseKind as K;
    for (army, kind, mark, d) in [
        (Faction::British, K::Bofors, SquadRole::LineInfantry, 25.0),
        (Faction::British, K::SeventeenPounder, SquadRole::LightTank, 40.0),
        (Faction::British, K::MortarPit, SquadRole::LineInfantry, 50.0),
        (Faction::Wehrmacht, K::Pak43, SquadRole::LightTank, 40.0),
    ] {
        let mut w = field(&ArmyStatsDb::defaults(), army, 3);
        finished_defense(&mut w, 0, kind, 0.0, -20.0, 0.0);
        let own = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, own, 12.0, -20.0, 0.0);
        let foe = w.spawn_squad(1, mark).unwrap();
        put(&mut w, foe, 0.0, -20.0 + d, PI);
        w.squads.get_mut(&own).unwrap().vision_radius = 90.0;
        for id in [own, foe] {
            w.squads.get_mut(&id).unwrap().hold_fire = true;
        }
        let full = w.squads[&foe].total_hp();
        secs(&mut w, 40.0);
        let left = w.squads.get(&foe).map_or(0.0, |s| s.total_hp());
        assert!(left < full, "{kind:?} takes nothing off {mark:?} at {d} m");
    }
}

// ---- 3. abilities ----------------------------------------------------------------------------

/// Press button `stem` of `squad`, at the target it asks for, beside a twin match in which nobody
/// does: `field -> "without => with"` of everything that came to differ in `s` seconds.
fn press(l: &Live, squad: &str, stem: &str, s: u32) -> BTreeMap<String, String> {
    let kit = l.db.squad_kits.get(squad).unwrap_or_else(|| panic!("no kit: {squad}"));
    let spec = kit.abilities.iter().find(|a| a.stem == stem).unwrap_or_else(|| {
        panic!("{squad} has no {stem}: {:?}", kit.abilities.iter().map(|a| &a.stem).collect::<Vec<_>>())
    });
    use_ability(l, squad, spec, s).unwrap_or_else(|e| panic!("{squad} {stem}: {e}"))
}

/// The number in the field falls (or its squad is wiped out), or rises.
const LESS: &str = "<";
const MORE: &str = ">";

/// Press each button and look for what it must change: a field, and what its new value holds.
fn press_all(rows: &[(&str, &str, &str, &str)]) {
    let Some(l) = live() else { return };
    let faults: Vec<String> = each(rows, |&(squad, stem, field, holds)| {
        let diff = press(&l, squad, stem, 30);
        let hit = diff.get(field).is_some_and(|v| {
            let Some((was, now)) = v.split_once(" => ") else { return holds == LESS };
            let by = |x: &str| x.parse::<f32>().unwrap_or(0.0);
            match holds {
                LESS => by(now) < by(was),
                MORE => by(now) > by(was),
                _ => now.contains(holds),
            }
        });
        (!hit).then(|| format!("{squad} {stem}: no {field} with {holds:?} in {diff:#?}"))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn live_british_abilities_do_what_they_say() {
    press_all(&[
        (CHURCHILL, "churchill_crew_grenade_targeted", "foe.health", LESS),
        ("cromwell_mk4_75mm_squad_mp", "tune_up_bonus_mp", "self.speed", MORE),
        ("tommy_squad_mp", "tommy_gammon_bomb_heavy_mp", "foe.health", LESS),
        ("tommy_squad_mp", "tommy_mills_bomb_mp", "foe.health", LESS),
        (BRITISH_OFFICER, "tommy_gammon_bomb_medium_mp", "foe.health", LESS),
        (BRITISH_OFFICER, "heroic_charge_mp", "friend.buffs", "heroic_charge_mp"),
        (BRITISH_OFFICER, "officer_recon_sweep", "world.planes", "1"),
        (BRITISH_OFFICER, "smoke_barrage_tommy_flare_officer_mp", "world.smoke", "1"),
        (BRITISH_OFFICER, "qf_25lb_coordinated_fire_order_officer_no_smoke_mp", "foe.health", LESS),
    ]);
}

#[test]
fn live_okw_abilities_do_what_they_say() {
    press_all(&[
        ("king_tiger_squad_mp", "combat_blitz_king_tiger_mp", "self.speed", MORE),
        ("goliath_mp", "goliath_self_destruct_mp", "world.squads", "4"),
        ("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", "stuka_half_track_recon_sweep", "world.planes", "1"),
        ("jaeger_light_infantry_recon_squad_mp", "jaeger_booby_trap", "world.traps", "Booby"),
        ("assault_pioneer_squad_mp", "pioneer_volks_salvage", "world.wrecks", "0"),
        ("volksgrenadier_squad_mp", "volksgrenadier_panzerfaust_mp", "foe tank.health", LESS),
    ]);
}

#[test]
fn live_wehrmacht_abilities_do_what_they_say() {
    press_all(&[
        ("brummbar_squad_mp", "brummbar_bunker_buster_mp", "foe.health", LESS),
        ("howitzer_105mm_le_fh18_artillery_mp", "howitzer_105mm_barrage_ability_mp", "foe.health", LESS),
        ("howitzer_105mm_le_fh18_artillery_mp", "howitzer_105mm_airburst_barrage_ability_mp", "foe.health", LESS),
        ("panzer_grenadier_squad_mp", "panzer_grenadier_bundled_grenade_mp", "foe.health", LESS),
        ("grenadier_squad_mp", "grenadier_panzerfaust_mp", "foe tank.health", LESS),
    ]);
}

#[test]
fn live_soviet_abilities_do_what_they_say() {
    press_all(&[
        ("kv-8_mp", "kv-8_flame_45mm_toggle_mp", "self.gun", "kv-8_45mm_mp"),
        ("t_34_76_squad_mp", "t-34_ramming_ability_mp", "foe tank.state", "engine true"),
        ("conscript_squad_mp", "anti_tank_grenade_mp", "foe tank.health", LESS),
        ("conscript_squad_mp", "merge_ability_mp", "friend.soldiers", "6/6"),
        ("conscript_squad_mp", "conscript_molotov_cocktail_mp", "world.fire", "1"),
        ("m1942_zis-3_76mm_at_gun_squad_mp", "at_76mm_he_barrage_ability_mp", "foe.health", LESS),
    ]);
}

#[test]
fn live_us_abilities_do_what_they_say() {
    press_all(&[
        ("major_squad_mp", "officer_retreat_point_mp", "world.orders", "0 1 0"),
        ("pathfinder_squad_mp", "pathfinder_plant_beacon", "world.beacons", "1"),
        ("aef_halftrack_squad_mp", "vehicle_crew_repair_toggle_mp", "self.health", MORE),
        ("m4a3_sherman_squad_mp", "sherman_ammo_switch_he_shell_mp", "self.gun", "sherman_m3_75mm_he_shell_mp"),
        ("m4a3_sherman_squad_mp", "sherman_ammo_switch_ap_shell_mp", "self.gun", "sherman_m3_75mm_mp"),
        ("m4a3_sherman_squad_mp", "sherman_smoke_shell_shot_wp_mp", "world.smoke", "1"),
        ("riflemen_squad_mp", "mk2_fragmentation_grenade_mp", "foe.health", LESS),
        ("riflemen_squad_mp", "rifleman_at_rifle_grenade_vet", "foe tank.health", LESS),
    ]);
}

/// The heavy Gammon bomb and the engine tune-up come with Hammer, the Churchill's grenade does
/// not: the buttons are locked until the research is in.
#[test]
fn live_hammer_opens_the_gammon_bomb_and_war_speed() {
    let Some(l) = live() else { return };
    for (squad, stem) in [("tommy_squad_mp", "tommy_gammon_bomb_heavy_mp"), ("cromwell_mk4_75mm_squad_mp", "tune_up_bonus_mp")] {
        for (tech, open) in [(BuildingTech::BritishAnvilSpec, false), (BuildingTech::BritishHammerSpec, true)] {
            let mut w = field(&l.db, Faction::British, 5);
            w.players[0].building_techs.insert(tech);
            let id = spawn(&mut w, &l, 0, squad, 0.0, 0.0, 0.0).unwrap();
            let spec = l.db.squad_kits[squad].abilities.iter().find(|a| a.stem == stem).unwrap();
            assert_eq!(w.ability_lock(&w.squads[&id], spec).is_none(), open, "{stem} with {tech:?}");
        }
    }
}

/// The medics tend everyone within 15 m for 30 s, and pack up when told to move.
#[test]
fn live_british_medics_heal_the_men_around_them_until_they_move() {
    let Some(l) = live() else { return };
    let kit = &l.db.squad_kits[BRITISH_MEDICS];
    let heal = kit.abilities.iter().find(|a| a.stem == "medic_area_heal").unwrap_or_else(|| {
        panic!("{:?}", kit.abilities.iter().map(|a| &a.stem).collect::<Vec<_>>())
    });
    assert_eq!((heal.cost_mun, heal.recharge_secs), (0.0, 60.0));
    let hurt = |w: &mut SimWorld, z: f32| {
        let id = spawn(w, &l, 0, "tommy_squad_mp", 0.0, z, 0.0).unwrap();
        for hp in &mut w.squads.get_mut(&id).unwrap().model_hps {
            *hp *= 0.3;
        }
        id
    };
    let mut w = field(&l.db, Faction::British, 5);
    let medics = spawn(&mut w, &l, 0, BRITISH_MEDICS, 0.0, 0.0, 0.0).unwrap();
    assert_eq!(w.squads[&medics].models, 3);
    let (near, far) = (hurt(&mut w, 12.0), hurt(&mut w, 30.0));
    let was = [near, far].map(|id| w.squads[&id].total_hp());
    let press = SimCommand::ActivateSquadAbility {
        squad_id: medics,
        ability_stem: "medic_area_heal".into(),
        target_x: 0.0,
        target_z: 0.0,
        target_squad: None,
        end_x: None,
        end_z: None,
    };
    w.apply_commands(0, &[press]);
    secs(&mut w, 10.0);
    let now = [near, far].map(|id| w.squads[&id].total_hp());
    assert!(now[0] > was[0] + 20.0, "{was:?} -> {now:?}");
    assert_eq!(now[1], was[1], "out of reach");
    w.apply_commands(0, &[SimCommand::Move { squad_id: medics, x: 0.0, z: -8.0, facing: None }]);
    secs(&mut w, 1.0);
    let packed = w.squads[&near].total_hp();
    secs(&mut w, 5.0);
    assert_eq!(w.squads[&near].total_hp(), packed, "nobody tends them on the move");
}

/// The searchlight sweep puts what is near on the minimap, and finds camouflage farther out.
#[test]
fn live_the_infrared_sweep_finds_what_is_near() {
    let Some(l) = live() else { return };
    let uhu = crate::okw_scouting::UHU_SBPS;
    let mut w = field(&l.db, Faction::Okw, 5);
    let car = spawn(&mut w, &l, 0, uhu, 0.0, 0.0, 0.0).unwrap();
    assert!(!armed(&w.squads[&car]), "it has no gun");
    let foes = [
        spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 80.0, 0.0).unwrap(),
        spawn(&mut w, &l, 1, SU_76, 20.0, 80.0, 0.0).unwrap(),
    ];
    for id in foes {
        w.squads.get_mut(&id).unwrap().hold_fire = true;
    }
    secs(&mut w, 1.0);
    let reach = |w: &SimWorld| crate::visibility::camouflage::squad_camo_detection_radius(&w.squads[&car]);
    assert!(foes.iter().all(|id| !w.is_squad_visible_to_team(*id, 0)));
    assert!(w.minimap_contacts(0).is_empty(), "it does not look by itself");
    assert_eq!(reach(&w), 25.0);
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: car,
            ability_stem: "detection_ir_half_track_mp".into(),
            target_x: 0.0,
            target_z: 0.0,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
    secs(&mut w, 1.0);
    assert_eq!(w.minimap_contacts(0).len(), 2);
    assert!(foes.iter().all(|id| !w.is_squad_visible_to_team(*id, 0)), "dots are no view");
    assert_eq!(reach(&w), 37.5);
}

/// Valiant Assault speeds the infantry up for as long as its card says, and no longer.
#[test]
fn live_valiant_assault_runs_out_on_time() {
    let Some(l) = live() else { return };
    let (mut w, slot) = commanded(&l.db, Faction::Okw, "valiant_assault");
    let men = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let gun = |w: &SimWorld| w.squads[&men].vet_mods().accuracy_mult;
    let plain = gun(&w);
    w.apply_commands(0, &[SimCommand::UseRetailCommanderAbility { slot, x: 0.0, z: 0.0 }]);
    let mut on = 0;
    for _ in 0..120 * SIM_TICK_HZ {
        w.step();
        on += u32::from(gun(&w) != plain);
    }
    let lasted = on as f32 * SIM_DT;
    let want = crate::commanders::commander_cards::VALIANT_ASSAULT_SECS;
    assert!((lasted - want).abs() < 1.5, "{lasted} s, the card says {want}");
}

/// One squirt of a flamethrower burns the men beside the one it was aimed at.
#[test]
fn live_a_flame_burns_the_men_beside_its_mark() {
    let Some(l) = live() else { return };
    let mut w = field(&l.db, Faction::Soviet, 5);
    let id = spawn(&mut w, &l, 0, "combat_engineer_squad_mp", 0.0, 0.0, 0.0).unwrap();
    fit(&mut w, id, "engineer_flamethrower_mp");
    // The flamethrower alone.
    w.squads.get_mut(&id).unwrap().weapon.damage = 0.0;
    let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 12.0, PI).unwrap();
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let mut most = 0;
    for _ in 0..12 * SIM_TICK_HZ {
        let was = w.squads[&foe].model_hps.clone();
        w.step();
        let Some(f) = w.squads.get(&foe) else { break };
        most = most.max(f.model_hps.iter().zip(&was).filter(|(now, was)| now < was).count());
    }
    assert!(most >= 2, "{most} men burnt at once");
}

/// A Goliath driven up to a squad tears it apart, digs a heavy crater and is spent.
#[test]
fn live_a_goliath_blows_up_the_squad_it_reaches() {
    let Some(l) = live() else { return };
    let mut w = field(&l.db, Faction::Okw, 5);
    let goliath = spawn(&mut w, &l, 0, "goliath_mp", 0.0, 0.0, 0.0).unwrap();
    let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 3.0, PI).unwrap();
    let (full, dug) = (w.squads[&foe].total_hp(), w.craters.len());
    assert!(w.activate_squad_ability(0, goliath, "goliath_self_destruct_mp", (0.0, 3.0), None, None));
    secs(&mut w, 5.0);
    assert!(!w.squads.contains_key(&goliath), "spent");
    let left = w.squads.get(&foe).map_or(0.0, |s| s.total_hp());
    assert!(left < full * 0.4, "{left} of {full} left");
    assert!(w.craters.len() > dug, "a crater");
}

/// Hull Down is a KV-1's button; the KV-8, on the same hull, has none.
#[test]
fn live_a_kv_8_has_no_hull_down() {
    let Some(l) = live() else { return };
    for (tank, digs) in [("kv-8_mp", false), ("kv-1_commander_mp", true)] {
        let mut w = field(&l.db, Faction::Soviet, 5);
        let id = spawn(&mut w, &l, 0, tank, 0.0, 0.0, 0.0).unwrap();
        grant(&mut w, id, &[]);
        let shown = l.db.squad_kits[tank]
            .abilities
            .iter()
            .any(|a| a.stem.contains("hulldown") && w.ability_displayed(&w.squads[&id], a));
        assert_eq!(shown, digs, "{tank}");
    }
}

// ---- 4. duels --------------------------------------------------------------------------------

/// How a duel is fought.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ground {
    Open,
    /// Both stand behind their own sandbags.
    BothWalled,
    /// Only the second squad has sandbags in front of it.
    FoeWalled,
    /// The second squad holds a house.
    FoeHoused,
    /// Both walk at each other, firing.
    Closing,
}

/// One pairing of the bench.
struct Bout {
    a: &'static str,
    b: &'static str,
    /// Kit upgrade `a` has bought.
    kit: Option<&'static str>,
    dist: f32,
    ground: Ground,
}

const fn bout(a: &'static str, b: &'static str, dist: f32, ground: Ground) -> Bout {
    Bout { a, b, kit: None, dist, ground }
}

/// Twenty fights: wins of either side, seconds and the health the winners keep.
#[derive(Debug, Default, Clone, Copy)]
struct Score {
    a: u32,
    b: u32,
    secs: f32,
    /// Share of its health the winner has left, on average.
    kept: [f32; 2],
    /// Most suppression `a` ever laid on `b`.
    pressed: f32,
}

const HOUSE: u32 = 9001;

fn house(x: f32, z: f32) -> WorldBuilding {
    WorldBuilding {
        id: HOUSE,
        entity_id: HOUSE,
        x,
        z,
        radius: 7.0,
        hp: 5000.0,
        max_hp: 5000.0,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 4.0,
        half_d: 4.0,
        ..Default::default()
    }
}

fn share(s: &Squad) -> f32 {
    s.total_hp() / (s.hp_per_model * s.max_models as f32)
}

/// Fight `bout` over twenty seeds, the sides taking turns to be placed first.
fn fight(db: &ArmyStatsDb, bout: &Bout) -> Score {
    let mut score = Score::default();
    let (a, b) = (row(db, bout.a), row(db, bout.b));
    let half = bout.dist / 2.0;
    for seed in 0..20u64 {
        let mut w = field(db, army_of(db, bout.a), seed);
        let mut ids = [0; 2];
        for k in if seed % 2 == 0 { [0, 1] } else { [1, 0] } {
            let (bp, stem, z, yaw) = [(&a, bout.a, -half, 0.0), (&b, bout.b, half, PI)][k];
            let id = w.spawn_blueprint(k as PlayerId, bp.clone()).expect("room");
            w.squads.get_mut(&id).unwrap().retail_squad = stem.into();
            put(&mut w, id, 0.0, z, yaw);
            ids[k] = id;
        }
        let [ia, ib] = ids;
        if let Some(up) = bout.kit {
            fit(&mut w, ia, up);
        }
        if bout.ground == Ground::BothWalled {
            finished_defense(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, -half + 1.2, 0.0);
        }
        match bout.ground {
            Ground::BothWalled | Ground::FoeWalled => {
                finished_defense(&mut w, 1, FieldDefenseKind::Sandbags, 0.0, half - 1.2, 0.0);
            }
            Ground::FoeHoused => {
                w.world_buildings.push(house(0.0, half + 4.0));
                assert!(w.enter_garrison(ib, HOUSE));
            }
            Ground::Closing => {
                w.apply_commands(0, &[SimCommand::AttackMove { squad_id: ia, x: 0.0, z: half }]);
                w.apply_commands(1, &[SimCommand::AttackMove { squad_id: ib, x: 0.0, z: -half }]);
            }
            Ground::Open => {}
        }
        for id in ids {
            let s = w.squads.get_mut(&id).unwrap();
            s.vision_radius = s.vision_radius.max(bout.dist + 10.0);
        }
        w.update_team_intel();
        let mut t = 0;
        while t < 240 * SIM_TICK_HZ && !ids.iter().any(|&i| out_of_action(&w, i)) {
            w.step();
            t += 1;
            score.pressed = score.pressed.max(w.squads.get(&ib).map_or(0.0, |s| s.suppression));
        }
        score.secs += t as f32 * SIM_DT / 20.0;
        match ids.map(|i| out_of_action(&w, i)) {
            [false, true] => {
                score.a += 1;
                score.kept[0] += share(&w.squads[&ia]);
            }
            [true, false] => {
                score.b += 1;
                score.kept[1] += share(&w.squads[&ib]);
            }
            _ => {}
        }
    }
    score.kept[0] /= score.a.max(1) as f32;
    score.kept[1] /= score.b.max(1) as f32;
    score
}

fn bench() -> Vec<Bout> {
    use Ground::*;
    let (sturm, cons) = ("assault_pioneer_squad_mp", "conscript_squad_mp");
    let (tommy, gren) = ("tommy_squad_mp", "grenadier_squad_mp");
    let (pgren, t34, p4) = ("panzer_grenadier_squad_mp", "t_34_76_squad_mp", "panzer_iv_squad_mp");
    let (rifle, volks) = ("riflemen_squad_mp", "volksgrenadier_squad_mp");
    let ce = |b, dist, ground| Bout { a: "combat_engineer_squad_mp", b, kit: Some("engineer_flamethrower_mp"), dist, ground };
    vec![
        bout(JAGDPANZER, SU_76, 35.0, Open),
        bout(JAGDPANZER, SU_76, 50.0, Open),
        bout(sturm, cons, 5.0, Open),
        bout(sturm, cons, 5.0, FoeWalled),
        bout(sturm, cons, 25.0, FoeWalled),
        bout(tommy, gren, 25.0, BothWalled),
        bout(tommy, gren, 25.0, Open),
        bout(tommy, gren, 40.0, Closing),
        bout(pgren, cons, 10.0, Open),
        bout(pgren, cons, 25.0, Open),
        bout(t34, p4, 30.0, Open),
        bout(t34, p4, 45.0, Closing),
        bout(CHURCHILL, "pak40_75mm_at_gun_squad_mp", 40.0, Open),
        bout(rifle, volks, 20.0, Open),
        bout(rifle, volks, 30.0, Closing),
        ce(gren, 15.0, Open),
        ce(gren, 15.0, FoeWalled),
        ce(gren, 15.0, FoeHoused),
        bout("combat_engineer_squad_mp", gren, 15.0, FoeWalled),
    ]
}

/// The bench on retail's numbers. The bands are what the two cards promise, wide enough for
/// the dice and too narrow for a rule that broke.
#[test]
fn live_the_duels_end_as_retail_has_them() {
    let Some(l) = live() else { return };
    let bouts = bench();
    let s = each(&bouts, |b| fight(&l.db, b));
    let wins = |i: usize, band: std::ops::RangeInclusive<u32>| {
        let (b, s) = (&bouts[i], &s[i]);
        assert!(band.contains(&s.a), "{} v {} at {} m, {:?}: {s:?}, not {band:?}", b.a, b.b, b.dist, b.ground);
    };
    // The Jagdpanzer IV against the SU-76.
    wins(0, 19..=20);
    wins(1, 19..=20);
    // Sturmpioneers shred Conscripts at 5 m, sandbags or not, and lose to the wall at 25 m.
    wins(2, 18..=20);
    wins(3, 18..=20);
    assert!((s[2].secs - s[3].secs).abs() < 2.0, "the wall is worth nothing at 5 m");
    wins(4, 0..=3);
    // Sections hold a small edge over Grenadiers, more of one in cover.
    wins(5, 11..=19);
    wins(6, 8..=17);
    wins(7, 8..=17);
    // Panzergrenadiers win by killing, not by pinning.
    wins(8, 18..=20);
    wins(9, 16..=20);
    assert_eq!((s[8].pressed, s[9].pressed), (0.0, 0.0), "no suppression");
    // The dearer Panzer IV has the better of a T-34, not the run of it.
    wins(10, 2..=10);
    wins(11, 4..=12);
    // A Churchill that stands still in front of a PaK 40 loses, but takes its time over it.
    wins(12, 0..=8);
    assert!(s[12].secs > 35.0, "{:?}", s[12]);
    // Riflemen and Volksgrenadiers trade.
    wins(13, 9..=17);
    wins(14, 6..=15);
    // A flamethrower does better against a wall and best against a house; carbines alone fail.
    assert!(s[16].a > s[15].a, "{:?} walled, {:?} in the open", s[16], s[15]);
    wins(17, 18..=20);
    wins(18, 0..=2);
}

#[test]
#[ignore = "prints the duel bench"]
fn report_duel_bench() {
    let Some(l) = live() else { return };
    let bouts = bench();
    let scores = each(&bouts, |b| fight(&l.db, b));
    println!("| pairing | m | ground | wins | seconds | winner keeps | suppression |");
    for (b, s) in bouts.iter().zip(scores) {
        println!(
            "| {}{} v {} | {} | {:?} | {}-{} | {:.0} | {:.0}% / {:.0}% | {:.2} |",
            b.a,
            b.kit.map_or(String::new(), |k| format!(" + {k}")),
            b.b,
            b.dist,
            b.ground,
            s.a,
            s.b,
            s.secs,
            s.kept[0] * 100.0,
            s.kept[1] * 100.0,
            s.pressed
        );
    }
    for lost in [false, true] {
        println!("ordered onto infantry, lost from sight {lost}: the Jagdpanzer IV wins {} of 20", wins_under_orders(&l, lost));
    }
}
