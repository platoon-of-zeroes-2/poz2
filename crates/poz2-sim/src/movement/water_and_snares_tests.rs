//! Milestone 79 lane A (BUG-444 to BUG-455): one or more tests per playtest fix.
use poz2_map::portable_math::PortableMath;
use crate::gameplay_tests::{place, test_map, test_world};
use crate::*;
use crate::abilities::at_snares::{snare_deflection_damage_mult, SNARE_DEFLECTION_DAMAGE};
use crate::base::usf_base::{on_usf_base_ring, USF_INNER_PILLBOXES};
use crate::combat::suppression::{
    immune_to_suppression, received_suppression_state_mult, RETREAT_RECEIVED_SUPPRESSION_MULT,
};
use crate::combat::team_weapon_pack_up::team_weapon_holds_for_pack_up;
use crate::cover::cover_seats::{
    is_tiny_nudge, SEAT_HYSTERESIS_M, SEPARATION_DEADZONE_M, TINY_MOVE_FACING_M,
};
use crate::vehicles::vehicle_criticals::OPTICS_DAMAGED_SECS;
use crate::vehicles::vehicle_facing::casemate_fire_cone_rad;
use poz2_map::{WaterDepthClass, WaterMark};

fn steps(w: &mut SimWorld, ticks: u32) {
    for _ in 0..ticks {
        w.step();
    }
}

fn secs(s: f32) -> u32 {
    (s / SIM_DT).round() as u32
}

fn world_of(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 79,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 5000;
    }
    w
}

/// The test map with a river south of the bases: deep (ground 9.0 m) south of z = -60, a
/// shallow ford (9.6 m) from -60 to -40, dry (11 m) north of it. Water plane 10 m.
pub(crate) fn ford_world() -> SimWorld {
    let mut map = test_map(false);
    map.vfs_base = "m79-ford-world".into();
    let (vw, vh) = (129usize, 129usize);
    let mut heights = vec![11.0f32; vw * vh];
    for z in 0..vh {
        let wz = -128.0 + z as f32 * 2.0;
        for x in 0..vw {
            heights[z * vw + x] = if wz < -60.0 {
                9.0
            } else if wz < -40.0 {
                9.6
            } else {
                11.0
            };
        }
    }
    map.heightfield = poz2_map::Heightfield {
        width: vw,
        height: vh,
        cell_size: 2.0,
        heights,
        min_height: 9.0,
        max_height: 11.0,
    };
    map.set_water_marks(vec![WaterMark {
        x: 0.0,
        y: 10.0,
        z: -90.0,
    }]);
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 79,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    for p in &mut w.players {
        p.popcap_max = 5000;
    }
    w
}

fn ord_move(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    let owner = w.squads[&id].owner;
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: None,
        }],
    );
}

// ---- BUG-444 / BUG-445: water --------------------------------------------------------

/// BUG-444: a squad standing in the ford is on red (Negative) cover; on the dry bank it is
/// not. The ford is open to infantry.
#[test]
fn m79_shallow_ford_is_red_cover_for_infantry() {
    let mut w = ford_world();
    assert_eq!(w.map().water_class_at(0.0, -50.0), WaterDepthClass::Shallow);
    assert!(w.negative_cover_at(0.0, -50.0), "the ford is red cover");
    assert!(!w.negative_cover_at(0.0, -20.0), "the bank is open ground");
    assert!(!w.nav.is_blocked_world(0.0, -50.0), "infantry wade the ford");
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, 0.0, -50.0);
    steps(&mut w, 8);
    let sq = &w.squads[&inf];
    assert_eq!(sq.cover, CoverLevel::Open);
    assert!(sq.negative_cover, "a squad in shallow water takes red cover");
    let dry = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, dry, 20.0, -20.0);
    steps(&mut w, 8);
    assert!(!w.squads[&dry].negative_cover);
}

/// BUG-445: deep water is closed to every agent in the nav grid.
#[test]
fn m79_deep_water_is_closed_in_the_nav_grid() {
    let w = ford_world();
    assert!(w.map().is_deep_water(0.0, -80.0));
    for agent in [
        NavAgent::Infantry,
        NavAgent::Wheeled,
        NavAgent::LightTracked,
        NavAgent::tracked_for(poz2_map::CrushTier::Heavy),
    ] {
        assert!(
            w.nav.is_blocked_world_for(0.0, -80.0, agent),
            "{agent:?} may not enter deep water"
        );
        assert!(!w.nav.is_blocked_world_for(0.0, -20.0, agent), "{agent:?} on the bank");
    }
}

