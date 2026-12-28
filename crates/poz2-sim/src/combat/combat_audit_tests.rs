//! Milestone 47: deep retail combat audit and JD's playtest fixes (see [`crate::garrison::garrison_facing`]).
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::abilities::satchel_charges::{satchel_structure_damage, RG42_FAR_DAMAGE_MULT};
use crate::base::start_positions::resolve_team_start_slots;
use crate::combat::defense_targeting::is_neutral_defense;
use crate::combat::hmg_traverse::traverse_hmg;
use crate::combat::suppression::suppression_recover_mult;
use crate::combat::weapon_pickups::can_pick_up_slot_item;
use crate::construction::wire_placement::ai_wire_spot;
use crate::garrison::firing_positions::FIRING_POSITIONS_RANGE_ADD_M;
use crate::squads::squad_merge::{merged_conscript_hit_mult, ModelOrigin};

fn live_db() -> Option<ArmyStatsDb> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    let vfs = poz2_vfs::Vfs::mount(&dir, "english").ok()?;
    Some(ArmyStatsDb::load_from_vfs(&vfs))
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 4747,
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
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn hold_fire(w: &mut SimWorld, id: SquadId) {
    w.squads.get_mut(&id).unwrap().hold_fire = true;
}

fn spawn(w: &mut SimWorld, player: PlayerId, sbps: &str, role: SquadRole) -> SquadId {
    let id = match w.stats.retail_unit_blueprint(sbps).cloned() {
        Some(bp) => w.spawn_blueprint(player, bp).unwrap(),
        None => w.spawn_squad(player, role).unwrap(),
    };
    w.squads.get_mut(&id).unwrap().retail_squad = sbps.to_string();
    id
}

fn house(w: &mut SimWorld, id: u32, x: f32, z: f32, hp: f32) {
    w.world_buildings.push(WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: 5.0,
        hp,
        max_hp: hp,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 4.0,
        half_d: 3.0,
        ..Default::default()
    });
}

fn fd(
    owner: PlayerId,
    team: TeamId,
    faction: Faction,
    kind: FieldDefenseKind,
    x: f32,
    z: f32,
    progress: f32,
) -> FieldDefense {
    FieldDefense {
        id: 0,
        owner,
        team,
        faction,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: 400.0,
        max_hp: 400.0,
        build_progress: progress,
        build_time_secs: 5.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

fn lay(w: &mut SimWorld, owner: PlayerId, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    let (team, faction) = (
        w.players[owner as usize].team,
        w.players[owner as usize].faction,
    );
    w.field_defenses.push(FieldDefense {
        id,
        ..fd(owner, team, faction, kind, x, z, 1.0)
    });
    id
}

fn defense(w: &SimWorld, id: u32) -> &FieldDefense {
    w.field_defenses.iter().find(|d| d.id == id).unwrap()
}

// ---- 1. mortar cadence ---------------------------------------------------------------

/// Live `m1_81mm_mortar_team_mp` (patch 4.0.24336.0): `fire_aim_time` 0.25-0.75,
/// `wind_up` 2, `wind_down` 2, cooldown 0, `reload` 6 after every shell.
fn retail_m1_81mm() -> WeaponStats {
    WeaponStats {
        name: "M1 81mm Mortar".into(),
        damage: 80.0,
        range_near: 25.0,
        range_mid: 50.0,
        range_far: 75.0,
        aim_time_secs: 0.5,
        aim_mult_near: 1.0,
        aim_mult_mid: 1.0,
        aim_mult_far: 1.0,
        wind_up_secs: 2.0,
        wind_down_secs: 2.0,
        cooldown_secs: 0.0,
        cd_mult_near: 1.0,
        cd_mult_mid: 1.0,
        cd_mult_far: 1.0,
        mag_size: 1,
        reload_secs: 6.0,
        reload_mult_near: 1.0,
        reload_mult_mid: 1.0,
        reload_mult_far: 1.0,
        aoe_radius: 4.0,
        is_mortar: true,
        ..Default::default()
    }
}

#[test]
fn mortar_shell_cycle_is_the_full_retail_cycle() {
    let w = retail_m1_81mm();
    assert!((w.mortar_shot_cycle_secs(50.0, 1.0, 1.0) - 10.5).abs() < 0.01);
    // The old cadence was the bare reload: 6 s, and 2.5 s for mortars authoring a cooldown.
    assert!(w.mortar_shot_cycle_secs(50.0, 1.0, 1.0) > w.effective_reload_secs(50.0, 1.0) + 4.0);
    // HM-38 (`hm_38_120mm_mortar_mp`): aim 0.5, wind 1.5 + 1.125, reload 8.9.
    let hm38 = WeaponStats {
        wind_up_secs: 1.5,
        wind_down_secs: 1.125,
        reload_secs: 8.9,
        ..retail_m1_81mm()
    };
    assert!((hm38.mortar_shot_cycle_secs(50.0, 1.0, 1.0) - 12.025).abs() < 0.01);
    // GrW 34 half-track (`grw34_81mm_mortar_halftrack_mp`): cooldown 6, no reload.
    let ht = WeaponStats {
        wind_up_secs: 2.3,
        wind_down_secs: 1.5,
        cooldown_secs: 6.0,
        reload_secs: 0.0,
        ..retail_m1_81mm()
    };
    assert!((ht.mortar_shot_cycle_secs(50.0, 1.0, 1.0) - 10.3).abs() < 0.01);
    // Veterancy reload bonuses still shorten it.
    assert!(w.mortar_shot_cycle_secs(50.0, 1.0, 0.8) < 10.5 - 1.1);
}

#[test]
fn a_mortar_team_drops_one_shell_per_retail_cycle() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    put(&mut w, mortar, -60.0, -40.0);
    w.squads.get_mut(&mortar).unwrap().weapon = retail_m1_81mm();
    let target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, target, -60.0, 0.0);
    hold_fire(&mut w, target);
    // Keep the target in sight and alive.
    w.squads.get_mut(&target).unwrap().model_hps = vec![100_000.0; 4];
    let mut fired: Vec<u64> = Vec::new();
    let mut known: BTreeSet<u32> = BTreeSet::new();
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        for g in &w.grenades {
            if g.source_squad == Some(mortar) && g.source_mortar && known.insert(g.id) {
                fired.push(w.tick);
            }
        }
        w.squads.get_mut(&target).unwrap().x = -60.0;
        w.squads.get_mut(&target).unwrap().z = 0.0;
    }
    assert!(fired.len() >= 2, "the mortar fires ({fired:?})");
    assert!(
        fired.len() <= 7,
        "60 s holds at most six or seven shells ({fired:?})"
    );
    for pair in fired.windows(2) {
        let secs = (pair[1] - pair[0]) as f32 / SIM_TICK_HZ as f32;
        assert!(secs >= 10.0, "shell interval {secs} s");
    }
}

