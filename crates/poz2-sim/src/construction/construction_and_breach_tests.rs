//! Milestone 26 playtest polish, pass 1 (simulation): one or more focused tests per
//! deliverable. Live-archive tests return early when no CoH2 install is mounted.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::combat::abandoned_weapons::abandoned_weapon_attack_range;
use crate::combat::aim_and_sight_buffs::{
    FOCUSED_SIGHT_SPEED_MULT, FOCUSED_SIGHT_STEM, TAKE_AIM_RANGE_ADD_M, TAKE_AIM_SIGHT_MULT,
    TRACKING_SIGHT_MULT, VICKERS_TAKE_AIM_RANGE_ADD_M,
};
use crate::combat::attack_ground::{
    barrage_scatter_at, squad_can_attack_ground, BARRAGE_DISTANCE_SCATTER_MAX_M,
    BARRAGE_DISTANCE_SCATTER_RATIO,
};
use crate::combat::friendly_fire::{FRIENDLY_FIRE_CANNON, FRIENDLY_FIRE_INDIRECT};
use crate::commanders::super_heavy_cap::{is_super_heavy_sbps, squad_is_super_heavy};
use crate::construction::construction_orders::{
    squad_can_build_building, squad_can_build_defense, AT_GUN_AP_AOE_RADIUS_M,
    MAX_BUILDERS_PER_SITE,
};
use crate::garrison::house_breaches::{
    BREACH_EAST, BREACH_FACE_FIRE_BONUS, BREACH_ROOF, BREACH_ROOF_FIRE_BONUS,
    DAMAGED_HOUSE_COVER_PENALTY,
};
use crate::indirect::craters::{
    shell_crater_size, DEMO_CRATER_DEPTH_M, DEMO_CRATER_RADIUS_M, MAX_CRATERS,
    SHELL_CRATER_MAX_DEPTH_M, SHELL_CRATER_MAX_RADIUS_M, SHELL_CRATER_MIN_DEPTH_M,
    SHELL_CRATER_MIN_RADIUS_M,
};
use crate::squads::squad_merge::is_m26_merge_target;
use crate::vehicles::kv8_weapons::{KV8_FLAME_WEAPON_NAME, KV8_GUN_WEAPON_NAME, KV8_TOGGLE_STEM};
use crate::vehicles::vehicle_facing::{
    infantry_fire_half_arc, tank_mg_can_bear, turn_toward, vehicle_casemate_half_arc_rad,
    vehicle_will_auto_reverse, STANDING_FIRE_HALF_ARC_RAD,
};
use crate::protocol::PlayerController;

// ---- helpers ------------------------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 2626,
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

/// A squad of `role` standing still at `(x, z)`, facing +z.
fn unit(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
    sq.order_queue.clear();
    id
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn hp(w: &SimWorld, id: SquadId) -> f32 {
    w.squads
        .get(&id)
        .map_or(0.0, |s| s.model_hps.iter().take(s.models as usize).sum())
}

/// A free building spot for `kind` near player `pid`'s HQ.
fn building_spot(w: &SimWorld, pid: PlayerId, kind: BuildingKind) -> (f32, f32) {
    let (hx, hz) = (w.players[pid as usize].hq_x, w.players[pid as usize].hq_z);
    for r in [25.0f32, 32.0, 40.0, 50.0] {
        for i in 0..16 {
            let a = i as f32 * std::f32::consts::TAU / 16.0;
            let (x, z) = (hx + a.psin() * r, hz + a.pcos() * r);
            if w.can_place_building(x, z, kind) {
                return (x, z);
            }
        }
    }
    panic!("no spot for {kind:?}");
}

fn defense(
    id: u32,
    owner: PlayerId,
    faction: Faction,
    kind: FieldDefenseKind,
    x: f32,
    z: f32,
    progress: f32,
) -> FieldDefense {
    FieldDefense {
        id,
        owner,
        team: owner as TeamId,
        faction,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: 100.0,
        max_hp: 100.0,
        build_progress: progress,
        build_time_secs: 10.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

fn house(id: u32, x: f32, z: f32, half_w: f32, half_d: f32) -> WorldBuilding {
    WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: half_w.max(half_d),
        hp: 1000.0,
        max_hp: 1000.0,
        destroyed: false,
        num_slots: 6,
        num_squad_slots: 1,
        percent_unload_on_death: 0.0,
        half_w,
        half_d,
        ..Default::default()
    }
}

// ---- 1. Cancel construction ---------------------------------------------------------

#[test]
fn cancel_building_refunds_the_exact_price_and_frees_the_ground() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (x, z) = building_spot(&w, 0, BuildingKind::Barracks);
    let before = w.players[0].resources.clone();
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x,
            z,
        }],
    );
    let id = w
        .buildings
        .iter()
        .find(|b| b.kind == BuildingKind::Barracks && b.owner == 0)
        .expect("placed")
        .id;
    assert!(
        w.players[0].resources.manpower < before.manpower,
        "the site was paid for"
    );
    assert!(w.nav.is_blocked_world(x, z));
    assert!(w.can_cancel_building(0, id));
    assert!(!w.can_cancel_building(1, id), "only the owner cancels");
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .unwrap()
        .id;
    assert!(!w.can_cancel_building(0, hq), "never the HQ");

    w.apply_commands(0, &[SimCommand::CancelBuilding { building_id: id }]);
    assert!(!w.buildings.iter().any(|b| b.id == id));
    let after = &w.players[0].resources;
    assert_eq!(after.manpower, before.manpower, "exact manpower refund");
    assert_eq!(after.fuel, before.fuel, "exact fuel refund");
    assert!(!w.nav.is_blocked_world(x, z), "footprint freed");
    assert!(w.can_place_building(x, z, BuildingKind::Barracks));
}

#[test]
fn finished_buildings_cannot_be_cancelled() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (x, z) = building_spot(&w, 0, BuildingKind::Barracks);
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x,
            z,
        }],
    );
    let b = w
        .buildings
        .iter_mut()
        .find(|b| b.kind == BuildingKind::Barracks && b.owner == 0)
        .unwrap();
    b.build_progress = 1.0;
    b.hp = b.max_hp;
    let id = b.id;
    assert!(!w.can_cancel_building(0, id));
    w.apply_commands(0, &[SimCommand::CancelBuilding { building_id: id }]);
    assert!(w.buildings.iter().any(|b| b.id == id));
}

