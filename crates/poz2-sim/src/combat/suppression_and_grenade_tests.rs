//! Milestone 52, Lane D: retail suppression build-up and recovery (BUG-081) and the
//! grenade fuse audit (BUG-080).
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use poz2_rgd::RgdValue;

fn world_with(db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 5281,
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

fn squad(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    put(w, id, x, z);
    id
}

/// A squad that never shoots back and cannot die, so a long timeline stays one squad.
fn target(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = squad(w, pid, role, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.hold_fire = true;
    sq.model_hps.fill(1.0e6);
    id
}

fn fill_cover(w: &mut SimWorld, cover: CoverLevel) {
    let cell = match cover {
        CoverLevel::Open => 0,
        CoverLevel::Light => 1,
        CoverLevel::Heavy => 2,
    };
    w.map_mut().cover.cells.fill(cell);
}

/// Seconds from an HMG's first burst until its target is first yellow and first red.
#[derive(Debug, Clone, Copy)]
struct Timeline {
    first_shot: Option<f32>,
    yellow: Option<f32>,
    red: Option<f32>,
}

fn hmg_timeline(
    db: &ArmyStatsDb,
    mg: Faction,
    foe: Faction,
    foe_role: SquadRole,
    cover: CoverLevel,
    gap: f32,
    secs: f32,
) -> Timeline {
    let mut w = world_with(db.clone(), mg, foe);
    fill_cover(&mut w, cover);
    let gun = squad(&mut w, 0, SquadRole::MachineGun, 0.0, -60.0);
    w.squads.get_mut(&gun).unwrap().setup_progress = 1.0;
    let t = target(&mut w, 1, foe_role, 0.0, -60.0 + gap);
    let mut tl = Timeline {
        first_shot: None,
        yellow: None,
        red: None,
    };
    for tick in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        let now = (tick + 1) as f32 * SIM_DT;
        if tl.first_shot.is_none() && w.last_shots.iter().any(|s| s.team == w.squads[&gun].team) {
            tl.first_shot = Some(now);
        }
        let sq = &w.squads[&t];
        let since = tl.first_shot.map(|f| now - f);
        if tl.yellow.is_none() && sq.suppression_status != SuppressionStatus::Normal {
            tl.yellow = since;
        }
        if tl.red.is_none() && sq.suppression_status == SuppressionStatus::Pinned {
            tl.red = since;
        }
    }
    tl
}

fn near(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

/// A thrown projectile carrying `fuse_total` seconds from release to detonation.
fn thrown(payload: GrenadePayload, fuse_total: f32) -> ActiveGrenade {
    ActiveGrenade {
        id: 1,
        owner_team: 0,
        start_x: 0.0,
        start_z: 0.0,
        target_x: 12.0,
        target_z: 0.0,
        fuse_total,
        fuse_remaining: fuse_total,
        payload,
        source_player: 0,
        source_name: String::new(),
        source_role: SquadRole::LineInfantry,
        source_mortar: false,
        source_squad: None,
    }
}

/// Seconds a squad kit's thrown charge lies on the ground before it goes off in the sim.
fn kit_ground_fuse(stem: &str) -> (GrenadePayload, f32) {
    let spec = crate::squad_kits::offline_ability_static(stem)
        .unwrap_or_else(|| panic!("{stem}: no kit ability"));
    let (payload, _, fuse) = crate::abilities::squad_kit_actions::kit_grenade_payload(spec);
    (payload, thrown(payload, fuse).ground_fuse_secs())
}

fn live_f32(l: &Live, path: &str, keys: &[&str]) -> f32 {
    l.rgd(path)
        .root
        .get_path(keys)
        .and_then(RgdValue::as_f32)
        .unwrap_or_else(|| panic!("{path}: no {keys:?}"))
}

/// The projectile blueprint a live weapon fires.
fn live_projectile_path(l: &Live, weapon: &str) -> String {
    let wp = l
        .weapons
        .get(weapon)
        .unwrap_or_else(|| panic!("{weapon}: no weapon file"));
    let rgd = l.rgd(wp);
    let proj = rgd
        .root
        .get_path(&["weapon_bag", "projectile", "projectile"])
        .and_then(RgdValue::as_str)
        .unwrap_or_else(|| panic!("{weapon}: no projectile"))
        .rsplit(['\\', '/'])
        .next()
        .unwrap()
        .trim_end_matches(".lua")
        .to_string();
    l.ebps
        .get(&proj)
        .unwrap_or_else(|| panic!("{weapon}: no ebps {proj}"))
        .clone()
}

/// A Soviet Guards (`guards_troops_mp`) or Shock Troops (`shock_troops_mp`) squad holding fire.
fn soviet_frag_squad(w: &mut SimWorld, name: &str, x: f32, z: f32) -> SquadId {
    let id = squad(w, 0, SquadRole::LineInfantry, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.display_name = name.to_string();
    sq.retail_squad = if name.contains("Shock") {
        "shock_troops_mp"
    } else {
        "guards_troops_mp"
    }
    .into();
    sq.hold_fire = true;
    id
}

// ---- BUG-080: grenade fuses ---------------------------------------------------------------

/// Every squad-kit grenade, satchel and explosive of the five armies, with the weapon its
/// retail ability fires (4.0.24336.0) and the ground fuse its projectile authors.
pub(crate) const KIT_CHARGES: &[(&str, &str, f32)] = &[
    // Soviet
    (
        "guards_throw_defensive_grenade_mp",
        "guard_troop_rgd_33_sleeved_mp",
        1.25,
    ),
    (
        "guards_airborne_throw_defensive_grenade_mp",
        "guard_troop_rgd_33_sleeved_mp",
        1.25,
    ),
    (
        "assault_guards_grenade_mp",
        "guard_troop_assault_grenade_rgd_33_sleeved_mp",
        1.25,
    ),
    (
        "rgd_33_partisan_grenade_mp",
        "guard_troop_rgd_33_sleeved_mp",
        1.25,
    ),
    (
        "rgd_33_partisan_squad_grenade_mp",
        "guard_troop_rgd_33_sleeved_mp",
        1.25,
    ),
    ("rg_42_anti_personnel_grenade_mp", "rg_42_mp", 0.75),
    (
        "satchel_charge_throw_ability_mp",
        "penal_troop_satchel_charge_at_skillshot_mp",
        3.3,
    ),
    (
        "satchel_charge_throw_ability_homing_mp",
        "penal_troop_satchel_charge_at_mp",
        3.3,
    ),
    (
        "conscript_molotov_cocktail_mp",
        "molotov_cocktail_weapon_mp",
        0.0,
    ),
    (
        "partisan_molotov_cocktail_mp",
        "molotov_cocktail_weapon_mp",
        0.0,
    ),
    // Wehrmacht
    (
        "grenadier_rifle_grenade_ability_mp",
        "grenadier_kar_98k_rifle_grenade_mp",
        0.0,
    ),
    (
        "grenadier_model_24_grenade_mp",
        "stielgranate_grenade_mp",
        1.25,
    ),
    (
        "panzer_grenadier_bundled_grenade_mp",
        "panzer_grenadier_bundled_stielgranate_mp",
        1.25,
    ),
    (
        "pioneer_satchel_charge_throw_ability_mp",
        "penal_troop_satchel_charge_at_skillshot_mp",
        3.3,
    ),
    (
        "stormtrooper_fire_grenade_mp",
        "fire_grenade_stormtrooper_weapon_mp",
        0.75,
    ),
    // OKW
    (
        "volksgrenadier_fire_grenade_mp",
        "fire_grenade_weapon_mp",
        0.75,
    ),
    (
        "volksgrenadier_grenade_firestorm_mp",
        "stielgranate_grenade_mp",
        1.25,
    ),
    (
        "urban_assault_satchel_charge_throw_ability_mp",
        "urban_assault_satchel_charge_mp",
        3.3,
    ),
    (
        "tank_throw_defensive_grenade_mp",
        "guard_troop_rgd_33_sleeved_mp",
        1.25,
    ),
    // US Forces
    ("mk2_fragmentation_grenade_mp", "mk2_mp", 1.25),
    (
        "paratrooper_mk2_fragmentation_grenade_mp",
        "mk2_paratrooper_mp",
        0.75,
    ),
    (
        "ranger_mk2_fragmentation_grenade_mp",
        "mk2_paratrooper_mp",
        0.75,
    ),
    ("molotov_grenade_mp", "riflemen_molotov_weapon_mp", 0.0),
    (
        "cavalry_at_satchel_charge_homing_mp",
        "penal_troop_satchel_charge_at_mp",
        3.3,
    ),
    // British
    ("tommy_mills_bomb_mp", "tommy_mills_bomb", 1.25),
    (
        "tommy_gammon_bomb_medium_mp",
        "tommy_gammon_bomb_medium",
        1.25,
    ),
    ("tommy_gammon_bomb_heavy_mp", "tommy_gammon_bomb_heavy", 3.3),
    (
        "tommy_molotov_grenade_mp",
        "riflemen_molotov_weapon_mp",
        0.0,
    ),
];

#[test]
fn every_kit_charge_waits_its_retail_ground_fuse() {
    for (stem, _, retail) in KIT_CHARGES {
        let (payload, ground) = kit_ground_fuse(stem);
        assert!(
            near(ground, *retail, 1e-3),
            "{stem} ({payload:?}): sim {ground} s, retail {retail} s"
        );
    }
}

#[test]
fn live_projectiles_author_the_ground_fuses_the_sim_uses() {
    let Some(l) = live() else { return };
    for (stem, weapon, table) in KIT_CHARGES {
        let proj = live_projectile_path(&l, weapon);
        let retail = live_f32(&l, &proj, &["projectile_ext", "delay_detonate_time"]);
        assert!(
            near(retail, *table, 1e-3),
            "{weapon} ({proj}): archive {retail}, table {table}"
        );
        let (_, ground) = kit_ground_fuse(stem);
        assert!(
            near(ground, retail, 1e-3),
            "{stem}: sim {ground} s, archive {retail} s"
        );
    }
}

#[test]
fn rifle_grenades_carry_no_fuse_and_frags_do() {
    let (payload, ground) = kit_ground_fuse("grenadier_rifle_grenade_ability_mp");
    assert_eq!(payload, GrenadePayload::RifleGrenade);
    assert_eq!(ground, 0.0);
    for d in [15.0, 22.0, 30.0] {
        let g = thrown(
            GrenadePayload::RifleGrenade,
            crate::indirect::shell_flight::rifle_grenade_flight_secs(d),
        );
        assert_eq!(g.ground_fuse_secs(), 0.0, "{d} m");
        assert!(
            !g.shows_fuse_countdown(),
            "{d} m rifle grenade shows a fuse"
        );
        assert!(near(g.flight_secs(), g.fuse_total, 1e-6));
    }
    for (payload, fuse) in [
        (GrenadePayload::Molotov, MOLOTOV_FLIGHT_SECS),
        (GrenadePayload::RifleGrenade, RIFLE_GRENADE_FLIGHT_SECS),
    ] {
        assert!(!thrown(payload, fuse).shows_fuse_countdown(), "{payload:?}");
    }
    for (payload, fuse) in [
        (GrenadePayload::Blast, FRAG_GRENADE_FUSE_SECS),
        (GrenadePayload::Blast, SOVIET_FRAG_FUSE_SECS),
        (GrenadePayload::BundleGrenade, FRAG_GRENADE_FUSE_SECS),
        (GrenadePayload::BundleGrenade, crate::indirect::shell_flight::GAMMON_HEAVY_FUSE_SECS),
        (
            GrenadePayload::SatchelCharge,
            SATCHEL_FLIGHT_SECS + SATCHEL_FUSE_SECS,
        ),
        (
            GrenadePayload::IncendiaryGrenade,
            INCENDIARY_GRENADE_FUSE_SECS,
        ),
    ] {
        assert!(
            thrown(payload, fuse).shows_fuse_countdown(),
            "{payload:?} {fuse}"
        );
    }
    // A mortar shell never shows one, whatever its flight.
    let mut shell = thrown(GrenadePayload::Blast, FRAG_GRENADE_FUSE_SECS);
    shell.source_mortar = true;
    assert!(!shell.shows_fuse_countdown());
}

#[test]
fn rifle_grenade_flight_follows_range() {
    // Retail `grenadier_rifle_grenade`: speed 7 + 0.3 per metre, acceleration 10.
    assert!(near(
        crate::indirect::shell_flight::rifle_grenade_flight_secs(22.0),
        RIFLE_GRENADE_FLIGHT_SECS,
        0.01
    ));
    let short = crate::indirect::shell_flight::rifle_grenade_flight_secs(RIFLE_GRENADE_MIN_RANGE);
    let long = crate::indirect::shell_flight::rifle_grenade_flight_secs(RIFLE_GRENADE_RANGE);
    assert!(near(short, 0.93, 0.01), "15 m: {short}");
    assert!(near(long, 1.33, 0.01), "30 m: {long}");
    let mut last = 0.0;
    for d in 15..=30 {
        let t = crate::indirect::shell_flight::rifle_grenade_flight_secs(d as f32);
        assert!(t > last);
        last = t;
    }
}

#[test]
fn live_rifle_grenade_matches_the_archive() {
    let Some(l) = live() else { return };
    let wp = &l.weapons["grenadier_kar_98k_rifle_grenade_mp"];
    let proj = live_projectile_path(&l, "grenadier_kar_98k_rifle_grenade_mp");
    assert_eq!(
        live_f32(&l, &proj, &["projectile_ext", "delay_detonate_time"]),
        0.0
    );
    assert_eq!(
        live_f32(&l, &proj, &["projectile_ext", "speed"]),
        crate::indirect::shell_flight::RIFLE_GRENADE_SPEED
    );
    assert_eq!(
        live_f32(&l, &proj, &["projectile_ext", "acceleration"]),
        crate::indirect::shell_flight::RIFLE_GRENADE_ACCEL
    );
    assert!(near(
        live_f32(
            &l,
            &proj,
            &["projectile_ext", "artillery", "speed_distance_multiplier"]
        ),
        crate::indirect::shell_flight::RIFLE_GRENADE_SPEED_PER_M,
        1e-4
    ));
    assert_eq!(
        live_f32(&l, wp, &["weapon_bag", "range", "max"]),
        RIFLE_GRENADE_RANGE
    );
    assert_eq!(
        live_f32(&l, wp, &["weapon_bag", "range", "min"]),
        RIFLE_GRENADE_MIN_RANGE
    );
    assert_eq!(
        live_f32(
            &l,
            wp,
            &["weapon_bag", "area_effect", "area_info", "radius"]
        ),
        RIFLE_GRENADE_RADIUS
    );
    assert_eq!(
        live_f32(&l, wp, &["weapon_bag", "damage", "max"]),
        RIFLE_GRENADE_DAMAGE
    );
}

#[test]
fn grenadier_rifle_grenade_bursts_on_impact_at_every_range() {
    for d in [16.0f32, 22.0, 29.0] {
        let mut w = world_with(ArmyStatsDb::defaults(), Faction::Wehrmacht, Faction::Soviet);
        let gren = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        w.squads.get_mut(&gren).unwrap().hold_fire = true;
        w.players[0].faction_techs.insert(FactionTech::BattlePhase1);
        w.apply_commands(
            0,
            &[SimCommand::ThrowGrenade {
                squad_id: gren,
                x: d,
                z: 0.0,
            }],
        );
        assert_eq!(
            w.squads[&gren].pending_throw.expect("wind-up").payload,
            GrenadePayload::RifleGrenade
        );
        let mut launched = None;
        let mut burst = None;
        // M75 (BUG-410): the shot leaves the rifle of the soldier nearest the target, so
        // the flight is timed from him, not from the squad's centre.
        let mut shot = d;
        for tick in 1..=(6 * SIM_TICK_HZ) {
            w.step();
            match (launched, w.grenades.first()) {
                (None, Some(g)) => {
                    assert!(
                        !g.shows_fuse_countdown(),
                        "{d} m: rifle grenade shows a fuse"
                    );
                    assert_eq!(g.ground_fuse_secs(), 0.0);
                    shot = dist_sq(g.start_x, g.start_z, g.target_x, g.target_z).sqrt();
                    assert!(shot <= d + 0.01, "{d} m: thrown from {shot} m");
                    launched = Some(tick);
                }
                (Some(t0), None) if burst.is_none() => burst = Some((tick - t0) as f32 * SIM_DT),
                _ => {}
            }
        }
        let flight = crate::indirect::shell_flight::rifle_grenade_flight_secs(shot);
        let burst = burst.expect("burst");
        assert!(
            (burst - flight).abs() <= SIM_DT + 1e-3,
            "{d} m: burst after {burst} s, flight {flight} s"
        );
    }
}

#[test]
fn guards_throw_the_rgd_33_and_shock_troops_the_rg_42() {
    for (name, windup, fuse) in [
        (
            "Guards Rifle Infantry",
            crate::indirect::shell_flight::RGD33_WINDUP_SECS,
            FRAG_GRENADE_FUSE_SECS,
        ),
        (
            "Shock Troops",
            SOVIET_FRAG_WINDUP_SECS,
            SOVIET_FRAG_FUSE_SECS,
        ),
    ] {
        let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet, Faction::Wehrmacht);
        let id = soviet_frag_squad(&mut w, name, 0.0, 0.0);
        w.squads.get_mut(&id).unwrap().facing_yaw = std::f32::consts::FRAC_PI_2;
        w.apply_commands(
            0,
            &[SimCommand::ThrowGrenade {
                squad_id: id,
                x: 12.0,
                z: 0.0,
            }],
        );
        let pt = w.squads[&id]
            .pending_throw
            .unwrap_or_else(|| panic!("{name}: no throw"));
        assert_eq!(pt.payload, GrenadePayload::Blast, "{name}");
        assert!(
            near(
                pt.windup_remaining,
                windup + crate::abilities::grenade_aim::THROW_FIRE_AIM_SECS,
                1e-4
            ),
            "{name}: wind-up {}",
            pt.windup_remaining
        );
        assert!(
            near(pt.fuse_secs, fuse, 1e-4),
            "{name}: fuse {}",
            pt.fuse_secs
        );
        let g = thrown(GrenadePayload::Blast, pt.fuse_secs);
        let delay = if name.starts_with("Guards") {
            FRAG_GRENADE_DELAY_SECS
        } else {
            SOVIET_FRAG_DELAY_SECS
        };
        assert!(near(g.ground_fuse_secs(), delay, 1e-4), "{name}");
        assert!(g.shows_fuse_countdown());
    }
}

// ---- BUG-081: suppression build-up ----------------------------------------------------------

const T: SuppressionThresholds = SuppressionThresholds {
    pin_activate: 0.60,
    pin_recover: 0.50,
    suppressed_activate: 0.20,
    suppressed_recover: 0.15,
};

#[test]
fn a_burst_lays_full_rounds_until_yellow_then_half() {
    // MG42: 0.012 a round. 17 rounds reach 0.204 (yellow); the other 17 lay half each.
    let total = crate::combat::suppression::burst_suppression(0.0, SuppressionStatus::Normal, T, 0.012, 34, 1.0, 0.5, 0.1);
    assert!(near(total, 17.0 * 0.012 + 17.0 * 0.006, 1e-4), "{total}");
    // A squad already yellow takes half of every round, a pinned one a tenth.
    let yellow = crate::combat::suppression::burst_suppression(
        0.3,
        SuppressionStatus::Suppressed,
        T,
        0.012,
        10,
        1.0,
        0.5,
        0.1,
    );
    assert!(near(yellow, 0.06, 1e-5), "{yellow}");
    let red = crate::combat::suppression::burst_suppression(0.7, SuppressionStatus::Pinned, T, 0.012, 10, 1.0, 0.5, 0.1);
    assert!(near(red, 0.012, 1e-5), "{red}");
    // The Maxim keeps 0.65 on a yellow squad.
    let maxim = crate::combat::suppression::burst_suppression(
        0.3,
        SuppressionStatus::Suppressed,
        T,
        0.0065,
        10,
        1.0,
        0.65,
        0.1,
    );
    assert!(near(maxim, 0.065 * 0.65, 1e-5), "{maxim}");
    // A squad that shrugs off half (received 0.5) stays white twice as long.
    let tough = crate::combat::suppression::burst_suppression(0.0, SuppressionStatus::Normal, T, 0.012, 34, 0.5, 0.5, 0.1);
    assert!(near(tough, 34.0 * 0.012, 1e-4), "{tough}");
    assert_eq!(
        crate::combat::suppression::burst_suppression(0.0, SuppressionStatus::Normal, T, 0.0, 34, 1.0, 0.5, 0.1),
        0.0
    );
    assert_eq!(
        crate::combat::suppression::burst_suppression(0.0, SuppressionStatus::Normal, T, 0.012, 0, 1.0, 0.5, 0.1),
        0.0
    );
}

#[test]
fn one_live_burst_never_pins_a_fresh_squad() {
    // Retail per-round amounts and the longest burst each HMG fires (near range x1.5).
    for (gun, per_round, rounds) in [
        ("MG42", 0.012, 40),
        ("MG34", 0.0125, 40),
        ("Maxim", 0.0065, 45),
        ("Vickers", 0.0081, 60),
        ("M2HB", 0.054, 8),
    ] {
        let mult = if gun == "Maxim" { 0.65 } else { 0.5 };
        let total = crate::combat::suppression::burst_suppression(
            0.0,
            SuppressionStatus::Normal,
            T,
            per_round,
            rounds,
            1.0,
            mult,
            0.1,
        );
        assert!(total < T.pin_activate, "{gun}: one burst lays {total}");
    }
}

#[test]
fn state_multipliers_default_to_retail() {
    let w = WeaponStats::default();
    assert_eq!(
        crate::combat::suppression::state_suppression_mult(&w, SuppressionStatus::Normal),
        1.0
    );
    assert_eq!(
        crate::combat::suppression::state_suppression_mult(&w, SuppressionStatus::Suppressed),
        0.5
    );
    assert_eq!(
        crate::combat::suppression::state_suppression_mult(&w, SuppressionStatus::Pinned),
        0.1
    );
}

/// Retail HMG team weapons: `(stem, suppression per round against infantry,
/// target_suppressed, target_pinned)`.
const LIVE_HMGS: &[(&str, f32, f32, f32)] = &[
    ("hmg_team_mg42_mp", 0.012, 0.5, 0.1),
    ("hmg_team_mg34_mp", 0.0125, 0.5, 0.1),
    ("maxim_m1910_hmg_mp", 0.0065, 0.65, 0.1),
    ("vickers_hmg_mp", 0.00805, 0.5, 0.1),
    ("m2hb_50cal_mp", 0.054, 0.5, 0.1),
    ("m1919a4_30cal_mp", 0.0175, 0.5, 0.1),
    ("dshk_38_sokolov_mp", 0.03, 0.5, 0.1),
];

#[test]
fn live_hmg_suppression_matches_the_archive() {
    let Some(l) = live() else { return };
    for (stem, per_round, sup, pin) in LIVE_HMGS {
        let wp = &l.weapons[*stem];
        let raw = live_f32(&l, wp, &["weapon_bag", "suppression", "amount"]);
        assert!(raw > 0.0, "{stem}: archive amount {raw}");
        let raw_sup = live_f32(
            &l,
            wp,
            &[
                "weapon_bag",
                "suppression",
                "target_suppressed_multipliers",
                "suppression_multiplier",
            ],
        );
        let raw_pin = live_f32(
            &l,
            wp,
            &[
                "weapon_bag",
                "suppression",
                "target_pinned_multipliers",
                "suppression_multiplier",
            ],
        );
        assert!(
            near(raw_sup, *sup, 1e-4) && near(raw_pin, *pin, 1e-4),
            "{stem}: {raw_sup} / {raw_pin}"
        );
        let ws =
            crate::stats::decode_retail_weapon(&l.vfs, stem).unwrap_or_else(|| panic!("{stem}"));
        assert!(
            near(ws.suppression_per_shot, *per_round, 1e-5),
            "{stem}: loader {}",
            ws.suppression_per_shot
        );
        assert!(
            near(ws.target_suppressed_supp_mult, raw_sup, 1e-5),
            "{stem}"
        );
        assert!(near(ws.target_pinned_supp_mult, raw_pin, 1e-5), "{stem}");
    }
    // The HMG each army fields reads the same weapon.
    for (f, stem) in [
        (Faction::Wehrmacht, "hmg_team_mg42_mp"),
        (Faction::Okw, "hmg_team_mg34_mp"),
        (Faction::Soviet, "maxim_m1910_hmg_mp"),
        (Faction::British, "vickers_hmg_mp"),
        (Faction::UsForces, "m2hb_50cal_mp"),
    ] {
        let w = &l.db.get_for_faction(f, SquadRole::MachineGun).weapon;
        let want = LIVE_HMGS.iter().find(|h| h.0 == stem).unwrap();
        assert!(
            near(w.suppression_per_shot, want.1, 1e-5),
            "{f:?}: {} per round",
            w.suppression_per_shot
        );
        assert!(near(w.target_suppressed_supp_mult, want.2, 1e-5), "{f:?}");
    }
}

#[test]
fn live_rifles_lay_no_suppression() {
    let Some(l) = live() else { return };
    for f in Faction::all() {
        let w = &l.db.get_for_faction(f, SquadRole::LineInfantry).weapon;
        assert_eq!(w.suppression_per_shot, 0.0, "{f:?} {}", w.name);
    }
}

/// BUG-319 (M71): the archive suppresses squads on foot and no vehicle.
#[test]
fn live_bug319_no_vehicle_can_be_suppressed() {
    let Some(l) = live() else { return };
    let flag = |stem: &str| {
        let rgd = l.rgd(&l.sbps[stem]);
        match rgd.root.get_path(&[
            "squad_combat_behaviour_ext",
            "suppression",
            "can_be_suppressed",
        ]) {
            Some(RgdValue::Bool(b)) => Some(*b),
            // Aircraft have no combat behaviour at all.
            _ => None,
        }
    };
    assert!(flag("conscript_squad_mp") == Some(true) && flag("grenadier_squad_mp") == Some(true));
    let vehicles: Vec<(&String, bool)> = l
        .sbps
        .iter()
        .filter(|(k, v)| v.contains("/vehicles/") && k.ends_with("_mp"))
        .filter_map(|(k, _)| Some((k, flag(k)?)))
        .collect();
    assert!(vehicles.len() > 40, "{}", vehicles.len());
    let soft: Vec<&String> = vehicles.iter().filter(|v| v.1).map(|v| v.0).collect();
    assert!(soft.is_empty(), "{soft:?}");
}

#[test]
fn live_squad_suppression_profile_matches_the_archive() {
    let Some(l) = live() else { return };
    for stem in [
        "conscript_squad_mp",
        "grenadier_squad_mp",
        "volksgrenadier_squad_mp",
        "riflemen_squad_mp",
        "tommy_squad_mp",
    ] {
        let p = &l.sbps[stem];
        let s = |k: &[&str]| {
            let mut path = vec!["squad_combat_behaviour_ext", "suppression"];
            path.extend_from_slice(k);
            live_f32(&l, p, &path)
        };
        let t = SuppressionThresholds::default();
        assert!(
            near(s(&["pin_down_activate_threshold"]), t.pin_activate, 1e-4),
            "{stem}"
        );
        assert!(
            near(s(&["pin_down_recover_threshold"]), t.pin_recover, 1e-4),
            "{stem}"
        );
        assert!(
            near(
                s(&["suppressed_activate_threshold"]),
                t.suppressed_activate,
                1e-4
            ),
            "{stem}"
        );
        assert!(
            near(
                s(&["suppressed_recover_threshold"]),
                t.suppressed_recover,
                1e-4
            ),
            "{stem}"
        );
        assert!(
            near(s(&["recover_rate"]), SUPPRESSION_RECOVER_PER_SEC, 1e-5),
            "{stem}"
        );
        assert!(
            near(
                s(&["noncombat_delay"]),
                SUPPRESSION_NONCOMBAT_DELAY_SECS,
                1e-4
            ),
            "{stem}"
        );
        assert!(
            near(
                s(&["noncombat_recover_multiplier"]),
                SUPPRESSION_NONCOMBAT_RECOVER_MULT,
                1e-4
            ),
            "{stem}"
        );
        for (key, cover, garrison) in [
            ("tp_open", CoverLevel::Open, false),
            ("tp_light", CoverLevel::Light, false),
            ("tp_heavy", CoverLevel::Heavy, false),
            ("tp_garrison_cover", CoverLevel::Open, true),
        ] {
            let retail = s(&["cover_info", key, "recover_multiplier"]);
            let sim = suppression_cover_recover_mult(cover, garrison);
            assert!(
                near(retail, sim, 1e-4),
                "{stem} {key}: archive {retail}, sim {sim}"
            );
        }
    }
}

#[test]
fn live_mortar_and_grenade_blasts_carry_area_suppression() {
    let Some(l) = live() else { return };
    let grw = &l
        .db
        .get_for_faction(Faction::Wehrmacht, SquadRole::Mortar)
        .weapon;
    assert_eq!(grw.aoe_suppression, [1.0, 0.75, 0.5], "{}", grw.name);
    for weapon in [
        "stielgranate_grenade_mp",
        "mk2_mp",
        "tommy_mills_bomb",
        "grenadier_kar_98k_rifle_grenade_mp",
        "penal_troop_satchel_charge_at_skillshot_mp",
    ] {
        let wp = &l.weapons[weapon];
        for band in ["near", "mid", "far"] {
            let v = live_f32(&l, wp, &["weapon_bag", "area_effect", "suppression", band]);
            assert!(
                near(v, crate::combat::suppression::GRENADE_AREA_SUPPRESSION, 1e-4),
                "{weapon} {band}: {v}"
            );
        }
    }
    let molotov = &l.weapons["molotov_cocktail_weapon_mp"];
    assert_eq!(
        live_f32(
            &l,
            molotov,
            &["weapon_bag", "area_effect", "suppression", "near"]
        ),
        0.0
    );
}

#[test]
fn blast_suppression_follows_the_payload() {
    let grenade =
        crate::combat::suppression::blast_suppression_weapon(GrenadePayload::Blast, false, Some(&WeaponStats::default()))
            .expect("frag");
    assert_eq!(grenade.aoe_suppression, [crate::combat::suppression::GRENADE_AREA_SUPPRESSION; 3]);
    for p in [
        GrenadePayload::BundleGrenade,
        GrenadePayload::RifleGrenade,
        GrenadePayload::SatchelCharge,
    ] {
        assert!(
            crate::combat::suppression::blast_suppression_weapon(p, false, Some(&WeaponStats::default())).is_some(),
            "{p:?}"
        );
    }
    for p in [GrenadePayload::Molotov, GrenadePayload::IncendiaryGrenade] {
        assert!(
            crate::combat::suppression::blast_suppression_weapon(p, false, Some(&WeaponStats::default())).is_none(),
            "{p:?}"
        );
    }
    assert!(crate::combat::suppression::blast_suppression_weapon(GrenadePayload::Blast, false, None).is_none());
    // A mortar lays its own weapon's bands, or none.
    assert!(
        crate::combat::suppression::blast_suppression_weapon(GrenadePayload::Blast, true, Some(&WeaponStats::default()))
            .is_none()
    );
    let grw = WeaponStats {
        aoe_suppression: [1.0, 0.75, 0.5],
        ..WeaponStats::default()
    };
    let shell =
        crate::combat::suppression::blast_suppression_weapon(GrenadePayload::Blast, true, Some(&grw)).expect("mortar");
    assert_eq!(shell.aoe_suppression, [1.0, 0.75, 0.5]);
    // Bands fall off across the blast and stop at its edge.
    let profile = crate::stats::AoeProfile::default();
    assert_eq!(
        crate::combat::suppression::blast_suppression_at([1.0, 0.75, 0.5], &profile, 0.0, 4.0),
        1.0
    );
    assert!(near(
        crate::combat::suppression::blast_suppression_at([1.0, 0.75, 0.5], &profile, 2.0, 4.0),
        0.75,
        1e-4
    ));
    assert!(near(
        crate::combat::suppression::blast_suppression_at([1.0, 0.75, 0.5], &profile, 3.5, 4.0),
        0.5,
        1e-4
    ));
    assert_eq!(
        crate::combat::suppression::blast_suppression_at([1.0, 0.75, 0.5], &profile, 4.5, 4.0),
        0.0
    );
    assert_eq!(crate::combat::suppression::blast_suppression_at([0.0; 3], &profile, 0.0, 4.0), 0.0);
}

#[test]
fn a_hand_grenade_suppresses_what_it_lands_on() {
    for (cover, lo, hi) in [
        (CoverLevel::Open, 0.05, 0.11),
        (CoverLevel::Heavy, 0.0, 0.011),
    ] {
        let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet, Faction::Wehrmacht);
        fill_cover(&mut w, cover);
        let gren = soviet_frag_squad(&mut w, "Guards Rifle Infantry", 0.0, 0.0);
        let foe = target(&mut w, 1, SquadRole::LineInfantry, 0.0, 12.0);
        let (fx, fz) = (w.squads[&foe].x, w.squads[&foe].z);
        w.apply_commands(
            0,
            &[SimCommand::ThrowGrenade {
                squad_id: gren,
                x: fx,
                z: fz,
            }],
        );
        assert!(w.squads[&gren].pending_throw.is_some(), "no throw");
        let mut peak = 0.0f32;
        for _ in 0..(5 * SIM_TICK_HZ) {
            w.step();
            peak = peak.max(w.squads[&foe].suppression);
        }
        assert!(
            peak > lo && peak <= hi,
            "{cover:?}: grenade suppression {peak}"
        );
        assert_ne!(w.squads[&foe].suppression_status, SuppressionStatus::Pinned);
    }
}

#[test]
fn live_hmgs_suppress_at_once_but_pin_only_after_several_bursts() {
    let Some(l) = live() else { return };
    for (mg, foe) in [
        (Faction::Wehrmacht, Faction::Soviet),
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::British, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
        (Faction::Okw, Faction::UsForces),
    ] {
        let open = hmg_timeline(
            &l.db,
            mg,
            foe,
            SquadRole::LineInfantry,
            CoverLevel::Open,
            25.0,
            30.0,
        );
        assert!(open.first_shot.is_some(), "{mg:?}: never fired");
        let yellow = open.yellow.expect("yellow in the open");
        let red = open.red.expect("pinned in the open");
        assert!(yellow <= 2.0, "{mg:?}: yellow after {yellow} s");
        assert!(
            (5.0..=15.0).contains(&red),
            "{mg:?}: pinned after {red} s ({open:?})"
        );
        let light = hmg_timeline(
            &l.db,
            mg,
            foe,
            SquadRole::LineInfantry,
            CoverLevel::Light,
            25.0,
            30.0,
        );
        assert!(
            light.red.is_none(),
            "{mg:?}: pinned in light cover ({light:?})"
        );
        let heavy = hmg_timeline(
            &l.db,
            mg,
            foe,
            SquadRole::LineInfantry,
            CoverLevel::Heavy,
            25.0,
            30.0,
        );
        assert!(
            heavy.yellow.is_none(),
            "{mg:?}: suppressed in heavy cover ({heavy:?})"
        );
    }
}

#[test]
fn rifle_fire_never_suppresses() {
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Wehrmacht, Faction::Soviet);
    let _shooter = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let foe = target(&mut w, 1, SquadRole::LineInfantry, 0.0, 20.0);
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
        assert_eq!(w.squads[&foe].suppression, 0.0);
    }
    assert!(
        w.squads[&foe].last_damaged_tick.is_some(),
        "the rifles never hit"
    );
}