/// BUG-445: an infantry squad and a tank ordered into the deep pool never stand in it.
#[test]
fn m79_no_unit_walks_or_drives_into_deep_water() {
    let mut w = ford_world();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    place(&mut w, inf, -10.0, -45.0);
    place(&mut w, tank, 10.0, -30.0);
    // They are enemies: this is a walk, not a fight.
    for id in [inf, tank] {
        w.squads.get_mut(&id).unwrap().hold_fire = true;
    }
    ord_move(&mut w, inf, -10.0, -100.0);
    ord_move(&mut w, tank, 10.0, -100.0);
    for _ in 0..secs(30.0) {
        w.step();
        for id in [inf, tank] {
            let s = &w.squads[&id];
            assert!(
                !w.map().is_deep_water(s.x, s.z),
                "{:?} in deep water at ({:.1}, {:.1})",
                s.role,
                s.x,
                s.z
            );
        }
    }
}

/// BUG-445: a squad shoved into deep water (a vault, a push-out) is put back on dry ground
/// the same tick.
#[test]
fn m79_a_squad_pushed_into_deep_water_comes_straight_back() {
    let mut w = ford_world();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, 0.0, -45.0);
    steps(&mut w, 4);
    if let Some(s) = w.squads.get_mut(&inf) {
        s.z = -85.0;
    }
    w.step();
    let s = &w.squads[&inf];
    assert!(!w.map().is_deep_water(s.x, s.z), "back at ({:.1}, {:.1})", s.x, s.z);
    assert!(s.z > -61.0, "back on the ford or the bank: {:.1}", s.z);
}

// ---- BUG-446: retreat ----------------------------------------------------------------

/// BUG-446: a retreating squad takes no suppression (retail `squad_retreat_ext`
/// `received_suppression_squad_modifier` x0); its received accuracy stays x0.4.
#[test]
fn m79_retreating_squads_take_no_suppression() {
    let mut w = test_world();
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tick = w.tick;
    {
        let s = w.squads.get_mut(&a).unwrap();
        s.retreating = true;
        s.receive_suppression(0.5, tick);
        assert_eq!(s.suppression, 0.0, "retreating: x0");
        assert_eq!(received_suppression_state_mult(s), RETREAT_RECEIVED_SUPPRESSION_MULT);
    }
    {
        let s = w.squads.get_mut(&b).unwrap();
        s.receive_suppression(0.5, tick);
        assert!(s.suppression > 0.0, "standing: suppressed");
    }
    let weapon = w.squads[&b].weapon.clone();
    let retreating = w.squads[&a].clone();
    let fresh_level = retreating.suppression;
    crate::combat::suppression::burst_suppression_on(&retreating, &weapon, 0.05, 6);
    assert_eq!(retreating.suppression, fresh_level);
    assert!((RETREAT_RECEIVED_ACCURACY_MULT - 0.4).abs() < 1e-6);
}

/// BUG-446: the retail retreat modifiers, read from the live archive when it is installed.
#[test]
fn live_m79_retreat_modifiers_match_squad_retreat_ext() {
    use poz2_rgd::RgdValue;
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for path in [
        "attrib/sbps/races/aef/soldiers/riflemen_squad/riflemen_squad_mp.rgd",
        "attrib/sbps/races/soviet/soldiers/conscript_squad/conscript_squad_mp.rgd",
    ] {
        let f = l.rgd(path);
        let ext = f
            .root
            .get("squad_retreat_ext")
            .and_then(RgdValue::as_table)
            .expect("squad_retreat_ext");
        let m = |k: &str| {
            ext.get_path(&["modifiers", k, "value"])
                .and_then(RgdValue::as_f32)
                .unwrap_or_else(|| panic!("{path}: {k}"))
        };
        assert!((m("received_accuracy_modifier") - RETREAT_RECEIVED_ACCURACY_MULT).abs() < 1e-4);
        assert!(
            (m("received_suppression_squad_modifier") - RETREAT_RECEIVED_SUPPRESSION_MULT).abs()
                < 1e-6
        );
        // No received damage, target size or blast modifier: those stay x1 on retreat.
        for absent in [
            "received_damage_modifier",
            "target_size_modifier",
            "received_explosion_damage_modifier",
        ] {
            assert!(ext.get_path(&["modifiers", absent]).is_none(), "{path}: {absent}");
        }
    }
}

// ---- BUG-447: AT guns ----------------------------------------------------------------

