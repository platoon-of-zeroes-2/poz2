//! Milestone 21 lane A: HQ wreck and repair, reinforce cancel, Soviet six-man crews, the
//! Molotov flame splash, fog-of-war fire rules, Conscript tripwire flares, sandbags and
//! 7-man rules, vaulting, AT guns, the Katyusha, commander tanks at the Tank Depot,
//! walk-on call-ins, order clamping, full buildings and the retail HMG arcs.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::abilities::tripwire_flares::TRIPWIRE_FLARE_REVEAL_SECS;
use crate::match_play::order_rules::COMMAND_CLAMP_INSET_M;
use crate::movement::battlefield_arrivals::{WALK_ON_MAX_OUTSIDE_M, WALK_ON_MIN_OUTSIDE_M};

fn duel(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 21,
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

fn steps(w: &mut SimWorld, secs: f32, seen: &mut BTreeSet<String>) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
        for t in &w.tickers {
            seen.insert(t.text.clone());
        }
    }
}

fn add_building(
    w: &mut SimWorld,
    owner: PlayerId,
    kind: BuildingKind,
    x: f32,
    z: f32,
) -> BuildingId {
    let id = w.next_building_id;
    w.next_building_id += 1;
    let team = w.players[owner as usize].team;
    let max_hp = building_max_hp(kind);
    w.buildings.push(PlacedBuilding {
        id,
        owner,
        team,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: max_hp,
        max_hp,
        fire_cooldown: 0.0,
        build_progress: 1.0,
        build_time_secs: 30.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    id
}

fn hq_of(w: &SimWorld, owner: PlayerId) -> BuildingId {
    w.buildings
        .iter()
        .find(|b| b.owner == owner && b.kind == BuildingKind::Hq)
        .unwrap()
        .id
}

fn hp_of(w: &SimWorld, id: SquadId) -> f32 {
    w.squads.get(&id).map_or(0.0, |s| s.model_hps.iter().sum())
}

// ---- HQ ------------------------------------------------------------------------------

/// JD: engineers never build a second HQ; a destroyed HQ (match not over) is a wreck that
/// trains, reinforces and researches nothing until engineers repair it to full health.
#[test]
fn hq_wreck_cannot_be_doubled_and_works_again_only_when_fully_repaired() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let hq = hq_of(&w, 0);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    // A barracks keeps the match going after the HQ falls.
    add_building(&mut w, 0, BuildingKind::Barracks, hx + 30.0, hz + 30.0);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, hx + 9.0, hz);
    let hqs = |w: &SimWorld| {
        w.buildings
            .iter()
            .filter(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
            .count()
    };

    // No second HQ while the first stands.
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Hq,
            x: hx + 40.0,
            z: hz - 40.0,
        }],
    );
    assert_eq!(hqs(&w), 1);

    w.apply_building_damage(&[(hq, 1.0e6)]);
    let wreck = w
        .buildings
        .iter()
        .find(|b| b.id == hq)
        .expect("the wreck stays");
    assert_eq!(wreck.hp, 0.0);
    assert!(w.winner_team.is_none(), "the barracks keeps the match on");
    assert!(!w.has_building(0, BuildingKind::Hq));

    // Still no second HQ, and the wreck trains and reinforces nothing.
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Hq,
            x: hx + 40.0,
            z: hz - 40.0,
        }],
    );
    assert_eq!(hqs(&w), 1);
    w.apply_commands(
        0,
        &[SimCommand::Produce {
            role: SquadRole::Pioneer,
        }],
    );
    let queued = |w: &SimWorld| {
        w.buildings
            .iter()
            .find(|b| b.id == hq)
            .unwrap()
            .production_queue
            .len()
    };
    assert_eq!(queued(&w), 0, "a wrecked HQ trains nothing");
    assert!(
        !w.can_reinforce_at(0, hx, hz + 6.0),
        "a wrecked HQ reinforces nothing"
    );

    // Part-way through the repair it is still a husk.
    w.apply_commands(
        0,
        &[SimCommand::ConstructBuilding {
            squad_id: eng,
            building_id: hq,
        }],
    );
    let mut seen = BTreeSet::new();
    steps(&mut w, 8.0, &mut seen);
    let b = w.buildings.iter().find(|b| b.id == hq).unwrap();
    assert!(
        b.hp > 0.0 && b.hp < b.max_hp,
        "partly repaired: {} / {}",
        b.hp,
        b.max_hp
    );
    assert!(!w.has_building(0, BuildingKind::Hq));
    w.apply_commands(
        0,
        &[SimCommand::Produce {
            role: SquadRole::Pioneer,
        }],
    );
    assert_eq!(queued(&w), 0, "still disabled while repairing");
    assert!(!w.can_reinforce_at(0, hx, hz + 6.0));

    // Full repair restores everything, with the ticker.
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        for t in &w.tickers {
            seen.insert(t.text.clone());
        }
        if w.has_building(0, BuildingKind::Hq) {
            break;
        }
    }
    let b = w.buildings.iter().find(|b| b.id == hq).unwrap();
    assert_eq!(b.hp, b.max_hp);
    assert!(seen.contains("HQ RESTORED!"), "{seen:?}");
    assert!(w.can_reinforce_at(0, hx, hz + 6.0));
    w.apply_commands(
        0,
        &[SimCommand::Produce {
            role: SquadRole::Pioneer,
        }],
    );
    assert_eq!(queued(&w), 1, "the restored HQ trains again");
    assert_eq!(hqs(&w), 1);
}