// ---- BUG-081: suppression recovery ----------------------------------------------------------

fn pinned_squad(w: &mut SimWorld, pid: PlayerId, x: f32, z: f32) -> SquadId {
    let id = target(w, pid, SquadRole::LineInfantry, x, z);
    let tick = w.tick;
    let sq = w.squads.get_mut(&id).unwrap();
    sq.suppression = 0.65;
    sq.suppression_status = SuppressionStatus::Pinned;
    sq.last_suppression_hit_tick = Some(tick);
    id
}

#[test]
fn a_pinned_squad_out_of_combat_recovers_after_the_noncombat_delay() {
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet, Faction::Wehrmacht);
    let id = pinned_squad(&mut w, 0, 0.0, 0.0);
    // In combat: 0.008/s x 0.75 (open), so 7 s take only 0.042.
    for _ in 0..(13 * SIM_TICK_HZ / 2) {
        w.step();
    }
    let sq = &w.squads[&id];
    assert!(
        near(sq.suppression, 0.65 - 6.5 * 0.006, 0.002),
        "{}",
        sq.suppression
    );
    assert_eq!(sq.suppression_status, SuppressionStatus::Pinned);
    // Past the 7 s delay recovery runs 50x (0.3/s): clear in about two more seconds.
    for _ in 0..(3 * SIM_TICK_HZ) {
        w.step();
    }
    let sq = &w.squads[&id];
    assert_eq!(sq.suppression, 0.0);
    assert_eq!(sq.suppression_status, SuppressionStatus::Normal);
}