#[test]
fn live_mortars_fire_every_ten_to_thirteen_seconds() {
    let Some(db) = live_db() else {
        return;
    };
    // Retail team mortars: M1 81 mm 10.5 s, GrW 34 10.5 s, PM-41 11.1 s, HM-38 12.0 s,
    // British 3-inch 10.3 s, M2 60 mm 8.5 s.
    let mut checked = 0;
    for sbps in [
        "hm-120_38_mortar_squad_mp",
        "pm-82_41_mortar_squad_mp",
        "mortar_team_81mm_mp",
        "m1_81mm_mortar_squad_mp",
        "m2_60mm_mortar_squad_mp",
        "brit_3_inch_mortar_team_mp",
    ] {
        let Some(unit) = db.retail_unit_blueprint(sbps) else {
            continue;
        };
        let w = &unit.weapon;
        if !w.is_mortar {
            continue;
        }
        checked += 1;
        let cycle = w.mortar_shot_cycle_secs(50.0, 1.0, 1.0);
        assert!(
            (8.0..=13.5).contains(&cycle),
            "{} cycle {cycle} s (cooldown {}, reload {})",
            w.name,
            w.cooldown_secs,
            w.reload_secs
        );
    }
    assert!(checked >= 1, "no live mortar decoded");
    let hm38 = db
        .soviet_hm120
        .weapon
        .mortar_shot_cycle_secs(50.0, 1.0, 1.0);
    assert!((hm38 - 12.025).abs() < 0.05, "HM-38 {hm38} s");
}

// ---- 2. suppression recovery ----------------------------------------------------------

#[test]
fn retail_suppression_recovery_constants() {
    assert!((SUPPRESSION_RECOVER_PER_SEC - 0.008).abs() < 1e-6);
    assert!((suppression_recover_mult(CoverLevel::Open, false) - 0.75).abs() < 1e-6);
    assert!((suppression_recover_mult(CoverLevel::Light, false) - 2.5).abs() < 1e-6);
    assert!((suppression_recover_mult(CoverLevel::Heavy, false) - 5.0).abs() < 1e-6);
    assert!((suppression_recover_mult(CoverLevel::Open, true) - 500.0).abs() < 1e-6);
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert_eq!(w.squads[&id].noncombat_delay_ticks, 7 * SIM_TICK_HZ);
    assert!((w.squads[&id].noncombat_recover_multiplier - 50.0).abs() < 1e-6);
    let _ = &mut w;
}