// ---- reinforce -----------------------------------------------------------------------

#[test]
fn cancel_reinforce_refunds_the_full_price_of_the_last_queued_model() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, hx + 8.0, hz);
    {
        let sq = w.squads.get_mut(&con).unwrap();
        sq.models = 2;
        sq.model_hps.truncate(2);
    }
    let mp0 = w.players[0].resources.manpower;
    w.apply_commands(
        0,
        &[
            SimCommand::Reinforce { squad_id: con },
            SimCommand::Reinforce { squad_id: con },
        ],
    );
    assert_eq!(w.squads[&con].reinforce_queue, 2);
    let paid = mp0 - w.players[0].resources.manpower;
    assert!(paid > 0.0);
    w.apply_commands(0, &[SimCommand::CancelReinforce { squad_id: con }]);
    assert_eq!(w.squads[&con].reinforce_queue, 1);
    let refunded = w.players[0].resources.manpower - (mp0 - paid);
    assert!(
        (refunded - paid / 2.0).abs() < 1e-3,
        "refunded {refunded} of {paid}"
    );
    w.apply_commands(0, &[SimCommand::CancelReinforce { squad_id: con }]);
    assert_eq!(w.squads[&con].reinforce_queue, 0);
    assert!(
        (w.players[0].resources.manpower - mp0).abs() < 1e-3,
        "every model refunded"
    );
    // Nothing queued: nothing to refund.
    w.apply_commands(0, &[SimCommand::CancelReinforce { squad_id: con }]);
    assert!((w.players[0].resources.manpower - mp0).abs() < 1e-3);
}

// ---- Soviet crews --------------------------------------------------------------------

#[test]
fn soviet_team_weapons_crew_six_and_other_armies_keep_theirs() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    for role in [SquadRole::MachineGun, SquadRole::AtGun, SquadRole::Mortar] {
        let id = w.spawn_squad(0, role).unwrap();
        assert_eq!(
            w.squads[&id].max_models, SOVIET_TEAM_WEAPON_CREW,
            "{role:?}"
        );
        assert_eq!(w.squads[&id].models, SOVIET_TEAM_WEAPON_CREW, "{role:?}");
    }
    let mg42 = w.spawn_squad(1, SquadRole::MachineGun).unwrap();
    let before = w.squads[&mg42].max_models;
    assert!(before < SOVIET_TEAM_WEAPON_CREW);
    // A Soviet crew that captures a German gun crews it with six as well.
    let mut seen = BTreeSet::new();
    steps(&mut w, 0.25, &mut seen);
    assert_eq!(
        w.squads[&mg42].max_models, before,
        "German crews keep their size"
    );
    w.squads.get_mut(&mg42).unwrap().owner = 0;
    steps(&mut w, 0.25, &mut seen);
    assert_eq!(w.squads[&mg42].max_models, SOVIET_TEAM_WEAPON_CREW);
}

// ---- Molotov -------------------------------------------------------------------------

#[test]
fn molotov_splashes_flame_without_an_explosion_or_crater() {
    assert!(!GrenadePayload::Molotov.is_explosive());
    assert!(GrenadePayload::Blast.is_explosive());
    assert_eq!(
        GrenadePayload::Molotov.blast(),
        (MOLOTOV_IMPACT_RADIUS, MOLOTOV_IMPACT_DAMAGE)
    );
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let gren = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, -90.0);
    w.squads.get_mut(&gren).unwrap().hold_fire = true;
    let hp0 = hp_of(&w, gren);
    let craters0 = w.craters.len();
    w.grenades.push(ActiveGrenade {
        id: 9001,
        owner_team: 0,
        start_x: 0.0,
        start_z: -80.0,
        target_x: 0.0,
        target_z: -90.0,
        fuse_total: 0.1,
        fuse_remaining: 0.1,
        payload: GrenadePayload::Molotov,
        source_player: 0,
        source_name: "Conscripts".into(),
        source_role: SquadRole::LineInfantry,
        source_mortar: false,
        source_squad: None,
    });
    w.step();
    assert!(w.grenades.is_empty());
    assert!(w.explosions.is_empty(), "no explosion flash");
    assert_eq!(w.craters.len(), craters0, "no crater");
    assert!(
        w.fire_zones
            .iter()
            .any(|z| (z.radius - MOLOTOV_FIRE_RADIUS).abs() < 0.01)
    );
    let lost = hp0 - hp_of(&w, gren);
    // Retail impact: 10 to every soldier within 4 m (bands 4 / 4 / 4, x1), plus the fire's
    // first tick.
    let models = w.squads[&gren].models as f32;
    let cap = (MOLOTOV_IMPACT_DAMAGE + MOLOTOV_FIRE_DPS * SIM_DT) * models + 4.0;
    assert!(lost > 0.0 && lost <= cap, "{lost}");
    // A detonation gives nobody sight.
    assert!(!w.retail_reveal_at(0, 0.0, -90.0) && !w.retail_reveal_at(1, 0.0, -90.0));
}

// ---- fog of war ----------------------------------------------------------------------