#[test]
fn a_pinned_squad_under_rifle_fire_stays_in_combat() {
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet, Faction::Wehrmacht);
    let id = pinned_squad(&mut w, 0, 0.0, 0.0);
    let _rifles = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 18.0);
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
    }
    let sq = &w.squads[&id];
    assert!(sq.last_damaged_tick.is_some(), "never shot");
    // No 50x: twelve seconds of in-combat recovery only (0.072).
    assert!(
        sq.suppression > 0.65 - 12.0 * 0.006 - 0.01,
        "{}",
        sq.suppression
    );
    assert_eq!(sq.suppression_status, SuppressionStatus::Pinned);
}

#[test]
fn noncombat_clock_runs_from_the_latest_combat() {
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet, Faction::Wehrmacht);
    let id = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    assert_eq!(crate::combat::suppression::noncombat_reference_tick(sq), None);
    sq.last_suppression_hit_tick = Some(10);
    sq.last_combat_tick = Some(40);
    sq.last_damaged_tick = Some(25);
    assert_eq!(crate::combat::suppression::noncombat_reference_tick(sq), Some(40));
    sq.last_damaged_tick = Some(90);
    assert_eq!(crate::combat::suppression::noncombat_reference_tick(sq), Some(90));
}

#[test]
fn cover_speeds_in_combat_recovery() {
    // Retail `cover_info` recover multipliers on the 0.008/s base.
    for (cover, per_sec) in [
        (CoverLevel::Open, 0.006),
        (CoverLevel::Light, 0.02),
        (CoverLevel::Heavy, 0.04),
    ] {
        let d = suppression_decay_amount(
            SUPPRESSION_RECOVER_PER_SEC,
            suppression_cover_recover_mult(cover, false),
            10,
            Some(9),
            56,
            50.0,
        );
        assert!(near(d, per_sec, 1e-6), "{cover:?}: {d}");
    }
}

