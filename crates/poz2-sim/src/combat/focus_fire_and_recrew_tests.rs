//! Milestone 35 lane A: JD's playtest fixes. Focus fire, retail suppression on the target,
//! team-weapon crew sidearms, picked-up guns that redeploy, recrew hand-overs, rally points,
//! Guards and Penal weapon buttons, the Molotov's reach, houses that block every squad on
//! foot, moving fire, decrewed guns, fog sources, an AI that saves for tanks, caches and
//! demolition charges, and the T-70 against walls.
use crate::*;
use crate::combat::pinned_infantry::{
    pinned_too_long_mult, target_suppression_mods, PINNED_TOO_LONG_RECEIVED_ACCURACY_MULT,
    PINNED_TOO_LONG_SECS,
};
use crate::combat::team_weapon_crews::{
    crew_sidearm_count, crew_sidearm_weapon, decrewed_weapon_max_hp,
    retail_team_weapon_setup_teardown, start_pickup_redeploy, team_weapon_gun_servers,
    DECREWED_WEAPON_ARMOR, DECREWED_WEAPON_HP, HMG_GUN_SERVERS, PICKUP_REDEPLOY_MIN_SECS,
};
use crate::construction::resource_caches::RESOURCE_CACHE_BUILT_ARMOR;
use crate::garrison::house_footprints::foot_discs;
use crate::visibility::static_vision::{
    field_defense_vision_m, CACHE_VISION_M, EMPLACEMENT_VISION_M, HQ_VISION_M, MG_NEST_VISION_M,
    MORTAR_EMPLACEMENT_VISION_M, POINT_VISION_M,
};

fn duel(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 35,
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

fn hold_all(w: &mut SimWorld) {
    for sq in w.squads.values_mut() {
        sq.hold_fire = true;
    }
}

// ---- 1. Focus fire ---------------------------------------------------------------------

#[test]
fn most_hits_land_on_the_most_wounded_soldier() {
    let hps = [80.0, 35.0, 80.0, 80.0];
    // Rolls below the focus share all strike soldier 1.
    for roll in [0.0, 0.3, FOCUS_FIRE_HIT_SHARE - 0.01] {
        assert_eq!(focused_hit_model_index(&hps, roll), 1, "roll {roll}");
    }
    // The rest spread over the others, never the focus.
    let mut others = std::collections::BTreeSet::new();
    for i in 0..40 {
        let roll = FOCUS_FIRE_HIT_SHARE + (1.0 - FOCUS_FIRE_HIT_SHARE) * (i as f32 + 0.5) / 40.0;
        let idx = focused_hit_model_index(&hps, roll);
        assert_ne!(idx, 1);
        others.insert(idx);
    }
    assert_eq!(others.len(), 3, "{others:?}");
    // A full-health squad focuses its first soldier.
    assert_eq!(focused_hit_model_index(&[80.0; 5], 0.1), 0);
}

#[test]
fn soldiers_die_one_by_one_under_rifle_fire() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut sq = w.squads[&id].clone();
    let full = sq.model_hps[0];
    let mut wounded_max = 0;
    for i in 0..200u32 {
        if sq.model_hps.is_empty() {
            break;
        }
        let roll = det_roll(i as u64, 7, 0x35);
        apply_hits_to_random_models(&mut sq, &[16.0], &[roll]);
        let wounded = sq.model_hps.iter().filter(|h| **h < full).count();
        wounded_max = wounded_max.max(wounded);
    }
    // Uniform spread wounds every man before anyone falls; focus fire keeps it to a few.
    assert!(wounded_max <= 3, "{wounded_max} soldiers wounded at once");
}

// ---- 2 and 6. Suppression on the target --------------------------------------------------

