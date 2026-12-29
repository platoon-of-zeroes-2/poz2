//! Crushed wire, wrecks and houses under fire, drawn from the real sim end to end. Every test runs
//! the real sim; only the windows, the GPU and the network socket are left out.
use super::*;
use crate::launch_loadout_tests::{request, retail_id};
use crate::m21_render_clarity_tests::sim_with;
use crate::m41_lane_b_tests::{FakeLink, ready_bridge};
use bevy::ecs::system::RunSystemOnce;
use poz2_map::{PlacedEntity, ScenarioMap};
use poz2_sim::vehicles::vehicle_crush::{CrushEvent, CrushKind};
use poz2_sim::{MatchSetup, SIM_TICK_HZ};

const WIRE: u32 = 7100;
const FENCE_X: f32 = 10.0;

/// A flat 1v1 with a run of map barbed wire across `x = 10`, the piece at `z = 0` being
/// [`WIRE`], and nobody on it.
pub(crate) fn wired(a: Faction, b: Faction) -> SimWorld {
    let mut map: ScenarioMap = crate::fog::tests::flat_map();
    for i in 0..5u32 {
        map.placed_entities.push(PlacedEntity {
            id: if i == 2 { WIRE } else { 7000 + i },
            ebp_name: "barbed_wire_01".into(),
            basis_x: [0.0, 0.0, 1.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [-1.0, 0.0, 0.0],
            pos: [FENCE_X, 0.0, (i as f32 - 2.0) * 4.4],
        });
    }
    let setup = MatchSetup { seed: 701, players: vec![(0, a), (1, b)] };
    let mut w = SimWorld::from_map_with_setup(map, poz2_sim::ArmyStatsDb::defaults(), &setup);
    w.squads.clear();
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.munitions = 3000.0;
        p.resources.fuel = 3000.0;
        p.popcap_max = 500;
    }
    w
}

pub(crate) fn field(w: &mut SimWorld, pid: poz2_sim::PlayerId, sbps: &str, x: f32, z: f32, yaw: f32) -> SquadId {
    let bp = w.stats.retail_unit_blueprint(sbps).cloned().unwrap_or_else(|| {
        let unit = poz2_sim::protocol::RETAIL_ROSTER.iter().find(|u| u.sbps == sbps);
        w.stats.roster_blueprint(unit.unwrap_or_else(|| panic!("{sbps} is not fielded")))
    });
    let id = w.spawn_blueprint(pid, bp).expect("spawned");
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z, sq.facing_yaw) = (x, z, yaw);
    sq.target_pos = None;
    sq.waypoints.clear();
    id
}

pub(crate) fn ecs(world: SimWorld, pov: FogPov) -> World {
    let mut ecs = World::new();
    let mut sim = sim_with(world, pov);
    sim.paused = false;
    ecs.insert_resource(sim);
    ecs.insert_resource(Time::<()>::default());
    ecs.insert_resource(SharedAssets::default());
    ecs.insert_resource(UnitRenderLibrary::default());
    ecs.insert_resource(CombatVfxState::default());
    ecs
}

fn count<C: Component>(ecs: &mut World) -> usize {
    ecs.query::<&C>().iter(ecs).count()
}

/// Spawn the drawn body of map prop `id`.
fn prop_body(ecs: &mut World, id: u32, x: f32, z: f32) -> Entity {
    ecs.spawn((Transform::from_xyz(x, 0.0, z), props::MapPropVisual { entity_id: id })).id()
}

// ---- BUG-293: tickers through the fog -------------------------------------------------