#[test]
fn a_pinned_squad_stays_down_for_the_retail_seven_seconds() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, -60.0, -40.0);
    hold_fire(&mut w, id);
    let tick = w.tick;
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.suppression = 0.9;
        sq.last_suppression_hit_tick = Some(tick);
        sq.refresh_suppression_status();
        assert_eq!(sq.suppression_status, SuppressionStatus::Pinned);
    }
    steps(&mut w, 6.0);
    let sq = &w.squads[&id];
    assert_eq!(
        sq.suppression_status,
        SuppressionStatus::Pinned,
        "still pinned 6 s on ({})",
        sq.suppression
    );
    assert!(
        sq.suppression > 0.6,
        "in-combat recovery is slow ({})",
        sq.suppression
    );
    steps(&mut w, 6.0);
    let sq = &w.squads[&id];
    assert!(
        sq.suppression < 0.15,
        "noncombat recovery after 7 s ({})",
        sq.suppression
    );
    assert_eq!(sq.suppression_status, SuppressionStatus::Normal);
}

// ---- 3. explosives --------------------------------------------------------------------

#[test]
fn satchel_building_damage_follows_the_retail_bands() {
    assert!(
        (satchel_structure_damage(0.5) - 1360.0).abs() < 0.1,
        "near x4"
    );
    assert!(
        (satchel_structure_damage(2.0) - 680.0).abs() < 0.1,
        "mid x2"
    );
    assert!(satchel_structure_damage(3.5) < 3.0, "far x0.0077");
    assert_eq!(satchel_structure_damage(4.0), 0.0);
}

fn satchel_at(w: &mut SimWorld, x: f32, z: f32) {
    let id = w.next_fx_id;
    w.next_fx_id += 1;
    w.grenades.push(ActiveGrenade {
        id,
        owner_team: 1,
        start_x: x - 3.0,
        start_z: z,
        target_x: x,
        target_z: z,
        fuse_total: 0.1,
        fuse_remaining: 0.1,
        payload: GrenadePayload::SatchelCharge,
        source_player: 1,
        source_name: "Pioneer Squad".into(),
        source_role: SquadRole::Pioneer,
        source_mortar: false,
        source_squad: None,
    });
}

#[test]
fn a_satchel_against_a_house_wall_flattens_it_and_breaches_a_big_one() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    // A 1000 HP cottage: the charge set against its east wall (half width 4).
    house(&mut w, 9701, 0.0, -60.0, 1000.0);
    satchel_at(&mut w, 4.6, -60.0);
    steps(&mut w, 0.5);
    let b = w.world_buildings.iter().find(|b| b.id == 9701).unwrap();
    assert!(b.destroyed, "an ordinary house is flattened (hp {})", b.hp);

    // A big 4000 HP hall loses the satcheled wall and takes the full x4 band.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9702, 0.0, -60.0, 4000.0);
    satchel_at(&mut w, 4.6, -60.0);
    steps(&mut w, 0.5);
    let b = w.world_buildings.iter().find(|b| b.id == 9702).unwrap();
    assert!(!b.destroyed);
    assert!(
        b.hp <= 4000.0 - 1360.0 + 1.0,
        "x4 building damage ({})",
        b.hp
    );
    assert_ne!(
        b.breached_faces & b.face_toward(10.0, -60.0),
        0,
        "the east wall is blown out"
    );
}

#[test]
fn shock_troop_rg42_keeps_its_wide_far_band() {
    let g = |name: &str| ActiveGrenade {
        id: 1,
        owner_team: 0,
        start_x: 0.0,
        start_z: 0.0,
        target_x: 10.0,
        target_z: 0.0,
        fuse_total: SOVIET_FRAG_FUSE_SECS,
        fuse_remaining: SOVIET_FRAG_FUSE_SECS,
        payload: GrenadePayload::Blast,
        source_player: 0,
        source_name: name.into(),
        source_role: SquadRole::LineInfantry,
        source_mortar: false,
        source_squad: None,
    };
    assert!(g("Shock Troops").is_rg42());
    assert!(!g("Guards Rifle Infantry").is_rg42());
    assert!((RG42_FAR_DAMAGE_MULT - 0.5).abs() < 1e-6);
    // The other hand frags keep 0.25.
    assert!((GrenadePayload::Blast.aoe_profile().far_mult - 0.25).abs() < 1e-6);
}

// ---- 4. neutral field defenses --------------------------------------------------------