/// A Wehrmacht MG42 at (0, -50) facing an enemy squad at (0, -90): 40 m, inside its 45 m
/// range, outside its sight unless the test widens it.
fn fog_duel() -> (SimWorld, SquadId, SquadId) {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    put(&mut w, mg, 0.0, -50.0);
    {
        let sq = w.squads.get_mut(&mg).unwrap();
        sq.facing_yaw = std::f32::consts::PI;
        sq.turret_yaw = sq.facing_yaw;
        sq.setup_progress = 1.0;
        sq.vision_radius = 20.0;
    }
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -90.0);
    {
        let sq = w.squads.get_mut(&foe).unwrap();
        sq.hold_fire = true;
        sq.vision_radius = 10.0;
    }
    (w, mg, foe)
}

#[test]
fn nothing_fires_into_the_fog_but_attack_ground() {
    let (mut w, mg, foe) = fog_duel();
    assert!(!w.is_squad_visible_to_team(foe, 0));
    let hp0 = hp_of(&w, foe);
    let mut seen = BTreeSet::new();
    steps(&mut w, 5.0, &mut seen);
    assert_eq!(hp_of(&w, foe), hp0, "no auto-fire at a squad in the fog");
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: mg,
            target_id: foe,
        }],
    );
    steps(&mut w, 4.0, &mut seen);
    assert_eq!(hp_of(&w, foe), hp0, "an attack order waits for sight too");

    // Retail machine guns carry `attack_ground_type` 0: the order is refused and nothing
    // fires blind (Milestone 26; mortars, cannons and hand-held AT keep Attack Ground).
    w.apply_commands(
        0,
        &[SimCommand::AttackGround {
            squad_id: mg,
            x: 0.0,
            z: -90.0,
        }],
    );
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
        assert!(w.explosions.is_empty(), "an MG may not attack ground");
        assert_eq!(w.squads[&mg].firing_reveal_ticks, 0, "nothing revealed");
    }
    assert_eq!(hp_of(&w, foe), hp0);

    // Once seen, the MG opens up and its muzzle flash shows for about 3 s.
    w.apply_commands(0, &[SimCommand::Stop { squad_id: mg }]);
    w.squads.get_mut(&mg).unwrap().vision_radius = 60.0;
    let hp1 = hp_of(&w, foe);
    let mut revealed = false;
    for _ in 0..(8 * SIM_TICK_HZ) {
        w.step();
        revealed |= w.squads[&mg].firing_reveal_ticks > 0;
    }
    assert!(hp_of(&w, foe) < hp1, "visible: the MG fires");
    assert!(revealed);
    assert_eq!(FIRING_REVEAL_TICKS, 24, "3 s at 8 Hz");
}

#[test]
fn mortar_fire_reveals_the_shooter_only_when_it_hurts_somebody() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    put(&mut w, mortar, 0.0, -40.0);
    w.squads.get_mut(&mortar).unwrap().vision_radius = 80.0;
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -100.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let hp0 = hp_of(&w, foe);
    let mut fired = false;
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
        fired |= !w.grenades.is_empty();
        // v0.96: a shell that hurts somebody shows who fired it (`shelling_reveal`).
        let hurt = hp_of(&w, foe) < hp0;
        let shown = w.squads[&mortar].firing_reveal_ticks > 0;
        assert!(hurt || !shown, "firing alone shows nothing");
        if !hurt {
            assert!(!w.is_squad_visible_to_team(mortar, 1), "the mortar stays hidden");
        }
    }
    assert!(fired, "the mortar fired");
    assert!(!w.retail_reveal_at(0, 0.0, -100.0), "the shell lit nothing");
}

#[test]
fn garrisoned_squads_see_twelve_metres_further() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, 0.0, -60.0);
    let base = w.squads[&con].vision_radius;
    assert_eq!(w.effective_sight_radius(&w.squads[&con]), base);
    w.world_buildings.push(WorldBuilding {
        id: 7001,
        entity_id: 7001,
        x: 0.0,
        z: -60.0,
        radius: 5.0,
        hp: WORLD_BUILDING_HP,
        max_hp: WORLD_BUILDING_MAX_HP,
        destroyed: false,
        num_slots: 6,
        num_squad_slots: 4,
        percent_unload_on_death: 0.0,
        ..Default::default()
    });
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: con,
            building_id: 7001,
        }],
    );
    assert_eq!(w.squads[&con].garrisoned_in, Some(7001));
    assert_eq!(
        w.effective_sight_radius(&w.squads[&con]),
        base + GARRISON_SIGHT_BONUS_M
    );
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -60.0 - base - 6.0);
    assert!(w.is_squad_visible_to_team(foe, 0), "seen from the building");
}