#[test]
fn unfinished_defense_refunds_fully_and_finished_sandbags_scuttle_free() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = unit(&mut w, 0, SquadRole::Pioneer, -20.0, -60.0);
    // The first priced item on Soviet Combat Engineers' menu (mines in this build).
    let kind = [
        FieldDefenseKind::LandMine,
        FieldDefenseKind::TankTrap,
        FieldDefenseKind::Bunker,
    ]
    .into_iter()
    .find(|k| {
        FieldDefenseKind::can_build(Faction::Soviet, SquadRole::Pioneer, None, *k)
            && k.cost() != (0.0, 0.0, 0.0)
            && k.required_building_tech().is_none()
    })
    .expect("a priced engineer defense");
    let res0 = w.players[0].resources.clone();
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: eng,
            kind,
            x: -20.0,
            z: -52.0,
            yaw: 0.0,
        }],
    );
    let mut site = None;
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        site = w
            .field_defenses
            .iter()
            .find(|d| d.kind == kind && d.owner == 0 && !d.destroyed)
            .cloned();
        if site.is_some() {
            break;
        }
    }
    let d = site.expect("site placed");
    assert!(d.build_progress < 0.999);
    let paid = w.players[0].resources.clone();
    assert!(
        paid.manpower < res0.manpower || paid.munitions < res0.munitions || paid.fuel < res0.fuel,
        "the site was paid for"
    );
    w.apply_commands(0, &[SimCommand::CancelFieldDefense { defense_id: d.id }]);
    assert!(
        w.field_defenses
            .iter()
            .find(|f| f.id == d.id)
            .is_none_or(|f| f.destroyed)
    );
    let now = &w.players[0].resources;
    // Income ticks on while the engineers walk: compare against the price, not the start.
    let (cmp, cmu, cfu) = w.field_defense_terms(0, kind).0;
    assert!(
        (now.manpower - (paid.manpower + cmp)).abs() < 1e-3,
        "manpower back in full"
    );
    assert!(
        (now.munitions - (paid.munitions + cmu)).abs() < 1e-3,
        "munitions back in full"
    );
    assert!(
        (now.fuel - (paid.fuel + cfu)).abs() < 1e-3,
        "fuel back in full"
    );
    assert_eq!(w.squads[&eng].order, OrderKind::None, "the builders stop");

    // A finished sandbag wall: scuttled, nothing refunded, its cover goes.
    w.field_defenses.push(defense(
        8801,
        0,
        Faction::Soviet,
        FieldDefenseKind::Sandbags,
        10.0,
        -50.0,
        1.0,
    ));
    let res = w.players[0].resources.clone();
    w.apply_commands(0, &[SimCommand::CancelFieldDefense { defense_id: 8801 }]);
    assert!(
        w.field_defenses
            .iter()
            .find(|f| f.id == 8801)
            .is_none_or(|f| f.destroyed),
        "scuttled"
    );
    let now = &w.players[0].resources;
    assert_eq!(
        (now.manpower, now.munitions, now.fuel),
        (res.manpower, res.munitions, res.fuel),
        "scuttling is free"
    );

    // A finished bunker is not scuttled.
    w.field_defenses.push(defense(
        8802,
        0,
        Faction::Soviet,
        FieldDefenseKind::Bunker,
        30.0,
        -50.0,
        1.0,
    ));
    w.apply_commands(0, &[SimCommand::CancelFieldDefense { defense_id: 8802 }]);
    assert!(
        !w.field_defenses
            .iter()
            .find(|f| f.id == 8802)
            .unwrap()
            .destroyed
    );
}

#[test]
fn defense_cover_comes_back_when_the_defense_goes() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let idx = w.map().cover.cells.len() / 2;
    let old = w.map().cover.cells[idx];
    w.map_mut().cover.cells[idx] = 3;
    w.field_defenses.push(defense(
        8803,
        0,
        Faction::Soviet,
        FieldDefenseKind::Sandbags,
        0.0,
        0.0,
        1.0,
    ));
    w.note_defense_cover(8803, vec![(idx, old)]);
    w.apply_commands(0, &[SimCommand::CancelFieldDefense { defense_id: 8803 }]);
    assert_eq!(w.map().cover.cells[idx], old, "cover cell restored");
}

// ---- 2. Assist construction and repair -----------------------------------------------

#[test]
fn builders_are_gated_by_squad_and_capped_at_eight() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = unit(&mut w, 0, SquadRole::Pioneer, 0.0, 0.0);
    let cons = unit(&mut w, 0, SquadRole::LineInfantry, 3.0, 0.0);
    let tank = unit(&mut w, 0, SquadRole::LightTank, 6.0, 0.0);
    let (e, c, t) = (&w.squads[&eng], &w.squads[&cons], &w.squads[&tank]);
    assert!(squad_can_build_building(e));
    assert!(!squad_can_build_building(c));
    assert!(!squad_can_build_building(t));
    assert!(squad_can_build_defense(e, FieldDefenseKind::Bunker));
    assert!(squad_can_build_defense(c, FieldDefenseKind::Sandbags));
    assert!(!squad_can_build_defense(t, FieldDefenseKind::Sandbags));

    let mut counts = BTreeMap::new();
    let allowed = (0..10)
        .filter(|_| SimWorld::builder_allowed(&mut counts, 1))
        .count();
    assert_eq!(allowed, MAX_BUILDERS_PER_SITE);
    assert_eq!(MAX_BUILDERS_PER_SITE, 8);
}

#[test]
fn construct_defense_assists_and_engineers_repair_damaged_defenses() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    // Conscripts help on an unfinished sandbag wall.
    w.field_defenses.push(defense(
        8810,
        0,
        Faction::Soviet,
        FieldDefenseKind::Sandbags,
        0.0,
        -40.0,
        0.2,
    ));
    let cons = unit(&mut w, 0, SquadRole::LineInfantry, 0.0, -30.0);
    w.apply_commands(
        0,
        &[SimCommand::ConstructDefense {
            squad_id: cons,
            defense_id: 8810,
        }],
    );
    assert_eq!(w.squads[&cons].order, OrderKind::ConstructDefense(8810));
    let p0 = w
        .field_defenses
        .iter()
        .find(|d| d.id == 8810)
        .unwrap()
        .build_progress;
    steps(&mut w, 8.0);
    let p1 = w
        .field_defenses
        .iter()
        .find(|d| d.id == 8810)
        .unwrap()
        .build_progress;
    assert!(p1 > p0, "the conscripts built: {p0} -> {p1}");

    // An enemy squad may not help.
    let foe = unit(&mut w, 1, SquadRole::Pioneer, 5.0, -30.0);
    w.apply_commands(
        1,
        &[SimCommand::ConstructDefense {
            squad_id: foe,
            defense_id: 8810,
        }],
    );
    assert_ne!(w.squads[&foe].order, OrderKind::ConstructDefense(8810));

    // A damaged finished bunker: engineers repair it, conscripts may not.
    let mut bunker = defense(
        8811,
        0,
        Faction::Soviet,
        FieldDefenseKind::Bunker,
        30.0,
        -40.0,
        1.0,
    );
    bunker.hp = 40.0;
    bunker.max_hp = 400.0;
    w.field_defenses.push(bunker);
    let cons2 = unit(&mut w, 0, SquadRole::LineInfantry, 30.0, -32.0);
    w.apply_commands(
        0,
        &[SimCommand::ConstructDefense {
            squad_id: cons2,
            defense_id: 8811,
        }],
    );
    assert_ne!(
        w.squads[&cons2].order,
        OrderKind::ConstructDefense(8811),
        "repairs are engineers' work"
    );
    let eng = unit(&mut w, 0, SquadRole::Pioneer, 30.0, -33.0);
    w.apply_commands(
        0,
        &[SimCommand::ConstructDefense {
            squad_id: eng,
            defense_id: 8811,
        }],
    );
    assert_eq!(w.squads[&eng].order, OrderKind::ConstructDefense(8811));
    steps(&mut w, 10.0);
    let hp1 = w.field_defenses.iter().find(|d| d.id == 8811).unwrap().hp;
    assert!(hp1 > 60.0, "repaired: {hp1}");
}

// ---- 4. Conscript merge --------------------------------------------------------------

#[test]
fn conscript_merge_picks_the_clicked_or_closest_eligible_squad() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let cons = unit(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    w.squads.get_mut(&cons).unwrap().retail_squad = "conscript_squad_mp".into();
    // Below-strength squads: a team weapon nearby, a vehicle and a sniper closer still.
    let mg = unit(&mut w, 0, SquadRole::MachineGun, 6.0, 10.0);
    let tank = unit(&mut w, 0, SquadRole::LightTank, 0.5, 10.0);
    let sniper = unit(&mut w, 0, SquadRole::Sniper, 1.0, 10.0);
    for id in [mg, sniper] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.max_models = sq.max_models.max(2);
        sq.models = sq.max_models - 1;
    }
    assert!(is_m26_merge_target(&w.squads[&mg]));
    assert!(!is_m26_merge_target(&w.squads[&tank]), "no vehicles");
    assert!(!is_m26_merge_target(&w.squads[&sniper]), "no snipers");
    let mut officer = w.squads[&mg].clone();
    officer.role = SquadRole::LineInfantry;
    officer.retail_squad = "commissar_squad_mp".into();
    assert!(!is_m26_merge_target(&officer), "no officers");
    officer.retail_squad = "partisan_squad_mp".into();
    assert!(!is_m26_merge_target(&officer), "no partisans");

    // Clicking the ground near them: the closest eligible squad (the MG), not the tank.
    let ok = w.activate_squad_ability(0, cons, "merge_ability_mp", (1.0, 10.0), None, None);
    assert!(ok, "merge ordered");
    assert_eq!(w.squads[&cons].order, OrderKind::Merge(mg));

    // Nothing eligible within 8 m of the click: refused.
    let cons2 = unit(&mut w, 0, SquadRole::LineInfantry, -40.0, 0.0);
    w.squads.get_mut(&cons2).unwrap().retail_squad = "conscript_squad_mp".into();
    assert!(!w.activate_squad_ability(0, cons2, "merge_ability_mp", (-40.0, 60.0), None, None));
}