/// BUG-447: every AT gun crew is immune to suppression, however it gets there.
#[test]
fn m79_at_guns_are_never_suppressed() {
    let mut w = test_world();
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    place(&mut w, gun, -40.0, 10.0);
    place(&mut w, mg, -40.0, -10.0);
    let tick = w.tick;
    w.squads.get_mut(&gun).unwrap().receive_suppression(1.0, tick);
    w.squads.get_mut(&mg).unwrap().receive_suppression(0.3, tick);
    assert_eq!(w.squads[&gun].suppression, 0.0);
    assert!(w.squads[&mg].suppression > 0.0, "HMG crews still can be suppressed");
    assert!(immune_to_suppression(&w.squads[&gun]));
    // Set straight on it (an ability, an old path): gone the next tick.
    w.squads.get_mut(&gun).unwrap().suppression = 1.0;
    w.step();
    assert_eq!(w.squads[&gun].suppression, 0.0);
    assert!(!w.squads[&gun].is_pinned());
}

fn deployed_gun(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    place(w, gun, x, z);
    let s = w.squads.get_mut(&gun).unwrap();
    s.setup_progress = 1.0;
    s.packup_timer_secs = 0.0;
    gun
}

fn ticks_before_rolling(w: &mut SimWorld, gun: SquadId) -> u32 {
    let start = (w.squads[&gun].x, w.squads[&gun].z);
    for t in 0..secs(10.0) {
        w.step();
        let s = &w.squads[&gun];
        if dist_sq(s.x, s.z, start.0, start.1) > 0.01 {
            return t;
        }
    }
    u32::MAX
}

/// BUG-447: a set-up AT gun lifts its trails for its whole teardown before the carriage
/// moves an inch.
#[test]
fn m79_at_gun_packs_up_fully_before_it_moves() {
    let mut w = test_world();
    let gun = deployed_gun(&mut w, -40.0, 10.0);
    let teardown = crate::combat::team_weapon_crews::team_weapon_teardown_secs(&w.squads[&gun]);
    assert!(teardown >= 1.0, "towed guns lift their trails: {teardown} s");
    ord_move(&mut w, gun, -40.0, 40.0);
    assert!(w.squads[&gun].packup_timer_secs > 0.0);
    let t = ticks_before_rolling(&mut w, gun);
    assert!(
        t as f32 * SIM_DT >= teardown - SIM_DT,
        "rolled after {:.2} s of a {teardown:.2} s pack-up",
        t as f32 * SIM_DT
    );
    assert!(t != u32::MAX, "it does leave");
}

/// BUG-447: a gun with its trails only half down lifts them too; it used to drive off at
/// once.
#[test]
fn m79_half_set_up_at_gun_still_lifts_its_trails() {
    let mut w = test_world();
    let gun = deployed_gun(&mut w, -40.0, 10.0);
    w.squads.get_mut(&gun).unwrap().setup_progress = 0.5;
    let teardown = crate::combat::team_weapon_crews::team_weapon_teardown_secs(&w.squads[&gun]);
    ord_move(&mut w, gun, -40.0, 40.0);
    let t = ticks_before_rolling(&mut w, gun);
    assert!(
        t as f32 * SIM_DT >= teardown * 0.5 - SIM_DT,
        "rolled after {:.2} s",
        t as f32 * SIM_DT
    );
    // Any path that hands it a goal without starting the pack-up is caught at the gate.
    let gun2 = deployed_gun(&mut w, -30.0, 10.0);
    let s = w.squads.get_mut(&gun2).unwrap();
    s.target_pos = Some((-30.0, 40.0));
    assert!(team_weapon_holds_for_pack_up(s));
    assert!(s.packup_timer_secs > 0.0 && s.setup_progress == 0.0);
}

/// BUG-447: the OKW's Raketenwerfer is an AT gun too: never suppressed. It has no trails
/// (retail `teardown` 0, no `antitank_guns.rga` lift), so it may run at once; every towed
/// gun with trails packs up first (above).
#[test]
fn m79_raketenwerfer_is_immune_and_has_no_trails_to_lift() {
    let mut w = world_of(Faction::Okw, Faction::Soviet);
    let rw = deployed_gun(&mut w, -30.0, 10.0);
    assert!(w.squads[&rw].retail_squad.starts_with("raketenwerfer"));
    let tick = w.tick;
    w.squads.get_mut(&rw).unwrap().receive_suppression(1.0, tick);
    assert_eq!(w.squads[&rw].suppression, 0.0, "never suppressed");
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: rw }]);
    assert!(w.squads[&rw].retreating);
    assert_eq!(w.squads[&rw].packup_timer_secs, 0.0, "no trails to lift");
}

// ---- BUG-448: snares -----------------------------------------------------------------