#[test]
fn retail_suppression_bands_and_penalties() {
    let t = SuppressionThresholds::default();
    assert_eq!((t.suppressed_activate, t.suppressed_recover), (0.20, 0.15));
    assert_eq!((t.pin_activate, t.pin_recover), (0.60, 0.50));
    assert_eq!(
        SuppressionState::from_level(0.2),
        SuppressionState::Suppressed
    );
    assert_eq!(SuppressionState::from_level(0.6), SuppressionState::Pinned);
    // The suppressed squad's own fire: x0.25 accuracy, x4 cooldown and reload.
    assert_eq!(SUPPRESSED_ACCURACY_MULT, 0.25);
    assert_eq!(SUPPRESSED_COOLDOWN_MULT, 4.0);
    assert_eq!(RETREAT_RECEIVED_ACCURACY_MULT, 0.4);
}

#[test]
fn incoming_fire_is_halved_on_suppressed_and_quartered_on_pinned_men() {
    let rifle = WeaponStats::default();
    assert_eq!(
        target_suppression_mods(&rifle, SuppressionState::None),
        (1.0, 1.0)
    );
    assert_eq!(
        target_suppression_mods(&rifle, SuppressionState::Suppressed),
        (0.5, 1.0)
    );
    assert_eq!(
        target_suppression_mods(&rifle, SuppressionState::Pinned),
        (0.25, 1.0)
    );
    // Per weapon: the retail PPSh-41 keeps 0.75 / 0.5.
    let ppsh = WeaponStats {
        target_suppressed_acc_mult: 0.75,
        target_pinned_acc_mult: 0.5,
        ..WeaponStats::default()
    };
    assert_eq!(
        target_suppression_mods(&ppsh, SuppressionState::Pinned).0,
        0.5
    );
}

#[test]
fn a_squad_pinned_too_long_is_easy_to_hit_again() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, 0.0);
    hold_all(&mut w);
    w.squads.get_mut(&id).unwrap().suppression = 0.95;
    w.step();
    assert_eq!(pinned_too_long_mult(&w.squads[&id]), 1.0);
    // Keep it pinned for the retail 10 s delay.
    for _ in 0..(11 * SIM_TICK_HZ) {
        w.squads.get_mut(&id).unwrap().suppression = 0.95;
        w.step();
    }
    assert!(w.squads[&id].pinned_secs >= PINNED_TOO_LONG_SECS);
    assert_eq!(
        pinned_too_long_mult(&w.squads[&id]),
        PINNED_TOO_LONG_RECEIVED_ACCURACY_MULT
    );
    w.squads.get_mut(&id).unwrap().suppression = 0.0;
    w.step();
    assert_eq!(w.squads[&id].pinned_secs, 0.0);
}

#[test]
fn a_suppressed_squad_outlives_an_unsuppressed_one() {
    // Identical Conscript squads under the same Grenadier fire; one is held in yellow.
    // Summed over six seeds so the comparison is not one lucky volley.
    let lost = |suppressed: bool, seed: u64| {
        let mut w = SimWorld::from_map_with_setup(
            gameplay_tests::test_map(false),
            ArmyStatsDb::defaults(),
            &MatchSetup {
                seed,
                players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)],
            },
        );
        let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let con = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, gren, 0.0, 0.0);
        put(&mut w, con, 0.0, 22.0);
        w.squads.get_mut(&con).unwrap().hold_fire = true;
        let hp0 = w.squads[&con].total_hp();
        for _ in 0..(15 * SIM_TICK_HZ) {
            if suppressed {
                w.squads.get_mut(&con).unwrap().suppression = 0.35;
            }
            w.step();
        }
        hp0 - w.squads.get(&con).map_or(0.0, |s| s.total_hp())
    };
    let (mut open, mut yellow) = (0.0, 0.0);
    for seed in 1..=6 {
        open += lost(false, seed);
        yellow += lost(true, seed);
    }
    assert!(open > 0.0, "the open squads took fire");
    assert!(
        yellow < open * 0.75,
        "yellow lost {yellow} vs {open} in the open"
    );
}

// ---- 3. Crew sidearms --------------------------------------------------------------------