// ---- 5. AT guns ----------------------------------------------------------------------

#[test]
fn at_guns_have_retail_ranges_and_no_bogus_splash_live() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    for (faction, range) in [
        (Faction::Soviet, 60.0),
        (Faction::Wehrmacht, 60.0),
        (Faction::UsForces, 60.0),
        (Faction::British, 60.0),
        (Faction::Okw, 55.0),
    ] {
        let bp = db.get_for_faction(faction, SquadRole::AtGun);
        assert!(
            (bp.weapon.range_far - range).abs() < 0.5,
            "{faction:?} {} {}",
            bp.weapon.name,
            bp.weapon.range_far
        );
        assert!(
            bp.weapon.aoe_radius <= AT_GUN_AP_AOE_RADIUS_M + 1e-3,
            "{faction:?} aoe {}",
            bp.weapon.aoe_radius
        );
    }
}

#[test]
fn offline_at_guns_carry_no_wide_ap_splash() {
    let db = ArmyStatsDb::defaults();
    for faction in [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::British,
        Faction::Okw,
    ] {
        let bp = db.get_for_faction(faction, SquadRole::AtGun);
        assert!(
            bp.weapon.aoe_radius <= AT_GUN_AP_AOE_RADIUS_M + 1e-3,
            "{faction:?} {}",
            bp.weapon.aoe_radius
        );
    }
}

#[test]
fn tracking_and_take_aim_buff_sight_and_range() {
    let tracking =
        crate::combat::aim_and_sight_buffs::retail_aim_buff("su76_su85_zis3_53k_isu152_infantry_tracking_mp").unwrap();
    assert!((tracking.vision_mult - TRACKING_SIGHT_MULT).abs() < 1e-6);
    let take_aim = crate::combat::aim_and_sight_buffs::retail_aim_buff("sniper_take_aim_mp").unwrap();
    assert!((take_aim.vision_mult - TAKE_AIM_SIGHT_MULT).abs() < 1e-6);
    assert!((take_aim.range_add - TAKE_AIM_RANGE_ADD_M).abs() < 1e-6);
    let vickers = crate::combat::aim_and_sight_buffs::retail_aim_buff("vickers_take_aim_mp").unwrap();
    assert!((vickers.range_add - VICKERS_TAKE_AIM_RANGE_ADD_M).abs() < 1e-6);
    assert!(crate::combat::aim_and_sight_buffs::retail_aim_buff("conscript_oorah_mp").is_none());
}

#[test]
fn free_fire_at_gun_prefers_vehicles_over_closer_infantry() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let gun = unit(&mut w, 0, SquadRole::AtGun, 0.0, 0.0);
    {
        let sq = w.squads.get_mut(&gun).unwrap();
        sq.vision_radius = 70.0;
        sq.setup_progress = 1.0;
    }
    let inf = unit(&mut w, 1, SquadRole::LineInfantry, 0.0, 20.0);
    let tank = unit(&mut w, 1, SquadRole::LightTank, 6.0, 40.0);
    for id in [inf, tank] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.hold_fire = true;
        sq.vision_radius = 5.0;
    }
    let (tx, tz) = (6.0, 40.0);
    let mut first = None;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        // The gun's cannon, not its crew's small arms (since Milestone 57 the barrel lays
        // at 14 deg/s, so a carbine may speak first).
        if let Some(s) = w.last_shots.iter().find(|s| s.team == 0 && s.is_cannon) {
            first = Some(s.to);
            break;
        }
    }
    let to = first.expect("the gun fired");
    assert!(
        dist_sq(to.0, to.1, tx, tz) < 25.0,
        "shot the tank, not the closer infantry: {to:?}"
    );
}

// ---- 6. Fire on the move, per-model bursts -------------------------------------------

#[test]
fn infantry_fires_in_a_wide_arc_on_the_move() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = unit(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    assert!((infantry_fire_half_arc(&w.squads[&id]) - STANDING_FIRE_HALF_ARC_RAD).abs() < 1e-6);
    w.squads.get_mut(&id).unwrap().target_pos = Some((0.0, 30.0));
    let arc = infantry_fire_half_arc(&w.squads[&id]);
    assert!(
        (arc.to_degrees() - 90.0).abs() < 0.01,
        "the rifle's retail ±90° on the move: {}",
        arc.to_degrees()
    );
}

#[test]
fn one_soldiers_burst_kills_only_one_enemy() {
    let grouped =
        crate::construction::construction_orders::group_hits_per_shooter(&[(0, 10.0), (1, 10.0), (2, 10.0), (3, 10.0)], 4);
    assert_eq!(
        grouped,
        vec![40.0],
        "four rounds of one soldier: one packet"
    );
    let two = crate::construction::construction_orders::group_hits_per_shooter(&[(0, 10.0), (5, 10.0)], 4);
    assert_eq!(two.len(), 2, "two soldiers, two packets");

    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let shooter = unit(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    {
        let sq = w.squads.get_mut(&shooter).unwrap();
        sq.models = 1;
        sq.max_models = 1;
        sq.model_hps.truncate(1);
        sq.vision_radius = 40.0;
        sq.weapon.damage = 10.0;
        sq.weapon.acc_near = 1.0;
        sq.weapon.acc_mid = 1.0;
        sq.weapon.acc_far = 1.0;
        sq.weapon.rounds_per_burst = 4;
    }
    let target = unit(&mut w, 1, SquadRole::LineInfantry, 0.0, 12.0);
    {
        let sq = w.squads.get_mut(&target).unwrap();
        sq.models = 2;
        sq.max_models = 2;
        sq.model_hps = vec![10.0, 10.0];
        sq.hold_fire = true;
    }
    let mut hit = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        if hp(&w, target) < 20.0 - 1e-3 {
            hit = true;
            break;
        }
    }
    assert!(hit, "the burst landed");
    assert_eq!(
        w.squads[&target].models, 1,
        "one soldier's burst kills only one enemy"
    );
}

// ---- 7. Flame: Molotov and flame artillery -------------------------------------------

#[test]
fn molotov_burns_at_the_retail_rate() {
    assert!(
        (MOLOTOV_FIRE_DPS - 7.5).abs() < 1e-6,
        "2 dmg × 1.25 Hz × 3 dots"
    );
    assert!((MOLOTOV_FIRE_RADIUS - 4.0).abs() < 1e-6);
    assert_eq!(MOLOTOV_FIRE_TICKS, 20 * SIM_TICK_HZ);
    assert!((MOLOTOV_COVER_BONUS - 1.0).abs() < 1e-6);
    assert!((GARRISON_MOLOTOV_MULT - 1.25).abs() < 1e-6);
}

#[test]
fn flame_artillery_barrages_leave_fire() {
    use crate::squad_kits::AbilityArchetype as A;
    for stem in [
        "walking_stuka_rocket_barrage_napalm_mp",
        "le_ig_18_incendiary_barrage_wg_mp",
        "mortar_team_incendiary_barrage_mp",
    ] {
        let key = crate::squad_kits::classify_ability(stem, "targeted", true, false);
        assert_eq!(A::from_audit(key, stem), A::BarrageIncendiary, "{stem}");
    }
}