/// BUG-448: a snare wound up on a tank that drives on during the wind-up still hits it
/// (it homes); only penetration decides.
#[test]
fn m79_released_snare_homes_on_a_tank_that_drove_on() {
    let mut w = world_of(Faction::Soviet, Faction::Wehrmacht);
    w.players[0].unlocked_at_grenade = true;
    let thrower = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    place(&mut w, thrower, 0.0, 0.0);
    place(&mut w, tank, 12.0, 0.0);
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.armor_front = 1.0;
        t.armor_rear = 1.0;
    }
    let hp = w.squads[&tank].total_hp();
    w.apply_commands(
        0,
        &[SimCommand::ThrowAtGrenade {
            squad_id: thrower,
            x: 12.0,
            z: 0.0,
        }],
    );
    // The tank drives on past the 15 m cast range while the arm swings.
    place(&mut w, tank, 18.0, 0.0);
    w.finish_snare_windups();
    assert!(w.squads[&thrower].at_grenade_cooldown_ticks > 0, "thrown");
    assert!(w.squads[&tank].total_hp() < hp, "the snare hit the hull");
}

/// BUG-448: the retail deflection damage of the snare weapons.
#[test]
fn m79_deflected_snares_land_their_retail_deflection_damage() {
    assert!((snare_deflection_damage_mult("panzerfaust_atw_mp") - 0.45).abs() < 1e-6);
    assert!((snare_deflection_damage_mult("rpg_43_anti_tank_grenade_mp") - 0.8).abs() < 1e-6);
    assert_eq!(
        snare_deflection_damage_mult("grenadier_kar_98k_antitank_rifle_grenade_mp"),
        0.0
    );
    for snare in crate::stats::RETAIL_AT_SNARES {
        assert!(
            SNARE_DEFLECTION_DAMAGE.iter().any(|(w, _)| *w == snare.weapon),
            "{} has no deflection row",
            snare.weapon
        );
    }
}

// ---- BUG-449: casemates --------------------------------------------------------------

fn casemate(w: &mut SimWorld, stem: &str, name: &str) -> Squad {
    let id = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let mut s = w.squads[&id].clone();
    s.retail_squad = stem.into();
    s.display_name = name.into();
    s.facing_yaw = 0.0;
    s.turret_yaw = 0.0;
    s.target_pos = None;
    s.waypoints.clear();
    s
}

/// BUG-449: every listed turretless vehicle has a narrow forward arc.
#[test]
fn m79_every_casemate_has_a_narrow_forward_arc() {
    let mut w = test_world();
    for (stem, name, deg) in [
        ("stug_iii_squad_mp", "StuG III G", 15.0),
        ("stug_iii_e_squad_mp", "StuG III E", 15.0),
        ("jagdpanzer_tank_destroyer_squad_mp", "Jagdpanzer IV", 15.0),
        ("jagdtiger_td_squad_mp", "Jagdtiger", 8.0),
        ("elefant_squad_mp", "Elefant", 15.0),
        ("su-76m_mp", "SU-76M", 5.0),
        ("su-85_mp", "SU-85", 15.0),
        ("isu-152_squad_mp", "ISU-152", 15.0),
    ] {
        let s = casemate(&mut w, stem, name);
        let half = crate::vehicles::vehicle_facing::vehicle_casemate_half_arc_rad(&s).expect(stem);
        assert!((half.to_degrees() - deg).abs() < 0.01, "{stem}: {}", half.to_degrees());
    }
}

/// BUG-449: a StuG with a target abeam turns its hull before it fires; it never fires with
/// the target outside its 15° arc plus the 5° fire cone, and never fires on the move.
#[test]
fn m79_casemate_turns_its_hull_and_never_fires_sideways() {
    let mut w = test_world();
    let mut s = casemate(&mut w, "stug_iii_squad_mp", "StuG III G");
    let half = crate::vehicles::vehicle_facing::vehicle_casemate_half_arc_rad(&s).unwrap();
    let target = std::f32::consts::FRAC_PI_2;
    let mut fired = false;
    for _ in 0..200 {
        if crate::vehicles::vehicle_facing::aim_vehicle_gun(&mut s, target) {
            let off = wrap_angle(target - s.facing_yaw).abs();
            assert!(off <= half + casemate_fire_cone_rad() + 1e-3, "fired {off} rad off");
            assert!(wrap_angle(s.turret_yaw - s.facing_yaw).abs() <= half + 1e-4);
            fired = true;
            break;
        }
        assert!(wrap_angle(s.turret_yaw - s.facing_yaw).abs() <= half + 1e-4);
    }
    assert!(fired, "the hull came round and the gun bore");
    // On the move it cannot swing the hull: a target behind is never engaged.
    let mut m = casemate(&mut w, "su-85_mp", "SU-85");
    m.target_pos = Some((0.0, 50.0));
    for _ in 0..100 {
        assert!(!crate::vehicles::vehicle_facing::aim_vehicle_gun(&mut m, std::f32::consts::PI));
    }
}