#[test]
fn crew_sidearms_are_each_armys_retail_weapon() {
    assert_eq!(
        crew_sidearm_weapon(Faction::Soviet).name,
        "mosin_nagant_rifle_weapon_crew_mp"
    );
    assert_eq!(
        crew_sidearm_weapon(Faction::Wehrmacht).name,
        "weapon_crew_&_pioneer_mp40_smg_mp"
    );
    assert_eq!(crew_sidearm_weapon(Faction::Okw).damage, 12.0);
    assert_eq!(crew_sidearm_weapon(Faction::UsForces).cooldown_secs, 4.0);
    assert_eq!(crew_sidearm_weapon(Faction::British).damage, 10.0);
    assert_eq!(team_weapon_gun_servers(SquadRole::MachineGun), 1);
    assert_eq!(team_weapon_gun_servers(SquadRole::AtGun), 2);
    assert_eq!(team_weapon_gun_servers(SquadRole::Mortar), 2);
}

#[test]
fn hmg_crew_shoot_infantry_behind_the_gun() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    put(&mut w, mg, 0.0, 0.0);
    {
        let sq = w.squads.get_mut(&mg).unwrap();
        sq.facing_yaw = 0.0;
        sq.turret_yaw = 0.0;
        sq.setup_progress = 1.0;
        sq.vision_radius = 40.0;
    }
    let spare = crew_sidearm_count(&w.squads[&mg]);
    assert!(spare >= 1, "the MG42 team has spare crew");
    // Conscripts 15 m straight behind the gun's arc.
    let con = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, 0.0, -15.0);
    w.squads.get_mut(&con).unwrap().hold_fire = true;
    let mut crew_shots = Vec::new();
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
        crew_shots.extend(w.last_crew_shots.iter().copied());
    }
    assert!(!crew_shots.is_empty(), "the crew fired their sidearms");
    for s in &crew_shots {
        assert_eq!(s.squad_id, mg);
        assert!(s.crew_model_index >= HMG_GUN_SERVERS, "never the gunner");
        assert!(s.yaw.abs() > 2.5, "toward the rear: yaw {}", s.yaw);
    }
    assert!(w.squads[&mg].crew_aim_yaw.is_some());
}

// ---- 4 and 5. Picked-up guns and recrews ---------------------------------------------------

#[test]
fn retail_setup_and_teardown_by_gun() {
    assert_eq!(
        retail_team_weapon_setup_teardown("m1910_maxim_heavy_machine_gun_squad_mp"),
        Some((3.0, 0.0))
    );
    assert_eq!(
        retail_team_weapon_setup_teardown("mg42_heavy_machine_gun_squad_mp"),
        Some((3.0, 2.5))
    );
    assert_eq!(
        retail_team_weapon_setup_teardown("m2hb_50cal_hmg_squad_mp"),
        Some((2.375, 0.0))
    );
    assert_eq!(
        retail_team_weapon_setup_teardown("pm-82_41_mortar_squad_mp"),
        Some((1.0, 1.9))
    );
    assert_eq!(
        retail_team_weapon_setup_teardown("m1_81mm_mortar_squad_mp"),
        Some((1.0, 2.0))
    );
    assert_eq!(
        retail_team_weapon_setup_teardown("pak40_75mm_at_gun_squad_mp"),
        Some((0.0, 0.0))
    );
    assert_eq!(
        retail_team_weapon_setup_teardown("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp"),
        Some((0.75, 0.0))
    );
}

#[test]
fn a_picked_up_maxim_packs_up_and_redeploys_before_it_fires() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    put(&mut w, mg, 0.0, 0.0);
    hold_all(&mut w);
    {
        let sq = w.squads.get_mut(&mg).unwrap();
        sq.retail_squad = "m1910_maxim_heavy_machine_gun_squad_mp".into();
        sq.setup_progress = 1.0;
        start_pickup_redeploy(sq);
        // Retail Maxim teardown is 0, but a gun just picked up still packs first.
        assert!(sq.packup_timer_secs >= PICKUP_REDEPLOY_MIN_SECS);
        assert_eq!(sq.setup_progress, 0.0);
        assert!(!sq.is_deployed());
    }
    steps(&mut w, PICKUP_REDEPLOY_MIN_SECS + 0.25);
    assert!(w.squads[&mg].setup_progress < 1.0, "still deploying");
    // Retail setup 3 s.
    steps(&mut w, 3.25);
    assert!(w.squads[&mg].is_deployed());
    assert!(!w.squads[&mg].pickup_redeploy);
}