// ---- issue #78: suppression beside the target ----------------------------------------------

/// The most suppression each of `ids` reaches in `secs`, nobody dying of it.
fn worst(w: &mut SimWorld, ids: &[SquadId], secs: u32) -> Vec<f32> {
    let mut out = vec![0.0f32; ids.len()];
    for _ in 0..secs * SIM_TICK_HZ {
        w.step();
        for (most, id) in out.iter_mut().zip(ids) {
            *most = most.max(w.squads[id].suppression);
        }
    }
    out
}

/// A machine gun on a vehicle suppresses the squads beside the one it fires at, as far out and
/// as hard as its weapon says.
#[test]
fn issue78_a_vehicle_machine_gun_suppresses_beside_its_target() {
    use crate::vehicles::vehicle_secondary_weapons::{SecondaryMount, VehicleSecondaryWeapon};
    let run = |amount: f32| {
        let mut w = world_with(ArmyStatsDb::defaults(), Faction::UsForces, Faction::Wehrmacht);
        w.squads.clear();
        let car = squad(&mut w, 0, SquadRole::LightTank, 0.0, -60.0);
        let hit = target(&mut w, 1, SquadRole::LineInfantry, 0.0, -45.0);
        let near = target(&mut w, 1, SquadRole::LineInfantry, 6.0, -43.0);
        let far = target(&mut w, 1, SquadRole::LineInfantry, 14.0, -43.0);
        let sq = w.squads.get_mut(&car).unwrap();
        // Its own gun stays out of it.
        (sq.weapon.damage, sq.weapon.aoe_radius) = (0.0, 0.0);
        sq.weapon.suppression_per_shot = 0.0;
        sq.shot_cooldown = 1.0e6;
        sq.secondary_weapons = vec![VehicleSecondaryWeapon {
            hardpoint: 2,
            mount: SecondaryMount::Pintle,
            weapon_stem: String::new(),
            weapon: stats::WeaponStats {
                damage: 1.0,
                range_far: 35.0,
                mag_size: 30,
                suppression_per_shot: amount,
                nearby_suppression_radius: 10.0,
                nearby_suppression_mult: 0.8,
                ..Default::default()
            },
            required_upgrade: None,
            cooldown_secs: 0.0,
            mag_remaining: 30,
            parent: None,
            laid_yaw: None,
        }];
        worst(&mut w, &[hit, near, far], 3)
    };
    let got = run(0.02);
    assert!(got[0] > 0.0 && got[1] > 0.0, "{got:?}");
    assert!(got[1] < got[0], "a share: {got:?}");
    assert_eq!(got[2], 0.0, "out of its reach");
    assert_eq!(run(0.0), [0.0; 3], "a gun that does not suppress");
}