#[test]
fn finished_sandbags_wire_and_tank_traps_are_never_auto_targeted() {
    for kind in [
        FieldDefenseKind::Sandbags,
        FieldDefenseKind::BarbedWire,
        FieldDefenseKind::TankTrap,
    ] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, rifles, -60.0, -40.0);
        let d = lay(&mut w, 1, kind, -60.0, -28.0);
        steps(&mut w, 4.0);
        let def = defense(&w, d);
        assert!(
            !def.destroyed && def.hp >= 400.0 - 0.01,
            "{kind:?} shot at ({})",
            def.hp
        );
    }
    // An empty slit trench is neutral; one with a squad in it is a target's position.
    let empty = fd(
        0,
        0,
        Faction::Soviet,
        FieldDefenseKind::SlitTrench,
        0.0,
        0.0,
        1.0,
    );
    assert!(is_neutral_defense(&empty, false));
    assert!(!is_neutral_defense(&empty, true));
    // Bunkers and caches stay enemy structures; unfinished free blueprints stay fair game.
    let bunker = fd(
        0,
        0,
        Faction::Soviet,
        FieldDefenseKind::Bunker,
        0.0,
        0.0,
        1.0,
    );
    assert!(!is_neutral_defense(&bunker, false));
    let blueprint = fd(
        0,
        0,
        Faction::Soviet,
        FieldDefenseKind::Sandbags,
        0.0,
        0.0,
        0.3,
    );
    assert!(!is_neutral_defense(&blueprint, false));
}

// ---- 5. HMG traverse and fog ----------------------------------------------------------

#[test]
fn an_hmg_swings_onto_its_target_before_it_fires() {
    let mut sq = world(Faction::Wehrmacht, Faction::Soviet)
        .squads
        .values()
        .next()
        .unwrap()
        .clone();
    sq.role = SquadRole::MachineGun;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.weapon.traverse_deg_per_sec = 40.0;
    let target = 50f32.to_radians();
    let half_arc = 60f32.to_radians();
    assert!(
        !traverse_hmg(&mut sq, target, half_arc),
        "not aimed on the first tick"
    );
    assert!(
        (sq.turret_yaw - 5f32.to_radians()).abs() < 1e-3,
        "40 deg/s for one tick"
    );
    let mut ticks = 1;
    while !traverse_hmg(&mut sq, target, half_arc) {
        ticks += 1;
        assert!(ticks < 40);
    }
    // 42 degrees to swing (50 less the 8 degree fire window) at 5 degrees a tick.
    assert!((8..=10).contains(&ticks), "aimed after {ticks} ticks");
    // A target outside the arc is never aimed at.
    let mut sq2 = sq.clone();
    sq2.turret_yaw = 0.0;
    for _ in 0..80 {
        assert!(!traverse_hmg(&mut sq2, 100f32.to_radians(), half_arc));
    }
    assert!(
        (sq2.turret_yaw - half_arc).abs() < 1e-3,
        "stops at the arc edge"
    );
}

#[test]
fn a_set_up_mg_holds_fire_until_its_gun_points_at_the_enemy() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    put(&mut w, mg, -60.0, -40.0);
    {
        let sq = w.squads.get_mut(&mg).unwrap();
        sq.facing_yaw = 0.0;
        sq.turret_yaw = 0.0;
        sq.weapon.traverse_deg_per_sec = 30.0;
    }
    let yaw = 45f32.to_radians();
    let enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(
        &mut w,
        enemy,
        -60.0 + yaw.psin() * 20.0,
        -40.0 + yaw.pcos() * 20.0,
    );
    hold_fire(&mut w, enemy);
    // The crew's sidearms may open up at once; the MG's own cycle starts only when it fires.
    let mut first_shot = None;
    for t in 0..(4 * SIM_TICK_HZ) {
        w.step();
        if w.squads[&mg].shot_cooldown > 0.0 {
            first_shot = Some(t + 1);
            break;
        }
        let sq = &w.squads[&mg];
        let to = (w.squads[&enemy].x - sq.x).patan2(w.squads[&enemy].z - sq.z);
        assert!(
            wrap_angle(to - sq.turret_yaw).abs() > 7.9f32.to_radians(),
            "aimed but silent at tick {t}"
        );
    }
    let first_shot = first_shot.expect("the MG fires once traversed");
    // 37 degrees to swing at 3.75 degrees a tick.
    assert!(first_shot >= 9, "first burst after {first_shot} ticks");
    let sq = &w.squads[&mg];
    let to = (w.squads[&enemy].x - sq.x).patan2(w.squads[&enemy].z - sq.z);
    assert!(
        wrap_angle(to - sq.turret_yaw).abs() <= 8.5f32.to_radians(),
        "gun on the enemy"
    );
}