#[test]
fn recrewing_a_dropped_gun_hands_over_the_donors_and_their_health() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, 0.0, 0.0);
    hold_all(&mut w);
    // Wound two conscripts so the handed-over health is visible.
    {
        let sq = w.squads.get_mut(&con).unwrap();
        let n = sq.model_hps.len();
        sq.model_hps[n - 1] = 21.0;
        sq.model_hps[n - 2] = 33.0;
    }
    let donor_models = w.squads[&con].models;
    w.dropped_weapons.push(DroppedWeapon {
        id: 7001,
        role: SquadRole::MachineGun,
        faction: Faction::Soviet,
        x: 2.0,
        z: 0.0,
        hp: DECREWED_WEAPON_HP,
        max_hp: DECREWED_WEAPON_HP,
        yaw: 0.0,
        display_name: "Maxim".into(),
        weapon: None,
        retail_squad: "m1910_maxim_heavy_machine_gun_squad_mp".into(),
    });
    w.apply_commands(
        0,
        &[SimCommand::RecrewWeapon {
            squad_id: con,
            drop_id: 7001,
        }],
    );
    let mut transfers = Vec::new();
    let mut donors = Vec::new();
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        transfers.extend(w.last_recrew_transfers.iter().copied());
        donors.extend(w.last_recrewed_donor_ids.iter().copied());
        if !transfers.is_empty() {
            break;
        }
    }
    let t = transfers.first().copied().expect("the gun was recrewed");
    assert_eq!(t.donor, con);
    let crew = &w.squads[&t.crew];
    assert_eq!(crew.role, SquadRole::MachineGun);
    assert!(
        crew.model_hps
            .iter()
            .any(|h| (*h - 21.0).abs() < 0.01 || (*h - 33.0).abs() < 0.01),
        "wounded soldiers stay wounded: {:?}",
        crew.model_hps
    );
    assert!(!crew.is_deployed(), "the recrewed gun must deploy first");
    if t.models >= donor_models {
        assert!(t.donor_consumed && donors.contains(&con));
    } else {
        assert!(
            w.squads.contains_key(&con),
            "the rest of the donor squad lives on"
        );
    }
}

// ---- 7. Rally points ---------------------------------------------------------------------