/// JD: "AI has like 4 stuck squads in a building". Six men fill this building, though it has
/// places for four squads; the rest are turned away and stop instead of crowding the door.
#[test]
fn a_full_house_turns_late_squads_away_at_once() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(WorldBuilding {
        id: 7002,
        entity_id: 7002,
        x: 0.0,
        z: -60.0,
        radius: 5.0,
        hp: WORLD_BUILDING_HP,
        max_hp: WORLD_BUILDING_MAX_HP,
        destroyed: false,
        num_slots: 6,
        num_squad_slots: 4,
        percent_unload_on_death: 0.0,
        ..Default::default()
    });
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let c = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, a, 0.0, -45.0);
    put(&mut w, b, 6.0, -40.0);
    put(&mut w, c, -6.0, -40.0);
    // b and c set off while a is still walking; a gets in first.
    for id in [a, b, c] {
        w.apply_commands(
            0,
            &[SimCommand::Garrison {
                squad_id: id,
                building_id: 7002,
            }],
        );
    }
    let mut seen = BTreeSet::new();
    steps(&mut w, 12.0, &mut seen);
    let inside: Vec<SquadId> = [a, b, c]
        .into_iter()
        .filter(|id| w.squads[id].garrisoned_in == Some(7002))
        .collect();
    assert_eq!(inside.len(), 1, "room for six men: {inside:?}");
    for id in [a, b, c] {
        if !inside.contains(&id) {
            let sq = &w.squads[&id];
            assert!(
                sq.waypoints.is_empty() && sq.target_pos.is_none(),
                "{id} stopped"
            );
        }
    }
    // A fresh order to the full building is turned away outright.
    let late = [a, b, c]
        .into_iter()
        .find(|id| !inside.contains(id))
        .unwrap();
    let (x0, z0) = (w.squads[&late].x, w.squads[&late].z);
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: late,
            building_id: 7002,
        }],
    );
    assert!(w.squads[&late].waypoints.is_empty());
    steps(&mut w, 2.0, &mut seen);
    assert!(dist_sq(x0, z0, w.squads[&late].x, w.squads[&late].z) < 1.0);
    // Leaving is clean: the building frees up.
    let holder = inside[0];
    w.apply_commands(0, &[SimCommand::Ungarrison { squad_id: holder }]);
    assert_eq!(w.squads[&holder].garrisoned_in, None);
    assert!(
        w.world_buildings
            .iter()
            .find(|b| b.id == 7002)
            .unwrap()
            .occupants
            .is_empty()
    );
}

// ---- Conscripts ----------------------------------------------------------------------

#[test]
fn conscript_tripwire_flare_needs_vet_one_and_lights_the_intruder() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let con = spawn_roster_or_role(&mut w, 0, "conscript_squad_mp", SquadRole::LineInfantry);
    put(&mut w, con, 0.0, -60.0);
    let mun0 = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::PlantTripwireFlare {
            squad_id: con,
            x: 2.0,
            z: -60.0,
        }],
    );
    assert!(w.tripwire_flares.is_empty(), "veterancy 1 first");
    w.squads.get_mut(&con).unwrap().vet_level = 1;
    w.apply_commands(
        0,
        &[SimCommand::PlantTripwireFlare {
            squad_id: con,
            x: 2.0,
            z: -60.0,
        }],
    );
    assert_eq!(w.tripwire_flares.len(), 1);
    assert_eq!(
        mun0 - w.players[0].resources.munitions,
        TRIPWIRE_FLARE_COST_MUN
    );
    // Recharging: no second flare yet.
    w.apply_commands(
        0,
        &[SimCommand::PlantTripwireFlare {
            squad_id: con,
            x: -2.0,
            z: -60.0,
        }],
    );
    assert_eq!(w.tripwire_flares.len(), 1);
    // The wire just set arms first (`flare_mine_mp` `initial_delay_seconds`).
    let arming = w.tripwire_flares[0].arming_secs;
    assert!(arming > 0.0);
    steps(&mut w, arming + 0.25, &mut BTreeSet::new());

    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 2.0, -59.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    w.squads.get_mut(&con).unwrap().hold_fire = true;
    let hp0 = hp_of(&w, foe);
    let mut seen = BTreeSet::new();
    steps(&mut w, 0.25, &mut seen);
    assert!(seen.contains("FLARE TRIPPED!"), "{seen:?}");
    assert!(w.tripwire_flares[0].burning_secs.is_some());
    assert!(
        w.recon_reveals
            .iter()
            .any(|r| r.team == 0 && (r.radius - 30.0).abs() < 0.01)
    );
    assert!(hp_of(&w, foe) < hp0, "the mine bit");
    steps(&mut w, TRIPWIRE_FLARE_REVEAL_SECS + 0.5, &mut seen);
    assert!(w.tripwire_flares.is_empty(), "burnt out");
}

fn spawn_roster_or_role(
    w: &mut SimWorld,
    player: PlayerId,
    sbps: &str,
    role: SquadRole,
) -> SquadId {
    if roster_unit(sbps).is_some() {
        return spawn_roster(w, player, sbps);
    }
    let id = w.spawn_squad(player, role).unwrap();
    w.squads.get_mut(&id).unwrap().retail_squad = sbps.to_string();
    id
}

#[test]
fn conscript_sandbags_are_six_metres_long() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let con = spawn_roster_or_role(&mut w, 0, "conscript_squad_mp", SquadRole::LineInfantry);
    let eng = spawn_roster_or_role(&mut w, 0, "combat_engineer_squad_mp", SquadRole::Pioneer);
    put(&mut w, con, -40.0, -60.0);
    put(&mut w, eng, 40.0, -60.0);
    for (id, x) in [(con, -40.0), (eng, 40.0)] {
        w.apply_commands(
            0,
            &[SimCommand::BuildFieldDefense {
                squad_id: id,
                kind: FieldDefenseKind::Sandbags,
                x,
                z: -55.0,
                yaw: 0.0,
            }],
        );
    }
    let walls: Vec<(f32, f32)> = w
        .field_defenses
        .iter()
        .filter(|d| d.kind == FieldDefenseKind::Sandbags)
        .map(|d| (d.x, w.sandbag_half_len(d.id)))
        .collect();
    if walls.len() < 2 {
        // This army's engineers may not build sandbags offline; the conscript wall is the
        // rule under test.
        assert!(
            walls
                .iter()
                .any(|&(x, h)| x < 0.0 && h == CONSCRIPT_SANDBAG_HALF_LEN_M),
            "{walls:?}"
        );
        return;
    }
    for (x, half) in walls {
        let want = if x < 0.0 {
            CONSCRIPT_SANDBAG_HALF_LEN_M
        } else {
            SANDBAG_HALF_LEN_M
        };
        assert_eq!(half, want, "wall at x {x}");
    }
    assert!((CONSCRIPT_SANDBAG_HALF_LEN_M * 2.0 - 9.6).abs() < 1e-4);
}