#[test]
fn hmg_nearby_suppression_never_reaches_a_squad_hidden_in_fog() {
    // Control: a neighbour in plain sight is suppressed alongside the target; hidden behind
    // smoke it is not.
    let run = |smoke: bool| -> (f32, f32) {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
        put(&mut w, mg, -60.0, -40.0);
        let r = w.squads[&mg].weapon.nearby_suppression_radius;
        let target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, target, -60.0, -15.0);
        let side = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        let off = (r * 0.6).max(1.0);
        put(&mut w, side, -60.0 + off, -15.0 - 0.5);
        for id in [target, side] {
            hold_fire(&mut w, id);
            w.squads.get_mut(&id).unwrap().model_hps = vec![100_000.0; 4];
        }
        {
            let sq = w.squads.get_mut(&mg).unwrap();
            sq.facing_yaw = 0.0;
            sq.turret_yaw = 0.0;
        }
        w.squads.get_mut(&mg).unwrap().focus_target = Some(target);
        if smoke {
            w.smoke_clouds.push(SmokeCloud {
                id: 99,
                x: -60.0 + off,
                z: -15.5,
                radius: (off * 0.7).max(0.6),
                remaining_secs: 60.0,
            });
        }
        let mut hidden_ok = true;
        for _ in 0..(6 * SIM_TICK_HZ) {
            w.step();
            if smoke && w.is_squad_visible_to_team(side, 0) {
                hidden_ok = false;
            }
        }
        if !hidden_ok {
            return (w.squads[&target].suppression, -1.0);
        }
        (w.squads[&target].suppression, w.squads[&side].suppression)
    };
    let (_, seen) = run(false);
    let (target_supp, hidden) = run(true);
    if hidden < 0.0 {
        // The smoke did not hide the neighbour on this map: nothing to check.
        return;
    }
    assert!(target_supp > 0.0, "the target is suppressed");
    assert_eq!(
        hidden, 0.0,
        "the hidden neighbour takes no suppression (seen one took {seen})"
    );
}

// ---- 6. garrison facing ---------------------------------------------------------------

#[test]
fn face_garrison_moves_the_gun_to_the_ordered_windows() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9200, 0.0, -60.0, 1000.0);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    put(&mut w, mg, 0.0, -60.0);
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: mg,
            building_id: 9200,
        }],
    );
    assert_eq!(w.squads[&mg].garrisoned_in, Some(9200));
    // Face west.
    w.apply_commands(
        0,
        &[SimCommand::FaceGarrison {
            squad_id: mg,
            yaw: -std::f32::consts::FRAC_PI_2,
        }],
    );
    assert!(w.garrison_facing_order(mg).is_some());
    steps(&mut w, 0.5);
    let (yaw, _) = w.garrison_weapon_window(mg).expect("aimed west");
    assert!(yaw.psin() < -0.9, "west window ({yaw})");
    // Re-face east with a right-drag on the house itself: the gun stays inside and is
    // carried across after the retail reposition time.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: mg,
            x: 1.0,
            z: -60.0,
            facing: Some(std::f32::consts::FRAC_PI_2),
        }],
    );
    assert_eq!(w.squads[&mg].garrisoned_in, Some(9200), "still garrisoned");
    w.step();
    assert!(w.garrison_weapon_window(mg).unwrap().1, "carrying the gun");
    steps(&mut w, crate::garrison::garrison_windows::GARRISON_WINDOW_REPOSITION_SECS + 0.5);
    let (yaw, moving) = w.garrison_weapon_window(mg).unwrap();
    assert!(!moving && yaw.psin() > 0.9, "east window ({yaw})");
    assert!(w.squads[&mg].facing_yaw.psin() > 0.9 && w.squads[&mg].turret_yaw.psin() > 0.9);
    // An ungarrisoned squad ignores the order.
    let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.apply_commands(
        0,
        &[SimCommand::FaceGarrison {
            squad_id: rifles,
            yaw: 1.0,
        }],
    );
    assert!(w.garrison_facing_order(rifles).is_none());
}

// ---- 7. Firing Positions ---------------------------------------------------------------