#[test]
fn building_rally_points_are_owned_clamped_and_followed() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .map(|b| b.id)
        .unwrap();
    // The enemy cannot set it.
    w.apply_commands(
        1,
        &[SimCommand::SetBuildingRallyPoint {
            building_id: hq,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert_eq!(
        w.buildings.iter().find(|b| b.id == hq).unwrap().rally_point,
        None
    );
    // Off the map: clamped inside.
    w.apply_commands(
        0,
        &[SimCommand::SetBuildingRallyPoint {
            building_id: hq,
            x: 1.0e6,
            z: 0.0,
        }],
    );
    let rp = w
        .buildings
        .iter()
        .find(|b| b.id == hq)
        .unwrap()
        .rally_point
        .unwrap();
    assert!(rp.0 < w.playable_width * 0.5, "{rp:?}");
    // NaN refused.
    assert!(!w.set_building_rally_point(0, hq, f32::NAN, 0.0));
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let (rx, rz) = (hx + 20.0, hz + 6.0);
    w.apply_commands(
        0,
        &[SimCommand::SetBuildingRallyPoint {
            building_id: hq,
            x: rx,
            z: rz,
        }],
    );
    let before: Vec<SquadId> = w.squads.keys().copied().collect();
    w.apply_commands(
        0,
        &[SimCommand::Produce {
            role: SquadRole::Pioneer,
        }],
    );
    steps(&mut w, 60.0);
    let fresh = w
        .squads
        .values()
        .find(|s| s.owner == 0 && !before.contains(&s.id))
        .expect("trained");
    assert!(
        dist_sq(fresh.x, fresh.z, rx, rz) < 6.0 * 6.0,
        "walked to the rally point: ({}, {})",
        fresh.x,
        fresh.z
    );
}

// ---- 8. Guards and Penal weapon buttons -------------------------------------------------

fn roster(w: &mut SimWorld, pid: PlayerId, sbps: &str) -> SquadId {
    let bp = match roster_unit(sbps) {
        Some(unit) => w.stats.roster_blueprint(unit),
        // Commander call-in squads (Guards) come from their doctrine blueprint.
        None => w
            .stats
            .doctrine_unit(&format!(
                "attrib/sbps/races/soviet/soldiers/troops/{sbps}.rgd"
            ))
            .cloned()
            .expect(sbps),
    };
    let id = w.spawn_blueprint(pid, bp).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    if sq.retail_squad.is_empty() {
        sq.retail_squad = sbps.to_string();
    }
    id
}

fn buttons(w: &SimWorld, id: SquadId) -> Vec<String> {
    w.squad_retail_upgrades(id)
        .into_iter()
        .map(|u| u.spec.stem)
        .collect()
}

#[test]
fn guards_hide_the_ptrs_they_carry_and_the_single_dp28_until_a_drop() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let g = roster(&mut w, 0, "guards_troops_mp");
    let b = buttons(&w, g);
    assert!(
        !b.iter().any(|s| s.starts_with("guard_ptrs_package")),
        "{b:?}"
    );
    assert!(
        !b.iter().any(|s| s == "guard_dp-28_lmg_package_1_mp"),
        "{b:?}"
    );
    assert!(b.iter().any(|s| s == "guard_dp-28_lmg_package_mp"), "{b:?}");
    // The hidden single-PTRS buy is refused by command too.
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::PurchaseSquadKitUpgrade {
            squad_id: g,
            upgrade_stem: "guard_ptrs_package_1_mp".into(),
        }],
    );
    assert_eq!(w.players[0].resources.munitions, mun);
}

#[test]
fn a_dropped_ptrs_offers_the_single_rebuy() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let g = roster(&mut w, 0, "guards_troops_mp");
    let kit = w.squad_kit(&w.squads[&g]).cloned().unwrap();
    let single = kit
        .upgrades
        .iter()
        .find(|u| u.stem == "guard_ptrs_package_1_mp")
        .unwrap()
        .clone();
    let pair = kit
        .upgrades
        .iter()
        .find(|u| u.stem == "guard_ptrs_package_2_mp")
        .unwrap()
        .clone();
    let mut sq = w.squads[&g].clone();
    let name = stats::retail_slot_weapon(&pair.weapon_stem).unwrap().name;
    sq.slot_weapons.retain(|s| s.weapon.name != name);
    assert!(
        !SimWorld::kit_upgrade_hidden(&sq, &kit, &pair),
        "none carried: the pair shows"
    );
    assert!(SimWorld::kit_upgrade_hidden(&sq, &kit, &single));
    sq.slot_weapons.push(SlotWeapon {
        upgrade: None,
        commander_upgrade: None,
        weapon: stats::retail_slot_weapon(&pair.weapon_stem).unwrap(),
        carriers: 1,
        cooldown_secs: 0.0,
        mag_remaining: 1,
        fixed: false,
        item_slots: 0,
    });
    assert!(SimWorld::kit_upgrade_hidden(&sq, &kit, &pair));
    assert!(
        !SimWorld::kit_upgrade_hidden(&sq, &kit, &single),
        "one left: the rebuy shows"
    );
}

#[test]
fn slot_weapons_drop_with_their_carriers() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let g = roster(&mut w, 0, "guards_troops_mp");
    put(&mut w, g, 0.0, 0.0);
    hold_all(&mut w);
    let carried = |w: &SimWorld| {
        w.squads[&g]
            .slot_weapons
            .iter()
            .map(|s| s.carriers)
            .sum::<u32>()
    };
    let start = carried(&w);
    // Kill soldiers until only the weapons' carriers could be left.
    for _ in 0..4 {
        let sq = w.squads.get_mut(&g).unwrap();
        let last = sq.model_hps.len() - 1;
        kill_model_at(sq, last);
        w.step();
    }
    let sq = &w.squads[&g];
    assert!(carried(&w) <= sq.models, "never more weapons than men");
    assert!(carried(&w) <= start);
}