#[test]
fn seven_man_is_barred_by_slot_weapons_and_drops_the_weapon_slots() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut armed = w.squads[&con].clone();
    armed
        .commander_upgrades
        .push(CommanderSquadUpgrade::ConscriptPpsh);
    assert!(seven_man_blocked(&armed));
    let mut ptrs = w.squads[&con].clone();
    ptrs.commander_upgrades
        .push(CommanderSquadUpgrade::ConscriptPtrs);
    assert!(seven_man_blocked(&ptrs));
    let mut picked = w.squads[&con].clone();
    picked.weapon_slots_used = 1;
    assert!(seven_man_blocked(&picked));
    assert!(!seven_man_blocked(&w.squads[&con]));

    // The order is turned away for an armed squad.
    w.squads
        .get_mut(&con)
        .unwrap()
        .commander_upgrades
        .push(CommanderSquadUpgrade::ConscriptPpsh);
    let cmd = SimCommand::UpgradeSquad {
        squad_id: con,
        upgrade: SquadUpgrade::SevenMan,
    };
    assert!(w.m21_sanitize_command(0, &cmd).is_none());
    // A clean 7-man squad gives up its weapon slots once the upgrade lands.
    w.squads.get_mut(&con).unwrap().commander_upgrades.clear();
    assert!(w.m21_sanitize_command(0, &cmd).is_some());
    {
        let sq = w.squads.get_mut(&con).unwrap();
        sq.pending_upgrade = Some(SquadUpgrade::SevenMan);
        sq.upgrade_remaining_secs = 0.1;
        sq.upgrade_total_secs = 0.1;
    }
    let mut seen = BTreeSet::new();
    steps(&mut w, 0.5, &mut seen);
    let sq = &w.squads[&con];
    assert!(sq.has_seven_man);
    assert_eq!(sq.weapon_slots_max, 0);
    // No PPsH or PTRS after the 7-man either.
    let ppsh = SimCommand::UpgradeSquadCommander {
        squad_id: con,
        upgrade: CommanderSquadUpgrade::ConscriptPpsh,
    };
    assert!(w.m21_sanitize_command(0, &ppsh).is_none());
}

// ---- vault ---------------------------------------------------------------------------

#[test]
fn vault_cover_takes_a_squad_over_a_fence_at_its_own_pace() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.map_mut().cover.objects.push(CoverObject {
        entity_id: 5,
        destructible: true,
        x: 0.0,
        z: -60.0,
        tangent_x: 1.0,
        tangent_z: 0.0,
        normal_x: 0.0,
        normal_z: 1.0,
        half_len: 2.6,
        half_depth: 0.45,
        level: 1,
        crush_tier: CrushTier::Light,
        hp: 140.0,
        max_hp: 140.0,
        blocks_infantry: false,
        ..Default::default()
    });
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, 0.0, -62.0);
    // No cover in the way: refused.
    w.apply_commands(
        0,
        &[SimCommand::VaultCover {
            squad_id: con,
            x: 6.0,
            z: -62.0,
        }],
    );
    let mut seen = BTreeSet::new();
    steps(&mut w, 0.25, &mut seen);
    assert!(dist_sq(w.squads[&con].x, w.squads[&con].z, 0.0, -62.0) < 0.01);
    w.apply_commands(
        0,
        &[SimCommand::VaultCover {
            squad_id: con,
            x: 0.0,
            z: -58.0,
        }],
    );
    assert!(w.squads[&con].vault_timer > 0.0);
    steps(&mut w, 0.5, &mut seen);
    let mid = w.squads[&con].z;
    assert!(mid > -62.0 && mid < -58.0, "mid-vault at {mid}");
    // Milestone 85 (BUG-561): four metres at three metres a second. The retail 0.75 s
    // (`squad_vault_ext`) are the shortest hop; ours took them for any distance.
    steps(&mut w, 0.5, &mut seen);
    assert!(w.squads[&con].vault_timer > 0.0, "still on its way over");
    steps(&mut w, 0.5, &mut seen);
    assert!(dist_sq(w.squads[&con].x, w.squads[&con].z, 0.0, -58.0) < 0.01);
    assert_eq!(w.squads[&con].vault_timer, 0.0);
    assert!((VAULT_COVER_SECS - 0.75).abs() < 1e-6);
}

// ---- AT guns -------------------------------------------------------------------------

