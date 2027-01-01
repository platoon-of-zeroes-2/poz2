//! Milestone 66 lane A gates: JD's 2026-12-14 playtest (BUG-222..248), sim side. Each test
//! names the bug it pins down.
use crate::*;

/// The flat test map on a 2 m nav grid (128 x 128 cells over 256 m).
fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 6666,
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
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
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

// ---- BUG-243: repair speed ---------------------------------------------------------------

/// BUG-243: engineers repair at the retail per-soldier `heal_action/amount`, not a flat
/// 18 HP/s per squad.
#[test]
fn engineer_repair_runs_at_the_retail_per_soldier_rate() {
    for (faction, per_man, vet2) in [
        (Faction::Soviet, 1.6, 1.0),
        (Faction::Wehrmacht, 1.6, 1.0),
        (Faction::UsForces, 1.6, 0.5),
        (Faction::British, 1.6, 0.5),
        (Faction::Okw, 2.0, 0.75),
    ] {
        let mut w = world(faction, Faction::Soviet);
        let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let models = w.squads[&eng].models as f32;
        let rate = w.engineer_repair_rate(&w.squads[&eng]);
        assert!(
            (rate - per_man * models).abs() < 1e-3,
            "{faction:?}: {rate} HP/s for {models} men"
        );
        assert!(
            rate < 10.0,
            "{faction:?}: {rate} HP/s is faster than retail"
        );
        w.squads.get_mut(&eng).unwrap().vet_level = 2;
        let rate2 = w.engineer_repair_rate(&w.squads[&eng]);
        assert!(
            (rate2 - (per_man + vet2) * models).abs() < 1e-3,
            "{faction:?} vet 2: {rate2}"
        );
        w.squads
            .get_mut(&eng)
            .unwrap()
            .commander_upgrades
            .push(CommanderSquadUpgrade::HeavyEngineers);
        let rate3 = w.engineer_repair_rate(&w.squads[&eng]);
        assert!(
            (rate3 - 2.0 * rate2).abs() < 1e-3,
            "{faction:?} Heavy Engineers double it: {rate3}"
        );
    }
}

/// The rate is the squad's own ability's, whatever army it fights for.
#[test]
fn a_squad_repairs_by_its_own_ability() {
    use crate::abilities::squad_kit_tests::{duel, kit_squad};
    for (army, sbps, vet, fitted, per_man) in [
        // The Soviet ability in American hands: +1.0 at veterancy 2, not +0.5.
        (Faction::UsForces, "assault_engineer_squad_mp", 2, None, 2.6),
        (Faction::British, "tommy_squad_mp", 0, None, 2.0),
        (Faction::British, "tommy_squad_mp", 2, None, 3.0),
        (Faction::British, "sapper_squad_recovery_mp", 0, None, 1.85),
        (Faction::Wehrmacht, "pioneer_squad_mp", 0, Some("pioneer_breakthrough_package_mp"), 1.9),
        (Faction::Wehrmacht, "pioneer_squad_mp", 2, Some("pioneer_minesweeper_mp"), 2.9),
        (Faction::Soviet, "conscript_squad_mp", 3, None, 1.06),
    ] {
        let mut w = duel(army, Faction::Okw);
        let id = kit_squad(&mut w, 0, SquadRole::Pioneer, sbps, 0.0, 0.0);
        w.squads.get_mut(&id).unwrap().vet_level = vet;
        if let Some(up) = fitted {
            w.m23.squads.entry(id).or_default().installed_kit_upgrades.insert(up.to_string());
        }
        let rate = w.engineer_repair_rate(&w.squads[&id]) / w.squads[&id].models as f32;
        assert!((rate - per_man).abs() < 1e-3, "{sbps} at rank {vet} with {fitted:?}: {rate}");
    }
}

/// BUG-243: four Soviet Combat Engineers weld 6.4 HP/s into a tank, ten seconds' worth
/// within a tick of 64 HP.
#[test]
fn a_tank_gains_the_retail_rate_while_engineers_weld() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, tank, 10.0, 0.0);
    put(&mut w, eng, 6.0, 0.0);
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.current_model_hp = t.hp_per_model * 0.3;
        t.hold_fire = true;
    }
    let rate = w.engineer_repair_rate(&w.squads[&eng]);
    w.apply_commands(
        0,
        &[SimCommand::RepairVehicle {
            squad_id: eng,
            target_squad_id: tank,
        }],
    );
    // Let them walk up and start.
    let mut start = None;
    for _ in 0..(20 * SIM_TICK_HZ) {
        let before = w.squads[&tank].current_model_hp;
        w.step();
        if w.squads[&tank].current_model_hp > before + 0.01 {
            start = Some(w.squads[&tank].current_model_hp);
            break;
        }
    }
    let start = start.expect("the engineers start welding");
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
    }
    let gained = w.squads[&tank].current_model_hp - start;
    assert!(
        (gained - rate * 10.0).abs() <= rate * SIM_DT * 2.0 + 0.5,
        "gained {gained:.1} HP in 10 s at {rate} HP/s"
    );
}

// ---- BUG-235: mortars do not suppress ------------------------------------------------------

/// BUG-235: a mortar barrage landing on infantry wounds them but never pins them.
#[test]
fn mortar_shells_suppress_no_one() {
    assert!(combat::suppression::is_mortar_shell(
        true,
        SquadRole::Mortar,
        "PM-41 82mm Mortar"
    ));
    assert!(combat::suppression::is_mortar_shell(
        true,
        SquadRole::LineInfantry,
        "3-inch Mortar Pit"
    ));
    assert!(!combat::suppression::is_mortar_shell(
        true,
        SquadRole::RocketArtillery,
        "Panzerwerfer"
    ));
    assert!(!combat::suppression::is_mortar_shell(
        false,
        SquadRole::LineInfantry,
        "Grenadiers"
    ));

    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    let target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, mortar, -40.0, 0.0);
    put(&mut w, target, 10.0, 0.0);
    w.squads.get_mut(&target).unwrap().hold_fire = true;
    w.apply_commands(
        0,
        &[SimCommand::Barrage {
            squad_id: mortar,
            x: 10.0,
            z: 0.0,
        }],
    );
    let hp0 = w.squads[&target].total_hp();
    let mut peak: f32 = 0.0;
    for _ in 0..(25 * SIM_TICK_HZ) {
        w.step();
        if let Some(t) = w.squads.get_mut(&target) {
            peak = peak.max(t.suppression);
            // Stand in the impact zone.
            t.x = 10.0;
            t.z = 0.0;
            t.target_pos = None;
            t.waypoints.clear();
        }
    }
    let hurt = w.squads.get(&target).is_none_or(|t| t.total_hp() < hp0);
    assert!(hurt, "the barrage landed");
    assert_eq!(peak, 0.0, "mortar shells laid {peak} suppression");
}

// ---- BUG-236 / 237: the Company Post's tanks ---------------------------------------------