#[test]
fn bug293_viewer_reads_enemy_building_xp_and_his_own_refusals_but_not_enemy_completions() {
    let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
    let (ex, ez) = (80.0, 0.0);
    assert!(!w.is_point_visible_to_team(0, ex, ez), "the enemy base is in the fog");
    // Player 0 orders a building on the enemy's base: the refusal is raised by the sim.
    w.tickers.clear();
    w.apply_commands(0, &[SimCommand::BuildStructure { kind: BuildingKind::Barracks, x: ex, z: ez }]);
    let refusal = w.tickers.first().cloned().expect("the sim answers the order");
    assert_eq!(refusal.issued_by, Some(0));
    let ticker = |text: &str, kind, everywhere| poz2_sim::BattleTicker {
        id: 90,
        x: ex,
        z: ez,
        text: text.into(),
        kind,
        remaining_secs: 8.0,
        always_visible_through_fow: everywhere,
        issued_by: None,
    };
    let xp = ticker("+210 XP", TickerKind::Xp, true);
    let done = ticker("KAMPFGRUPPE HQ COMPLETE!", TickerKind::Critical, false);
    let engine = ticker("ENGINE DAMAGED!", TickerKind::Critical, false);
    let reads = |t, pov, pid| battle_ticker::ticker_readable(&w, t, pov, pid);
    assert!(reads(&xp, FogPov::Team0Blue, 0), "enemy construction experience shows in the fog");
    assert!(!reads(&engine, FogPov::Team0Blue, 0), "what happens there does not");
    assert!(reads(&refusal, FogPov::Team0Blue, 0), "my own refusal: {}", refusal.text);
    // His own base: the enemy sees it. Nobody needs words over a finished building (#92).
    assert!(reads(&engine, FogPov::Team1Red, 1));
    assert!(reads(&engine, FogPov::ObserverAll, 0), "an observer reads both sides");
    assert!(!reads(&done, FogPov::Team1Red, 1) && !reads(&done, FogPov::ObserverAll, 0));
    // Watching the other side, the local player's own orders are no longer "his" answer.
    let mut far = refusal.clone();
    (far.x, far.z) = (-80.0, 0.0);
    assert!(!reads(&far, FogPov::Team1Red, 0));
}

// ---- BUG-290: the loadout as a lockstep order -----------------------------------------

#[test]
fn bug290_offline_and_session_matches_equip_the_lobby_loadout_the_same_way() {
    let officer = retail_id("infantry/officer_infantry.rgd");
    let req = request([Some(officer), None, None]);
    let order = session_loadout::retail_loadout_command(&req);

    // Offline: the order at tick 0.
    let mut offline = crate::m20_replay_tests::flat_world(13);
    offline.apply_commands(0, std::slice::from_ref(&order));
    assert_eq!(offline.players[0].retail_commanders, req.local_retail_commanders.map(Some));
    assert_eq!(offline.players[0].retail_bulletins, [Some(officer), None, None]);

    // Session: the seat sends it once when the match starts; a spectator sends nothing.
    let mut watcher = FakeLink::default();
    session_loadout::send_session_loadout(&mut watcher, &req);
    assert!(watcher.sent.is_empty());
    let mut link = FakeLink::default();
    link.seat = Some(1);
    session_loadout::send_session_loadout(&mut link, &req);
    let [poz2_net::NetMsg::Commands { commands }] = link.sent.as_slice() else { panic!("{:?}", link.sent) };
    assert_eq!(commands.as_slice(), std::slice::from_ref(&order));

    // Both peers apply the host's bundle and agree, the loadout included.
    let bundle = poz2_net::TickBundle { tick: 1, player_commands: vec![(1, commands.clone())], host_state_hash: None };
    let bridge = ready_bridge();
    let peer = || {
        let mut w = crate::m20_replay_tests::flat_world(13);
        assert!(bridge.apply_tick(&mut FakeLink::default(), &mut w, &bundle, &mut StepSinks::default()));
        w
    };
    let (a, b) = (peer(), peer());
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.players[0].retail_bulletins, [Some(officer), None, None]);
    assert_eq!(a.players[0].retail_commanders, req.local_retail_commanders.map(Some));
    assert_eq!(a.players[1].retail_bulletins, [None; 3]);
}

// ---- BUG-287: cutting the map's wire --------------------------------------------------