// ---- BUG-450: optics -----------------------------------------------------------------

/// BUG-450: damaged optics clear by themselves after 5 s; routine penetrations never
/// damage them.
#[test]
fn m79_optics_damage_is_temporary_and_only_from_special_hits() {
    let mut w = test_world();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    place(&mut w, tank, 60.0, 40.0);
    for roll in [0.0, 0.16, 0.18, 0.5] {
        w.roll_vehicle_criticals(tank, 0.1, roll);
        assert!(!w.squads[&tank].optics_damaged, "a routine penetration roll {roll}");
        assert_eq!(w.squads[&tank].crew_shocked_ticks, 0, "nor shocks the crew");
    }
    assert!(w.apply_vehicle_critical(tank, crate::vehicles::vehicle_criticals::VehicleCritical::OpticsDamaged));
    steps(&mut w, secs(OPTICS_DAMAGED_SECS - 1.0));
    assert!(w.squads[&tank].optics_damaged, "still blind after 4 s");
    steps(&mut w, secs(1.5));
    assert!(!w.squads[&tank].optics_damaged, "the optics clear after 5 s");
    assert!(w.m79.optics_secs.is_empty());
}

// ---- BUG-451: vehicles and team weapons ---------------------------------------------

/// BUG-451: a half-track driving through a set-up friendly MG's spot goes round it; the MG
/// is not shoved aside.
#[test]
fn m79_halftrack_paths_round_a_set_up_mg() {
    let mut w = world_of(Faction::Wehrmacht, Faction::Soviet);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    place(&mut w, mg, -20.0, 30.0);
    w.squads.get_mut(&mg).unwrap().setup_progress = 1.0;
    let ht = w.spawn_squad(0, SquadRole::Halftrack).unwrap();
    place(&mut w, ht, -50.0, 30.0);
    ord_move(&mut w, ht, 10.0, 30.0);
    let mut closest = f32::MAX;
    for _ in 0..secs(25.0) {
        w.step();
        let h = &w.squads[&ht];
        closest = closest.min(dist_sq(h.x, h.z, -20.0, 30.0).sqrt());
    }
    let m = &w.squads[&mg];
    assert!(
        dist_sq(m.x, m.z, -20.0, 30.0) < 0.05 * 0.05,
        "the MG stayed put: ({:.2}, {:.2})",
        m.x,
        m.z
    );
    assert!(closest >= 2.4, "the half-track kept clear: {closest:.2} m");
    let h = &w.squads[&ht];
    assert!(dist_sq(h.x, h.z, 10.0, 30.0) < 4.0 * 4.0, "and got there");
}

// ---- BUG-452: barbed wire ------------------------------------------------------------

fn wire(w: &mut SimWorld, id: u32, x: f32, z: f32, yaw: f32) {
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::Wehrmacht,
        kind: FieldDefenseKind::BarbedWire,
        x,
        z,
        yaw,
        hp: 200.0,
        max_hp: 200.0,
        build_progress: 1.0,
        build_time_secs: 5.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
}

/// BUG-452: nobody vaults into barbed wire behind a wall; a squad caught in wire may vault
/// out of it.
#[test]
fn m79_no_vault_lands_in_barbed_wire_but_one_may_vault_out() {
    let mut w = test_world();
    // Wire running east-west at z = 2, behind a wall at z = 0.
    wire(&mut w, 9001, 0.0, 2.0, std::f32::consts::FRAC_PI_2);
    assert!(w.m79_in_barbed_wire(0.0, 2.0));
    assert!(!w.m79_in_barbed_wire(0.0, -2.0));
    assert!(w.m79_vault_lands_in_wire((0.0, -2.0), (0.0, 2.0)), "into the wire");
    assert!(!w.m79_vault_lands_in_wire((0.0, 2.0), (0.0, -2.0)), "out of the wire");

    let into = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    place(&mut w, into, 0.0, -2.0);
    w.m21_begin_vault(into, (0.0, -2.0), (0.0, 2.0), Vec::new());
    assert!(
        w.m21_vault(into).is_none(),
        "the vault into the wire is refused"
    );

    let out = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    place(&mut w, out, 0.5, 2.0);
    w.m21_begin_vault(out, (0.5, 2.0), (0.5, -2.0), Vec::new());
    assert!(
        w.m21_vault(out).is_some(),
        "vaulting out of the wire is allowed"
    );

    // A destroyed wire stops nothing.
    w.field_defenses.last_mut().unwrap().destroyed = true;
    assert!(!w.m79_vault_lands_in_wire((0.0, -2.0), (0.0, 2.0)));
}