// ---- 8. KV-8 -------------------------------------------------------------------------

#[test]
fn kv8_starts_on_the_flamethrower_and_toggles_to_the_45mm() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let kv8 = unit(&mut w, 0, SquadRole::LightTank, 0.0, 0.0);
    {
        let sq = w.squads.get_mut(&kv8).unwrap();
        sq.retail_squad = "kv-8_mp".into();
        sq.display_name = "KV-8".into();
    }
    w.step();
    let sq = &w.squads[&kv8];
    assert_eq!(sq.weapon.name, KV8_FLAME_WEAPON_NAME);
    assert!(!sq.weapon.is_cannon && (sq.weapon.range_far - 30.0).abs() < 1e-3);
    assert!(squad_fires_flame(sq));
    assert!(!w.kv8_gun_active(kv8));

    assert!(w.activate_squad_ability(0, kv8, KV8_TOGGLE_STEM, (0.0, 0.0), None, None));
    let sq = &w.squads[&kv8];
    assert_eq!(sq.weapon.name, KV8_GUN_WEAPON_NAME);
    assert!(sq.weapon.is_cannon && (sq.weapon.range_far - 40.0).abs() < 1e-3);
    assert!((sq.weapon.damage - 80.0).abs() < 1e-3 && (sq.weapon.pen_near - 140.0).abs() < 1e-3);
    assert!(!squad_fires_flame(sq), "the 45 mm fires shells");
    assert!(w.kv8_gun_active(kv8));
    steps(&mut w, 1.0);
    assert_eq!(
        w.squads[&kv8].weapon.name, KV8_GUN_WEAPON_NAME,
        "stays on the gun"
    );

    w.toggle_kv8_weapon(kv8);
    assert_eq!(
        w.squads[&kv8].weapon.name, KV8_FLAME_WEAPON_NAME,
        "and back"
    );
    assert!(!w.kv8_gun_active(kv8));
}

// ---- 9. Vehicle turning ----------------------------------------------------------------

#[test]
fn vehicles_turn_at_their_rate_and_auto_reverse_short_moves_behind() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = unit(&mut w, 0, SquadRole::LightTank, 0.0, 0.0);
    let sq = w.squads[&tank].clone();
    assert!(
        vehicle_will_auto_reverse(&sq, 0.0, -15.0),
        "short move behind: reverse"
    );
    assert!(
        !vehicle_will_auto_reverse(&sq, 0.0, -30.0),
        "long move: turn"
    );
    assert!(!vehicle_will_auto_reverse(&sq, 0.0, 15.0), "ahead: drive");
    assert!(!vehicle_will_auto_reverse(&sq, 15.0, 0.0), "abeam: turn");
    let inf = unit(&mut w, 0, SquadRole::LineInfantry, 5.0, 0.0);
    assert!(!vehicle_will_auto_reverse(&w.squads[&inf], 5.0, -10.0));

    // No snaps: one tick turns at most rate × dt.
    let mut s = sq.clone();
    let rate = s.rotation_rate_rad.max(0.05);
    crate::vehicles::vehicle_facing::face_or_turn(&mut s, std::f32::consts::PI * 0.9);
    assert!(
        s.facing_yaw.abs() <= rate * SIM_DT + 1e-4,
        "{} vs {}",
        s.facing_yaw,
        rate * SIM_DT
    );
    let t = turn_toward(0.0, 1.0, 1.0);
    assert!((t - SIM_DT).abs() < 1e-5);
}

#[test]
fn tank_machine_guns_fire_inside_their_arcs() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = unit(&mut w, 0, SquadRole::LightTank, 0.0, 0.0);
    let mut sq = w.squads[&tank].clone();
    sq.facing_yaw = 1.0;
    sq.turret_yaw = 0.0;
    assert!(tank_mg_can_bear(&sq, 0.08), "coax ±6° of the turret");
    assert!(!tank_mg_can_bear(&sq, 0.3), "outside coax and hull arcs");
    assert!(tank_mg_can_bear(&sq, 1.25), "hull ±18° of the hull");
    assert!(!tank_mg_can_bear(&sq, 1.5));
}

// ---- 10. Crushing, vanishing buildings, map clamp, emergency engineers ------------------

#[test]
fn medium_tanks_crush_sandbags_and_wire_but_infantry_does_not() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.field_defenses.push(defense(
        8820,
        1,
        Faction::Wehrmacht,
        FieldDefenseKind::Sandbags,
        0.0,
        10.0,
        1.0,
    ));
    w.field_defenses.push(defense(
        8821,
        1,
        Faction::Wehrmacht,
        FieldDefenseKind::BarbedWire,
        20.0,
        10.0,
        1.0,
    ));
    let inf = unit(&mut w, 0, SquadRole::LineInfantry, 20.0, 10.0);
    w.squads.get_mut(&inf).unwrap().cur_speed = 1.0;
    let tank = unit(&mut w, 0, SquadRole::LightTank, 0.0, 10.0);
    w.squads.get_mut(&tank).unwrap().cur_speed = 2.0;
    w.step_m26_after_movement();
    assert!(
        w.field_defenses
            .iter()
            .find(|d| d.id == 8820)
            .unwrap()
            .destroyed,
        "tank crushed the sandbags"
    );
    assert!(
        !w.field_defenses
            .iter()
            .find(|d| d.id == 8821)
            .unwrap()
            .destroyed,
        "infantry does not crush wire"
    );
}

#[test]
fn destroyed_base_buildings_vanish_and_okw_hqs_leave_a_truck_wreck() {
    let mut w = world(Faction::Okw, Faction::Soviet);
    let (x, z) = building_spot(&w, 0, BuildingKind::Barracks);
    let id = 7676;
    w.buildings.push(PlacedBuilding {
        id,
        owner: 0,
        team: 0,
        kind: BuildingKind::Barracks,
        x,
        z,
        yaw: 0.4,
        hp: 100.0,
        max_hp: 100.0,
        fire_cooldown: 0.0,
        build_progress: 1.0,
        build_time_secs: 0.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    w.nav
        .set_obstacle_disc(x, z, building_obstacle_radius(BuildingKind::Barracks), true);
    let wrecks = w.wrecks.len();
    w.apply_building_damage(&[(id, 1.0e6)]);
    assert!(!w.buildings.iter().any(|b| b.id == id), "gone");
    assert!(!w.nav.is_blocked_world(x, z), "nothing left blocking");
    assert_eq!(w.wrecks.len(), wrecks + 1);
    assert_eq!(
        w.wrecks.last().unwrap().retail_squad,
        "sws_halftrack_squad_mp"
    );
}

#[test]
fn commands_clamp_inside_the_playable_map() {
    let w = world(Faction::Soviet, Faction::Wehrmacht);
    let (x, z) = w.clamp_to_playable(1.0e4, -1.0e4);
    assert!(x < w.playable_width * 0.5 && z > -w.playable_height * 0.5);
    assert_eq!(w.clamp_to_playable(3.0, -4.0), (3.0, -4.0));
}

#[test]
fn emergency_engineers_come_when_the_hq_is_a_ruin_and_no_engineer_lives() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    assert!(!w.can_call_emergency_engineers(0), "HQ standing");
    let hq = w
        .buildings
        .iter()
        .position(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .unwrap();
    w.buildings[hq].hp = 0.0;
    let engineers: Vec<SquadId> = w
        .squads
        .values()
        .filter(|s| s.owner == 0 && squad_can_build_building(s))
        .map(|s| s.id)
        .collect();
    for id in &engineers {
        w.squads.remove(id);
    }
    assert!(w.can_call_emergency_engineers(0));
    let obs = w.observe(0);
    assert!(obs.can_call_emergency_engineers);
    let mut ai = crate::ai::TacticalAiController::new("m26", 0.5);
    let cmds = ai.decide(&obs);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, SimCommand::CallInEmergencyEngineers)),
        "the AI calls them"
    );

    let mp0 = w.players[0].resources.manpower;
    let cost = w.emergency_engineers_cost(0);
    assert!(cost > 0.0);
    w.apply_commands(0, &[SimCommand::CallInEmergencyEngineers]);
    assert!(
        (w.players[0].resources.manpower - (mp0 - cost)).abs() < 1e-3,
        "normal engineer price"
    );
    assert!(
        w.squads
            .values()
            .any(|s| s.owner == 0 && squad_can_build_building(s)),
        "engineers on the way"
    );
    assert!(!w.can_call_emergency_engineers(0), "only while none live");
}