/// Men beside a vehicle a machine gun fires at are suppressed; the vehicle, a gun crew of the
/// kind retail never suppresses and a squad on the run are not.
#[test]
fn issue78_suppression_beside_a_vehicle_spares_whoever_is_immune() {
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let gun = squad(&mut w, 0, SquadRole::MachineGun, 0.0, -60.0);
    let car = target(&mut w, 1, SquadRole::ScoutVehicle, 0.0, -40.0);
    let men = target(&mut w, 1, SquadRole::LineInfantry, 5.0, -40.0);
    let crew = target(&mut w, 1, SquadRole::AtGun, -5.0, -40.0);
    let runs = target(&mut w, 1, SquadRole::LineInfantry, 0.0, -35.0);
    let sq = w.squads.get_mut(&gun).unwrap();
    sq.setup_progress = 1.0;
    sq.focus_target = Some(car);
    let ids = [car, men, crew, runs];
    let mut most = [0.0f32; 4];
    for _ in 0..8 * SIM_TICK_HZ {
        // It stands where it is: only its retreat counts.
        w.squads.get_mut(&runs).unwrap().retreating = true;
        put(&mut w, runs, 0.0, -35.0);
        w.squads.get_mut(&runs).unwrap().retreating = true;
        w.step();
        for (m, id) in most.iter_mut().zip(ids) {
            *m = m.max(w.squads.get(&id).map_or(0.0, |s| s.suppression));
        }
    }
    assert!(most[1] > 0.0, "{most:?}");
    assert_eq!((most[0], most[2], most[3]), (0.0, 0.0, 0.0), "{most:?}");
}