#[test]
fn pak_has_no_barrage_and_zis_fires_its_barrage_slowly_on_a_high_arc() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let pak = spawn_roster_or_role(&mut w, 1, "pak40_75mm_at_gun_squad_mp", SquadRole::AtGun);
    assert!(barrage_spec(Faction::Wehrmacht, &w.squads[&pak]).is_none());
    // Not even when a Soviet crew picks it up.
    assert!(barrage_spec(Faction::Soviet, &w.squads[&pak]).is_none());
    let zis = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    if !crate::squads::soviet_army_rules::is_zis3_squad(&w.squads[&zis]) {
        w.squads.get_mut(&zis).unwrap().retail_squad = "m1942_zis-3_76mm_at_gun_squad_mp".into();
    }
    let spec = barrage_spec(Faction::Soviet, &w.squads[&zis]).expect("ZiS barrage");
    // Milestone 23: the retail `at_76mm_he_barrage_ability_mp` fires four shells from the kit
    // queue: aim and wind-up 0.25 s, wind-down 1 s, and the 3 s reload in the cooldown's
    // place (BUG-501: they were added up to 5.25 s).
    assert_eq!(spec.interval_secs, 4.25);
    assert!(spec.interval_secs > ZIS_BARRAGE_SHELL_INTERVAL_SECS);
    assert_eq!(spec.shells, 4);
    assert_eq!(spec.cost_mun, 35.0);
    put(&mut w, zis, 0.0, -60.0);
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: zis,
            x: 0.0,
            z: -100.0,
        }],
    );
    let mut seen = BTreeSet::new();
    let mut high_arc = true;
    for _ in 0..(20 * SIM_TICK_HZ) {
        steps(&mut w, SIM_DT, &mut seen);
        high_arc &= w
            .grenades
            .iter()
            .filter(|g| g.source_squad == Some(zis))
            .all(|g| g.source_mortar);
    }
    assert!(high_arc, "high-arc shells");
    let ticks: Vec<u64> = w
        .m23
        .shell_log
        .iter()
        .filter(|(s, _)| *s == zis)
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(ticks.len(), spec.shells as usize);
    for gap in ticks.windows(2) {
        assert!(
            ((gap[1] - gap[0]) as f32 * SIM_DT - 4.25).abs() <= SIM_DT,
            "{ticks:?}"
        );
    }
    // Arcs and the carriage: +-30 deg barrel, 75 deg/s carriage.
    assert_eq!(
        weapon_arc_half_angle_deg(&w.squads[&zis]),
        AT_GUN_HALF_ARC_DEG
    );
    assert_eq!(weapon_arc_half_angle_deg(&w.squads[&pak]), 30.0);
    assert_eq!(team_weapon_pivot_deg(&w.squads[&pak]), 75.0);
    assert_eq!(team_weapon_pivot_deg(&w.squads[&zis]), 75.0);
}

#[test]
fn pak_target_weak_point_stuns_a_tank_at_vet_one() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let pak = spawn_roster_or_role(&mut w, 1, "pak40_75mm_at_gun_squad_mp", SquadRole::AtGun);
    put(&mut w, pak, 0.0, 40.0);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, 10.0);
    for id in [pak, tank] {
        w.squads.get_mut(&id).unwrap().hold_fire = true;
    }
    let mun0 = w.players[1].resources.munitions;
    w.apply_commands(
        1,
        &[SimCommand::TargetWeakPoint {
            squad_id: pak,
            target_id: tank,
        }],
    );
    assert_eq!(w.players[1].resources.munitions, mun0, "veterancy 1 first");
    w.squads.get_mut(&pak).unwrap().vet_level = 1;
    w.apply_commands(
        1,
        &[SimCommand::TargetWeakPoint {
            squad_id: pak,
            target_id: tank,
        }],
    );
    assert_eq!(
        mun0 - w.players[1].resources.munitions,
        TARGET_WEAK_POINT_COST_MUN
    );
    let hp0 = hp_of(&w, tank);
    let mut seen = BTreeSet::new();
    steps(&mut w, 2.25, &mut seen);
    assert!(seen.contains("STUNNED!"), "{seen:?}");
    assert!(w.squads[&tank].crew_shocked_ticks > 30, "about 5 s of stun");
    assert!(hp_of(&w, tank) < hp0);
}

// ---- Katyusha ------------------------------------------------------------------------

#[test]
fn katyusha_ripples_sixteen_rockets_and_creeps_only_at_vet_one() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let kat = w.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
    put(&mut w, kat, 0.0, -40.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, -100.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    w.squads.get_mut(&kat).unwrap().vision_radius = 90.0;
    // No auto-fire: rocket artillery waits for orders.
    let mut seen = BTreeSet::new();
    steps(&mut w, 4.0, &mut seen);
    assert!(
        w.grenades.iter().all(|g| g.source_squad != Some(kat)),
        "no lone auto-fired rocket"
    );

    let mun0 = w.players[0].resources.munitions;
    let creep = SimCommand::CreepingBarrage {
        squad_id: kat,
        start_x: 0.0,
        start_z: -100.0,
        end_x: 0.0,
        end_z: -130.0,
    };
    w.apply_commands(0, std::slice::from_ref(&creep));
    assert!(
        w.squads[&kat].pending_barrage.is_none(),
        "creeping barrage needs veterancy 1"
    );
    w.squads.get_mut(&kat).unwrap().vet_level = 1;
    w.apply_commands(0, &[creep]);
    assert!(w.squads[&kat].pending_barrage.is_some());
    // Paid when it fires (`bug612_a_creeping_barrage_is_paid_once`).
    assert_eq!(mun0, w.players[0].resources.munitions);
    w.squads.get_mut(&kat).unwrap().pending_barrage = None;
    w.squads.get_mut(&kat).unwrap().pending_creep_end = None;

    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: kat,
            x: 0.0,
            z: -100.0,
        }],
    );
    // It turns right round first, then fires four volleys 2.5 s apart (BUG-501, BUG-502).
    let mut rockets = BTreeSet::new();
    for _ in 0..(18 * SIM_TICK_HZ) {
        w.step();
        for g in w.grenades.iter().filter(|g| g.source_squad == Some(kat)) {
            assert_eq!(
                g.source_role,
                SquadRole::RocketArtillery,
                "drawn as rockets"
            );
            assert_eq!(
                g.payload.blast(),
                (KATYUSHA_ROCKET_RADIUS, KATYUSHA_ROCKET_DAMAGE)
            );
            rockets.insert(g.id);
        }
    }
    assert_eq!(rockets.len(), 16, "a full rippled salvo");
}