// ---- 11. Craters, abandoned weapons --------------------------------------------------

#[test]
fn craters_are_permanent_sized_merged_and_capped() {
    let (r, d) = shell_crater_size(0.5);
    assert!(
        (r - SHELL_CRATER_MIN_RADIUS_M).abs() < 1e-6 && (d - SHELL_CRATER_MIN_DEPTH_M).abs() < 1e-6
    );
    let (r, d) = shell_crater_size(20.0);
    assert!(
        (r - SHELL_CRATER_MAX_RADIUS_M).abs() < 1e-6 && (d - SHELL_CRATER_MAX_DEPTH_M).abs() < 1e-6
    );

    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.craters.clear();
    w.add_crater(0.0, 0.0, 2.5, 0.4, false);
    w.add_crater(0.5, 0.0, 2.0, 0.3, false);
    assert_eq!(w.craters.len(), 1, "a smaller blast within 0.8 m merges");
    w.add_demolition_crater(0.2, 0.0);
    assert_eq!(
        w.craters.len(),
        1,
        "the demolition crater swallows the shell crater"
    );
    let c = &w.craters[0];
    assert!(
        c.heavy_cover
            && (c.radius - DEMO_CRATER_RADIUS_M).abs() < 1e-6
            && (c.depth - DEMO_CRATER_DEPTH_M).abs() < 1e-6
    );
    steps(&mut w, 120.0);
    assert_eq!(w.craters.len(), 1, "craters never heal");

    for i in 0..(MAX_CRATERS + 50) {
        w.add_crater(
            (i % 100) as f32 * 2.0 - 100.0,
            (i / 100) as f32 * 2.0 + 10.0,
            1.8,
            0.25,
            false,
        );
    }
    assert_eq!(w.craters.len(), MAX_CRATERS, "capped at 800");
}

#[test]
fn squads_can_be_ordered_to_destroy_an_abandoned_team_weapon() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.dropped_weapons.push(DroppedWeapon {
        id: 5151,
        role: SquadRole::MachineGun,
        faction: Faction::Wehrmacht,
        x: 0.0,
        z: 20.0,
        hp: 120.0,
        max_hp: 120.0,
        yaw: 0.0,
        display_name: "MG42".into(),
        weapon: None,
        retail_squad: String::new(),
    });
    let tank = unit(&mut w, 0, SquadRole::LightTank, 0.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::AttackAbandonedWeapon {
            squad_id: tank,
            weapon_id: 5151,
        }],
    );
    assert_eq!(
        w.squads[&tank].order,
        OrderKind::AttackAbandonedWeapon(5151)
    );
    assert!(abandoned_weapon_attack_range(&w.squads[&tank]) >= 12.0);
    steps(&mut w, 40.0);
    assert!(
        !w.dropped_weapons.iter().any(|d| d.id == 5151),
        "the gun was destroyed"
    );
}

/// An empty gun of the Wehrmacht at `(x, z)`.
fn empty_gun(w: &mut SimWorld, id: u32, x: f32, z: f32) {
    w.dropped_weapons.push(DroppedWeapon {
        id,
        role: SquadRole::MachineGun,
        faction: Faction::Wehrmacht,
        x,
        z,
        hp: 350.0,
        max_hp: 350.0,
        yaw: 0.0,
        display_name: "MG42".into(),
        weapon: None,
        retail_squad: String::new(),
    });
}

fn drop_hp(w: &SimWorld, id: u32) -> f32 {
    w.dropped_weapons
        .iter()
        .find(|d| d.id == id)
        .map_or(0.0, |d| d.hp)
}

/// An anti-tank gun down and ready, looking along +z.
fn at_gun_down(w: &mut SimWorld, pid: PlayerId, x: f32, z: f32) -> SquadId {
    let id = unit(w, pid, SquadRole::AtGun, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.setup_progress = 1.0;
    sq.packup_timer_secs = 0.0;
    id
}

/// Issue #141: on an attack-move the gun used to fire at the empty gun until it broke, with a
/// tank in front of it.
#[test]
fn an_at_gun_on_attack_move_shoots_the_tank_not_the_empty_gun() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let gun = at_gun_down(&mut w, 0, 0.0, 0.0);
    empty_gun(&mut w, 5151, 3.0, 15.0);
    let tank = unit(&mut w, 1, SquadRole::LightTank, 0.0, 30.0);
    w.squads.get_mut(&tank).unwrap().hold_fire = true;
    let before = hp(&w, tank);
    w.apply_commands(
        0,
        &[SimCommand::AttackMove {
            squad_id: gun,
            x: 0.0,
            z: 60.0,
        }],
    );
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        assert_eq!(drop_hp(&w, 5151), 350.0, "the empty gun is left alone");
        if hp(&w, tank) < before {
            return;
        }
    }
    panic!("the tank was never hit");
}

#[test]
fn attack_move_passes_an_empty_gun() {
    for role in [SquadRole::AtGun, SquadRole::LightTank] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let id = unit(&mut w, 0, role, 0.0, 0.0);
        empty_gun(&mut w, 5151, 6.0, 15.0);
        w.apply_commands(
            0,
            &[SimCommand::AttackMove {
                squad_id: id,
                x: 0.0,
                z: 30.0,
            }],
        );
        for _ in 0..(90 * SIM_TICK_HZ) {
            w.step();
            assert!(
                !w.last_shots.iter().any(|s| s.shooter_id == Some(id)),
                "{role:?} shoots at nothing"
            );
        }
        assert_eq!(drop_hp(&w, 5151), 350.0, "{role:?}");
        let z = w.squads[&id].z;
        assert!((z - 30.0).abs() < 4.0, "{role:?} got to {z}");
    }
}

/// Told to break an empty gun beside it, an anti-tank gun turns its trails first and a
/// casemate its hull: they used to fire at once, sideways.
#[test]
fn an_ordered_gun_turns_before_it_shoots_an_empty_gun() {
    for casemate in [false, true] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let id = if casemate {
            stug(&mut w, 0.0, 0.0)
        } else {
            at_gun_down(&mut w, 0, 0.0, 0.0)
        };
        empty_gun(&mut w, 5151, 20.0, 0.0);
        w.apply_commands(
            0,
            &[SimCommand::AttackDrop {
                squad_id: id,
                drop_id: 5151,
            }],
        );
        w.step();
        assert_eq!(drop_hp(&w, 5151), 350.0, "no shot on the first tick");
        let mut shots = 0;
        for _ in 0..(90 * SIM_TICK_HZ) {
            w.step();
            let sq = &w.squads[&id];
            let off = |yaw: f32| wrap_angle(std::f32::consts::FRAC_PI_2 - yaw).abs();
            for _ in w.last_shots.iter().filter(|s| s.shooter_id == Some(id)) {
                shots += 1;
                assert!(off(sq.turret_yaw) < 0.13, "barrel {} off", off(sq.turret_yaw));
                let arc = vehicle_casemate_half_arc_rad(sq)
                    .unwrap_or_else(|| crate::crewed_weapon_half_arc(sq));
                assert!(off(sq.facing_yaw) <= arc + 0.13, "carriage {} off", off(sq.facing_yaw));
            }
        }
        assert!(shots > 0);
        assert_eq!(drop_hp(&w, 5151), 0.0, "casemate {casemate}: it broke");
    }
}