/// Attack Ground with a gun that suppresses lays its share on a squad near the point, seen or
/// not; one with a shell that suppresses nobody lays none.
#[test]
fn live_issue78_attack_ground_suppresses_beside_the_point() {
    use crate::abilities::execution_audit_tests::{put, range_world, spawn};
    let Some(l) = live() else { return };
    let run = |army: Faction, stem: &str, foe: &str| {
        let mut w = range_world(&l.db, army, 78);
        let gun = spawn(&mut w, &l, 0, stem, 0.0, -20.0, 0.0).unwrap();
        let men = spawn(&mut w, &l, 1, foe, 8.0, 5.0, 0.0).unwrap();
        // Only the gun it aims at the ground.
        w.squads.get_mut(&gun).unwrap().secondary_weapons.clear();
        w.smoke_clouds.push(SmokeCloud { id: 99, x: 8.0, z: 5.0, radius: 5.0, remaining_secs: 60.0 });
        w.apply_commands(0, &[SimCommand::AttackGround { squad_id: gun, x: 0.0, z: 5.0 }]);
        let mut most = 0.0f32;
        for _ in 0..10 * SIM_TICK_HZ {
            put(&mut w, men, 8.0, 5.0, 0.0);
            let s = w.squads.get_mut(&men).unwrap();
            s.hold_fire = true;
            s.model_hps.fill(1.0e6);
            w.step();
            assert!(!w.is_squad_visible_to_team(men, 0), "{stem}: the smoke hides it");
            most = most.max(w.squads[&men].suppression);
        }
        most
    };
    let flak = "sdkfz_251_17_flak_halftrack_squad_mp";
    assert!(run(Faction::Okw, flak, "conscript_squad_mp") > 0.0, "{flak}");
    let tank = "m4a3_sherman_squad_mp";
    assert_eq!(run(Faction::UsForces, tank, "grenadier_squad_mp"), 0.0, "{tank}");
}