#[test]
fn bug287_a_click_on_map_wire_cuts_it_and_the_drawn_wire_goes() {
    use crate::input::{WireHover, cut_wire_click, wire_hover_target};
    let mut w = wired(Faction::UsForces, Faction::Wehrmacht);
    let cutters = field(&mut w, 0, "assault_engineer_squad_mp", 5.0, 0.0, 0.0);
    let echelon = field(&mut w, 0, "rear_echelon_squad_mp", 0.0, 8.0, 0.0);
    let rifles = field(&mut w, 0, "riflemen_squad_mp", 0.0, -8.0, 0.0);
    let pick = |ids: &[SquadId]| ids.iter().copied().collect::<HashSet<SquadId>>();
    let hover = |w: &SimWorld, ids: &[SquadId], x| wire_hover_target(w, 0, &pick(ids), x, 0.0);
    assert_eq!(hover(&w, &[cutters], FENCE_X), Some(WireHover::Cut));
    assert_eq!(hover(&w, &[echelon], FENCE_X), Some(WireHover::NeedsUpgrade), "no minesweeper, no cutters");
    assert_eq!(hover(&w, &[rifles], FENCE_X), None);
    assert_eq!(hover(&w, &[rifles, echelon, cutters], FENCE_X), Some(WireHover::Cut));
    assert_eq!(hover(&w, &[cutters], FENCE_X + 6.0), None, "open ground");
    assert_eq!(wire_hover_target(&w, 1, &pick(&[cutters]), FENCE_X, 0.0), None, "not the enemy's men");
    assert!(cut_wire_click(&w, 0, &pick(&[rifles, echelon]), FENCE_X, 0.0).is_none());
    let (_, _, order) = cut_wire_click(&w, 0, &pick(&[rifles, cutters]), FENCE_X, 0.0).expect("an order");
    assert_eq!(order, SimCommand::CutMapWire { squad_id: cutters, prop_id: WIRE });

    assert_eq!(crush_debris::wire_cut_badge(&w, cutters), None);
    w.apply_commands(0, &[order]);
    let mut ecs = ecs(w, FogPov::Team0Blue);
    let body = prop_body(&mut ecs, WIRE, FENCE_X, 0.0);
    let beside = prop_body(&mut ecs, 7001, FENCE_X, -4.4);
    let mut bursts = Schedule::default();
    bursts.add_systems(crush_debris::sync_crush_bursts);
    bursts.run(&mut ecs);
    let mut badges = Vec::new();
    for _ in 0..20 * SIM_TICK_HZ {
        ecs.resource_mut::<SimResource>().world.step();
        bursts.run(&mut ecs);
        ecs.run_system_once(sync_buildings_and_destruction).unwrap();
        let world = &ecs.resource::<SimResource>().world;
        badges.extend(crush_debris::wire_cut_badge(world, cutters));
        let cut = world.destroyed_props.contains(&WIRE);
        assert_eq!(ecs.get_entity(body).is_err(), cut, "the wire is drawn until the tick it falls");
        if cut {
            break;
        }
    }
    assert!(ecs.get_entity(body).is_err(), "cut");
    assert!(ecs.get_entity(beside).is_ok(), "only that piece");
    badges.dedup();
    let pct: Vec<u32> = badges.iter().map(|b| b.trim_start_matches("CUT ").trim_end_matches('%').parse().unwrap()).collect();
    assert!(pct.len() > 20 && pct.is_sorted() && *pct.last().unwrap() >= 90, "{badges:?}");
    let chips = count::<DebrisChunk>(&mut ecs);
    assert!((1..=8).contains(&chips), "cut strands drop, nothing flies: {chips}");
}

// ---- BUG-291: what a hull drives over -------------------------------------------------