/// A StuG III of player 0 at `(x, z)`, looking along +z.
fn stug(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    let id = unit(w, 0, SquadRole::LightTank, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = "stug_iii_squad_mp".into();
    assert!(vehicle_casemate_half_arc_rad(sq).is_some(), "a casemate");
    id
}

/// A new target calls off the sandbags: the hull used to swing between the two and the gun
/// fired at neither.
#[test]
fn an_order_onto_an_empty_gun_ends_the_attack_on_a_defence() {
    for abandoned in [false, true] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let id = stug(&mut w, 0.0, 0.0);
        w.field_defenses.push(defense(
            77,
            1,
            Faction::Soviet,
            FieldDefenseKind::TankTrap,
            20.0,
            0.0,
            1.0,
        ));
        w.field_defenses.last_mut().unwrap().hp = 1.0e6;
        empty_gun(&mut w, 5151, 0.0, 20.0);
        assert!(w.order_attack_field_defense(0, id, 77));
        steps(&mut w, 5.0);
        let order = if abandoned {
            SimCommand::AttackAbandonedWeapon {
                squad_id: id,
                weapon_id: 5151,
            }
        } else {
            SimCommand::AttackDrop {
                squad_id: id,
                drop_id: 5151,
            }
        };
        w.apply_commands(0, &[order]);
        steps(&mut w, 60.0);
        assert_eq!(drop_hp(&w, 5151), 0.0, "abandoned {abandoned}: it stands");
    }
}

/// So does a casemate told to break sandbags beside it.
#[test]
fn a_casemate_turns_before_an_ordered_shot_at_a_defence() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let id = stug(&mut w, 0.0, 0.0);
    w.field_defenses.push(defense(
        77,
        1,
        Faction::Soviet,
        FieldDefenseKind::Sandbags,
        20.0,
        0.0,
        1.0,
    ));
    let arc = vehicle_casemate_half_arc_rad(&w.squads[&id]).unwrap();
    assert!(w.order_attack_field_defense(0, id, 77));
    let mut turned_first = false;
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        let off = wrap_angle(std::f32::consts::FRAC_PI_2 - w.squads[&id].facing_yaw).abs();
        if w.last_shots.iter().any(|s| s.shooter_id == Some(id)) {
            assert!(turned_first && off <= arc + 0.13, "fired {off} off its bow");
            return;
        }
        turned_first |= off > arc;
    }
    panic!("it never fired");
}

/// Retail lets no unit pick an empty team weapon as a target of its own.
#[test]
fn live_every_team_weapon_is_shot_by_order_only() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut seen = 0;
    for e in l.vfs.iter() {
        let path = e.vfs_path.as_str();
        if !path.starts_with("attrib/ebps/races/")
            || !path.contains("/team_weapons/")
            || !path.ends_with("_mp.rgd")
        {
            continue;
        }
        let root = l.rgd(path).root;
        let Some(how) = root
            .get_path(&["type_ext", "weapon_targeting"])
            .and_then(poz2_rgd::RgdValue::as_str)
        else {
            continue;
        };
        assert_eq!(how, "manual_only", "{path}");
        seen += 1;
    }
    assert!(seen >= 20, "only {seen} team weapons read");
}

// ---- 12. Breached houses --------------------------------------------------------------

#[test]
fn breached_walls_open_firing_ports_and_damaged_houses_shelter_less() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(6100, 0.0, 30.0, 6.0, 4.0));
    let src = DamageSource::labeled(1, "Mortar", SquadRole::Mortar, true);
    // A light hit on a healthy house opens nothing.
    w.note_house_breach(6100, 0.0, 30.0, 10.0, Some(&src));
    assert_eq!(w.world_buildings[0].breached_faces, 0);
    // A heavy indirect hit opens the roof; a direct hit from the east the east wall.
    w.note_house_breach(6100, 0.0, 30.0, 200.0, Some(&src));
    assert_eq!(w.world_buildings[0].breached_faces, BREACH_ROOF);
    w.breach_house_wall(6100, 30.0, 30.0);
    assert_eq!(
        w.world_buildings[0].breached_faces,
        BREACH_ROOF | BREACH_EAST
    );
    let b = &w.world_buildings[0];
    assert_eq!(b.breach_count(), 2);
    let want = 1.0 + BREACH_FACE_FIRE_BONUS + BREACH_ROOF_FIRE_BONUS;
    assert!((w.house_fire_mult(Some(6100)) - want).abs() < 1e-6);
    assert!((w.house_cover_mult(Some(6100)) - 1.0).abs() < 1e-6);
    w.world_buildings[0].hp = 300.0;
    assert!((w.house_cover_mult(Some(6100)) - DAMAGED_HOUSE_COVER_PENALTY).abs() < 1e-6);
    assert!((w.house_fire_mult(None) - 1.0).abs() < 1e-6);
}

// ---- 13. Attack Ground gate --------------------------------------------------------------

#[test]
fn only_weapons_that_can_attack_ground_take_the_order() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let shocks = unit(&mut w, 0, SquadRole::EliteInfantry, 0.0, 0.0);
    w.squads.get_mut(&shocks).unwrap().retail_squad = "shock_troops_mp".into();
    let mg = unit(&mut w, 0, SquadRole::MachineGun, 5.0, 0.0);
    let sniper = unit(&mut w, 0, SquadRole::Sniper, 10.0, 0.0);
    let guards = unit(&mut w, 0, SquadRole::LineInfantry, 15.0, 0.0);
    {
        let sq = w.squads.get_mut(&guards).unwrap();
        sq.retail_squad = "guard_troop_squad_mp".into();
        sq.weapon.pen_near = 100.0; // PTRS-41
    }
    let tank = unit(&mut w, 0, SquadRole::LightTank, 20.0, 0.0);
    let gun = unit(&mut w, 0, SquadRole::AtGun, 25.0, 0.0);
    let mortar = unit(&mut w, 0, SquadRole::Mortar, 30.0, 0.0);
    let flamer = unit(&mut w, 0, SquadRole::Pioneer, 35.0, 0.0);
    w.squads.get_mut(&flamer).unwrap().has_flamethrower = true;
    for (id, ok) in [
        (shocks, false),
        (mg, false),
        (sniper, false),
        (guards, true),
        (tank, true),
        (gun, true),
        (mortar, true),
        (flamer, true),
    ] {
        assert_eq!(
            squad_can_attack_ground(&w.squads[&id]),
            ok,
            "{:?}",
            w.squads[&id].role
        );
    }
    w.apply_commands(
        0,
        &[SimCommand::AttackGround {
            squad_id: shocks,
            x: 0.0,
            z: 30.0,
        }],
    );
    assert!(
        !matches!(w.squads[&shocks].order, OrderKind::AttackGround { .. }),
        "Shocks refused"
    );
    w.apply_commands(
        0,
        &[SimCommand::AttackGround {
            squad_id: mortar,
            x: 30.0,
            z: 50.0,
        }],
    );
    assert!(
        matches!(w.squads[&mortar].order, OrderKind::AttackGround { .. }),
        "mortar accepted"
    );
}

// ---- 14. Distance-scaled barrage scatter -------------------------------------------------