// ---- BUG-453: infantry micro-movement ------------------------------------------------

fn goal_world(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let s = &w.squads[&id];
    s.slot_goal_offsets
        .iter()
        .map(|&(ox, oz)| (s.x + ox, s.z + oz))
        .collect()
}

/// BUG-453: an idle squad's goal slots stay fixed in the world once it has settled.
#[test]
fn m79_idle_squad_goal_slots_stay_put() {
    let mut w = test_world();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, -30.0, 30.0);
    steps(&mut w, 24);
    let settled = goal_world(&w, inf);
    for _ in 0..40 {
        w.step();
        let now = goal_world(&w, inf);
        for (a, b) in settled.iter().zip(now.iter()) {
            assert!(dist_sq(a.0, a.1, b.0, b.1) < 0.01 * 0.01, "a goal slot moved");
        }
    }
}

/// BUG-453: a squad nudged a few centimetres keeps its soldiers' goals in the world; it
/// does not re-project every slot.
#[test]
fn m79_nudged_squad_keeps_its_formation() {
    let mut w = test_world();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, -30.0, 30.0);
    steps(&mut w, 24);
    let before = goal_world(&w, inf);
    if let Some(s) = w.squads.get_mut(&inf) {
        s.x += 0.2;
        s.z -= 0.15;
    }
    w.step();
    let after = goal_world(&w, inf);
    for (a, b) in before.iter().zip(after.iter()) {
        assert!(dist_sq(a.0, a.1, b.0, b.1) < 0.01 * 0.01, "slot re-projected");
    }
    // Moved past the hysteresis it solves afresh around the new centre.
    if let Some(s) = w.squads.get_mut(&inf) {
        s.x += SEAT_HYSTERESIS_M * 3.0;
    }
    w.step();
    let moved = goal_world(&w, inf);
    assert!(
        before
            .iter()
            .zip(moved.iter())
            .any(|(a, b)| dist_sq(a.0, a.1, b.0, b.1) > 0.25),
        "re-solved after a real move"
    );
}

/// BUG-453: two idle squads barely touching leave each other be: no shuffle back and
/// forth every tick.
#[test]
fn m79_idle_squads_barely_touching_do_not_trade_nudges() {
    let mut w = test_world();
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, a, -30.0, 30.0);
    place(&mut w, b, -30.0 + 2.3 - SEPARATION_DEADZONE_M * 0.5, 30.0);
    steps(&mut w, 2);
    let (ax, bx) = (w.squads[&a].x, w.squads[&b].x);
    steps(&mut w, 30);
    assert!((w.squads[&a].x - ax).abs() < 1e-3 && (w.squads[&b].x - bx).abs() < 1e-3);
}

/// BUG-453: a shuffle shorter than the facing threshold does not swing the squad round.
#[test]
fn m79_tiny_moves_do_not_snap_the_facing() {
    let mut w = test_world();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, -30.0, 30.0);
    steps(&mut w, 4);
    w.squads.get_mut(&inf).unwrap().facing_yaw = 0.0;
    // Half a metre to the side: a quarter turn off the facing.
    ord_move(&mut w, inf, -29.5, 30.0);
    steps(&mut w, 8);
    assert!(
        wrap_angle(w.squads[&inf].facing_yaw).abs() < 0.05,
        "facing swung to {}",
        w.squads[&inf].facing_yaw
    );
    assert!(is_tiny_nudge(TINY_MOVE_FACING_M * 0.5));
    assert!(!is_tiny_nudge(TINY_MOVE_FACING_M * 2.0));
}

// ---- BUG-454: AI ---------------------------------------------------------------------

fn obs_with(w: &mut SimWorld, pid: PlayerId) -> PlayerObservation {
    w.observe(pid)
}