/// BUG-236: Anvil unlocks the Churchill at the Company Post (Hammer the Comet), at the
/// retail spawner price; neither trains before its specialization.
#[test]
fn anvil_unlocks_the_churchill_at_the_company_post() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let post = add_building(&mut w, 0, BuildingKind::MotorPool, 30.0, 30.0);
    let units: Vec<&str> = w
        .british_company_post_spec_units(0)
        .iter()
        .map(|u| u.sbps)
        .collect();
    assert_eq!(
        units,
        vec!["centaur_aa_mk2_squad_mp"],
        "only the Centaur before a specialization (BUG-146)"
    );
    w.apply_commands(
        0,
        &[SimCommand::ProduceRetail {
            sbps: "churchill_default_squad_mp".into(),
        }],
    );
    assert!(
        w.buildings
            .iter()
            .find(|b| b.id == post)
            .unwrap()
            .production_queue
            .is_empty(),
        "no Churchill before Anvil"
    );

    w.players[0]
        .building_techs
        .insert(BuildingTech::BritishAnvilSpec);
    let units: Vec<&str> = w
        .british_company_post_spec_units(0)
        .iter()
        .map(|u| u.sbps)
        .collect();
    assert_eq!(
        units,
        vec!["centaur_aa_mk2_squad_mp", "churchill_default_squad_mp"],
        "Anvil adds the Churchill only"
    );
    let (mp, fuel) = (w.players[0].resources.manpower, w.players[0].resources.fuel);
    w.apply_commands(
        0,
        &[SimCommand::ProduceRetail {
            sbps: "churchill_default_squad_mp".into(),
        }],
    );
    let b = w.buildings.iter().find(|b| b.id == post).unwrap();
    assert_eq!(
        b.production_queue.len(),
        1,
        "the Churchill trains at the Company Post"
    );
    assert_eq!(
        b.production_queue[0].retail_sbps.as_deref(),
        Some("churchill_default_squad_mp")
    );
    assert_eq!(b.production_queue[0].total_secs, 60.0);
    assert!(
        (mp - w.players[0].resources.manpower - 490.0).abs() < 1.0,
        "490 MP"
    );
    assert!(
        (fuel - w.players[0].resources.fuel - 165.0).abs() < 1.0,
        "165 fuel"
    );

    let mut w = world(Faction::British, Faction::Wehrmacht);
    add_building(&mut w, 0, BuildingKind::MotorPool, 30.0, 30.0);
    w.players[0]
        .building_techs
        .insert(BuildingTech::BritishHammerSpec);
    let units: Vec<&str> = w
        .british_company_post_spec_units(0)
        .iter()
        .map(|u| u.sbps)
        .collect();
    assert_eq!(
        units,
        vec!["centaur_aa_mk2_squad_mp", "comet_tank_squad_mp"],
        "Hammer adds the Comet only"
    );
}

/// BUG-227 / 237: the Platoon Post (sim Barracks) trains the stock support weapons, the
/// Company Post (Motor Pool) the tanks; nothing British needs a building the British
/// never raise, except commander units (Commandos, mortar team, M5, Land Mattress).
#[test]
fn british_cards_sit_on_the_posts_retail_spawners_list() {
    use SquadRole as R;
    let at = |r| SimWorld::required_building_for_role(Faction::British, r);
    assert_eq!(at(R::Pioneer), BuildingKind::Hq);
    assert_eq!(at(R::LineInfantry), BuildingKind::Hq);
    assert_eq!(at(R::MachineGun), BuildingKind::Hq);
    assert_eq!(at(R::Sniper), BuildingKind::Barracks);
    assert_eq!(at(R::AtGun), BuildingKind::Barracks);
    assert_eq!(at(R::LightTank), BuildingKind::MotorPool);
    assert_eq!(at(R::TankDestroyer), BuildingKind::MotorPool);
    for r in [
        R::EliteInfantry,
        R::Mortar,
        R::Halftrack,
        R::RocketArtillery,
    ] {
        assert_eq!(
            at(r),
            BuildingKind::TankDepot,
            "{r:?} is a commander unit, not a stock card"
        );
    }
}

// ---- BUG-245: territory ------------------------------------------------------------------

/// Four territory sectors in a row: each player's base on its own map edge and the owned
/// forward ground between that base and the middle line.
fn split_territory(w: &mut SimWorld) {
    let left = w.players[0].hq_x < w.players[1].hq_x;
    std::sync::Arc::make_mut(&mut w.map).territory = Some(poz2_map::TerritoryGrid {
        width: 4,
        height: 1,
        sectors: if left {
            vec![1, 3, 4, 2]
        } else {
            vec![2, 4, 3, 1]
        },
    });
    for (pid, sector) in [(0usize, 3u8), (1, 4)] {
        let team = w.players[pid].team;
        let mut point = w.points[0].clone();
        (point.id, point.kind, point.sector_id) =
            (100 + sector as u32, PointKind::Strategic, sector);
        point.owner_team = Some(team);
        w.points.push(point);
    }
}

/// BUG-245: Royal Engineers build no emplacement, Forward Assembly or slit trench in enemy
/// territory; in their own they do. BUG-281 (M69): emplaced guns also stay out of the base.
#[test]
fn british_emplacements_stay_in_friendly_territory() {
    use FieldDefenseKind as K;
    let mut w = world(Faction::British, Faction::Wehrmacht);
    split_territory(&mut w);
    let quarter = w.playable_width * 0.125 * w.players[0].hq_x.signum();
    let (own_x, enemy_x, base_x) = (quarter, -quarter, w.players[0].hq_x);
    assert!(!w.point_in_player_base(0, own_x, 0.0) && w.point_in_player_base(0, base_x, 0.0));
    for kind in [
        K::MortarPit,
        K::Bofors,
        K::SeventeenPounder,
        K::Bunker,
        K::SlitTrench,
    ] {
        assert!(
            !w.field_defense_territory_ok(0, kind, enemy_x, 0.0),
            "{kind:?} in enemy ground"
        );
        assert!(
            w.field_defense_territory_ok(0, kind, own_x, 0.0),
            "{kind:?} at home"
        );
    }
    for kind in [K::MortarPit, K::Bofors, K::SeventeenPounder, K::Pak43] {
        assert_eq!(
            w.field_defense_territory_block(0, kind, base_x, 0.0),
            Some(TerritoryBlock::InsideBase),
            "{kind:?}"
        );
    }
    assert!(
        w.field_defense_territory_ok(0, K::Bunker, base_x, 0.0),
        "a bunker may stand in the base"
    );
    // Sandbags and wire go anywhere.
    assert!(w.field_defense_territory_ok(0, K::Sandbags, enemy_x, 0.0));
    // BUG-281 (M69): the other armies' trenches and bunkers follow the same live flags.
    assert!(!w.field_defense_territory_ok(1, K::SlitTrench, own_x, 0.0));
    assert!(!w.field_defense_territory_ok(1, K::Bunker, own_x, 0.0));

    w.players[0].unlocked_platoon_post = true;
    w.players[0].unlocked_company_post = true;
    let sap = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    for (x, built) in [(enemy_x, 0), (base_x, 0), (own_x, 1)] {
        put(&mut w, sap, x, 24.0);
        let before = w.field_defenses.len();
        w.apply_commands(
            0,
            &[SimCommand::BuildFieldDefense {
                squad_id: sap,
                kind: K::MortarPit,
                x,
                z: 20.0,
                yaw: 0.0,
            }],
        );
        assert_eq!(
            w.field_defenses.len(),
            before + built,
            "mortar pits at x {x}"
        );
    }
}