#[test]
fn guards_firing_positions_go_prone_and_cannot_move() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let g = spawn(&mut w, 0, "guards_troops_mp", SquadRole::LineInfantry);
    put(&mut w, g, -60.0, -40.0);
    w.squads.get_mut(&g).unwrap().vet_level = 1;
    let cd0 = w.squads[&g].weapon.cooldown_secs;
    let range0 = w.squads[&g].weapon.range_far;
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: g,
            ability_stem: "guard_hit_the_dirt_mp".into(),
            target_x: 0.0,
            target_z: 0.0,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
    w.step();
    let sq = &w.squads[&g];
    assert!(sq.is_prone_firing_positions(), "prone");
    if cd0 > 0.0 {
        assert!(
            (sq.weapon.cooldown_secs - cd0 * 0.75).abs() < 0.01,
            "retail cooldown x0.75"
        );
    }
    assert!(
        (sq.weapon.range_far - (range0 + FIRING_POSITIONS_RANGE_ADD_M)).abs() < 0.01,
        "range +2.5"
    );
    let (x0, z0) = (sq.x, sq.z);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: g,
            x: -20.0,
            z: -40.0,
            facing: None,
        }],
    );
    steps(&mut w, 3.0);
    let sq = &w.squads[&g];
    assert!(
        dist_sq(sq.x, sq.z, x0, z0) < 0.25,
        "pinned in place ({}, {})",
        sq.x,
        sq.z
    );
    assert!(sq.facing_yaw.psin() > 0.9, "turned toward the click");
    assert!(sq.is_prone_firing_positions(), "a move does not end it");
    // Retreat still ends it.
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: g }]);
    steps(&mut w, 1.0);
    assert!(!w.squads[&g].is_prone_firing_positions());
}

// ---- 8. conscript merge ----------------------------------------------------------------

#[test]
fn merged_conscripts_keep_their_model_and_defence_and_reinforcements_are_native() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let conscripts = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let guards = w.spawn_blueprint(0, w.stats.soviet_guards.clone()).unwrap();
    put(&mut w, conscripts, -40.0, 30.0);
    put(&mut w, guards, -36.0, 30.0);
    assert!(w.squads[&conscripts].is_conscript_squad());
    {
        let g = w.squads.get_mut(&guards).unwrap();
        g.model_hps.truncate(3);
        g.models = 3;
    }
    w.apply_commands(
        0,
        &[SimCommand::Merge {
            squad_id: conscripts,
            target_squad_id: guards,
        }],
    );
    for _ in 0..200 {
        w.step();
        if !w.squads.contains_key(&conscripts)
            || w.squads[&conscripts].order != OrderKind::Merge(guards)
        {
            break;
        }
    }
    let g = &w.squads[&guards];
    let merged = g.merged_conscript_count();
    assert!(
        merged >= 1,
        "conscripts joined as conscripts ({:?})",
        g.model_origins
    );
    assert_eq!(g.model_origins.len(), g.model_hps.len());
    assert_eq!(g.model_origin(0), ModelOrigin::Native);
    assert_eq!(
        g.model_origin(g.model_hps.len() - 1),
        ModelOrigin::MergedConscript
    );
    // Reinforcing adds the squad's own soldiers; the merged ones stay until they die.
    let n = g.model_hps.len();
    {
        let g = w.squads.get_mut(&guards).unwrap();
        g.model_hps.push(g.hp_per_model);
        g.models += 1;
        g.sync_model_origins();
    }
    let g = &w.squads[&guards];
    assert_eq!(g.model_origin(n), ModelOrigin::Native);
    assert_eq!(g.merged_conscript_count(), merged);
    // A merged conscript who dies leaves the list in step.
    let slot = (0..g.model_hps.len())
        .find(|&i| g.model_origin(i) == ModelOrigin::MergedConscript)
        .unwrap();
    let g = w.squads.get_mut(&guards).unwrap();
    kill_model_at(g, slot);
    assert_eq!(g.merged_conscript_count(), merged - 1);
    assert!(g.model_origins.is_empty() || g.model_origins.len() == g.model_hps.len());
}

#[test]
fn a_merged_conscript_is_hit_with_conscript_defence() {
    // Guards-like target size 0.85 and armor 1: the conscript (size 1) is easier to hit.
    let m = merged_conscript_hit_mult(0.5, 0.85, 1.0, 1.0);
    assert!((m - 1.0 / 0.85).abs() < 1e-3, "{m}");
    // Shock Troops armor 1.5 vs rifle penetration 1: the conscript (armor 1) always takes it.
    let m = merged_conscript_hit_mult(0.5, 1.0, 1.0, 1.5);
    assert!((m - 1.5).abs() < 1e-3, "{m}");
    // A grenade's penetration 25 goes through both armors: no change.
    let m = merged_conscript_hit_mult(0.5, 1.0, 25.0, 1.5);
    assert!((m - 1.0).abs() < 1e-3, "{m}");
    // Applied per soldier: a hit on a native soldier is unchanged.
    let mut sq = world(Faction::Soviet, Faction::Wehrmacht)
        .squads
        .values()
        .next()
        .unwrap()
        .clone();
    sq.model_hps = vec![80.0, 80.0];
    sq.models = 2;
    sq.model_origins = vec![ModelOrigin::Native, ModelOrigin::MergedConscript];
    apply_hits_to_random_models_with(&mut sq, &[10.0], &[0.0], 1.5, 0.0);
    // Roll 0 lands on the most wounded (lowest index on ties): the native soldier.
    assert_eq!(sq.model_hps, vec![70.0, 80.0]);
    // Focus moves to him; a roll past the focus share hits the merged conscript at x1.5.
    apply_hits_to_random_models_with(&mut sq, &[10.0], &[0.99], 1.5, 0.0);
    assert_eq!(sq.model_hps, vec![70.0, 65.0]);
}