// ---- 9. Molotov --------------------------------------------------------------------------

#[test]
fn molotov_uses_its_base_range_and_walks_into_it() {
    assert_eq!(MOLOTOV_THROW_RANGE_M, 15.0);
    assert!(molotov_windup_secs(0) > molotov_windup_secs(MOLOTOV_VET_RANK));
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.players[0].unlocked_molotov = true;
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, 0.0, 0.0);
    hold_all(&mut w);
    w.apply_commands(
        0,
        &[SimCommand::ThrowGrenade {
            squad_id: con,
            x: 0.0,
            z: 30.0,
        }],
    );
    let sq = &w.squads[&con];
    assert!(
        sq.pending_throw.is_none(),
        "30 m is out of reach: no throw from here"
    );
    assert!(
        sq.target_pos.is_some() || !sq.waypoints.is_empty(),
        "walks toward the target"
    );
    assert!(
        matches!(
            sq.order_queue.front(),
            Some(SimCommand::ThrowGrenade { .. })
        ),
        "throws once in range"
    );
}

// ---- 10. Houses block everyone on foot ---------------------------------------------------

#[test]
fn an_at_gun_walks_around_a_house_not_through_it() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    w.world_buildings.push(WorldBuilding {
        id: 9350,
        entity_id: 9350,
        x: 0.0,
        z: 10.0,
        radius: 6.0,
        hp: 1000.0,
        max_hp: 1000.0,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 5.0,
        half_d: 3.5,
        ..Default::default()
    });
    let at = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    put(&mut w, at, 0.0, -5.0);
    hold_all(&mut w);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: at,
            x: 0.0,
            z: 25.0,
            facing: None,
        }],
    );
    let house = w
        .world_buildings
        .iter()
        .find(|b| b.id == 9350)
        .unwrap()
        .clone();
    for _ in 0..(40 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&at];
        assert!(
            !house.footprint_contains(sq.x, sq.z, -0.5),
            "inside the house at ({:.1}, {:.1})",
            sq.x,
            sq.z
        );
    }
    let sq = &w.squads[&at];
    assert!(sq.z > 15.0, "got past the house (z {:.1})", sq.z);
}

#[test]
fn the_house_a_squad_garrisons_stays_open_to_it() {
    let structures = vec![(50.0, 50.0, 3.0)];
    let houses = vec![(1, 0.0, 0.0, 2.0), (2, 10.0, 0.0, 2.0)];
    assert_eq!(foot_discs(&structures, &houses, None).len(), 3);
    let open = foot_discs(&structures, &houses, Some(1));
    assert_eq!(open.len(), 2);
    assert!(!open.iter().any(|d| d.0 == 0.0 && d.1 == 0.0));
}

// ---- 11. Moving fire ---------------------------------------------------------------------

#[test]
fn infantry_fire_only_forward_on_the_move() {
    assert!((vehicles::vehicle_facing::MOVING_FIRE_HALF_ARC_RAD - std::f32::consts::FRAC_PI_4).abs() < 1e-6);
    const { assert!(vehicles::vehicle_facing::MOVING_FIRE_HALF_ARC_RAD < std::f32::consts::FRAC_PI_2) };
}

// ---- 12. Decrewed guns -------------------------------------------------------------------