#[test]
fn bug291_a_tank_bursts_the_wire_it_crushes_once_and_at_once() {
    let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
    let tank = field(&mut w, 0, "t_34_76_squad_mp", -5.0, 0.0, std::f32::consts::FRAC_PI_2);
    w.apply_commands(0, &[SimCommand::Move { squad_id: tank, x: 30.0, z: 0.0, facing: None }]);
    let mut ecs = ecs(w, FogPov::Team0Blue);
    let body = prop_body(&mut ecs, WIRE, FENCE_X, 0.0);
    let mut bursts = Schedule::default();
    bursts.add_systems(crush_debris::sync_crush_bursts);
    bursts.run(&mut ecs);
    let mut events = 0;
    let mut chips = 0;
    for _ in 0..20 * SIM_TICK_HZ {
        ecs.resource_mut::<SimResource>().world.step();
        // Two frames a tick: the second must not throw it again.
        bursts.run(&mut ecs);
        bursts.run(&mut ecs);
        ecs.run_system_once(sync_buildings_and_destruction).unwrap();
        let world = &ecs.resource::<SimResource>().world;
        let new: Vec<&CrushEvent> = world.m70.crush_events.iter().filter(|e| e.tick == world.tick).collect();
        let want: u32 = new.iter().filter_map(|e| crush_debris::crush_burst(world, e)).map(|b| b.count).sum();
        events += new.len();
        chips += want as usize;
        let gone = world.destroyed_props.contains(&WIRE);
        assert_eq!(ecs.get_entity(body).is_err(), gone, "the wire goes the tick the hull takes it");
        assert_eq!(count::<DebrisChunk>(&mut ecs), chips);
    }
    assert!(ecs.get_entity(body).is_err() && events >= 1 && chips >= 8, "{events} events, {chips} chips");
    assert_eq!(count::<CrushingProp>(&mut ecs), 0, "nothing tips over");
}

#[test]
fn bug291_crushed_wrecks_vanish_into_plate_and_unseen_crushes_stay_unseen() {
    let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
    let wreck = poz2_sim::TankWreck {
        id: 5,
        faction: Faction::Wehrmacht,
        role: SquadRole::LightTank,
        display_name: "Scout car".into(),
        x: 60.0,
        z: 0.0,
        yaw: 0.0,
        retail_squad: "scoutcar_sdkfz222_mp".into(),
    };
    w.wrecks.push(wreck.clone());
    let mut ecs = ecs(w, FogPov::Team0Blue);
    let mut frame = Schedule::default();
    frame.add_systems((sync_sim_wrecks_and_craters, crush_debris::sync_crush_bursts).chain());
    frame.run(&mut ecs);
    assert_eq!(count::<SimTankWreckVisual>(&mut ecs), 1);
    let crush = |ecs: &mut World| {
        let w = &mut ecs.resource_mut::<SimResource>().world;
        w.wrecks.clear();
        w.tick += 1;
        w.last_crushed_wrecks = vec![wreck.clone()];
        w.m70.next_crush_id += 1;
        let (id, tick) = (w.m70.next_crush_id, w.tick);
        w.m70.crush_events.push(CrushEvent {
            id,
            tick,
            kind: CrushKind::Wreck,
            x: 60.0,
            z: 0.0,
            yaw: 0.0,
            by: 999,
            source_id: 5,
            tier: poz2_map::CrushTier::Medium,
        });
    };
    crush(&mut ecs);
    frame.run(&mut ecs);
    assert_eq!(count::<SimTankWreckVisual>(&mut ecs), 0, "gone in the same frame");
    assert_eq!(count::<DebrisChunk>(&mut ecs), 0, "out in the fog nobody sees it burst");
    ecs.resource_mut::<SimResource>().fog_pov = FogPov::ObserverAll;
    crush(&mut ecs);
    frame.run(&mut ecs);
    assert_eq!(count::<DebrisChunk>(&mut ecs), 16, "one burst of plate, not two");
}

// ---- BUG-302: only flame smokes and burns a house -------------------------------------

const HOUSE: u32 = 9;

/// A house at the origin, shot at from 25 m by `sbps`.
fn house_under_fire(sbps: &str, dist: f32) -> (SimWorld, SquadId) {
    let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(poz2_sim::WorldBuilding {
        id: HOUSE,
        entity_id: 90_009,
        x: -30.0,
        z: 0.0,
        radius: 6.0,
        hp: 1000.0,
        max_hp: 1000.0,
        half_w: 5.0,
        half_d: 5.0,
        num_slots: 6,
        num_squad_slots: 1,
        ..Default::default()
    });
    let id = field(&mut w, 0, sbps, -30.0 - dist, 0.0, std::f32::consts::FRAC_PI_2);
    (w, id)
}