#[test]
fn barrage_scatter_grows_with_distance() {
    let far = barrage_scatter_at(
        1.0,
        90.0,
        BARRAGE_DISTANCE_SCATTER_RATIO,
        BARRAGE_DISTANCE_SCATTER_MAX_M,
    );
    let near = barrage_scatter_at(
        1.0,
        30.0,
        BARRAGE_DISTANCE_SCATTER_RATIO,
        BARRAGE_DISTANCE_SCATTER_MAX_M,
    );
    assert!((far - 10.0).abs() < 1e-4, "capped at 10 m: {far}");
    assert!((near - 5.01).abs() < 1e-3, "0.167 × 30: {near}");
    assert!(near < far);

    // The kit table carries the ZiS-3's retail ratio.
    let zis =
        crate::squad_kits::offline_ability_static("at_76mm_he_barrage_ability_mp").expect("kit");
    assert!((zis.scatter_ratio - 0.167).abs() < 1e-3 && (zis.scatter - 10.0).abs() < 1e-3);

    // Shells of a barrage 30 m away land tighter than one 90 m away.
    let spread = |dist: f32| -> f32 {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let gun = unit(&mut w, 0, SquadRole::AtGun, 0.0, -100.0);
        w.squads.get_mut(&gun).unwrap().retail_squad = "m1942_zis-3_76mm_at_gun_squad_mp".into();
        let spec = BarrageSpec {
            name: "Light Artillery Barrage",
            icon: "",
            shells: 40,
            first_delay_secs: 0.5,
            interval_secs: 0.25,
            range: 200.0,
            recharge_secs: 30.0,
            cost_mun: 0.0,
            damage: 1.0,
            radius: 1.0,
            scatter: 10.0,
        };
        let target = (0.0, -100.0 + dist);
        w.queue_kit_barrage(
            gun,
            "at_76mm_he_barrage_ability_mp".into(),
            crate::squad_kits::AbilityArchetype::BarrageHe,
            target,
            None,
            &spec,
        );
        let mut max = 0.0f32;
        for _ in 0..(15 * SIM_TICK_HZ) {
            w.step();
            for g in &w.grenades {
                max = max.max(dist_sq(g.target_x, g.target_z, target.0, target.1).sqrt());
            }
        }
        max
    };
    let (s30, s90) = (spread(30.0), spread(90.0));
    assert!(s30 > 0.0 && s30 <= 5.1, "30 m: {s30}");
    assert!(s90 > s30, "90 m spreads wider: {s90} vs {s30}");
}

// ---- 15. Team weapons settle -------------------------------------------------------------

#[test]
fn team_weapons_settle_behind_cover_without_dancing() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let mg = unit(&mut w, 0, SquadRole::MachineGun, 0.0, -60.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: mg,
            x: 0.0,
            z: -45.0,
            facing: None,
        }],
    );
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&mg];
        if sq.waypoints.is_empty()
            && sq.target_pos.is_none()
            && dist_sq(sq.x, sq.z, 0.0, -45.0) < 4.0
        {
            break;
        }
    }
    let settled = w.squads[&mg].clone();
    assert!(dist_sq(settled.x, settled.z, 0.0, -45.0) < 4.0, "arrived");
    for _ in 0..40 {
        w.step();
        let sq = &w.squads[&mg];
        assert_eq!(sq.cur_speed, 0.0);
        assert!(sq.target_pos.is_none());
        assert_eq!(sq.slot_offsets, w.squads[&mg].slot_offsets);
        assert!(
            dist_sq(sq.x, sq.z, settled.x, settled.z) < 1e-6,
            "no creeping"
        );
    }
    let end = w.squads[&mg].slot_offsets.clone();
    w.step();
    assert_eq!(w.squads[&mg].slot_offsets, end, "stable crew layout");
}

// ---- 16. Super-heavy cap -----------------------------------------------------------------

#[test]
fn one_super_heavy_tank_per_player() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    assert!(is_super_heavy_sbps(
        "attrib/sbps/races/soviet/vehicles/is-2_mp.rgd"
    ));
    assert!(is_super_heavy_sbps("king_tiger_squad_mp"));
    assert!(!is_super_heavy_sbps("t_34_76_squad_mp"));
    let produce = SimCommand::ProduceRetail {
        sbps: "is-2_mp".into(),
    };
    let call_in = SimCommand::UseCommanderAbility {
        ability: CommanderAbilityKind::CallInIs2,
        x: 0.0,
        z: 0.0,
    };
    assert!(!w.player_at_super_heavy_cap(0));
    assert!(
        w.m26_gate_command(0, &produce).is_some(),
        "the first is allowed"
    );

    let is2 = unit(&mut w, 0, SquadRole::LightTank, 0.0, 0.0);
    w.squads.get_mut(&is2).unwrap().retail_squad = "is-2_mp".into();
    assert!(squad_is_super_heavy(&w.squads[&is2]));
    assert!(w.player_at_super_heavy_cap(0));
    assert!(
        w.m26_gate_command(0, &produce).is_none(),
        "a second is blocked"
    );
    assert!(w.m26_gate_command(0, &call_in).is_none(), "by call-in too");
    assert!(
        w.m26_gate_command(1, &produce).is_some(),
        "the other player is not capped"
    );

    w.squads.get_mut(&is2).unwrap().models = 0;
    assert!(!w.player_at_super_heavy_cap(0));
    assert!(
        w.m26_gate_command(0, &call_in).is_some(),
        "a replacement after it dies"
    );
}

// ---- 17. Friendly fire -------------------------------------------------------------------

#[test]
fn friendly_blasts_hurt_far_less_and_give_no_experience() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let mortar = unit(&mut w, 0, SquadRole::Mortar, 0.0, -80.0);
    let friend = unit(&mut w, 0, SquadRole::LineInfantry, -3.0, 0.0);
    let foe = unit(&mut w, 1, SquadRole::LineInfantry, 3.0, 0.0);
    for id in [friend, foe] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.hold_fire = true;
        sq.model_hps = vec![80.0; sq.model_hps.len()];
        // Bunch the men on the squad centre so both squads stand the same distance away.
        sq.slot_offsets = vec![(0.0, 0.0); sq.slot_offsets.len()];
    }
    let src = DamageSource::from_squad(&w.squads[&mortar]);
    let (f0, e0) = (hp(&w, friend), hp(&w, foe));
    let xp0 = w.squads[&mortar].vet_xp;
    w.apply_aoe_blast_with(
        0.0,
        0.0,
        6.0,
        40.0,
        0.0,
        Some(&src),
        0.0,
        stats::AoeProfile::default(),
    );
    let (df, de) = (f0 - hp(&w, friend), e0 - hp(&w, foe));
    assert!(de > 0.0, "the enemy was hit");
    assert!(df < de * 0.1, "friendly {df} << enemy {de}");
    let xp_after_enemy = w.squads[&mortar].vet_xp;

    // A blast on friends only earns nothing.
    let lone = unit(&mut w, 0, SquadRole::LineInfantry, 40.0, 40.0);
    w.squads.get_mut(&lone).unwrap().hold_fire = true;
    w.apply_aoe_blast_with(
        40.0,
        40.0,
        6.0,
        40.0,
        0.0,
        Some(&src),
        0.0,
        stats::AoeProfile::default(),
    );
    assert_eq!(
        w.squads[&mortar].vet_xp, xp_after_enemy,
        "no experience for friendly fire"
    );
    let _ = xp0;
    assert!((crate::combat::friendly_fire::friendly_fire_mult(&src) - FRIENDLY_FIRE_INDIRECT).abs() < 1e-6);
    let tank = DamageSource::labeled(0, "T-34", SquadRole::LightTank, false);
    assert!((crate::combat::friendly_fire::friendly_fire_mult(&tank) - FRIENDLY_FIRE_CANNON).abs() < 1e-6);
}

// ---- 18. Rubble of a collapsed house ------------------------------------------------------