// ---- BUG-228: Forward Assembly upgrades ----------------------------------------------------

/// A finished Forward Assembly of player 0 at `(x, z)`.
pub(crate) fn forward_assembly(w: &mut SimWorld, x: f32, z: f32) -> u32 {
    w.players[0].unlocked_platoon_post = true;
    let sap = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(w, sap, x, z + 4.0);
    let n = w.field_defenses.len();
    w.apply_commands(
        0,
        &[SimCommand::BuildRetailConstruction {
            squad_id: sap,
            ebp: "brit_forward_hq_mp".into(),
            x,
            z,
            yaw: 0.0,
        }],
    );
    assert_eq!(
        w.field_defenses.len(),
        n + 1,
        "the Forward Assembly is laid out"
    );
    let d = w.field_defenses.last_mut().unwrap();
    d.build_progress = 1.0;
    d.hp = d.max_hp;
    let id = d.id;
    w.squads.get_mut(&sap).unwrap().order = OrderKind::None;
    assert!(w.is_forward_assembly(id));
    id
}

/// BUG-228: the medical station takes its retail 60 munitions and 25 s; the medics come
/// only when it is done; the retreat point is then refused (they are exclusive).
#[test]
fn forward_assembly_medics_take_their_research_time() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let fa = forward_assembly(&mut w, 0.0, 0.0);
    w.step();
    assert!(
        !w.retail_attendant_sources().iter().any(|(id, _)| *id == fa),
        "no medics before the research"
    );
    let mun = w.players[0].resources.munitions;
    // Render's bunker card still works: Medic maps to the medical station.
    w.apply_commands(
        0,
        &[SimCommand::UpgradeBunker {
            defense_id: fa,
            upgrade: BunkerUpgrade::Medic,
        }],
    );
    assert!(
        (mun - w.players[0].resources.munitions - 60.0).abs() < 0.01,
        "60 munitions"
    );
    let st = w.forward_assembly_status(fa);
    assert_eq!(st.upgrade, Some(ForwardAssemblyUpgrade::MedicStation));
    assert!(!st.done, "not instant");
    let mp = w.players[0].resources.manpower;
    w.apply_commands(
        0,
        &[SimCommand::UpgradeForwardAssembly {
            defense_id: fa,
            upgrade: ForwardAssemblyUpgrade::RetreatPoint,
        }],
    );
    assert_eq!(
        w.players[0].resources.manpower, mp,
        "exclusive: refused and unpaid"
    );
    for _ in 0..(24 * SIM_TICK_HZ) {
        w.step();
    }
    let st = w.forward_assembly_status(fa);
    assert!(!st.done && st.progress > 0.9, "24 s in: {:.2}", st.progress);
    assert!(!w.retail_attendant_sources().iter().any(|(id, _)| *id == fa));
    for _ in 0..(2 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(w.forward_assembly_status(fa).done, "done after 25 s");
    assert!(
        w.retail_attendant_sources().iter().any(|(id, _)| *id == fa),
        "medics once researched"
    );
    assert_eq!(
        w.field_defenses
            .iter()
            .find(|d| d.id == fa)
            .unwrap()
            .bunker_upgrade,
        BunkerUpgrade::None,
        "no MG"
    );
}

/// BUG-228: the retreat point takes 200 MP and 30 s, then near infantry retreat to it.
#[test]
fn forward_assembly_retreat_point_takes_30_seconds() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    // Halfway to the enemy.
    let (fx, fz) = (hx * 0.2, hz * 0.2);
    let fa = forward_assembly(&mut w, fx, fz);
    let mp = w.players[0].resources.manpower;
    let order = [SimCommand::UpgradeForwardAssembly {
        defense_id: fa,
        upgrade: ForwardAssemblyUpgrade::RetreatPoint,
    }];
    // `fwd_hq_retreat_mp` asks for the Company Command Post: refused and not paid without it.
    w.players[0].unlocked_company_post = false;
    w.apply_commands(0, &order);
    assert_eq!(w.players[0].resources.manpower, mp);
    assert!(w.forward_assembly_status(fa).upgrade.is_none());
    w.players[0].unlocked_company_post = true;
    w.apply_commands(0, &order);
    assert!(
        (mp - w.players[0].resources.manpower - 200.0).abs() < 0.01,
        "200 MP"
    );
    let near = (fx - hx * 0.1, fz - hz * 0.1);
    assert_eq!(
        w.retreat_destination(0, near.0, near.1),
        (hx, hz),
        "still the HQ while researching"
    );
    for _ in 0..(30 * SIM_TICK_HZ + 2) {
        w.step();
    }
    assert!(w.forward_assembly_status(fa).done);
    assert_eq!(
        w.retreat_destination(0, near.0, near.1),
        (fx, fz),
        "the assembly is the nearer retreat point"
    );
}

// ---- BUG-239 / 248: emplacement abilities ---------------------------------------------------

pub(crate) fn emplacement(w: &mut SimWorld, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    let max_hp = kind.max_hp();
    let team = w.players[0].team;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team,
        faction: Faction::British,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: max_hp,
        max_hp,
        build_progress: 1.0,
        build_time_secs: 30.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    id
}

/// BUG-239: the mortar pit carries its three retail barrages; the targeted barrage drops
/// three rounds on the point (a new pit mans one mortar, M74), then recharges 20 s.
#[test]
fn mortar_pit_barrages_land_and_recharge() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
    let abilities = |w: &SimWorld| -> Vec<EmplacementAbility> {
        let views = w.emplacement_abilities(pit);
        views.iter().map(|v| v.ability).collect()
    };
    // Milestone 85 (BUG-511): the 10 lb shells come with Anvil or Hammer.
    use EmplacementAbility as E;
    assert_eq!(abilities(&w), [E::MortarBarrage, E::MortarSmokeBarrage]);
    let techs = |w: &mut SimWorld| w.players[0].building_techs.clone();
    let before = techs(&mut w);
    for spec in [
        BuildingTech::BritishAnvilSpec,
        BuildingTech::BritishHammerSpec,
    ] {
        w.players[0].building_techs.insert(spec);
        let all = [
            E::MortarBarrage,
            E::MortarHeavyBarrage,
            E::MortarSmokeBarrage,
        ];
        assert_eq!(abilities(&w), all, "{spec:?}");
        w.players[0].building_techs = before.clone();
    }
    w.m66.hold_fire.insert(pit); // keep the auto-fire out of the count
    let target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, target, 20.0, 0.0);
    w.squads.get_mut(&target).unwrap().hold_fire = true;
    // Out of range (120 m) is refused.
    w.apply_commands(
        0,
        &[SimCommand::EmplacementAbility {
            defense_id: pit,
            ability: EmplacementAbility::MortarBarrage,
            x: 70.0,
            z: 0.0,
        }],
    );
    assert!(w.m66.rounds.is_empty());
    let hp0 = w.squads[&target].total_hp();
    w.apply_commands(
        0,
        &[SimCommand::EmplacementAbility {
            defense_id: pit,
            ability: EmplacementAbility::MortarBarrage,
            x: 20.0,
            z: 0.0,
        }],
    );
    assert_eq!(w.m66.rounds.len(), 3, "one mortar x 3 shells");
    let cd = w.emplacement_abilities(pit)[0].cooldown_secs;
    assert!((cd - 20.0).abs() < 0.01, "20 s recharge: {cd}");
    for _ in 0..(24 * SIM_TICK_HZ) {
        w.step();
        if let Some(t) = w.squads.get_mut(&target) {
            (t.x, t.z) = (20.0, 0.0);
        }
    }
    assert!(w.m66.rounds.is_empty(), "every round landed");
    assert!(
        w.squads.get(&target).is_none_or(|t| t.total_hp() < hp0),
        "the barrage hurt"
    );
    // Smoke: five clouds along the box.
    let clouds = w.smoke_clouds.len();
    w.apply_commands(
        0,
        &[SimCommand::EmplacementAbility {
            defense_id: pit,
            ability: EmplacementAbility::MortarSmokeBarrage,
            x: 40.0,
            z: 0.0,
        }],
    );
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(w.smoke_clouds.len() >= clouds + 5, "five smoke rounds");
}