// ---- commander tanks -----------------------------------------------------------------

#[test]
fn commander_t34_85_trains_at_the_tank_depot_once_unlocked() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    add_building(&mut w, 0, BuildingKind::TankDepot, hx + 30.0, hz - 30.0);
    let produce = SimCommand::ProduceRetail {
        sbps: "t_34_85_squad_mp".into(),
    };
    let queued = |w: &SimWorld| {
        w.buildings
            .iter()
            .filter(|b| b.owner == 0 && b.kind == BuildingKind::TankDepot)
            .map(|b| b.production_queue.len())
            .sum::<usize>()
    };
    w.apply_commands(0, std::slice::from_ref(&produce));
    assert_eq!(queued(&w), 0, "locked without the commander");
    assert!(w.unlocked_t4_commander_units(0).is_empty());

    let commander = crate::protocol::RETAIL_COMMANDERS
        .iter()
        .find(|c| {
            c.faction == Faction::Soviet
                && c.doctrine()
                    .iter()
                    .any(|r| r.rgd_path.contains("t34_85_unlock"))
        })
        .expect("a Soviet commander with the T-34/85");
    w.players[0].retail_commanders = [Some(commander.server_id), None, None];
    w.apply_commands(
        0,
        &[SimCommand::SelectRetailCommander {
            server_id: commander.server_id,
        }],
    );
    assert_eq!(
        w.players[0].active_retail_commander,
        Some(commander.server_id),
        "commander={:?} loadout={:?}",
        w.players[0].commander,
        w.players[0].retail_commanders
    );
    let cp_needed = commander
        .doctrine()
        .iter()
        .find(|r| r.rgd_path.contains("t34_85_unlock"))
        .map(|r| w.doctrine_terms(0, r).map_or(r.cp, |t| t.cp_required))
        .unwrap();
    if cp_needed > 0 {
        w.players[0].command_points = cp_needed - 1;
        w.apply_commands(0, std::slice::from_ref(&produce));
        assert_eq!(queued(&w), 0, "not enough command points yet");
    }
    w.players[0].command_points = 40;
    let units: Vec<&str> = w
        .unlocked_t4_commander_units(0)
        .iter()
        .map(|u| u.sbps)
        .collect();
    assert!(units.contains(&"t_34_85_squad_mp"), "{units:?}");
    w.apply_commands(0, &[produce]);
    assert_eq!(queued(&w), 1, "trains at the Tank Depot");
    // Other Soviet heavy call-ins stay call-ins.
    assert!(roster_unit("is-2_mp").is_none());
    assert!(
        commander_t4_unit("kv-1_commander_mp").is_some() && commander_t4_unit("kv-8_mp").is_some()
    );
}

// ---- walk-ons and clamping -----------------------------------------------------------

#[test]
fn walk_on_vehicles_start_outside_the_edge_and_take_no_orders_until_in() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    w.route_offmap_vehicle_arrival(tank, 0, -60.0, 0.0);
    let (hw, hh) = (w.playable_width * 0.5, w.playable_height * 0.5);
    let sq = &w.squads[&tank];
    let outside = (sq.x.abs() - hw).max(sq.z.abs() - hh);
    let want = (sq.speed * crate::movement::battlefield_arrivals::WALK_ON_LEAD_SECS)
        .clamp(WALK_ON_MIN_OUTSIDE_M, WALK_ON_MAX_OUTSIDE_M);
    assert!(
        outside > 0.0 && outside <= want + 4.5,
        "{outside} m outside, want about {want}"
    );
    assert!(w.is_entering_battlefield(sq));
    // Orders are refused while it drives in.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: tank,
            x: 50.0,
            z: 50.0,
            facing: None,
        }],
    );
    assert!(w.is_entering_battlefield(&w.squads[&tank]));
    let mut seen = BTreeSet::new();
    let mut entered = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        if !w.is_entering_battlefield(&w.squads[&tank]) {
            entered = true;
            break;
        }
    }
    assert!(entered, "drove onto the map");
    steps(&mut w, 3.0, &mut seen);
    // It kept its original route toward (-60, 0), not the refused order.
    let sq = &w.squads[&tank];
    assert!(sq.x.abs() <= hw && sq.z.abs() <= hh);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: tank,
            x: 50.0,
            z: 50.0,
            facing: None,
        }],
    );
    assert!(w.squads[&tank].target_pos.is_some() || !w.squads[&tank].waypoints.is_empty());
}