#[test]
fn decrewed_guns_have_retail_health_and_shrug_off_rifles() {
    assert_eq!(decrewed_weapon_max_hp("pak40_75mm_at_gun_squad_mp"), 350.0);
    assert_eq!(
        decrewed_weapon_max_hp("m1937_53-k_45mm_at_gun_squad_mp"),
        230.0
    );
    assert_eq!(DECREWED_WEAPON_ARMOR, 70.0);
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.dropped_weapons.push(DroppedWeapon {
        id: 7100,
        role: SquadRole::AtGun,
        faction: Faction::Wehrmacht,
        x: 0.0,
        z: 15.0,
        hp: 350.0,
        max_hp: 350.0,
        yaw: 0.0,
        display_name: "PaK 40".into(),
        weapon: None,
        retail_squad: "pak40_75mm_at_gun_squad_mp".into(),
    });
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, 0.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::AttackDrop {
            squad_id: con,
            drop_id: 7100,
        }],
    );
    steps(&mut w, 20.0);
    let hp = w
        .dropped_weapons
        .iter()
        .find(|d| d.id == 7100)
        .map_or(0.0, |d| d.hp);
    assert!(hp > 300.0, "rifles barely scratch armor 70: {hp}");
}

// ---- 13. Fog sources ---------------------------------------------------------------------

#[test]
fn retail_static_sight_radii() {
    assert_eq!(HQ_VISION_M, 35.0);
    assert_eq!(POINT_VISION_M, 5.0);
    assert_eq!(CACHE_VISION_M, 10.0);
    assert_eq!(MG_NEST_VISION_M, 45.0);
    assert_eq!(
        field_defense_vision_m(FieldDefenseKind::MortarPit),
        Some(MORTAR_EMPLACEMENT_VISION_M)
    );
    assert_eq!(
        field_defense_vision_m(FieldDefenseKind::Pak43),
        Some(EMPLACEMENT_VISION_M)
    );
    assert_eq!(field_defense_vision_m(FieldDefenseKind::Sandbags), None);
}

#[test]
fn owned_points_and_buildings_light_the_fog_for_their_team_only() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let i = 0;
    let (px, pz) = (w.points[i].x, w.points[i].z);
    w.points[i].owner_team = Some(0);
    assert!(w.is_point_visible_to_team(0, px + 3.0, pz));
    assert!(!w.static_vision_reaches(0, px + POINT_VISION_M + 3.0, pz));
    assert!(!w.static_vision_reaches(1, px + 3.0, pz));
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    assert!(w.is_point_visible_to_team(0, hx + 30.0, hz));
}

// ---- 14. The AI saves for tech and tanks ---------------------------------------------------

#[test]
fn the_ai_saves_for_its_next_tech_step_then_for_tanks() {
    let w = duel(Faction::Wehrmacht, Faction::Soviet);
    let mut obs = w.observe(0);
    let barracks = building_cost_for_faction(Faction::Wehrmacht, BuildingKind::Barracks);
    assert_eq!(crate::ai::savings_goal(&obs), (barracks.0, 0.0, barracks.1));
    obs.built_structures.push(BuildingKind::Barracks);
    assert_eq!(
        crate::ai::savings_goal(&obs),
        FactionTech::BattlePhase1.cost()
    );
    obs.faction_techs.push(FactionTech::BattlePhase1);
    obs.built_structures.push(BuildingKind::SupportDepot);
    assert_eq!(
        crate::ai::savings_goal(&obs),
        FactionTech::BattlePhase2.cost()
    );
    for kind in [BuildingKind::MotorPool, BuildingKind::TankDepot] {
        obs.built_structures.push(kind);
    }
    obs.faction_techs
        .extend([FactionTech::BattlePhase2, FactionTech::BattlePhase3]);
    assert_eq!(crate::ai::savings_goal(&obs), crate::ai::AI_TANK_SAVINGS);
}

#[test]
fn queued_units_are_in_the_ai_observation() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    w.apply_commands(
        0,
        &[SimCommand::Produce {
            role: SquadRole::Pioneer,
        }],
    );
    let obs = w.observe(0);
    assert!(
        obs.queued_roles.contains(&SquadRole::Pioneer),
        "{:?}",
        obs.queued_roles
    );
}

// ---- 15. Caches and demolition charges ----------------------------------------------------