/// Player 0's commander brings Improved Fortification.
pub(crate) fn grant_improved_fortification(w: &mut SimWorld) {
    let unlock = crate::doctrine::DoctrineUnlock::ImprovedFortification;
    let row = unlock.rows().next().expect("a commander has it");
    w.players[0]
        .doctrine_unlocks
        .insert(row.rgd_path.to_string());
    assert!(w.has_doctrine_unlock(0, unlock));
}

fn phosphorus_at(pit: u32, x: f32) -> SimCommand {
    SimCommand::EmplacementAbility {
        defense_id: pit,
        ability: EmplacementAbility::MortarPhosphorusBarrage,
        x,
        z: 0.0,
    }
}

/// #54: the pit's white phosphorus is for the owner of the commander passive, costs munitions,
/// and a braced pit does not fire it.
#[test]
fn the_pits_phosphorus_waits_on_improved_fortification() {
    use EmplacementAbility as E;
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
    w.m66.hold_fire.insert(pit);
    let offered = |w: &SimWorld| w.emplacement_abilities(pit);
    assert!(offered(&w).iter().all(|v| v.ability != E::MortarPhosphorusBarrage));
    w.apply_commands(0, &[phosphorus_at(pit, 0.0)]);
    assert!(w.m66.rounds.is_empty(), "not without the passive");

    grant_improved_fortification(&mut w);
    let card = *offered(&w).last().unwrap();
    assert_eq!(card.ability, E::MortarPhosphorusBarrage, "last on the card");
    assert!(card.cost_mun > 0.0 && card.targeted);
    w.players[0].resources.munitions = card.cost_mun - 1.0;
    w.apply_commands(0, &[phosphorus_at(pit, 0.0)]);
    assert!(w.m66.rounds.is_empty(), "too poor");

    w.players[0].resources.munitions = card.cost_mun;
    let braced = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 30.0);
    w.apply_commands(
        0,
        &[
            SimCommand::BraceEmplacement { defense_id: braced },
            phosphorus_at(braced, 0.0),
        ],
    );
    assert!(w.defense_braced(braced) && w.m66.rounds.is_empty());
    w.apply_commands(0, &[phosphorus_at(pit, 0.0)]);
    assert!(!w.m66.rounds.is_empty());
    assert_eq!(w.players[0].resources.munitions, 0.0);
    assert_eq!(offered(&w).last().unwrap().cooldown_secs, card.recharge_secs);
}

/// #54: every shell leaves smoke and burning phosphorus where it lands, with no blast. The
/// infantry in it is worn down, but white phosphorus alone kills nobody.
#[test]
fn pit_phosphorus_burns_and_smokes_where_it_lands() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
    w.m66.hold_fire.insert(pit);
    grant_improved_fortification(&mut w);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let hold = |w: &mut SimWorld| {
        put(w, foe, 0.0, 0.0);
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
    };
    hold(&mut w);
    let (men, hp) = (w.squads[&foe].models, w.squads[&foe].total_hp());
    w.apply_commands(0, &[phosphorus_at(pit, 0.0)]);
    let mut due: Vec<(f32, f32)> = w.m66.rounds.iter().map(|r| (r.x, r.z)).collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(due.len(), 4, "one mortar's salvo");
    let mut clouds = BTreeMap::new();
    let mut burns = BTreeMap::new();
    while !w.m66.rounds.is_empty() {
        w.step();
        hold(&mut w);
        assert!(w.last_explosion_classes().is_empty(), "no blast");
        clouds.extend(w.smoke_clouds.iter().map(|c| (c.id, (c.x, c.z))));
        burns.extend(w.m50.wp_burns.iter().map(|b| (b.0, (b.1, b.2))));
    }
    for (what, at) in [("smoke", clouds), ("fire", burns)] {
        let mut at: Vec<(f32, f32)> = at.into_values().collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(at, due, "{what} where each shell lands");
    }
    for _ in 0..30 * SIM_TICK_HZ {
        w.step();
        hold(&mut w);
    }
    let sq = &w.squads[&foe];
    assert_eq!(sq.models, men, "nobody dies of it");
    assert!(sq.total_hp() < hp, "it burns");
    assert!(w.m50.wp_burns.is_empty(), "it has burned out");
}

/// #54: what draws and hears a pit's rounds is told of each once it has left the gun, never of
/// those still to be fired.
#[test]
fn rounds_in_flight_are_told_only_once_they_have_left_the_gun() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
    w.m66.hold_fire.insert(pit);
    grant_improved_fortification(&mut w);
    w.apply_commands(0, &[phosphorus_at(pit, 0.0)]);
    assert_eq!(w.emplacement_rounds_in_flight().count(), 0, "still in the gun");
    let mut seen: BTreeMap<(u32, u32), f32> = BTreeMap::new();
    while !w.m66.rounds.is_empty() {
        for r in w.emplacement_rounds_in_flight() {
            assert_eq!((r.defense_id, r.owner), (pit, 0));
            assert_eq!((r.kind, r.from), (crate::construction::emplacement_abilities::RoundKind::MortarPhosphorus, Some((-60.0, 0.0))));
            assert!(r.secs_left > 0.0 && r.secs_left <= r.flight_secs);
            let before = seen.insert((r.at.0.to_bits(), r.at.1.to_bits()), r.secs_left);
            match before {
                Some(b) => assert!((b - r.secs_left - SIM_DT).abs() < 1.0e-3, "it comes down"),
                None => assert!(r.flight_secs - r.secs_left <= SIM_DT + 1.0e-3, "it just left"),
            }
        }
        w.step();
    }
    assert_eq!(seen.len(), 4);
    assert!(seen.values().all(|left| *left <= SIM_DT + 1.0e-3), "told of to the end: {seen:?}");
}

/// The state hash tells one shell from another: a phosphorus round is no smoke round.
#[test]
fn the_state_hash_knows_what_is_in_the_air() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
    grant_improved_fortification(&mut w);
    w.apply_commands(0, &[phosphorus_at(pit, 0.0)]);
    let mut other = w.clone();
    other.m66.rounds[0].kind =
        crate::construction::emplacement_abilities::RoundKind::MortarSmoke;
    assert_ne!(w.state_hash(), other.state_hash());
}