/// BUG-454: a walking HMG that meets enemy infantry sets up where it stands, facing them.
#[test]
fn m79_ai_hmg_sets_up_on_contact() {
    let mut w = world_of(Faction::Wehrmacht, Faction::Soviet);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    place(&mut w, mg, -40.0, 0.0);
    ord_move(&mut w, mg, 0.0, 0.0);
    let mut obs = obs_with(&mut w, 0);
    let me = obs.own_squads.iter().find(|s| s.id == mg).unwrap().clone();
    assert!(!me.idle);
    assert!(crate::ai::hmg_setup_on_contact(&me, &obs).is_none(), "nobody in sight");
    obs.enemies.push(ObservedEnemy {
        squad_id: 77,
        owner: 1,
        role: SquadRole::LineInfantry,
        x: -40.0,
        z: 30.0,
        models: 6,
        ticks_since_seen: 0,
        garrisoned: false,
    });
    match crate::ai::hmg_setup_on_contact(&me, &obs) {
        Some(SimCommand::Move {
            squad_id,
            x,
            z,
            facing: Some(f),
        }) => {
            assert_eq!(squad_id, mg);
            assert!(dist_sq(x, z, me.x, me.z) < 1e-4, "stops where it stands");
            assert!(wrap_angle(f - 0.0).abs() < 0.05, "faces the enemy: {f}");
        }
        other => panic!("no set-up order: {other:?}"),
    }
    obs.enemies[0].z = 80.0;
    assert!(crate::ai::hmg_setup_on_contact(&me, &obs).is_none(), "too far to bother");
}

/// BUG-454: mortars hold well back of enemies. (Where an ambulance stands:
/// `bug538_the_ambulance_stays_at_home` in `ai_match_play_tests.rs`.)
#[test]
fn m79_ai_keeps_indirect_fire_behind_the_front() {
    let mut w = world_of(Faction::UsForces, Faction::Wehrmacht);
    let rifle = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, rifle, 0.0, 0.0);
    let mut obs = obs_with(&mut w, 0);
    obs.enemies.push(ObservedEnemy {
        squad_id: 88,
        owner: 1,
        role: SquadRole::LineInfantry,
        x: 20.0,
        z: 0.0,
        models: 5,
        ticks_since_seen: 0,
        garrisoned: false,
    });
    let (ax, az) = crate::ai::indirect_anchor(&obs, 10.0, 0.0, crate::ai::INDIRECT_MIN_ENEMY_GAP_M);
    assert!(
        dist_sq(ax, az, 20.0, 0.0) >= (crate::ai::INDIRECT_MIN_ENEMY_GAP_M - 0.5).powi(2),
        "anchor ({ax:.1}, {az:.1}) too close to the enemy"
    );
    assert!(crate::squads::dismounted_crews::is_ambulance("dodge_wc51_ambulance_squad_mp"));
}

/// BUG-454: Wehrmacht openings take a Panzer IV or an Ostwind as their first armor, never a
/// StuG III G; the US Forces reach the Motor Pool before side research.
#[test]
fn m79_ai_techs_to_armor_and_opens_with_panzer_iv_or_ostwind() {
    use crate::ai::ai_elite::{Step, Unit};
    for s in crate::ai::ai_elite::strategies_for(Faction::Wehrmacht) {
        let first_armor = s.opening.iter().find_map(|step| match step {
            Step::U(Unit::Role(
                r @ (SquadRole::LightTank | SquadRole::AssaultGun | SquadRole::TankDestroyer),
            )) => Some(format!("{r:?}")),
            Step::U(Unit::Retail(sbps))
                if sbps.contains("panzer_iv")
                    || sbps.contains("ostwind")
                    || sbps.contains("stug")
                    || sbps.contains("panther") =>
            {
                Some((*sbps).to_string())
            }
            _ => None,
        });
        if let Some(armor) = first_armor {
            assert!(
                armor.contains("panzer_iv") || armor.contains("ostwind") || armor == "LightTank",
                "{}: opens with {armor}",
                s.key
            );
        }
    }
    use crate::ai::TechStep;
    let usf = crate::ai::tech_path(Faction::UsForces);
    let motor = usf
        .iter()
        .position(|s| *s == TechStep::Build(BuildingKind::MotorPool))
        .unwrap();
    let grenades = usf
        .iter()
        .position(|s| *s == TechStep::Research(FactionTech::UsfGrenades))
        .unwrap();
    assert!(motor < grenades, "armor before side research");
}

// ---- BUG-451 (AI side) / BUG-454: AT guns -------------------------------------------