/// The .50 cal of an M15A1 suppresses the squad beside its target.
#[test]
fn live_issue78_the_m15s_machine_guns_suppress_beside_their_target() {
    use crate::abilities::execution_audit_tests::{put, range_world, spawn};
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::UsForces, 79);
    let stem = "m15a1_aa_halftrack_squad_mp";
    let car = spawn(&mut w, &l, 0, stem, 0.0, -20.0, 0.0).unwrap();
    let guns = &w.squads[&car].secondary_weapons;
    let fifty = guns
        .iter()
        .find(|g| g.weapon.suppression_per_shot > 0.0 && g.weapon.nearby_suppression_radius > 0.0)
        .unwrap_or_else(|| panic!("{stem}: {:?}", guns.iter().map(|g| &g.weapon_stem).collect::<Vec<_>>()))
        .clone();
    let beside = fifty.weapon.nearby_suppression_radius * 0.6;
    let sq = w.squads.get_mut(&car).unwrap();
    sq.secondary_weapons = vec![fifty];
    let hit = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let men = spawn(&mut w, &l, 1, "grenadier_squad_mp", beside, 1.0, 0.0).unwrap();
    let mut most = 0.0f32;
    for _ in 0..10 * SIM_TICK_HZ {
        w.squads.get_mut(&car).unwrap().shot_cooldown = 1.0e6;
        for (id, x, z) in [(hit, 0.0, 0.0), (men, beside, 1.0)] {
            put(&mut w, id, x, z, 0.0);
            let s = w.squads.get_mut(&id).unwrap();
            s.hold_fire = true;
            s.model_hps.fill(1.0e6);
        }
        w.step();
        most = most.max(w.squads[&men].suppression);
    }
    assert!(most > 0.0);
}