/// BUG-248: the Bofors suppression barrage pins infantry; hold fire silences the gun.
#[test]
fn bofors_suppression_barrage_and_hold_fire() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let bofors = emplacement(&mut w, FieldDefenseKind::Bofors, -40.0, 0.0);
    assert_eq!(
        w.emplacement_abilities(bofors)[0].ability,
        EmplacementAbility::BoforsSuppressionBarrage
    );
    w.apply_commands(
        0,
        &[SimCommand::ToggleEmplacementHoldFire { defense_id: bofors }],
    );
    assert!(w.emplacement_hold_fire(bofors));
    let target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, target, -10.0, 0.0);
    w.squads.get_mut(&target).unwrap().hold_fire = true;
    for _ in 0..(3 * SIM_TICK_HZ) {
        w.step();
    }
    assert_eq!(
        w.squads[&target].suppression, 0.0,
        "a gun on hold fire stays silent"
    );
    let barrage = |x: f32| SimCommand::EmplacementAbility {
        defense_id: bofors,
        ability: EmplacementAbility::BoforsSuppressionBarrage,
        x,
        z: 0.0,
    };
    // Milestone 85 (BUG-516): not nearer than its retail 40 m.
    w.apply_commands(0, &[barrage(-10.0)]);
    assert!(w.m66.rounds.is_empty(), "30 m is too close");
    assert_eq!(w.emplacement_abilities(bofors)[0].cooldown_secs, 0.0);
    w.apply_commands(0, &[barrage(5.0)]);
    assert_eq!(w.m66.rounds.len(), 25, "25 rounds");
    let mut peak: f32 = 0.0;
    for _ in 0..(28 * SIM_TICK_HZ) {
        w.step();
        if let Some(t) = w.squads.get_mut(&target) {
            peak = peak.max(t.suppression);
            (t.x, t.z) = (5.0, 0.0);
        }
    }
    assert!(w.m66.rounds.is_empty(), "every round landed");
    let state = SuppressionState::from_level(peak);
    assert_ne!(state, SuppressionState::None, "it suppresses: {peak}");
    w.apply_commands(
        0,
        &[SimCommand::ToggleEmplacementHoldFire { defense_id: bofors }],
    );
    assert!(!w.emplacement_hold_fire(bofors));
}

/// BUG-248: the 17-pounder's piercing shot costs 60 munitions, runs 34 s and deals the
/// retail 320 per round; braced emplacements cannot use it.
#[test]
fn seventeen_pounder_piercing_shot() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let gun = emplacement(&mut w, FieldDefenseKind::SeventeenPounder, -40.0, 0.0);
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::EmplacementAbility {
            defense_id: gun,
            ability: EmplacementAbility::PiercingShot,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert!((mun - w.players[0].resources.munitions - 60.0).abs() < 0.01);
    assert!((w.piercing_shot_secs(gun) - 34.0).abs() < 0.01);
    assert_eq!(w.seventeen_pounder_damage(gun, 240.0), 320.0);
    let v = w.emplacement_abilities(gun)[0];
    assert!((v.cooldown_secs - 90.0).abs() < 0.01 && v.active_secs > 33.0);
    for _ in 0..(35 * SIM_TICK_HZ) {
        w.step();
    }
    assert_eq!(
        w.seventeen_pounder_damage(gun, 240.0),
        240.0,
        "the piercing rounds are spent"
    );
    // Braced: no ability.
    let gun2 = emplacement(&mut w, FieldDefenseKind::SeventeenPounder, -40.0, 20.0);
    w.apply_commands(0, &[SimCommand::BraceEmplacement { defense_id: gun2 }]);
    assert!(w.defense_braced(gun2));
    w.apply_commands(
        0,
        &[SimCommand::EmplacementAbility {
            defense_id: gun2,
            ability: EmplacementAbility::PiercingShot,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert_eq!(w.piercing_shot_secs(gun2), 0.0);
}

// ---- BUG-247: Firefly Tulip rockets ---------------------------------------------------------

/// BUG-247: the Firefly's Tulip rockets are locked until the 30-munition, 10 s upgrade is
/// fitted; then the strike fires a two-rocket volley and `has_tulip_rockets` is set.
#[test]
fn firefly_tulips_are_a_paid_upgrade() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let ff = w.spawn_squad(0, SquadRole::TankDestroyer).unwrap();
    put(&mut w, ff, 0.0, 0.0);
    w.squads.get_mut(&ff).unwrap().retail_squad = "sherman_firefly_squad_mp".into();
    let kit = w.squad_kit(&w.squads[&ff]).expect("Firefly kit").clone();
    let up = kit
        .upgrade(abilities::firefly_tulips::FIREFLY_TULIP_UPGRADE)
        .expect("the Tulip upgrade is on the card");
    assert_eq!((up.cost_mun, up.time_secs), (30.0, 10.0));
    let strike = kit
        .abilities
        .iter()
        .find(|a| a.stem == abilities::firefly_tulips::FIREFLY_TULIP_ABILITY)
        .unwrap();
    assert_eq!(strike.shells, 2, "two rockets a volley");
    assert_eq!((strike.cost_mun, strike.recharge_secs), (80.0, 80.0));

    let locked = |w: &SimWorld| {
        w.squad_retail_abilities(ff)
            .into_iter()
            .find(|v| v.spec.stem == abilities::firefly_tulips::FIREFLY_TULIP_ABILITY)
            .map(|v| v.locked_reason.is_some())
    };
    assert_eq!(locked(&w), Some(true), "no Tulips before the upgrade");
    assert!(!w.squads[&ff].has_tulip_rockets());
    let mun = w.players[0].resources.munitions;
    assert!(w.purchase_squad_kit_upgrade(0, ff, abilities::firefly_tulips::FIREFLY_TULIP_UPGRADE));
    assert!((mun - w.players[0].resources.munitions - 30.0).abs() < 0.01);
    for _ in 0..(9 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(!w.squads[&ff].has_tulip_rockets(), "10 s to fit");
    for _ in 0..(2 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(w.squads[&ff].has_tulip_rockets());
    assert_eq!(locked(&w), Some(false), "the strike is open once fitted");
}

// ---- BUG-242: Cromwell smoke shell ---------------------------------------------------------

/// BUG-242: the Cromwell's smoke ability fires a smoke shell from its gun to a ground point
/// in range; the cloud blooms there, not on the tank.
#[test]
fn cromwell_smoke_is_a_gun_shell_at_a_ground_point() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let cromwell = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    put(&mut w, cromwell, 0.0, 0.0);
    w.squads.get_mut(&cromwell).unwrap().retail_squad = "cromwell_mk4_75mm_squad_mp".into();
    let spec = w
        .squad_kit(&w.squads[&cromwell])
        .and_then(|k| {
            k.abilities
                .iter()
                .find(|a| a.stem == "cromwell_smoke_shell_shot_mp")
                .cloned()
        })
        .expect("the Cromwell's smoke shell");
    assert_eq!(spec.range_max, 45.0);
    let clouds = w.smoke_clouds.len();
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: cromwell,
            ability_stem: spec.stem.clone(),
            target_x: 30.0,
            target_z: 0.0,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
    let mut fired = false;
    for _ in 0..(4 * SIM_TICK_HZ) {
        w.step();
        fired |= w
            .last_shots
            .iter()
            .any(|s| s.is_cannon && (s.to.0 - 30.0).abs() < 0.5 && s.to.1.abs() < 0.5);
    }
    assert!(fired, "the main gun fired at the point");
    let new: Vec<_> = w.smoke_clouds[clouds..].to_vec();
    assert_eq!(new.len(), 1, "one cloud");
    assert!(
        (new[0].x - 30.0).abs() < 0.5 && new[0].z.abs() < 0.5,
        "at the impact, not the tank: ({}, {})",
        new[0].x,
        new[0].z
    );
}

// ---- BUG-244: throw wind-ups ----------------------------------------------------------------

fn faust_setup() -> (SimWorld, SquadId, SquadId) {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.players[0].unlocked_at_grenade = true;
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, gren, 0.0, 0.0);
    put(&mut w, tank, 10.0, 0.0);
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.hold_fire = true;
        t.armor_front = 50.0;
        t.armor_rear = 50.0;
    }
    w.squads.get_mut(&gren).unwrap().hold_fire = true;
    (w, gren, tank)
}

/// BUG-244: a Panzerfaust is aimed for its retail 1.655 s before it fires; render reads
/// the wind-up from `active_throw_windup`.
#[test]
fn panzerfaust_fires_after_its_windup() {
    let (mut w, gren, tank) = faust_setup();
    let hp0 = w.squads[&tank].total_hp();
    let mun0 = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::ThrowAtGrenade {
            squad_id: gren,
            x: 10.0,
            z: 0.0,
        }],
    );
    let wu = w.squads[&gren].active_throw_windup().expect("aiming");
    assert_eq!(wu.kind, abilities::at_snares::ThrowWindupKind::AtSnare);
    assert!(
        (wu.total_secs.unwrap() - abilities::at_snares::PANZERFAUST_WINDUP_SECS).abs() < 1e-3,
        "{wu:?}"
    );
    assert_eq!(w.squads[&tank].total_hp(), hp0, "nothing flies yet");
    for _ in 0..12 {
        w.step();
    }
    assert_eq!(w.squads[&tank].total_hp(), hp0, "1.5 s in: still aiming");
    assert!(w.players[0].resources.munitions >= mun0, "paid on release");
    for _ in 0..4 {
        w.step();
    }
    assert!(w.squads[&gren].active_throw_windup().is_none());
    assert!(
        (hp0 - w.squads[&tank].total_hp() - 100.0).abs() < 1.0,
        "the retail 100 damage"
    );
    assert!(w.players[0].resources.munitions < mun0 - 20.0, "paid");
}