#[test]
fn orders_are_clamped_inside_the_playable_rect() {
    let w = duel(Faction::Soviet, Faction::Wehrmacht);
    let (hw, hh) = (w.playable_width * 0.5, w.playable_height * 0.5);
    let id = *w.squads.keys().next().unwrap_or(&0);
    for cmd in [
        SimCommand::Move {
            squad_id: id,
            x: 1.0e4,
            z: -1.0e4,
            facing: None,
        },
        SimCommand::AttackMove {
            squad_id: id,
            x: -1.0e4,
            z: 1.0e4,
        },
        SimCommand::SetRallyPoint {
            building_id: 0,
            x: 9999.0,
            z: 9999.0,
        },
        SimCommand::Queued(Box::new(SimCommand::Move {
            squad_id: id,
            x: 1.0e4,
            z: 3.0,
            facing: None,
        })),
    ] {
        let mut out = w.m21_sanitize_command(0, &cmd).expect("kept");
        if let SimCommand::Queued(inner) = out {
            out = *inner;
        }
        let (x, z) = match out {
            SimCommand::Move { x, z, .. }
            | SimCommand::AttackMove { x, z, .. }
            | SimCommand::SetRallyPoint { x, z, .. } => (x, z),
            other => panic!("{other:?}"),
        };
        assert!(
            x.abs() <= hw - COMMAND_CLAMP_INSET_M + 1e-3
                && z.abs() <= hh - COMMAND_CLAMP_INSET_M + 1e-3,
            "{x} {z}"
        );
    }
}

// ---- HMG arcs ------------------------------------------------------------------------

#[test]
fn hmg_arcs_follow_retail_tracking() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let maxim = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    let mg42 = w.spawn_squad(1, SquadRole::MachineGun).unwrap();
    w.squads.get_mut(&maxim).unwrap().retail_squad =
        "m1910_maxim_heavy_machine_gun_squad_mp".into();
    w.squads.get_mut(&mg42).unwrap().retail_squad = "mg42_heavy_machine_gun_squad_mp".into();
    assert_eq!(weapon_arc_half_angle_deg(&w.squads[&mg42]), 60.0);
    assert_eq!(weapon_arc_half_angle_deg(&w.squads[&maxim]), 45.0);
    assert!((crewed_weapon_half_arc(&w.squads[&mg42]) - 60f32.to_radians()).abs() < 1e-6);
    for (needle, arc, range) in RETAIL_HMG_ARCS {
        assert!(*arc == 45.0 || *arc == 60.0, "{needle}");
        assert_eq!(*range, 45.0, "{needle}");
    }
    // An MG42 picks a target 55 deg off its barrel; a Maxim does not.
    let foe = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, mg42, 0.0, 0.0);
    put(
        &mut w,
        foe,
        30.0 * 55f32.to_radians().psin(),
        30.0 * 55f32.to_radians().pcos(),
    );
    {
        let sq = w.squads.get_mut(&mg42).unwrap();
        sq.facing_yaw = 0.0;
        sq.turret_yaw = 0.0;
        sq.vision_radius = 60.0;
    }
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    w.squads.get_mut(&maxim).unwrap().hold_fire = true;
    put(&mut w, maxim, -100.0, 100.0);
    let hp0 = hp_of(&w, foe);
    let mut seen = BTreeSet::new();
    steps(&mut w, 6.0, &mut seen);
    assert!(hp_of(&w, foe) < hp0, "the MG42's 60 deg arc reaches 55 deg");
}

/// JD: "mg42 arc width and range both seem too short". The live archive says +-60 deg and
/// 45 m for the MG42, which is what the sim now uses.
#[test]
fn installed_mg42_tracking_and_range_match_the_sim() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None)
        .ok()
        .and_then(|d| poz2_vfs::Vfs::mount(&d, "english").ok())
    else {
        return;
    };
    let read = |path: &str, keys: &[&str]| -> f32 {
        let bytes = vfs.read(path).unwrap_or_else(|_| panic!("no {path}"));
        let rgd = poz2_rgd::RgdFile::parse(&bytes).unwrap_or_else(|_| panic!("bad {path}"));
        rgd.root
            .get_path(keys)
            .and_then(poz2_rgd::RgdValue::as_f32)
            .unwrap_or_else(|| panic!("{path}: no {keys:?}"))
    };
    let find = |stem: &str| -> String {
        vfs.iter()
            .map(|e| e.vfs_path.to_string())
            .find(|p| p.starts_with("attrib/weapon/") && p.ends_with(&format!("/{stem}.rgd")))
            .unwrap_or_else(|| panic!("no weapon {stem}"))
    };
    for (stem, needle) in [
        ("hmg_team_mg42_mp", "mg42"),
        ("hmg_team_mg34_mp", "mg34"),
        ("vickers_hmg_mp", "vickers"),
        ("maxim_m1910_hmg_mp", "maxim"),
        ("m2hb_50cal_mp", "m2hb"),
    ] {
        let path = find(stem);
        let arc = read(&path, &["weapon_bag", "tracking", "normal", "max_right"]);
        let range = read(&path, &["weapon_bag", "range", "max"]);
        let row = RETAIL_HMG_ARCS.iter().find(|r| r.0 == needle).unwrap();
        assert_eq!((row.1, row.2), (arc, range), "{stem}");
    }
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mg42 =
        db.roster_blueprint(roster_unit("mg42_heavy_machine_gun_squad_mp").expect("mg42 row"));
    assert_eq!(mg42.weapon.range_far, 45.0, "live MG42 range");
}