#[test]
fn a_finished_cache_turns_rifle_fire_with_armor_9() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::Soviet,
        kind: FieldDefenseKind::FuelCache,
        x: 0.0,
        z: 0.0,
        yaw: 0.0,
        hp: RESOURCE_CACHE_HP,
        max_hp: RESOURCE_CACHE_HP,
        build_progress: 1.0,
        build_time_secs: 80.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    let rifle = WeaponStats {
        pen_near: 1.0,
        pen_mid: 1.0,
        pen_far: 1.0,
        ..WeaponStats::default()
    };
    let mult = w.field_defense_pen_mult(id, &rifle, 10.0);
    assert!(
        (mult - 1.0 / RESOURCE_CACHE_BUILT_ARMOR).abs() < 1e-4,
        "{mult}"
    );
    let cannon = WeaponStats {
        pen_near: 120.0,
        pen_mid: 110.0,
        pen_far: 100.0,
        ..WeaponStats::default()
    };
    assert_eq!(w.field_defense_pen_mult(id, &cannon, 10.0), 1.0);
    w.field_defenses.last_mut().unwrap().build_progress = 0.5;
    assert_eq!(
        w.field_defense_pen_mult(id, &rifle, 10.0),
        1.0,
        "unbuilt: armor 0"
    );
}

fn kit_squad(
    w: &mut SimWorld,
    pid: PlayerId,
    role: SquadRole,
    sbps: &str,
    x: f32,
    z: f32,
) -> SquadId {
    let id = w.spawn_squad(pid, role).unwrap();
    put(w, id, x, z);
    w.squads.get_mut(&id).unwrap().retail_squad = sbps.into();
    id
}

fn plant(w: &mut SimWorld, eng: SquadId, at: (f32, f32)) {
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: eng,
            ability_stem: "engineer_demo_mp".into(),
            target_x: at.0,
            target_z: at.1,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
}

#[test]
fn a_demolition_charge_takes_ten_seconds_to_plant() {
    assert_eq!(DEMO_CHARGE_PLANT_SECS, 10.0);
    assert_eq!(
        demo_charge_plant_secs("paratrooper_timed_demo_mp"),
        PARATROOPER_DEMO_PLANT_SECS
    );
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let eng = kit_squad(
        &mut w,
        0,
        SquadRole::Pioneer,
        "combat_engineer_squad_mp",
        0.0,
        0.0,
    );
    hold_all(&mut w);
    plant(&mut w, eng, (3.0, 0.0));
    assert_eq!(w.demo_charges.len(), 1);
    let id = w.demo_charges[0].id;
    assert_eq!(w.demo_charge_build_progress(id), 0.0);
    steps(&mut w, 5.0);
    let p = w.demo_charge_build_progress(id);
    assert!((0.4..0.6).contains(&p), "half planted: {p}");
    assert!(!w.detonate_demo_charge(0, id), "not armed while planting");
    steps(&mut w, 5.25);
    assert_eq!(w.demo_charge_build_progress(id), 1.0);
    assert!(w.demo_charges[0].is_armed());
}

#[test]
fn walking_off_interrupts_the_planting() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let eng = kit_squad(
        &mut w,
        0,
        SquadRole::Pioneer,
        "combat_engineer_squad_mp",
        0.0,
        0.0,
    );
    hold_all(&mut w);
    plant(&mut w, eng, (3.0, 0.0));
    assert_eq!(w.demo_charges.len(), 1);
    steps(&mut w, 2.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: eng,
            x: -30.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 1.0);
    assert!(w.demo_charges.is_empty(), "the planting stopped");
}

// ---- 16. T-70 against walls ----------------------------------------------------------------

#[test]
fn the_t70_cannot_crush_brick_or_concrete_walls() {
    use poz2_map::CrushTier;
    let t70 = retail_vehicle_crush_tier("t-70m_mp", "T-70");
    assert_eq!(t70, CrushTier::Light, "retail `crush_light`");
    let (brick, _) = poz2_map::crush_profile_for_prop("brick_m_01", None);
    assert_eq!(brick, CrushTier::Medium);
    assert!(!brick.crushed_by(t70));
    assert!(brick.crushed_by(retail_vehicle_crush_tier("t_34_76_squad_mp", "")));
}