/// BUG-454: an AT gun sits behind the friendly front and faces the threat.
#[test]
fn m79_ai_at_gun_stays_behind_the_front_facing_the_threat() {
    let mut w = world_of(Faction::Wehrmacht, Faction::Soviet);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    place(&mut w, gren, 0.0, 0.0);
    place(&mut w, gun, -10.0, 5.0);
    let mut obs = obs_with(&mut w, 0);
    obs.enemies.push(ObservedEnemy {
        squad_id: 99,
        owner: 1,
        role: SquadRole::LightTank,
        x: 40.0,
        z: 0.0,
        models: 1,
        ticks_since_seen: 0,
        garrisoned: false,
    });
    let me = obs.own_squads.iter().find(|s| s.id == gun).unwrap().clone();
    let lanes = crate::ai_team_lanes::LanePlan::default();
    let SimCommand::Move { x, z, facing, .. } = crate::ai::position_at_gun(&me, &obs, &lanes)
    else {
        panic!("a move");
    };
    assert!(
        dist_sq(x, z, 40.0, 0.0) > dist_sq(0.0, 0.0, 40.0, 0.0),
        "the gun stays behind the grenadiers: ({x:.1}, {z:.1})"
    );
    let face = facing.expect("faces the threat");
    let want = (40.0 - x).patan2(0.0 - z);
    assert!(wrap_angle(face - want).abs() < 0.2);
}

// ---- BUG-455: US Forces base ---------------------------------------------------------

/// BUG-455: the US Forces ring is Heavy cover (not its gate), with three pillboxes inside.
#[test]
fn m79_usf_base_ring_is_green_cover_with_three_inner_pillboxes() {
    // Retail-size 2 m cover cells (the stock test map's are 8 m, wider than the gate).
    let mut map = test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 79,
            players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)],
        },
    );
    let p = &w.players[0];
    let (hx, hz) = (p.hq_x, p.hq_z);
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .unwrap();
    let (fx, fz) = (hq.yaw.psin(), hq.yaw.pcos());
    let (rx, rz) = (fz, -fx);
    let at = |side: f32, fwd: f32| (hx + rx * side + fx * fwd, hz + rz * side + fz * fwd);
    let r = crate::base::usf_base::USF_BASE_RING_RADIUS_M;
    for (side, fwd) in [(r, 0.0), (-r, 0.0), (0.0, -r), (r * std::f32::consts::FRAC_1_SQRT_2, -r * std::f32::consts::FRAC_1_SQRT_2)] {
        let (x, z) = at(side, fwd);
        assert_eq!(w.cover_at(x, z), CoverLevel::Heavy, "ring at ({side}, {fwd})");
    }
    let (gx, gz) = at(0.0, r);
    assert_ne!(w.cover_at(gx, gz), CoverLevel::Heavy, "the gate is open");
    let inner: Vec<&PlacedBuilding> = w
        .buildings
        .iter()
        .filter(|b| b.owner == 0 && w.m79_is_usf_inner_pillbox(b))
        .collect();
    assert_eq!(inner.len(), USF_INNER_PILLBOXES, "three pillboxes inside the ring");
    for b in &inner {
        assert!(dist_sq(b.x, b.z, hx, hz) < r * r);
        assert!(b.is_complete());
    }
    // The Wehrmacht base gets none.
    assert!(
        !w.buildings
            .iter()
            .any(|b| b.owner == 1 && w.m79_is_usf_inner_pillbox(b))
    );
    assert!(on_usf_base_ring(r, 0.0) && !on_usf_base_ring(0.0, r));
}

// ---- BUG-455 (crew and racks) --------------------------------------------------------

/// US Forces vehicles bail out Vehicle Crews (never Riflemen); BAR and Bazooka come only
/// from the base's Weapon Rack, while officers keep their field upgrades.
#[test]
fn m79_usf_vehicle_crews_and_rack_pickups() {
    let mut w = world_of(Faction::UsForces, Faction::Wehrmacht);
    let sherman = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let mut s = w.squads[&sherman].clone();
    for stem in [
        "m4a3_sherman_squad_mp",
        "m20_utility_car_squad_mp",
        "m36_tank_destroyer_squad_mp",
    ] {
        s.retail_squad = stem.into();
        assert_eq!(
            crate::us_dismount_squad(&s),
            Some(crate::US_VEHICLE_CREW_SQUAD),
            "{stem}"
        );
    }
    assert!(crate::US_VEHICLE_CREW_SQUAD.contains("vehicle_crew"));

    w.players[0].faction_techs.insert(FactionTech::UsfWeaponRacks);
    let rifle = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, rifle, 0.0, 60.0);
    let field = w.squad_available_upgrades(rifle);
    assert!(
        !field.contains(&SquadUpgrade::Bar) && !field.contains(&SquadUpgrade::Bazooka),
        "no BAR or Bazooka in the field: {field:?}"
    );
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    place(&mut w, rifle, hx + 6.0, hz);
    let home = w.squad_available_upgrades(rifle);
    assert!(home.contains(&SquadUpgrade::Bar), "the rack hands out the BAR: {home:?}");
    assert!(home.contains(&SquadUpgrade::Bazooka));
}