/// BUG-244: a move order during the wind-up calls the Panzerfaust off, unpaid; so does a
/// retreat.
#[test]
fn a_move_order_cancels_the_windup() {
    let (mut w, gren, tank) = faust_setup();
    let hp0 = w.squads[&tank].total_hp();
    let mun0 = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::ThrowAtGrenade {
            squad_id: gren,
            x: 10.0,
            z: 0.0,
        }],
    );
    for _ in 0..4 {
        w.step();
    }
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: gren,
            x: -20.0,
            z: 0.0,
            facing: None,
        }],
    );
    assert!(
        w.squads[&gren].active_throw_windup().is_none(),
        "called off"
    );
    for _ in 0..24 {
        w.step();
    }
    assert_eq!(w.squads[&tank].total_hp(), hp0);
    assert!(w.players[0].resources.munitions >= mun0, "unpaid");

    // A hand grenade too.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, 0.0);
    w.squads.get_mut(&gren).unwrap().pending_throw = Some(PendingThrow {
        target_x: 10.0,
        target_z: 0.0,
        windup_remaining: 1.0,
        payload: GrenadePayload::Blast,
        fuse_secs: 1.5,
    });
    w.step();
    assert_eq!(
        w.squads[&gren].active_throw_windup().map(|t| t.kind),
        Some(abilities::at_snares::ThrowWindupKind::Grenade)
    );
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: gren }]);
    assert!(w.squads[&gren].pending_throw.is_none());
}

/// BUG-244: one Panzerfaust (100) never engine-crits a full-health medium tank (the
/// critical's retail `remove_at_health` 0.75), but does once the tank is below 75%.
#[test]
fn one_faust_does_not_engine_crit_a_full_health_tank() {
    let (mut w, gren, tank) = faust_setup();
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.hp_per_model = 640.0;
        t.current_model_hp = 640.0;
        t.model_hps = vec![640.0];
    }
    w.apply_commands(
        0,
        &[SimCommand::ThrowAtGrenade {
            squad_id: gren,
            x: 10.0,
            z: 0.0,
        }],
    );
    for _ in 0..16 {
        w.step();
    }
    assert!(w.squads[&tank].current_model_hp < 640.0, "hit");
    assert!(
        !w.squads[&tank].engine_damaged,
        "540/640 is above 75%: no engine critical"
    );

    let (mut w, gren, tank) = faust_setup();
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.hp_per_model = 640.0;
        t.current_model_hp = 440.0;
        t.model_hps = vec![440.0];
    }
    w.apply_commands(
        0,
        &[SimCommand::ThrowAtGrenade {
            squad_id: gren,
            x: 10.0,
            z: 0.0,
        }],
    );
    for _ in 0..16 {
        w.step();
    }
    assert!(w.squads[&tank].engine_damaged, "below 75%: the snare lands");
    assert_eq!(
        crate::stats::retail_at_snare("grenadier_panzerfaust_mp")
            .unwrap()
            .damage,
        100.0
    );
}

// ---- BUG-226: AI Pioneers close in ------------------------------------------------------------

/// One AI decision round for the players in `ais` (index = player id), as the soak drives it.
pub(crate) fn drive_ai(w: &mut SimWorld, ais: &mut [Option<crate::ai::TacticalAiController>]) {
    use crate::PlayerController;
    let mut all = Vec::new();
    for (pid, ai) in ais.iter_mut().enumerate() {
        if let Some(ai) = ai
            && ai.thinks_at(w.tick)
        {
            let obs = w.observe(pid as PlayerId);
            all.push((pid as PlayerId, ai.decide(&obs)));
        }
    }
    for (pid, cmds) in all {
        w.apply_commands(pid, &cmds);
    }
}

/// An enemy squad that stands still, holds its fire and cannot be killed.
fn dummy(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).unwrap();
    put(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.hold_fire = true;
    sq.model_hps.iter_mut().for_each(|h| *h = 1.0e6);
    id
}