#[test]
fn collapsed_house_rubble_blocks_its_whole_footprint_and_direct_fire() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(6200, 0.0, 30.0, 8.0, 3.0));
    w.collapse_world_building(6200, None);
    let b = &w.world_buildings[0];
    assert!(b.destroyed);
    assert_eq!(b.breached_faces, 0x1f);
    // Corner of the rectangle (beyond the inscribed disc) is blocked too.
    assert!(
        w.nav.is_blocked_world(7.0, 31.5),
        "full footprint blocks movement"
    );
    assert!(w.nav.is_blocked_world(0.0, 30.0));
    assert!(
        w.rubble_blocks_direct_fire(0.0, 0.0, 0.0, 60.0),
        "direct fire stops"
    );
    assert!(
        !w.rubble_blocks_direct_fire(20.0, 0.0, 20.0, 60.0),
        "lines beside it pass"
    );
    // No garrison in a ruin.
    let inf = unit(&mut w, 0, SquadRole::LineInfantry, 0.0, 20.0);
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: inf,
            building_id: 6200,
        }],
    );
    steps(&mut w, 5.0);
    assert!(w.squads[&inf].garrisoned_in.is_none());
}

// ---- 19. Attack ground on vehicles and structures -------------------------------------------

#[test]
fn attack_ground_on_a_vehicle_hits_most_of_the_time_with_a_pen_roll() {
    let mut hits = 0;
    let trials = 40;
    for seed in 0..trials as u64 {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        w.rng_state = w.rng_state.wrapping_add(seed * 7919 + 1);
        let tank = unit(&mut w, 0, SquadRole::LightTank, 0.0, 0.0);
        let target = unit(&mut w, 1, SquadRole::LightTank, 0.0, 25.0);
        let hp0 = hp(&w, target);
        let shooter = w.squads[&tank].clone();
        w.m26_fire_attack_ground(&shooter, 0.0, 25.0);
        // Only a direct hit counts (a miss still splashes the hull for a quarter).
        if w.last_shots.iter().any(|s| s.hit) {
            hits += 1;
            assert!(hp(&w, target) <= hp0, "a direct hit hurts or deflects");
        }
    }
    let rate = hits as f32 / trials as f32;
    assert!((0.5..=0.95).contains(&rate), "direct-hit rate {rate}");
}

#[test]
fn attack_ground_on_a_structure_deals_the_full_shell() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.field_defenses.push(defense(
        8830,
        1,
        Faction::Wehrmacht,
        FieldDefenseKind::Bunker,
        0.0,
        30.0,
        1.0,
    ));
    w.field_defenses.last_mut().unwrap().max_hp = 1000.0;
    w.field_defenses.last_mut().unwrap().hp = 1000.0;
    let mortar = unit(&mut w, 0, SquadRole::Mortar, 0.0, 0.0);
    w.apply_commands(0, &[SimCommand::AttackGround { squad_id: mortar, x: 0.0, z: 30.0 }]);
    // Laying, aiming and the flight come first, and shells scatter: a few of them.
    steps(&mut w, 40.0);
    let hp1 = w.field_defenses.iter().find(|d| d.id == 8830).unwrap().hp;
    assert!(hp1 < 1000.0, "the bunker took the shell: {hp1}");
}

// ---- 20. SU-85 Focused Sight -----------------------------------------------------------

#[test]
fn su85_focused_sight_sees_far_ahead_and_little_to_the_side() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let su = unit(&mut w, 0, SquadRole::TankDestroyer, 0.0, -60.0);
    {
        let sq = w.squads.get_mut(&su).unwrap();
        sq.retail_squad = "su-85_mp".into();
        sq.display_name = "SU-85".into();
        sq.vision_radius = 35.0;
        sq.hold_fire = true;
    }
    let ahead = unit(&mut w, 1, SquadRole::LineInfantry, 0.0, 0.0);
    let flank = unit(&mut w, 1, SquadRole::LineInfantry, 50.0, -60.0);
    let near = unit(&mut w, 1, SquadRole::LineInfantry, 30.0, -60.0);
    for id in [ahead, flank, near] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.hold_fire = true;
        sq.vision_radius = 1.0;
    }
    // Every other team-0 squad goes blind so only the SU-85 spots.
    for sq in w.squads.values_mut().filter(|s| s.team == 0 && s.id != su) {
        sq.vision_radius = 0.0;
        sq.x = 0.0;
        sq.z = -125.0;
    }
    let speed0 = w.squads[&su].speed;
    assert!(
        w.is_squad_visible_to_team(near, 0),
        "30 m flank seen by normal sight"
    );
    assert!(
        !w.is_squad_visible_to_team(ahead, 0),
        "60 m ahead out of normal sight"
    );

    assert!(w.activate_squad_ability(0, su, FOCUSED_SIGHT_STEM, (0.0, 0.0), None, None));
    assert!(w.m26.focused_sight.contains(&su));
    assert!(
        w.is_squad_visible_to_team(ahead, 0),
        "sees 60 m straight ahead"
    );
    assert!(
        !w.is_squad_visible_to_team(flank, 0),
        "but not 50 m to the flank"
    );
    assert!(
        !w.is_squad_visible_to_team(near, 0),
        "nor 30 m to the flank"
    );
    assert!(
        (w.squads[&su].speed - speed0 * FOCUSED_SIGHT_SPEED_MULT).abs() < 1e-3,
        "slower"
    );
    let cone = w.sight_cone(&w.squads[&su]).unwrap();
    assert!((cone.half.to_degrees() - 12.15).abs() < 0.1 && (cone.range - 65.0).abs() < 1e-3);
    assert_eq!(cone.inner, 5.0);

    // Toggle off: back to normal.
    assert!(w.activate_squad_ability(0, su, FOCUSED_SIGHT_STEM, (0.0, 0.0), None, None));
    assert!(!w.m26.focused_sight.contains(&su));
    assert!((w.squads[&su].speed - speed0).abs() < 1e-3);
    assert!(w.is_squad_visible_to_team(near, 0));
}

// ---- 21. Casemate arcs -----------------------------------------------------------------

#[test]
fn casemate_guns_traverse_only_inside_their_retail_arcs() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let su = unit(&mut w, 0, SquadRole::TankDestroyer, 0.0, 0.0);
    let mut sq = w.squads[&su].clone();
    for (name, deg) in [
        ("su-85_mp", 15.0),
        ("su-76m_mp", 5.0),
        ("jagdtiger_td_squad_mp", 8.0),
        ("brummbar_squad_mp", 25.0),
        ("m7b1_priest_squad_mp", 20.0),
        ("elefant_tank_destroyer_squad_mp", 15.0),
        ("isu-152_mp", 15.0),
    ] {
        sq.retail_squad = name.into();
        sq.display_name = String::new();
        let half = vehicle_casemate_half_arc_rad(&sq).unwrap_or_else(|| panic!("{name}"));
        assert!((half.to_degrees() - deg).abs() < 0.01, "{name}");
    }
    sq.retail_squad = "t_34_76_squad_mp".into();
    assert!(vehicle_casemate_half_arc_rad(&sq).is_none(), "turreted");

    // An SU-85 lays its gun 40° right: the gun stops at 15°, the hull pivots slowly.
    sq.retail_squad = "su-85_mp".into();
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.target_pos = None;
    sq.waypoints.clear();
    let want = 40f32.to_radians();
    let mut on = false;
    for _ in 0..(10 * SIM_TICK_HZ) {
        on = crate::vehicles::vehicle_facing::aim_vehicle_gun(&mut sq, want);
        let rel = wrap_angle(sq.turret_yaw - sq.facing_yaw);
        assert!(
            rel.abs() <= 15f32.to_radians() + 1e-4,
            "gun inside its arc: {}",
            rel.to_degrees()
        );
        if on {
            break;
        }
    }
    assert!(on, "the hull pivoted until the gun bore");
    // The gun bears within its ±12.5° lay tolerance, so the hull turned past 40 - 15 - 12.6°.
    assert!(
        sq.facing_yaw > 12f32.to_radians(),
        "hull turned: {}",
        sq.facing_yaw.to_degrees()
    );
}