// ---- 9. slot-weapon pickups ------------------------------------------------------------

fn drop_item(w: &mut SimWorld, upgrade: SquadUpgrade, x: f32, z: f32) -> u32 {
    let id = w.next_fx_id;
    w.next_fx_id += 1;
    w.dropped_slot_items.push(DroppedSlotItem {
        id,
        upgrade,
        x,
        z,
        ttl_ticks: SLOT_ITEM_TTL_TICKS,
    });
    id
}

fn walk_and_pick(w: &mut SimWorld, player: PlayerId, squad: SquadId, item: u32) {
    w.apply_commands(
        player,
        &[SimCommand::PickupSlotItem {
            squad_id: squad,
            item_id: item,
        }],
    );
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        if !w.dropped_slot_items.iter().any(|i| i.id == item) {
            break;
        }
    }
}

#[test]
fn any_infantry_squad_picks_up_a_dropped_lmg_as_one_more_carrier() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, -60.0, -40.0);
    hold_fire(&mut w, gren);
    {
        let sq = w.squads.get_mut(&gren).unwrap();
        sq.weapon_slots_max = sq.weapon_slots_max.max(2);
    }
    // A Grenadier squad that already carries an LMG 42 takes a second one.
    let first = drop_item(&mut w, SquadUpgrade::Mg42Lmg, -58.0, -40.0);
    walk_and_pick(&mut w, 0, gren, first);
    let lmg = |w: &SimWorld, id| {
        w.squads[&id]
            .slot_weapons
            .iter()
            .find(|s| s.upgrade == Some(SquadUpgrade::Mg42Lmg))
            .map_or(0, |s| s.carriers)
    };
    assert_eq!(lmg(&w, gren), 1, "picked up the first");
    let second = drop_item(&mut w, SquadUpgrade::Mg42Lmg, -58.0, -38.0);
    walk_and_pick(&mut w, 0, gren, second);
    assert_eq!(lmg(&w, gren), 2, "a second LMG 42 joins the first");

    // An enemy squad takes a dropped DP-28 as one gun (the package hands out two).
    let cons = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, cons, -30.0, -40.0);
    hold_fire(&mut w, cons);
    w.squads.get_mut(&cons).unwrap().weapon_slots_max = 2;
    let dp = drop_item(&mut w, SquadUpgrade::Dp28, -28.0, -40.0);
    walk_and_pick(&mut w, 1, cons, dp);
    let carriers: u32 = w.squads[&cons]
        .slot_weapons
        .iter()
        .filter(|s| s.upgrade == Some(SquadUpgrade::Dp28))
        .map(|s| s.carriers)
        .sum();
    assert_eq!(carriers, 1);

    // Snipers and team weapons never pick weapons up.
    let sniper = w.spawn_squad(0, SquadRole::Sniper).unwrap();
    assert!(!can_pick_up_slot_item(
        &w.squads[&sniper],
        SquadUpgrade::Mg42Lmg
    ));
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    assert!(!can_pick_up_slot_item(
        &w.squads[&mg],
        SquadUpgrade::Mg42Lmg
    ));
}

// ---- 10. AI wire ------------------------------------------------------------------------