/// BUG-226: AI Pioneers (MP40) that meet enemy riflemen at 32 m, with Grenadiers beside them,
/// walk in to their 6-10 m stand-off instead of trading shots at the MP40's far band. (Alone
/// they walk away: BUG-541, M85.)
#[test]
fn ai_pioneers_close_from_32_m_to_under_12_m() {
    for level in [10u8, 15, 18] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        // Only the two squads of the fight.
        w.squads.clear();
        let foe = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, 0.0);
        let pio = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        put(&mut w, pio, -32.0, 0.0);
        dummy(&mut w, 0, SquadRole::LineInfantry, -33.0, 8.0);
        {
            let wp = &mut w.squads.get_mut(&pio).unwrap().weapon;
            wp.rounds_per_burst = 17;
            (wp.range_near, wp.range_mid, wp.range_far) = (8.0, 15.0, 35.0);
            w.squads
                .get_mut(&pio)
                .unwrap()
                .model_hps
                .iter_mut()
                .for_each(|h| *h = 1.0e6);
        }
        assert!(
            crate::combat::close_quarters::close_range_standoff(&w.squads[&pio]).is_some(),
            "an SMG squad"
        );
        // Nothing to spend: the Pioneers fight instead of building.
        w.players[0].resources = Resources {
            manpower: 0.0,
            munitions: 0.0,
            fuel: 0.0,
        };
        let mut ais = [
            Some(
                crate::ai::TacticalAiController::new_with_level(0, level)
                    .with_strategy_seed(w.seed),
            ),
            None,
        ];
        let mut best = f32::MAX;
        let gap = |w: &SimWorld| {
            dist_sq(
                w.squads[&pio].x,
                w.squads[&pio].z,
                w.squads[&foe].x,
                w.squads[&foe].z,
            )
            .sqrt()
        };
        for _ in 0..(30 * SIM_TICK_HZ) {
            drive_ai(&mut w, &mut ais);
            w.step();
            best = best.min(gap(&w));
        }
        let d = gap(&w);
        assert!(
            best < 12.0,
            "level {level}: the Pioneers never closed: nearest {best:.1} m, ended at {d:.1} m (order {:?})",
            w.squads[&pio].order
        );
        assert!(d < 14.0, "level {level}: and stayed close: {d:.1} m");
    }
}

// ---- BUG-246: bare infantry keep off tanks -----------------------------------------------

/// BUG-246: AI Conscripts with no AT weapon and no snare to throw do not charge a Panzer IV
/// 25 m away: they step back out of its reach and stay out, at every level.
#[test]
fn ai_bare_infantry_withdraw_from_a_tank() {
    for level in [5u8, 10, 18] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        w.squads.clear();
        let tank = dummy(&mut w, 1, SquadRole::LightTank, 0.0, 0.0);
        let cons = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, cons, -25.0, 0.0);
        w.squads
            .get_mut(&cons)
            .unwrap()
            .model_hps
            .iter_mut()
            .for_each(|h| *h = 1.0e6);
        // No munitions: no snare to throw, nothing to build.
        w.players[0].resources = Resources {
            manpower: 0.0,
            munitions: 0.0,
            fuel: 0.0,
        };
        let obs = w.observe(0);
        assert!(
            !obs.m66.anti_tank.contains(&cons) && !obs.m60.snares.iter().any(|s| s.0 == cons),
            "bare infantry"
        );
        let mut ais = [
            Some(
                crate::ai::TacticalAiController::new_with_level(0, level)
                    .with_strategy_seed(w.seed),
            ),
            None,
        ];
        let gap = |w: &SimWorld| {
            dist_sq(
                w.squads[&cons].x,
                w.squads[&cons].z,
                w.squads[&tank].x,
                w.squads[&tank].z,
            )
            .sqrt()
        };
        let mut nearest = f32::MAX;
        for _ in 0..(25 * SIM_TICK_HZ) {
            drive_ai(&mut w, &mut ais);
            w.step();
            nearest = nearest.min(gap(&w));
            assert!(
                !matches!(w.squads[&cons].order, OrderKind::AttackSquad(t) if t == tank),
                "level {level}: ordered at the tank"
            );
        }
        let d = gap(&w);
        assert!(
            nearest > 23.0,
            "level {level}: the Conscripts closed on the tank to {nearest:.1} m"
        );
        assert!(
            d >= crate::ai_danger_avoidance::TANK_DANGER_M,
            "level {level}: still in the tank's reach at {d:.1} m"
        );
    }
}

/// BUG-246: a squad that can hurt armour (an AT rifle, launcher or gun) is not pulled back.
#[test]
fn anti_tank_squads_count_as_anti_tank() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    let cons = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let obs = w.observe(0);
    assert!(obs.m66.anti_tank.contains(&gun));
    assert!(!obs.m66.anti_tank.contains(&cons));
    w.squads.get_mut(&cons).unwrap().weapon.pen_near = 120.0; // a launcher picked up
    assert!(w.observe(0).m66.anti_tank.contains(&cons));
}

// ---- BUG-241: the AI walks out of seen artillery -----------------------------------------

/// BUG-241: a mortar pit's heavy barrage lands on AI Grenadiers capturing the victory
/// point; they see it come in and walk out of the strike, at every level.
#[test]
fn ai_squads_walk_out_of_a_seen_barrage() {
    for level in [5u8, 10, 18] {
        let mut w = world(Faction::British, Faction::Wehrmacht);
        w.squads.clear();
        w.players[0]
            .building_techs
            .insert(BuildingTech::BritishAnvilSpec);
        let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, -60.0, 0.0);
        w.m66.hold_fire.insert(pit);
        let gren = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, gren, 0.0, 20.0);
        w.squads
            .get_mut(&gren)
            .unwrap()
            .model_hps
            .iter_mut()
            .for_each(|h| *h = 1.0e6);
        w.players[1].resources = Resources {
            manpower: 0.0,
            munitions: 0.0,
            fuel: 0.0,
        };
        w.apply_commands(
            0,
            &[SimCommand::EmplacementAbility {
                defense_id: pit,
                ability: EmplacementAbility::MortarHeavyBarrage,
                x: 0.0,
                z: 20.0,
            }],
        );
        let team = w.players[1].team;
        assert!(w.seen_artillery_zones(team).is_empty(), "nothing has been fired yet");
        let mut zones = Vec::new();
        for _ in 0..4 * SIM_TICK_HZ {
            w.step();
            zones = w.seen_artillery_zones(team);
            if !zones.is_empty() {
                break;
            }
        }
        assert_eq!(zones.len(), 1, "the barrage is heard: {zones:?}");
        let zone = zones[0];
        assert!(zone.covers(0.0, 20.0, 0.0));
        let mut ais = [
            None,
            Some(
                crate::ai::TacticalAiController::new_with_level(1, level)
                    .with_strategy_seed(w.seed),
            ),
        ];
        // A master hears where it will land; the others walk once the first round has hit.
        let secs = if level >= 18 { 6 } else { 12 };
        let mut d = 0.0f32;
        for _ in 0..(secs * SIM_TICK_HZ) {
            drive_ai(&mut w, &mut ais);
            w.step();
            let sq = &w.squads[&gren];
            d = d.max(dist_sq(sq.x, sq.z, zone.x, zone.z).sqrt());
        }
        assert!(
            d > zone.radius,
            "level {level}: still under the barrage: {d:.1} m from its centre, radius {:.1}",
            zone.radius
        );
    }
}