/// Draw `secs` of the house's smoke, fire, light and breach systems; returns the particles
/// left in the air and the lights lit.
fn draw_house(ecs: &mut World, secs: f32) -> (usize, usize) {
    for _ in 0..(secs * 20.0) as u32 {
        ecs.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(50));
        ecs.run_system_once(sync_building_fire_progression).unwrap();
        ecs.run_system_once(sync_burning_house_lights).unwrap();
    }
    let air = count::<VolumetricPuff>(ecs) + count::<CombatVfxParticle>(ecs);
    (air, count::<BurningHouseLight>(ecs))
}

#[test]
fn bug302_shells_down_to_thirty_percent_neither_smoke_nor_burn_a_house() {
    let (mut w, tank) = house_under_fire("t_34_76_squad_mp", 25.0);
    w.apply_commands(0, &[SimCommand::AttackGround { squad_id: tank, x: -30.0, z: 0.0 }]);
    for _ in 0..400 * SIM_TICK_HZ {
        w.step();
        let hp = w.world_buildings.iter().find(|b| b.id == HOUSE).map_or(0.0, |b| b.hp);
        if hp <= 300.0 {
            break;
        }
    }
    let state = w.building_damage_state(HOUSE).expect("standing");
    assert!(!state.destroyed && state.health_frac <= 0.30, "shelled to {}", state.hp);
    assert_eq!(state.fire_stage, poz2_sim::BuildingFireStage::None);
    let mut ecs = ecs(w, FogPov::ObserverAll);
    ecs.insert_resource(BuildingFireVfx::default());
    assert_eq!(draw_house(&mut ecs, 5.0), (0, 0), "{} HP of shell damage shows no smoke or fire", state.hp);
    // Nor do the holes: a puff of dust as the wall opens, then nothing more.
    ecs.insert_resource(RetailSetPieceAssets::default());
    ecs.resource_mut::<SimResource>().world.world_buildings[0].breached_faces = poz2_sim::garrison::house_breaches::BREACH_WEST;
    for _ in 0..40 {
        ecs.run_system_once(sync_house_breaches).unwrap();
    }
    assert_eq!(count::<HouseBreachVisual>(&mut ecs), 1);
    let dust: Vec<f32> = ecs.query::<&VolumetricPuff>().iter(&ecs).map(|p| p.spec.max_age).collect();
    assert_eq!(dust.len(), BREACH_DUST_PUFFS);
    assert!(dust.iter().all(|&l| l <= BREACH_DUST_SECS), "{dust:?}");
}

#[test]
fn bug302_a_flamethrower_smokes_then_ignites_the_house() {
    let (mut w, eng) = house_under_fire("combat_engineer_squad_mp", 10.0);
    w.apply_commands(0, &[SimCommand::UpgradeSquad { squad_id: eng, upgrade: poz2_sim::SquadUpgrade::Flamethrower }]);
    let mut ecs = ecs(w, FogPov::ObserverAll);
    ecs.insert_resource(BuildingFireVfx::default());
    let mut seen = Vec::new();
    let mut smoked = 0;
    for t in 0..240 * SIM_TICK_HZ {
        let world = &mut ecs.resource_mut::<SimResource>().world;
        if t % SIM_TICK_HZ == 0 {
            world.apply_commands(0, &[SimCommand::AttackGround { squad_id: eng, x: -33.0, z: 0.0 }]);
        }
        world.step();
        let state = world.building_damage_state(HOUSE).expect("a house");
        if seen.last() == Some(&state.fire_stage) {
            continue;
        }
        seen.push(state.fire_stage);
        let (air, lights) = draw_house(&mut ecs, 1.0);
        match state.fire_stage {
            poz2_sim::BuildingFireStage::None => assert_eq!((air, lights), (0, 0)),
            poz2_sim::BuildingFireStage::Smoking => {
                assert!(state.flame_damage >= state.smoking_damage && state.flame_damage < state.ignition_damage);
                assert!(air > 0 && lights == 0, "smoke without fire");
                smoked = air;
            }
            poz2_sim::BuildingFireStage::Burning => {
                assert!(air > smoked && lights == 1, "alight");
                break;
            }
        }
    }
    use poz2_sim::BuildingFireStage as S;
    assert_eq!(seen, [S::None, S::Smoking, S::Burning]);
}