#[test]
fn level_ten_ai_wires_the_enemy_side_of_its_sandbags() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let mut obs = w.observe(0);
    obs.tick = u64::from(SIM_TICK_HZ) * 240;
    obs.resources.munitions = 0.0;
    obs.own_squads.clear();
    obs.enemies.clear();
    obs.garrison_spots.clear();
    obs.hq = (-100.0, 0.0);
    obs.points = vec![ObservedPoint {
        id: 77,
        kind: PointKind::Victory,
        x: 20.0,
        z: 0.0,
        owner_team: Some(obs.team),
        capture_progress: 1.0,
        sector_id: 0,
    }];
    let base = |id, role, x, z| ObservedSquad {
        id,
        role,
        x,
        z,
        hp_ratio: 1.0,
        models: 4,
        max_models: 4,
        suppression: 0.0,
        retreating: false,
        cover: CoverLevel::Open,
        idle: true,
        order: OrderKind::None,
        in_combat: false,
        can_snare: false,
        garrisoned: false,
        ambulance: false,
    };
    obs.own_squads = vec![
        base(1, SquadRole::LineInfantry, 22.0, 3.0),
        base(2, SquadRole::Pioneer, 25.0, 4.0),
    ];
    let mut ai = crate::ai::TacticalAiController::new_with_level(0, 10);
    let cmds = ai.fieldcraft_orders_for_test(&obs);
    let bags = cmds.iter().find_map(|c| match c {
        SimCommand::BuildFieldDefense {
            kind: FieldDefenseKind::Sandbags,
            x,
            z,
            yaw,
            ..
        } => Some((*x, *z, *yaw)),
        _ => None,
    });
    let wire = cmds.iter().find_map(|c| match c {
        SimCommand::BuildFieldDefense {
            kind: FieldDefenseKind::BarbedWire,
            x,
            z,
            yaw,
            squad_id,
        } => Some((*x, *z, *yaw, *squad_id)),
        SimCommand::Queued(inner) => match inner.as_ref() {
            SimCommand::BuildFieldDefense {
                kind: FieldDefenseKind::BarbedWire,
                x,
                z,
                yaw,
                squad_id,
            } => Some((*x, *z, *yaw, *squad_id)),
            _ => None,
        },
        _ => None,
    });
    let (bx, bz, byaw) = bags.expect("sandbags at the victory point");
    let (wx, wz, wyaw, _) = wire.expect("wire on the enemy side");
    // The enemy is toward +x (the HQ is at -100): the wire sits further toward +x.
    assert!(wx > bx + 1.0, "enemy side ({wx} vs {bx})");
    assert!((wz - bz).abs() < 0.5);
    assert!((wyaw - byaw).abs() < 1e-4, "laid along the wall");
    let (ex, ez) = ai_wire_spot(bx, bz, 1.0, 0.0);
    assert!((ex - wx).abs() < 1e-3 && (ez - wz).abs() < 1e-3);
    let _ = &mut w;
}

// ---- 11. team start picks --------------------------------------------------------------

#[test]
fn team_start_slots_honour_picks_and_fill_the_rest() {
    // 2v2: players 0, 2 on team 0; 1, 3 on team 1; two starts a side.
    let teams = [0u8, 1, 0, 1];
    let slots = resolve_team_start_slots(&teams, [2, 2], &[(0, 1), (3, 0)]);
    assert_eq!(slots, vec![1, 1, 0, 0]);
    // A clash: the second claim falls back to the free start.
    let slots = resolve_team_start_slots(&teams, [2, 2], &[(0, 0), (2, 0)]);
    assert_eq!(slots[0], 0);
    assert_eq!(slots[2], 1);
    // Out-of-range picks are ignored.
    let slots = resolve_team_start_slots(&teams, [2, 2], &[(1, 9)]);
    assert_eq!(slots, vec![0, 0, 1, 1]);
}

#[test]
fn team_pick_rules_seat_players_on_their_chosen_starts() {
    let map = gameplay_tests::test_map(false);
    let setup = MatchSetup {
        seed: 47,
        players: vec![
            (0, Faction::Soviet),
            (1, Faction::Wehrmacht),
            (0, Faction::UsForces),
            (1, Faction::Okw),
        ],
    };
    let fixed = SimWorld::from_map_with_rules(
        map.clone(),
        ArmyStatsDb::defaults(),
        &setup,
        &MatchRules::default(),
    );
    let rules = MatchRules {
        team_start_assignments: vec![(0, 1), (2, 0), (1, 1), (3, 0)],
        ..MatchRules::default().with_team_pick()
    };
    let picked = SimWorld::from_map_with_rules(map, ArmyStatsDb::defaults(), &setup, &rules);
    let hq = |w: &SimWorld, p: usize| (w.players[p].hq_x, w.players[p].hq_z);
    // Each pair swapped starts on its own side.
    assert_eq!(hq(&picked, 0), hq(&fixed, 2));
    assert_eq!(hq(&picked, 2), hq(&fixed, 0));
    assert_eq!(hq(&picked, 1), hq(&fixed, 3));
    assert_eq!(hq(&picked, 3), hq(&fixed, 1));
    assert!(rules.is_team_pick() && !MatchRules::default().is_team_pick());
    // The picks enter the lockstep hash only for Team Pick matches.
    assert_ne!(picked.state_hash(), fixed.state_hash());
}