/// BUG-241: off-map strikes and rocket salvos are seen too; an unseen one is not.
#[test]
fn seen_artillery_zones_cover_off_map_strikes() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let eye = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, eye, 0.0, 0.0);
    for (i, (x, z)) in [(2.0f32, 0.0f32), (-3.0, 4.0), (5.0, -6.0)]
        .into_iter()
        .enumerate()
    {
        w.grenades.push(ActiveGrenade {
            id: 900 + i as u32,
            owner_team: w.players[1].team,
            start_x: x - 20.0,
            start_z: z,
            target_x: x,
            target_z: z,
            fuse_total: 4.0,
            fuse_remaining: 4.0,
            payload: GrenadePayload::Shell {
                radius_dm: 60,
                damage: 100,
            },
            source_player: 1,
            source_name: "Off-map".into(),
            source_role: SquadRole::LineInfantry,
            source_mortar: true,
            source_squad: None,
        });
    }
    let zones = w.seen_artillery_zones(w.players[0].team);
    assert_eq!(zones.len(), 1, "one strike: {zones:?}");
    assert!(zones[0].covers(5.0, -6.0, 0.0) && zones[0].radius >= 8.0);
    assert!(
        w.seen_artillery_zones(w.players[1].team).is_empty(),
        "the caller does not flee its own strike"
    );
    // Out of everyone's sight: not seen.
    for g in &mut w.grenades {
        g.target_x += 200.0;
    }
    assert!(w.seen_artillery_zones(w.players[0].team).is_empty());
}

// ---- BUG-238: the British base ------------------------------------------------------------

/// BUG-238: the Platoon and Company Command Posts stand side by side beside the HQ, each
/// with its fixed 25-pounder, and a 25-pounder shell never digs green cover.
#[test]
fn british_posts_stand_beside_the_hq_with_their_guns() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
    }
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishCompanyPost,
        }],
    );
    for _ in 0..(120 * SIM_TICK_HZ) {
        w.step();
    }
    let at = |kind: BuildingKind| {
        let b = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == kind)
            .unwrap_or_else(|| panic!("{kind:?} stands"));
        (b.id, b.x, b.z, building_obstacle_radius(kind))
    };
    let hq = at(BuildingKind::Hq);
    let posts = [at(BuildingKind::Barracks), at(BuildingKind::MotorPool)];
    assert_eq!(
        w.buildings
            .iter()
            .filter(|b| b.owner == 0 && b.kind == BuildingKind::MotorPool)
            .count(),
        1,
        "one Company Post"
    );
    let mut all = vec![hq];
    for p in posts {
        // BUG-462 (M82): a wing of the HQ, not out in the yard.
        let d = dist_sq(hq.1, hq.2, p.1, p.2).sqrt();
        assert!(d <= 14.0, "a post stands beside the HQ: {d:.1} m");
        all.push(p);
    }
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            assert!(
                dist_sq(a.1, a.2, b.1, b.2).sqrt() >= a.3 + b.3,
                "no overlap"
            );
        }
    }
    let guns = w.british_base_guns(0);
    assert_eq!(guns.len(), 2, "one 25-pounder per post");
    for g in &guns {
        let post = posts
            .iter()
            .find(|p| p.0 == g.building_id)
            .expect("on a post");
        assert!(
            dist_sq(g.x, g.z, post.1, post.2).sqrt() <= 12.0,
            "fixed to its post"
        );
    }
    assert!(w.british_base_guns(1).is_empty());
    assert!(
        !w.buildings
            .iter()
            .any(|b| b.owner == 0 && b.kind == BuildingKind::TankDepot),
        "no stock Land Mattress"
    );

    // A 25-pounder shell digs a Light crater however big its blast; other shells this big
    // dig Heavy (green) cover.
    let r = crate::indirect::craters::HEAVY_CRATER_BLAST_RADIUS_M + 1.0;
    w.m22.blast_base_shell = Some(crate::indirect::base_artillery::BaseShellKind::Gun);
    w.spawn_crater(40.0, 40.0, r);
    w.m22.blast_base_shell = None;
    let base = w
        .craters
        .iter()
        .find(|c| dist_sq(c.x, c.z, 40.0, 40.0) < 1.0)
        .expect("a crater");
    assert!(!base.heavy_cover, "no green cover from base artillery");
    w.spawn_crater(-40.0, 40.0, r);
    assert!(
        w.craters
            .iter()
            .any(|c| dist_sq(c.x, c.z, -40.0, 40.0) < 1.0 && c.heavy_cover)
    );
}

/// BUG-233: the Land Mattress is no stock unit: its role needs the Tank Depot, which no
/// British post raises (checked with both posts up in the test above).
#[test]
fn land_mattress_is_a_commander_call_in() {
    assert_eq!(
        SimWorld::required_building_for_role(Faction::British, SquadRole::RocketArtillery),
        BuildingKind::TankDepot
    );
}

// ---- BUG-229: wire on the enemy face of a sandbag wall -----------------------------------

fn defense(
    w: &mut SimWorld,
    owner: PlayerId,
    kind: FieldDefenseKind,
    x: f32,
    z: f32,
    yaw: f32,
) -> u32 {
    let id = emplacement(w, kind, x, z);
    let team = w.players[owner as usize].team;
    let faction = w.players[owner as usize].faction;
    let d = w.field_defenses.iter_mut().find(|d| d.id == id).unwrap();
    (d.owner, d.team, d.faction, d.yaw) = (owner, team, faction, yaw);
    id
}

/// BUG-229: the AI strings its wire tight on the enemy face of a sandbag wall, and no
/// soldier is given a cover slot in that wire, so the wired face offers enemies no cover.
#[test]
fn wired_sandbag_face_gives_no_cover_slot() {
    // Tight: the wire's footprint starts right past the deepest wall's face.
    let (wx, wz) = crate::construction::wire_placement::ai_wire_spot(0.0, 0.0, 0.0, 1.0);
    assert!(wx.abs() < 1e-4);
    assert!(
        wz - crate::construction::wire_placement::WIRE_HALF_DEPTH_M >= 0.9 && wz - crate::construction::wire_placement::WIRE_HALF_DEPTH_M <= 1.2,
        "tight: {wz}"
    );

    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    defense(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, 0.0, 0.0);
    // A squad told onto the wall's +z face takes its cover there while the face is bare.
    let face = (0.0, 1.15);
    let toward_wall = std::f32::consts::PI;
    let bare = w.preview_cover_slots(face.0, face.1, toward_wall, 5);
    let on_face = |slots: &[(f32, f32, CoverLevel)]| {
        slots
            .iter()
            .filter(|s| s.2 == CoverLevel::Heavy && s.1 > 0.3 && s.0.abs() <= 3.0)
            .count()
    };
    assert!(on_face(&bare) > 0, "the bare face is cover: {bare:?}");

    defense(&mut w, 0, FieldDefenseKind::BarbedWire, wx, wz, 0.0);
    let wired = w.preview_cover_slots(face.0, face.1, toward_wall, 5);
    assert_eq!(on_face(&wired), 0, "no slot in the wire: {wired:?}");
    for s in wired.iter().filter(|s| s.2 != CoverLevel::Open) {
        assert!(
            !crate::construction::wire_placement::wire_denies_cover(wx, wz, 0.0, s.0, s.1),
            "cover slot {s:?} stands in the wire"
        );
    }
    // The home face keeps its cover.
    let home = w.preview_cover_slots(0.0, -1.15, 0.0, 5);
    assert!(
        home.iter().any(|s| s.2 == CoverLevel::Heavy && s.1 < 0.0),
        "{home:?}"
    );
}
